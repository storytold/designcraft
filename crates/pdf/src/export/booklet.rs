use super::common::{tf, to_path};
use super::images::ImageContentCache;
use super::metadata::file_info_metadata;
use super::pipeline::print_color;
use super::*;

/// One PDF from several (a book's documents), every page carried over as vectors; each part
/// comes with its pages' sizes (points).
pub fn merge_pdfs(parts: &[(Vec<u8>, Vec<(f32, f32)>)], title: Option<&str>) -> Result<Vec<u8>> {
    write::guard(|| merge_pdfs_inner(parts, title))
}

fn merge_pdfs_inner(parts: &[(Vec<u8>, Vec<(f32, f32)>)], title: Option<&str>) -> Result<Vec<u8>> {
    let metadata = Metadata { creator: "DesignCraft".into(), producer: "DesignCraft".into(), title: title.map(str::to_owned), ..Default::default() };
    let mut writer = Writer::new(krilla::SerializeSettings::default(), metadata);
    let pdf = writer.document_mut();
    let mut pages = 0;
    let mut has_optional_content = false;
    for (bytes, sizes) in parts {
        let variant = crate::optional_content::prepare(&Arc::new(bytes.clone()), None)?;
        has_optional_content |= !sizes.is_empty() && variant.has_optional_content;
        // The pages' trim and bleed boxes (bleed and printer's marks) carry over too.
        let boxes = craft_pdf::syntax::Pdf::new(variant.data.clone()).map_err(|e| PdfError::Write(format!("{e:?}")))?;
        let src = krilla::pdf::Pdf::new(variant.data).map_err(|e| PdfError::Write(format!("{e:?}")))?;
        let doc = krilla::pdf::PdfDocument::new(Arc::new(src));
        for (i, &(w, h)) in sizes.iter().enumerate() {
            let size = Size::from_wh(w.max(1.0), h.max(1.0)).ok_or(PdfError::NoPages)?;
            let mut settings = PageSettings::new(size);
            if let Some(source) = boxes.pages().get(i) {
                // PDF boxes count up from the bottom, the writer's down from the top.
                let page_box = |key: &[u8]| {
                    let r = source.raw().get::<craft_pdf::syntax::object::Rect>(key)?;
                    krilla::geom::Rect::from_ltrb(r.x0 as f32, h - r.y1 as f32, r.x1 as f32, h - r.y0 as f32)
                };
                let (trim, bleed) = (page_box(b"TrimBox"), page_box(b"BleedBox"));
                // A page whose boxes are the whole sheet (no bleed, no marks) had none in a merge
                // before they were carried over, and gets none now.
                let inside = |r: &krilla::geom::Rect| r.width() < w - 0.01 || r.height() < h - 0.01;
                if trim.iter().chain(bleed.iter()).any(inside) {
                    settings = settings.with_trim_box(trim).with_bleed_box(bleed);
                }
            }
            let mut page = pdf.start_page_with(settings);
            let mut s = page.surface();
            #[cfg(all(test, not(target_arch = "wasm32")))]
            unwind_tests::inject(&mut s);
            s.draw_pdf_page(&doc, size, i);
            s.finish();
            page.finish();
            pages += 1;
        }
    }
    if pages == 0 {
        return Err(PdfError::NoPages);
    }
    let bytes = writer.finish().map_err(PdfError::from)?;
    if has_optional_content { crate::optional_content::register(&bytes) } else { Ok(bytes) }
}

/// File › Print Booklet: how pages pair up on printer spreads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BookletKind {
    /// Folded and stapled: pages padded to a multiple of 4, outer pages together.
    #[default]
    SaddleStitch,
    /// Two pages side by side in reading order.
    TwoUpConsecutive,
}

