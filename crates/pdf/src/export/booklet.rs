use super::common::{tf, to_path};
use super::images::ImageContentCache;
use super::metadata::{export_time, file_info_metadata};
use super::pipeline::{destination_warning, marks_extent, outset, print_color};
use super::sheets::draw_clipped;
use super::*;

mod plan;
pub use plan::{
    BookletConflict, BookletKind, BookletOptions, BookletPart, BookletPlan, BookletSpread, ConflictCode, ConflictLevel, MAX_BOOKLET_PARTS,
    plan_booklet,
};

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

/// Plans the booklet `opts` asks for ([`plan_booklet`]) and writes it; a plan that can't be written
/// is refused with its reason. The report's warnings hold the plan's conflicts too.
pub fn export_booklet(doc: &Document, cache: &Cache, opts: &BookletOptions) -> Result<ExportReport> {
    let plan = plan_booklet(doc, cache, opts)?;
    let mut report = write_booklet(doc, cache, opts, &plan)?;
    report.warnings.extend(plan.conflicts.into_iter().map(|c| c.message));
    Ok(report)
}

/// The imposed PDF of `plan`, which [`plan_booklet`] made of `doc` and `opts`: a page per printer
/// spread, in the order the plan lists them (a caller may drop or reorder them).
pub fn write_booklet(doc: &Document, cache: &Cache, opts: &BookletOptions, plan: &BookletPlan) -> Result<ExportReport> {
    let scoped = opts.pdf.scope.document(doc);
    write::guard(|| write_booklet_inner(&scoped, cache, opts, plan))
}

fn write_booklet_inner(doc: &Document, cache: &Cache, opts: &BookletOptions, plan: &BookletPlan) -> Result<ExportReport> {
    if let Some(refusal) = plan.refusal() {
        return Err(if refusal.code == ConflictCode::NoPages { PdfError::NoPages } else { PdfError::Unsupported(refusal.message.clone()) });
    }
    if plan.spreads.is_empty() {
        return Err(PdfError::NoPages);
    }
    // Only what [`BookletOptions::pdf`] says is read: the walk would otherwise tag or embed media.
    let pdf_opts = &PdfOptions { standard: Standard::None, spreads: false, tagged: false, media: false, ..opts.pdf.clone() };
    let mut warnings = Vec::new();
    let cms = designcraft_color::cms::for_document(&doc.color_profiles);
    let srgb = crate::srgb_destination(&pdf_opts.output);
    let to_cmyk = if srgb { None } else { crate::color_out::CmykConverter::with_source(&pdf_opts.output, cms.clone())? };
    let (base, cmyk_icc) = if print_color(doc, pdf_opts) {
        let blending = to_cmyk.as_ref().map_or(&*cms, |conv| conv.destination());
        let (settings, icc, warning) = crate::pdfx::print_settings_and_profile_with(blending, false)?;
        warnings.extend(destination_warning(warning, to_cmyk.as_deref()));
        (settings, Some(icc))
    } else {
        (krilla::SerializeSettings::default(), None)
    };
    let settings = krilla::SerializeSettings { compress_content_streams: pdf_opts.compress, ..base };
    let metadata = file_info_metadata(doc, pdf_opts.title.as_deref(), None);
    let mut writer = Writer::new(settings, metadata);
    let pdf = writer.document_mut();
    let mut ex = Exporter {
        drawing_items: Vec::new(),
        inks: crate::inks::ink_set(doc),
        doc,
        cache,
        composed: HashMap::new(),
        opts: pdf_opts,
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
        used_fonts: HashMap::new(),
        rgb_only: crate::rgb_output(pdf_opts),
        srgb,
        to_cmyk,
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
    let locate = |cell: Option<usize>| cell.and_then(|abs| doc.page_loc(abs));
    // Each page with the area of its document spread it draws, by printer spread and cell.
    type Drawn = (usize, (usize, usize), Rect);
    let drawn: Vec<Vec<Drawn>> = plan
        .spreads
        .iter()
        .map(|spread| {
            let pages = spread.cells.iter().enumerate().filter_map(|(cell, page)| Some((cell, locate(*page)?)));
            pages.filter_map(|(cell, at)| Some((cell, at, plan::cell_area(doc, opts, plan.parts.get(spread.part)?, spread, cell, at)?))).collect()
        })
        .collect();
    let views: Vec<(usize, Rect)> = drawn.iter().flatten().map(|(_, (si, _), area)| (*si, *area)).collect();
    ex.placed_widths = ex.placed_widths_on(&views);
    let title = pdf_opts.title.clone().unwrap_or_else(|| doc.title.clone());
    let created = pdf_opts.created.or_else(export_time);
    for (spread, pages) in plan.spreads.iter().zip(&drawn) {
        let part = plan.parts.get(spread.part).ok_or(PdfError::NoPages)?;
        let size = Size::from_wh(part.sheet_size.0 as f32, part.sheet_size.1 as f32).ok_or(PdfError::NoPages)?;
        let trim = Rect::new(0.0, 0.0, part.trim.0, part.trim.1);
        let mut settings = PageSettings::new(size);
        // Without marks and bleed the sheet's own box says all there is to say.
        if pdf_opts.marks.any() || part.bleed.iter().any(|side| *side > 0.0) {
            let paper = Rect::new(0.0, 0.0, part.sheet_size.0, part.sheet_size.1);
            let on_paper = |r: Rect| {
                let r = part.placement.matrix().transform_rect_bbox(r).intersect(paper);
                krilla::geom::Rect::from_ltrb(r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32)
            };
            settings = settings.with_trim_box(on_paper(trim)).with_bleed_box(on_paper(outset(trim, part.bleed)));
        }
        let mut page = pdf.start_page_with(settings);
        let mut s = page.surface();
        #[cfg(all(test, not(target_arch = "wasm32")))]
        unwind_tests::inject(&mut s);
        s.push_transform(&tf(part.placement.matrix()));
        // Paper wider than the spread and its margins would show what the margins cut off.
        let margins = if part.clipped { to_path(&outset(trim, part.margins).to_path(0.1)) } else { None };
        if let Some(clip) = &margins {
            s.push_clip_path(clip, &FillRule::NonZero);
        }
        for (cell, (si, pi), area) in pages {
            let Some(p) = doc.spreads.get(*si).and_then(|sp| sp.pages.get(*pi)) else { continue };
            let x = part.cell_x(*cell, spread.shifts.get(*cell).copied().unwrap_or(0.0));
            ex.clip = *area;
            draw_clipped(&mut s, Affine::translate((x - p.x, 0.0)), *area, |s| {
                ex.spread(s, *si);
                ex.guides(s, *si, *pi, part.placement.scale);
            });
        }
        if pdf_opts.marks.any() {
            let names: Vec<String> = spread.cells.iter().flatten().map(|abs| doc.page_name(*abs)).collect();
            let sheet = Sheet {
                spread: pages.first().map_or(0, |(_, (si, _), _)| *si),
                pages: spread.cells.iter().flatten().copied().collect(),
                trim,
                bleed: outset(trim, part.bleed),
                slug: None,
                marks: marks_extent(&pdf_opts.marks, trim, part.bleed),
                media: outset(trim, part.margins),
                label: names.join("–"),
            };
            ex.marks(&mut s, &sheet, &title, created);
        }
        if margins.is_some() {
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
    Ok(ExportReport { bytes, pages: plan.spreads.len(), warnings, of_settings: Vec::new(), subset_fallbacks: Vec::new() })
}