#[derive(Clone, Debug, Default)]
pub struct BookletOptions {
    pub kind: BookletKind,
    /// Gap between the two pages of a printer spread (points).
    pub space_between: f64,
    pub title: Option<String>,
    /// Sheet size (points, orientation applied). `None`: each sheet is the printer spread's size.
    /// A spread larger than the sheet is scaled down to fit; each spread is centred on its sheet.
    pub paper: Option<(f64, f64)>,
    /// The pages (0-based) in the booklet, in this order. `None`: every page.
    pub pages: Option<Vec<usize>>,
}

/// The printer spreads for `n` pages: (left, right) absolute page indices, `None` = blank.
pub fn booklet_pairs(n: usize, kind: BookletKind) -> Vec<(Option<usize>, Option<usize>)> {
    let page = |i: usize| (i < n).then_some(i);
    match kind {
        BookletKind::TwoUpConsecutive => (0..n.div_ceil(2)).map(|k| (page(2 * k), page(2 * k + 1))).collect(),
        BookletKind::SaddleStitch => {
            let m = n.div_ceil(4).max(1) * 4;
            (0..m / 2).map(|i| if i % 2 == 0 { (page(m - 1 - i), page(i)) } else { (page(i), page(m - 1 - i)) }).collect()
        }
    }
}

/// The sheet size for a printer spread of `spread` points, and where the spread goes on it:
/// scaled down to fit `paper` when larger (never up) and centred.
fn sheet_placement(spread: (f64, f64), paper: Option<(f64, f64)>) -> ((f64, f64), Affine) {
    let Some((w, h)) = paper.filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0) else {
        return (spread, Affine::IDENTITY);
    };
    let k = (w / spread.0).min(h / spread.1).min(1.0);
    let at = Affine::translate(((w - spread.0 * k) / 2.0, (h - spread.1 * k) / 2.0));
    ((w, h), at * Affine::scale(k))
}

/// An imposed PDF: two document pages per sheet, in booklet order.
pub fn export_booklet(doc: &Document, cache: &Cache, opts: &BookletOptions) -> Result<ExportReport> {
    write::guard(|| export_booklet_inner(doc, cache, opts))
}

fn export_booklet_inner(doc: &Document, cache: &Cache, opts: &BookletOptions) -> Result<ExportReport> {
    let pages: Vec<usize> = opts.pages.clone().unwrap_or_else(|| (0..doc.page_count()).collect());
    if let Some(bad) = pages.iter().find(|p| doc.page_loc(**p).is_none()) {
        return Err(PdfError::BadPage(bad.saturating_add(1)));
    }
    if pages.is_empty() {
        return Err(PdfError::NoPages);
    }
    let pdf_opts = PdfOptions { title: opts.title.clone(), ..PdfOptions::default() };
    let mut warnings = Vec::new();
    let cms = designcraft_color::cms::for_document(&doc.color_profiles);
    let (base, cmyk_icc) = if print_color(doc, &pdf_opts) {
        let (settings, icc, warning) = crate::pdfx::print_settings_and_profile_with(&cms, false)?;
        warnings.extend(warning);
        (settings, Some(icc))
    } else {
        (krilla::SerializeSettings::default(), None)
    };
    let settings = krilla::SerializeSettings { compress_content_streams: true, ..base };
    let metadata = file_info_metadata(doc, opts.title.as_deref(), None);
    let mut writer = Writer::new(settings, metadata);
    let pdf = writer.document_mut();
    let mut ex = Exporter {
        drawing_items: Vec::new(),
        inks: crate::inks::ink_set(doc),
        doc,
        cache,
        composed: HashMap::new(),
        opts: &pdf_opts,
        // A booklet gets no form fields, so a field frame's text is the only thing showing it.
        field_items: Default::default(),
        clip: Rect::ZERO,
        warnings,
        images: HashMap::new(),
        outputs: HashMap::new(),
        images_by_content: ImageContentCache::default(),
        cmyk_decode: super::Budget::new(super::images::MAX_CMYK_DECODE_BYTES),
        font_copy: super::Budget::new(super::images::MAX_FONT_COPY_BYTES),
        placed_widths: HashMap::new(),
        #[cfg(test)]
        image_conversions: 0,
        pdfs: HashMap::new(),
        variants: HashMap::new(),
        kept_layers: HashMap::new(),
        has_optional_content: false,
        show_groups: HashMap::new(),
        #[cfg(test)]
        pdf_preparations: 0,
        layer_error: None,
        // krilla's default.
        version: PdfVersion::Pdf17,
        too_new: Vec::new(),
        svgs: HashMap::new(),
        fonts: HashMap::new(),
        reverse_cmaps: HashMap::new(),
        rgb_only: false,
        srgb: false,
        to_cmyk: None,
        x1a_process: None,
        cms: cms.clone(),
        tags: Vec::new(),
        story_tags: HashMap::new(),
        tag_story: None,
        tag_through: false,
        tag_anchor: None,
        anchored_tags: std::collections::BTreeMap::new(),
        text_area: None,
        para_tags: HashMap::new(),
    };
    let page = |i: Option<usize>| i.and_then(|i| pages.get(i).copied());
    let pairs: Vec<_> = booklet_pairs(pages.len(), opts.kind).into_iter().map(|(l, r)| (page(l), page(r))).collect();
    // Each page is drawn in its own area of its spread.
    let page_area = |si: usize, pi: usize| {
        let p = &doc.spreads[si].pages[pi];
        Rect::new(p.x, 0.0, p.x + p.width, p.height)
    };
    let views: Vec<(usize, Rect)> =
        pairs.iter().flat_map(|(l, r)| [l, r]).filter_map(|abs| abs.and_then(|a| doc.page_loc(a))).map(|(si, pi)| (si, page_area(si, pi))).collect();
    ex.placed_widths = ex.placed_widths_on(&views);
    // Sheet size from the largest page.
    let (mut pw, mut ph) = (0.0f64, 0.0f64);
    for i in &pages {
        if let Some((si, pi)) = doc.page_loc(*i) {
            let p = &doc.spreads[si].pages[pi];
            pw = pw.max(p.width);
            ph = ph.max(p.height);
        }
    }
    let gap = opts.space_between.max(0.0);
    let spread = (2.0 * pw + gap, ph);
    let (sheet, placement) = sheet_placement(spread, opts.paper);
    let size = Size::from_wh(sheet.0 as f32, sheet.1 as f32).ok_or(PdfError::NoPages)?;
    for (left, right) in &pairs {
        let mut page = pdf.start_page_with(PageSettings::new(size));
        let mut s = page.surface();
        #[cfg(all(test, not(target_arch = "wasm32")))]
        unwind_tests::inject(&mut s);
        s.push_transform(&tf(placement));
        for (slot, abs) in [(0.0, left), (pw + gap, right)] {
            let Some((si, pi)) = abs.and_then(|a| doc.page_loc(a)) else { continue };
            let p = &doc.spreads[si].pages[pi];
            let r = page_area(si, pi);
            // Pages narrower than the slot sit against the fold.
            let dx = if slot == 0.0 { pw - p.width } else { 0.0 };
            s.push_transform(&tf(Affine::translate((slot + dx - p.x, (ph - p.height) / 2.0))));
            ex.clip = r;
            if let Some(clip) = to_path(&r.to_path(0.1)) {
                s.push_clip_path(&clip, &FillRule::NonZero);
                ex.spread(&mut s, si);
                s.pop();
            }
            s.pop();
        }
        s.pop();
        s.finish();
        page.finish();
    }
    ex.check_placed_versions()?;
    if let Some(error) = ex.layer_error {
        return Err(error);
    }
    let mut bytes = writer.finish().map_err(PdfError::from)?;
    if ex.has_optional_content {
        bytes = crate::optional_content::register(&bytes)?;
    }
    let mut warnings = ex.warnings;
    bytes = crate::default_cmyk::attach(bytes, cmyk_icc.as_deref(), &cms, Standard::None, &mut warnings)?;
    warnings.dedup();
    Ok(ExportReport { bytes, pages: pairs.len(), warnings })
}
