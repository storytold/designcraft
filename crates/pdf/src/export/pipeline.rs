use super::common::{tf, to_path};
use super::images::ImageContentCache;
use super::metadata::{date_time, export_time, file_info_metadata};
use super::*;

/// Export `doc` as PDF bytes.
pub fn export_pdf(doc: &Document, cache: &Cache, opts: &PdfOptions) -> Result<Vec<u8>> {
    export_pdf_with_report(doc, cache, opts).map(|r| r.bytes)
}

/// One output page: a document page or a spread, in spread coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    /// The spread it shows (0-based).
    pub spread: usize,
    /// The document pages it shows (0-based), in the order the spread lists them.
    pub pages: Vec<usize>,
    /// The page, or the pages of the spread together: the TrimBox.
    pub trim: Rect,
    /// `trim` with the bleed the export draws: the BleedBox.
    pub bleed: Rect,
    /// `trim` with the slug area and the bleed, when the export includes the slug: what lies in it prints.
    pub slug: Option<Rect>,
    /// What the marks reach, when any is on.
    pub marks: Option<Rect>,
    /// The whole output page: the MediaBox.
    pub media: Rect,
    /// Page name(s) for the page-information mark.
    pub label: String,
}

impl Sheet {
    /// The part that page content is drawn in: the slug area when it is included, else the bleed.
    pub(crate) fn shown(&self) -> Rect {
        self.slug.unwrap_or(self.bleed)
    }

    /// Distance from the page to its marks: their offset, but never inside the bleed.
    pub fn mark_start(&self, marks: &crate::Marks) -> f64 {
        let (trim, bleed) = (self.trim, self.bleed);
        mark_start(marks, [trim.y0 - bleed.y0, bleed.y1 - trim.y1, trim.x0 - bleed.x0, bleed.x1 - trim.x1])
    }
}

/// How long a crop mark is, and how deep the band around the page that holds the marks.
pub(crate) const MARK_LEN: f64 = 18.0;

/// The longest side of a PDF page, in points (200 in).
const MAX_PAGE_SIDE: f64 = 14_400.0;

/// `r` grown on each side (top, bottom, left, right).
pub(super) fn outset(r: Rect, [top, bottom, left, right]: [f64; 4]) -> Rect {
    Rect::new(r.x0 - left, r.y0 - top, r.x1 + right, r.y1 + bottom)
}

/// Whether a layer's items go into the PDF.
pub fn layer_exported(layer: &designcraft_doc::Layer) -> bool {
    layer.visible && layer.printable
}

/// Whether an item and everything inside it go into the PDF, its layer aside.
pub fn item_exported(it: &Item) -> bool {
    !it.hidden && !it.nonprinting
}

/// The items PDF export draws inside `it`: every item pasted into a frame (a frame keeps the
/// states of a multi-state group converted to it, and draws them all), or a group's shown
/// children (only the active state of a multi-state object).
pub fn drawn_children(it: &Item) -> impl Iterator<Item = &Arc<Item>> {
    let nested = it.has_nested_items();
    it.children().iter().filter(move |_| nested).chain(it.shown_children().filter(move |_| !nested))
}

/// The parent pages' items that page `pi` of spread `si` shows, on exported layers, each with the
/// offset that moves it onto the page: the parent's bases first, then the parent. None when the
/// page hides parent items; the items the page overrides are left out (their overrides are the
/// spread's own items).
pub fn shown_parent_items(doc: &Document, si: usize, pi: usize) -> Vec<(Affine, &Arc<Item>)> {
    let Some(page) = doc.spreads.get(si).and_then(|sp| sp.pages.get(pi)).filter(|page| page.show_parent_items) else { return Vec::new() };
    // What the canvas hides: this page's overrides and those of the parent pages behind it.
    let overridden = doc.overridden_parent_items(SpreadRef::Doc(si), pi);
    let mut out = Vec::new();
    for (ppi, ppage) in doc.shown_parent_pages(SpreadRef::Doc(si), pi) {
        let Some(parent) = doc.parents.get(ppi) else { continue };
        let Some(ppg) = parent.pages.get(ppage) else { continue };
        let dx = page.x - ppg.x;
        for it in &parent.items {
            if overridden.contains(&it.id) || !doc.layer(it.layer).is_some_and(layer_exported) {
                continue;
            }
            // Parent items belong to the parent page they sit on.
            if parent.page_at_x(it.bounds().center().x) != Some(ppage) && parent.pages.len() > 1 {
                continue;
            }
            out.push((Affine::translate((dx, 0.0)), it));
        }
    }
    out
}

/// Every item of spread `si` that goes into the PDF, with its parent's transform: the items on
/// exported layers, leaving out hidden and non-printing items with everything inside them.
pub(crate) fn exported_items(doc: &Document, si: usize) -> Vec<(Affine, &Item)> {
    let Some(sp) = doc.spreads.get(si) else { return Vec::new() };
    let mut stack: Vec<(Affine, &Item)> =
        sp.items.iter().filter(|it| doc.layer(it.layer).is_some_and(layer_exported)).map(|it| (Affine::IDENTITY, &**it)).collect();
    let mut out = Vec::new();
    while let Some((xf, it)) = stack.pop() {
        if !item_exported(it) {
            continue;
        }
        stack.extend(it.shown_children().map(|c| (xf * it.xf, &**c)));
        out.push((xf, it));
    }
    out
}

pub(super) fn bleed_lr(side: PageSide, b: [f64; 4]) -> (f64, f64) {
    // Bleed is top, bottom, inside, outside; single-sided pages read inside as left.
    if side == PageSide::Left { (b[3], b[2]) } else { (b[2], b[3]) }
}

/// What each exported sheet draws, in spread space, for each document page it carries: the part of
/// the sheet that is that page's. A sheet draws every item of its spread and keeps what falls in its
/// slug area when it is included, else in its bleed rectangle (the trim rectangle when bleed is off),
/// so an item reaches a page when it overlaps this. The rectangle runs the sheet's whole height, slug
/// or bleed included, and the page's own width, with that amount added on a side that is the sheet's edge (both sides of a single page, the outer ones of
/// a spread). A gap on a spread belongs to the page on its left. Empty when the options name pages
/// the document does not have.
pub fn page_reach(doc: &Document, opts: &PdfOptions) -> Vec<(usize, Rect)> {
    let Ok(sheets) = page_sheets(doc, opts) else { return vec![] };
    let mut out = Vec::new();
    let mut next = 0;
    let starts: Vec<_> = doc
        .spreads
        .iter()
        .map(|spread| {
            let first = next;
            next += spread.pages.len();
            first
        })
        .collect();
    for sh in &sheets {
        let first = starts[sh.spread];
        let Some(sp) = doc.spreads.get(sh.spread) else { continue };
        let start = out.len();
        let shown = sh.shown();
        for page in sh.pages.iter().copied() {
            let Some(pg) = page.checked_sub(first).and_then(|i| sp.pages.get(i)) else { continue };
            let x0 = if pg.x <= sh.trim.x0 { shown.x0 } else { pg.x };
            let x1 = if pg.x + pg.width >= sh.trim.x1 { shown.x1 } else { pg.x + pg.width };
            out.push((page, Rect::new(x0, shown.y0, x1, shown.y1)));
        }
        let sheet = &mut out[start..];
        if sheet.len() > 1 {
            // Reading order can run right to left. Sweep in physical order and
            // keep the furthest edge so overlapping pages don't create false gaps.
            sheet.sort_unstable_by(|a, b| a.1.x0.total_cmp(&b.1.x0));
            let mut right = 0;
            for i in 1..sheet.len() {
                if sheet[right].1.x1 < sheet[i].1.x0 {
                    sheet[right].1.x1 = sheet[i].1.x0;
                }
                if sheet[i].1.x1 > sheet[right].1.x1 {
                    right = i;
                }
            }
            sheet.sort_unstable_by_key(|(page, _)| *page);
        }
    }
    out
}

/// The spread each exported PDF page shows (in page order).
pub fn sheet_spreads(doc: &Document, opts: &PdfOptions) -> Vec<usize> {
    page_sheets(doc, opts).map(|v| v.iter().map(|s| s.spread).collect()).unwrap_or_default()
}

/// The output pages an export of `doc` with `opts` writes, in order, with their boxes. The export itself takes them from
/// here, so what is worked out from them agrees with the PDF.
pub fn page_sheets(doc: &Document, opts: &PdfOptions) -> Result<Vec<Sheet>> {
    let count = doc.page_count();
    let pages: Vec<usize> = match &opts.pages {
        Some(v) => v.clone(),
        None => (0..count).collect(),
    };
    if pages.is_empty() {
        return Err(PdfError::NoPages);
    }
    if let Some(bad) = pages.iter().find(|p| **p >= count) {
        return Err(PdfError::BadPage(bad.saturating_add(1)));
    }
    let b = used_bleed(doc, opts);
    let slug = opts.slug_amounts(doc);
    let mut out: Vec<Sheet> = Vec::new();
    // Selection order can be arbitrary. Index once instead of walking all
    // preceding spreads again for each selected page.
    let locations: Vec<_> = doc.spreads.iter().enumerate().flat_map(|(si, sp)| (0..sp.pages.len()).map(move |pi| (si, pi))).collect();
    let mut seen_spreads = vec![false; doc.spreads.len()];
    for abs in pages {
        let (si, pi) = locations[abs];
        let sp: &Spread = &doc.spreads[si];
        // The sides of the pages at the left and right edges: inside and outside amounts follow them.
        let (pages, trim, left_side, right_side, label) = if opts.spreads {
            if seen_spreads[si] {
                continue;
            }
            seen_spreads[si] = true;
            let first = abs - pi;
            // The outer edges by position: a right-to-left spread lists its right page first.
            let outer = sp.outer_page_indices();
            let left = outer.and_then(|(l, _)| sp.pages.get(l)).map_or(PageSide::Single, |p| p.side);
            let right = outer.and_then(|(_, r)| sp.pages.get(r)).map_or(PageSide::Single, |p| p.side);
            let pages: Vec<usize> = (first..first + sp.pages.len()).collect();
            let names: Vec<String> = pages.iter().map(|&page| doc.page_name(page)).collect();
            (pages, sp.bounds(), left, right, names.join("–"))
        } else {
            let p = &sp.pages[pi];
            (vec![abs], p.bounds(), p.side, p.side, doc.page_name(abs))
        };
        let by_side = |amounts: [f64; 4]| [amounts[0], amounts[1], bleed_lr(left_side, amounts).0, bleed_lr(right_side, amounts).1];
        let (bleed, slug) = (by_side(b), slug.map(by_side));
        let media = outset(trim, crate::marks::print_margins(&opts.marks, bleed, slug));
        if media != trim && media.width().max(media.height()) > MAX_PAGE_SIDE {
            return Err(PdfError::PageTooLarge);
        }
        out.push(Sheet {
            spread: si,
            pages,
            trim,
            bleed: outset(trim, bleed),
            slug: slug.map(|slug| outset(trim, slug).union(outset(trim, bleed))),
            marks: marks_extent(&opts.marks, trim, bleed),
            media,
            label,
        });
    }
    Ok(out)
}

/// The bleed this export draws around a page (top, bottom, inside, outside): the document's, its
/// own, or none.
pub(crate) fn used_bleed(doc: &Document, opts: &PdfOptions) -> [f64; 4] {
    opts.bleed_amounts(doc)
}

/// Distance from the trim edge where marks start: the offset, but never inside the bleed.
pub(crate) fn mark_start(marks: &crate::Marks, bleed: [f64; 4]) -> f64 {
    bleed.iter().copied().fold(marks.offset.max(0.0), f64::max)
}

/// What `marks` reach around `trim`, none without a mark. `bleed` is on each side of the trim, in any order.
pub(crate) fn marks_extent(marks: &crate::Marks, trim: Rect, bleed: [f64; 4]) -> Option<Rect> {
    let reach = mark_start(marks, bleed) + MARK_LEN;
    marks.any().then(|| trim.inflate(reach, reach))
}

/// Whether an export is CMYK print output: transparency blends in CMYK, in the document's CMYK
/// working space or the Output destination when converting (which PDF/X also carries as its
/// output intent). True when the document blends in CMYK, in PDF/X, and with an Output colour
/// conversion to CMYK; RGB exports ([`crate::rgb_output`]: PDF/A, sRGB Output) are not.
pub fn print_color(doc: &Document, opts: &PdfOptions) -> bool {
    !crate::rgb_output(opts)
        && (doc.settings.blend_space == designcraft_doc::BlendSpace::Cmyk
            || opts.standard.is_pdfx()
            || opts.output.conversion != crate::ColorConversion::None)
}

/// The warning for a CMYK profile that couldn't be written (`warning`), which for a converting
/// export says that the colours are still for the destination.
pub(super) fn destination_warning(warning: Option<String>, to_cmyk: Option<&crate::color_out::CmykConverter>) -> Option<String> {
    match (warning, to_cmyk) {
        (Some(_), Some(conv)) => Some(format!(
            "Output: the profile of the destination `{}` couldn't be written to the PDF, so the file names Coated FOGRA39 while its colours are for the destination",
            conv.destination().settings().cmyk
        )),
        (warning, _) => warning,
    }
}

/// Like [`export_pdf`], also returning warnings about approximated or dropped features. Colours
/// are written in `doc`'s own colour context (its profiles and intents over the working settings),
/// whichever document is shown.
pub fn export_pdf_with_report(doc: &Document, cache: &Cache, opts: &PdfOptions) -> Result<ExportReport> {
    if let Some((doc, cache, opts)) = crate::text_as_black(doc, cache, opts) {
        return export_pdf_with_report(&doc, &cache, &opts);
    }
    let scoped = opts.scope.document(doc);
    write::guard(|| export_pdf_with_report_inner(&scoped, cache, opts, &designcraft_color::cms::for_document(&doc.color_profiles)))
}

/// [`export_pdf_with_report`] with the colour settings of `cms` for the print output, rather than
/// the process-wide ones other tests share.
#[cfg(test)]
pub(crate) fn export_pdf_with_cms(doc: &Document, cache: &Cache, opts: &PdfOptions, cms: &designcraft_color::cms::Cms) -> Result<ExportReport> {
    write::guard(|| export_pdf_with_report_inner(doc, cache, opts, cms))
}

/// Whether a PDF of this standard gets its form fields (`add_form_fields` leaves them out of
/// PDF/X and PDF/A).
pub(crate) fn form_fields_exported(standard: Standard) -> bool {
    !matches!(standard, Standard::PdfX4 | Standard::PdfX1a | Standard::PdfA2b)
}

/// Whether buttons carry their actions as push-button fields with event actions: an interactive
/// PDF of a standard that takes form fields. Otherwise a button keeps one link annotation.
pub(crate) fn buttons_interactive(opts: &PdfOptions) -> bool {
    opts.media && form_fields_exported(opts.standard)
}

/// Form fields (Buttons and Forms) and, for interactive PDF, video and sound; not in PDF/X
/// or PDF/A: this update comes after krilla's validator ran, and its NeedAppearances fields and
/// Screen annotations aren't allowed in PDF/A.
///
/// `hide_field_text`: the export left the field frames' text out for their widgets, and wrote
/// buttons without links where they become push-button fields ([`buttons_interactive`]). On the
/// second pass it is false: the text is drawn and buttons are links, so no field or button widget is
/// added, or it would sit over text that can still be extracted (#3659). Media is still added.
///
/// False when fields were left out because the written file's structure couldn't be read, so the
/// frames whose text stood in for their widgets must be drawn again, and buttons written as links.
fn add_form_fields(
    bytes: &mut Vec<u8>,
    warnings: &mut Vec<String>,
    doc: &Document,
    cache: &Cache,
    sheets: &[Sheet],
    opts: &PdfOptions,
    hide_field_text: bool,
) -> bool {
    let fields = if opts.form_fields { crate::forms::collect(doc, sheets) } else { Vec::new() };
    let media = if opts.media { crate::forms::collect_media(doc, sheets) } else { Vec::new() };
    let interactive = buttons_interactive(opts) && hide_field_text;
    let buttons = interactive && crate::forms::actions::any(doc, sheets);
    // The button pass also hides the widgets of form fields that start hidden.
    let actions = buttons || (interactive && crate::forms::actions::any_hidden_field(doc, sheets));
    if fields.is_empty() && media.is_empty() && !buttons {
        return true;
    }
    if !form_fields_exported(opts.standard) {
        warnings.push(format!("{}: form fields and media were left out", opts.standard.label()));
        return true;
    }
    let fields = if hide_field_text {
        fields
    } else {
        if !fields.is_empty() {
            warnings.push("form fields couldn't be added to this PDF; their frame text is drawn instead".into());
        }
        Vec::new()
    };
    if fields.is_empty() && media.is_empty() && !buttons {
        return true;
    }
    match crate::forms::add_fields(&*bytes, &fields, &media) {
        Some((b, widgets)) => {
            *bytes = b;
            if actions {
                let placed: Vec<_> = crate::forms::field_ids(doc, sheets)
                    .into_iter()
                    .zip(&fields)
                    .zip(widgets)
                    .filter_map(|((id, f), w)| Some((id, f.0, w?)))
                    .collect();
                match crate::forms::actions::add(bytes, doc, cache, sheets, &placed) {
                    Some(b) => *bytes = b,
                    // The pages drew buttons with no link and their targets behind optional content:
                    // the export is redone with links, and that pass warns.
                    None => return false,
                }
            }
            true
        }
        None => {
            let what = if buttons { "form fields, media and button actions" } else { "form fields and media" };
            warnings.push(format!("{what} couldn't be added to this PDF"));
            // Media alone leaves no frame text behind, so only fields need the export redone; so do
            // buttons, which got no link and whose hidden targets sit behind optional content.
            fields.is_empty() && !buttons
        }
    }
}

fn export_pdf_with_report_inner(doc: &Document, cache: &Cache, opts: &PdfOptions, cms: &designcraft_color::cms::Cms) -> Result<ExportReport> {
    let placeholders = opts.placeholder_graphics.then(|| doc.with_placeholder_graphics());
    export_with_form_fields(placeholders.as_ref().unwrap_or(doc), cache, opts, cms, true)
}

/// The optional content groups of the items buttons show or hide, made before the pages draw them,
/// and every text anchor as a named destination, so jumps from other files resolve; where names
/// repeat, the earliest page wins.
fn add_button_targets(
    pdf: &mut krilla::Document,
    doc: &Document,
    cache: &Cache,
    sheets: &[Sheet],
) -> HashMap<designcraft_doc::ItemId, krilla::optional_content::OcgId> {
    let mut groups = HashMap::new();
    for (id, visible) in crate::forms::actions::show_groups(doc, sheets) {
        groups.insert(id, pdf.add_optional_content_group(crate::forms::actions::show_group_name(id), visible));
    }
    let index = cache.xref_index(doc);
    let mut anchors: Vec<(usize, &str)> = doc
        .stories
        .values()
        .flat_map(|st| st.anchors.iter())
        .filter(|a| !a.name.is_empty())
        .filter_map(|a| Some((crate::links::sheet_of_page(doc, sheets, index.page_index(a.id)?)?, a.name.as_str())))
        .collect();
    anchors.sort_by_key(|(i, _)| *i);
    for (i, name) in anchors {
        let dest = krilla::destination::XyzDestination::new(i, krilla::geom::Point::from_xy(0.0, 0.0));
        // A repeated name keeps its first destination.
        let _ = pdf.register_named_destination(krilla::destination::NamedDestination::new(name.to_string(), dest));
    }
    groups
}

/// One warning per item of the exported pages that starts hidden until triggered with no action in
/// an interactive PDF able to show it.
fn never_shown_warnings(doc: &Document, sheets: &[Sheet]) -> Vec<String> {
    crate::forms::actions::never_shown(doc, sheets)
        .into_iter()
        .map(|it| {
            let name = if it.name.is_empty() { format!("Object {}", it.id.0) } else { it.name.clone() };
            format!("\"{name}\" is hidden until triggered, but no action in this PDF shows it")
        })
        .collect()
}

/// One warning per item that starts hidden until triggered but that an interactive PDF draws
/// visible: each item [`Exporter::visit_drawn`] visits on `sheets` that starts hidden and is drawn
/// neither in a show/hide group of its own nor inside an item whose group starts off. Groups are
/// made only for the spreads' own items, so this is an item on a parent page, anchored in text or
/// in a state a frame draws with the rest.
fn never_hidden_warnings(ex: &mut Exporter, doc: &Document, sheets: &[Sheet]) -> Vec<String> {
    let starts_off: std::collections::HashSet<designcraft_doc::ItemId> =
        crate::forms::actions::show_groups(doc, sheets).into_iter().filter(|&(_, visible)| !visible).map(|(id, _)| id).collect();
    let views: Vec<(usize, Rect)> = sheets.iter().map(|sh| (sh.spread, sh.shown())).collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    ex.visit_drawn(&views, &mut |drawn| {
        let super::walk::Drawn::Item(it, _, outer) = drawn else { return };
        if crate::forms::actions::starts_hidden(it)
            && !starts_off.contains(&it.id)
            && !outer.iter().any(|id| starts_off.contains(id))
            && seen.insert(it.id)
        {
            let name = if it.name.is_empty() { format!("Object {}", it.id.0) } else { it.name.clone() };
            out.push(format!("\"{name}\" is hidden until triggered, but this PDF can't hide it where it is drawn, so it shows"));
        }
    });
    out
}

/// The warning for the button actions a PDF without push-button fields leaves out, if any.
/// `failed`: the PDF was to be interactive, but its fields couldn't be added.
fn left_out_warning(doc: &Document, sheets: &[Sheet], opts: &PdfOptions, failed: bool) -> Option<String> {
    let n = crate::forms::actions::left_out(doc, sheets);
    if failed {
        return crate::forms::actions::any(doc, sheets).then(|| {
            let lost = if n > 0 { format!(", and {n} button actions were left out") } else { String::new() };
            format!("button actions couldn't be added to this PDF: each button keeps at most one link{lost}")
        });
    }
    (n > 0).then(|| {
        if form_fields_exported(opts.standard) {
            format!("{n} button actions were left out: only an interactive PDF carries them")
        } else {
            format!("{}: {n} button actions were left out", opts.standard.label())
        }
    })
}

/// How an export writes its colours: what [`color_output`] makes of the options before anything is drawn.
pub(super) struct ColorOutput {
    /// The Output conversion into a CMYK destination.
    to_cmyk: Option<std::sync::Arc<crate::color_out::CmykConverter>>,
    /// The conversion of RGB process colour for PDF/X-1a.
    x1a_process: Option<crate::pdfx1a::ProcessConversion>,
    /// The writer's settings for the output's colours.
    base: krilla::SerializeSettings,
    /// The CMYK profile the file names, for CMYK print output.
    cmyk_icc: Option<Vec<u8>>,
}

/// All that [`color_output`] reads of a document and the export options.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ColorRequest {
    standard: Standard,
    output: crate::OutputSettings,
    /// Whether the export is CMYK print output ([`print_color`]).
    print: bool,
}

impl ColorRequest {
    pub(super) fn of(doc: &Document, opts: &PdfOptions) -> Self {
        Self { standard: opts.standard, output: opts.output.clone(), print: print_color(doc, opts) }
    }
}

/// The colours of an export that asks for `opts`, in the colour settings `cms`. Everything the export refuses about them
/// it refuses here, so [`super::check_colors`] says the same without exporting.
pub(super) fn color_output(opts: &ColorRequest, cms: &designcraft_color::cms::Cms, warnings: &mut Vec<String>) -> Result<ColorOutput> {
    crate::check_output(&opts.output)?;
    // Output: colour conversion to a CMYK destination; PDF/A stays RGB. Into sRGB the export
    // writes RGB only (`rgb_only`), which PDF/X can't be.
    let srgb = crate::srgb_destination(&opts.output);
    let to_cmyk = match opts.standard {
        Standard::PdfA2b if opts.output.conversion != crate::ColorConversion::None && !srgb => {
            warnings.push("PDF/A: Output colour conversion was left out (PDF/A exports are RGB)".to_string());
            None
        }
        Standard::PdfA2b => None,
        s if srgb => {
            if s.is_pdfx() {
                warnings.push(format!("{}: the sRGB destination was left out (PDF/X output is CMYK)", s.label()));
            }
            None
        }
        _ => crate::color_out::CmykConverter::with_source(&opts.output, std::sync::Arc::new(cms.clone()))?,
    };
    if !opts.print {
        return Ok(ColorOutput { to_cmyk, x1a_process: None, base: krilla::SerializeSettings::default(), cmyk_icc: None });
    }
    // An output intent only for PDF/X, as in InDesign; a converting export blends in, and
    // names as its output intent, the destination.
    let intent_cms = to_cmyk.as_ref().map_or(cms, |conv| conv.destination());
    let (settings, icc, warning) = crate::pdfx::print_settings_and_profile_with(intent_cms, opts.standard.is_pdfx())?;
    let mut x1a_process = None;
    if opts.standard == Standard::PdfX1a {
        crate::pdfx1a::check_intent(intent_cms, warning.is_some())?;
        // Without an Output conversion only: the converter turns every RGB colour into the
        // destination's CMYK itself, from the same display RGB, intent and black point compensation.
        if to_cmyk.is_none() {
            let profile = crate::pdfx::output_profile(intent_cms, warning.is_some());
            let colors = intent_cms.settings();
            x1a_process = crate::pdfx1a::ProcessConversion::new(&profile, colors.intent, colors.bpc);
        }
    }
    // The profile written then no longer names the space the colours were converted for.
    warnings.extend(destination_warning(warning, to_cmyk.as_deref()));
    let pdfx_version = (opts.standard == Standard::PdfX4).then(|| "PDF/X-4".to_string());
    Ok(ColorOutput { to_cmyk, x1a_process, base: krilla::SerializeSettings { pdfx_version, ..settings }, cmyk_icc: Some(icc) })
}

/// `hide_field_text`: leave a form-field frame's text out of the page for its widget (unless `PdfOptions::field_text`), and draw it
/// instead when the fields can't be added (the export is redone once without this). The redo
/// also writes buttons as links, without push-button fields or show/hide groups.
fn export_with_form_fields(
    doc: &Document,
    cache: &Cache,
    opts: &PdfOptions,
    cms: &designcraft_color::cms::Cms,
    hide_field_text: bool,
) -> Result<ExportReport> {
    crate::check_compression(&opts.compression)?;
    let sheets = page_sheets(doc, opts)?;
    let (version, archival) = match opts.standard {
        Standard::None => (PdfVersion::Pdf17, None),
        // PDF/X-1a starts as the PDF/X-4 print file, then is flattened.
        Standard::PdfX4 | Standard::PdfX1a => (PdfVersion::Pdf16, None),
        Standard::PdfA2b => (PdfVersion::Pdf17, Some(Archival::A2_B)),
    };
    let configuration = write::configuration(version, archival)?;
    let mut warnings = Vec::new();
    let ColorOutput { to_cmyk, x1a_process, base, cmyk_icc } = color_output(&ColorRequest::of(doc, opts), cms, &mut warnings)?;
    let settings = krilla::SerializeSettings { compress_content_streams: opts.compress, configuration, ..base };
    let title = opts.title.clone().unwrap_or_else(|| doc.title.clone());
    let created = opts.created.or_else(export_time);
    let metadata = Metadata { created: created.map(date_time), ..file_info_metadata(doc, opts.title.as_deref(), opts.author.as_deref()) };
    let display_doc_title = metadata.title.as_deref().is_some_and(|title| !title.trim().is_empty());
    let mut writer = Writer::new(settings, metadata);
    let pdf = writer.document_mut();

    let mut ex = Exporter {
        drawing_items: Vec::new(),
        inks: crate::inks::ink_set(doc),
        doc,
        cache,
        composed: HashMap::new(),
        opts,
        field_items: if hide_field_text && opts.form_fields && !opts.field_text && form_fields_exported(opts.standard) {
            crate::forms::field_items(doc, &sheets)
        } else {
            Default::default()
        },
        clip: Rect::ZERO,
        warnings,
        images: HashMap::new(),
        outputs: HashMap::new(),
        images_by_content: ImageContentCache::default(),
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
        version,
        too_new: Vec::new(),
        svgs: HashMap::new(),
        fonts: HashMap::new(),
        reverse_cmaps: HashMap::new(),
        used_fonts: HashMap::new(),
        rgb_only: crate::rgb_output(opts),
        srgb: crate::srgb_destination(&opts.output) && crate::rgb_output(opts),
        to_cmyk,
        x1a_process,
        cms: std::sync::Arc::new(cms.clone()),
        tags: Vec::new(),
        story_tags: HashMap::new(),
        tag_story: None,
        tag_through: false,
        tag_anchor: None,
        anchored_tags: std::collections::BTreeMap::new(),
        text_area: None,
        para_tags: HashMap::new(),
    };
    let views: Vec<(usize, Rect)> = sheets.iter().map(|sh| (sh.spread, sh.shown())).collect();
    ex.placed_widths = ex.placed_widths_on(&views);
    if archival.is_some() {
        ex.warn("PDF/A: CMYK colours were converted to RGB (no CMYK output intent profile is available yet)");
    }
    if let Some(o) = crate::links::outline(doc, &sheets) {
        pdf.set_outline(o);
    }
    // The redo after the fields couldn't be added writes buttons as links.
    let interactive = buttons_interactive(opts) && hide_field_text;
    if interactive {
        ex.show_groups = add_button_targets(pdf, doc, cache, &sheets);
    }
    // Link annotations on tagged text by (story, paragraph), for the structure tree.
    let mut link_tags: HashMap<(designcraft_doc::StoryId, usize), Vec<Identifier>> = HashMap::new();
    let mut subset_fallbacks = Vec::new();
    for (sheet_idx, sh) in sheets.iter().enumerate() {
        let size = Size::from_wh(sh.media.width().max(1.0) as f32, sh.media.height().max(1.0) as f32).ok_or(PdfError::NoPages)?;
        let local = |r: Rect| {
            krilla::geom::Rect::from_ltrb(
                (r.x0 - sh.media.x0) as f32,
                (r.y0 - sh.media.y0) as f32,
                (r.x1 - sh.media.x0) as f32,
                (r.y1 - sh.media.y0) as f32,
            )
        };
        let settings = PageSettings::new(size).with_trim_box(local(sh.trim)).with_bleed_box(local(sh.bleed));
        let mut page = pdf.start_page_with(settings);
        let mut s = page.surface();
        #[cfg(all(test, not(target_arch = "wasm32")))]
        unwind_tests::inject(&mut s);
        s.push_transform(&tf(Affine::translate(-sh.media.origin().to_vec2())));
        ex.clip = sh.shown();
        if let Some(clip) = to_path(&sh.shown().to_path(0.1)) {
            s.push_clip_path(&clip, &FillRule::NonZero);
            ex.spread(&mut s, sh.spread);
            s.pop();
        }
        if opts.tagged {
            s.start_tagged(ContentTag::Artifact(Artifact::new(ArtifactType::Page, None)));
        }
        let first = doc.first_page_of_spread(sh.spread);
        for page in &sh.pages {
            ex.guides(&mut s, sh.spread, page.saturating_sub(first), 1.0);
        }
        ex.marks(&mut s, sh, &title, created);
        // Every glyph the pages use is drawn by now.
        if sheet_idx + 1 == sheets.len() {
            subset_fallbacks = ex.complete_fonts(&mut s);
        }
        if opts.tagged {
            s.end_tagged();
        }
        s.pop();
        s.finish();
        let (plain, linked) = crate::links::annotations(doc, cache, &sheets, sheet_idx, interactive);
        for a in plain {
            page.add_annotation(a);
        }
        for (a, key) in linked {
            if opts.tagged && ex.story_tags.contains_key(&key.0) {
                link_tags.entry(key).or_default().push(page.add_tagged_annotation(a));
            } else {
                page.add_annotation(a);
            }
        }
        page.finish();
    }
    if opts.tagged {
        pdf.set_tag_tree(ex.tag_tree(link_tags));
    }
    let button_warnings: Vec<String> = if interactive {
        never_shown_warnings(doc, &sheets).into_iter().chain(never_hidden_warnings(&mut ex, doc, &sheets)).collect()
    } else {
        left_out_warning(doc, &sheets, opts, buttons_interactive(opts)).into_iter().collect()
    };
    ex.check_placed_versions()?;
    if let Some(error) = ex.layer_error {
        return Err(error);
    }
    let mut bytes = writer.finish().map_err(PdfError::from)?;
    let mut warnings = ex.warnings;
    let widget_frames = ex.field_items;
    if ex.has_optional_content {
        bytes = crate::optional_content::register(&bytes)?;
    }
    let added = add_form_fields(&mut bytes, &mut warnings, doc, cache, &sheets, opts, hide_field_text);
    warnings.extend(button_warnings);
    if !added && hide_field_text {
        // The field frames' text was left out for widgets that never arrived: export again with it
        // drawn, so the page shows the text rather than nothing (#2810).
        return export_with_form_fields(doc, cache, opts, cms, false);
    }
    if opts.standard == Standard::PdfX4 {
        // The XMP dates krilla doesn't write, then check the result after DefaultCMYK is attached.
        match crate::pdfx::make_pdfx4(&bytes, created) {
            Some(b) => bytes = b,
            None => warnings.push("PDF/X-4: the XMP metadata date couldn't be added".into()),
        }
    }
    bytes = crate::default_cmyk::attach(bytes, cmyk_icc.as_deref(), cms, opts.standard, &mut warnings)?;
    if opts.standard == Standard::PdfX4 {
        for issue in crate::pdfx::check_pdfx4(&bytes) {
            warnings.push(format!("PDF/X-4: {issue}"));
        }
    }
    if opts.standard == Standard::PdfX1a {
        bytes = crate::pdfx1a::flatten_x1a(&bytes, opts.flatten_dpi, &page_graphics(doc, &sheets), &mut warnings)?;
    }
    if display_doc_title {
        // Apply after standard conversion too: PDF/X-1a writes a new catalog when flattening.
        match crate::transitions::display_document_title(&bytes) {
            Some(b) => bytes = b,
            None => warnings.push("the PDF document title viewer preference couldn't be set".into()),
        }
    }
    warnings.dedup();
    Ok(ExportReport { bytes, pages: sheets.len(), warnings, of_settings: Vec::new(), subset_fallbacks, widget_frames })
}

/// Each sheet's name and the names of the graphics placed on it, for PDF/X-1a's errors.
fn page_graphics(doc: &Document, sheets: &[Sheet]) -> Vec<crate::pdfx1a::PageGraphics> {
    sheets
        .iter()
        .map(|sh| {
            let mut graphics: Vec<String> = Vec::new();
            for (xf, it) in exported_items(doc, sh.spread) {
                let Some(asset) = it.graphic().and_then(|g| doc.assets.get(&g.asset)) else { continue };
                let shown = xf.transform_rect_bbox(it.bounds()).intersect(sh.media);
                if shown.width() > 0.0 && shown.height() > 0.0 && !graphics.contains(&asset.name) {
                    graphics.push(asset.name.clone());
                }
            }
            crate::pdfx1a::PageGraphics { label: sh.label.clone(), graphics }
        })
        .collect()
}

/// `data` with its `%PDF-x.y` header (within the first 1024 bytes, where readers look for it)
/// changed from `from` to `to`, both the same length. `None` when the header isn't `from`.
pub(super) fn relabel_pdf_header(data: &[u8], from: &[u8], to: &[u8]) -> Option<Vec<u8>> {
    if from.len() != to.len() {
        return None;
    }
    let head = data.get(..data.len().min(1024))?;
    let at = head.windows(from.len()).position(|w| w == from)?;
    let mut out = data.to_vec();
    out.get_mut(at..at + to.len())?.copy_from_slice(to);
    Some(out)
}

/// `data` with every `/Version /1.7` changed to `/Version /1.6` in place, so the xref offsets
/// hold. The catalog's `/Version` wins over the header (TCPDF writes both), so relabelling the
/// header alone leaves the file a PDF 1.7. A catalog inside a compressed object stream is left as
/// it is, and the version check still names the file.
pub(super) fn relabel_catalog_version(mut data: Vec<u8>) -> Vec<u8> {
    const KEY: &[u8] = b"/Version";
    let mut from = 0;
    while let Some(at) = data.get(from..).and_then(|rest| rest.windows(KEY.len()).position(|w| w == KEY)) {
        let mut i = from + at + KEY.len();
        while data.get(i).is_some_and(|b| b" \t\r\n\x0c\0".contains(b)) {
            i += 1;
        }
        let ends = data.get(i + 4).is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'.');
        if data.get(i..i + 4) == Some(b"/1.7".as_slice())
            && ends
            && let Some(b) = data.get_mut(i + 3)
        {
            *b = b'6';
        }
        from = i;
    }
    data
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod second_pass_tests {
    use super::*;
    use designcraft_doc::build::NewDocument;
    use designcraft_doc::{ParaFormat, SpreadRef};

    /// The redo after a failed field insertion (`hide_field_text == false`) draws the field
    /// frame's text. If its own `add_form_fields` then succeeds, the widget must not land over
    /// that text and hide it but leave it extractable again (#3659, follow-up to #2915).
    #[test]
    fn the_second_pass_never_puts_a_widget_over_drawn_field_text() {
        let mut d = Document::new(&NewDocument { pages: 1, ..NewDocument::default() });
        let lid = d.default_layer();
        let (id, _) =
            d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 100.0, 300.0, 140.0), lid, "my private text", ParaFormat::default()).unwrap();
        d.item_mut(id).unwrap().form_field = Some(designcraft_doc::FormField {
            kind: designcraft_doc::FieldKind::TextField,
            name: "name".into(),
            value: String::new(),
            options: Vec::new(),
            multiline: false,
            required: false,
            font_size: 0.0,
        });
        let report =
            write::guard(|| export_with_form_fields(&d, &Cache::new(), &PdfOptions::default(), &designcraft_color::cms::active(), false)).unwrap();
        let has_widget = String::from_utf8_lossy(&report.bytes).contains("/AcroForm");
        let text = crate::tests::extract_text(&report.bytes).concat();
        assert!(!has_widget, "no field widget over drawn frame text");
        assert!(text.contains("my private text"), "the frame's text is drawn: {text:?}");
        assert!(report.warnings.iter().any(|w| w.contains("couldn't be added") && w.contains("frame text")), "{:?}", report.warnings);
    }

    /// Through the public export path: the first form-field insertion fails, so the export runs
    /// again with the frame text drawn and no widget. The retry still adds the media (#3659).
    #[test]
    fn the_second_pass_keeps_the_media_when_the_first_insertion_fails() {
        use designcraft_doc::{Asset, AssetData, AssetId, Content, Graphic, Item, ItemId, MediaOptions, Shape};

        let mut d = Document::new(&NewDocument { pages: 1, ..NewDocument::default() });
        let lid = d.default_layer();
        let (id, _) =
            d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 100.0, 300.0, 140.0), lid, "my private text", ParaFormat::default()).unwrap();
        d.item_mut(id).unwrap().form_field = Some(designcraft_doc::FormField {
            kind: designcraft_doc::FieldKind::TextField,
            name: "name".into(),
            value: String::new(),
            options: Vec::new(),
            multiline: false,
            required: false,
            font_size: 0.0,
        });
        let fresh = AssetId(d.alloc());
        let aid = d.add_asset(Asset {
            id: fresh,
            name: "clip.mp4".into(),
            mime: "video/mp4".into(),
            data: AssetData::embedded(vec![7u8; 64]),
            ..Default::default()
        });
        let mid = ItemId(d.alloc());
        let mut media = Item::new(mid, lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(36.0, 300.0, 200.0, 380.0)));
        media.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: aid,
            size: (164.0, 80.0),
            xf: Affine::translate((36.0, 300.0)),
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        media.media = Some(MediaOptions::default());
        d.insert_item(SpreadRef::Doc(0), media, None).unwrap();

        let opts = PdfOptions { media: true, ..Default::default() };
        let report = {
            let _fail_once = crate::forms::unreadable_tests::fail_next();
            export_pdf_with_report(&d, &Cache::new(), &opts).unwrap()
        };
        let bytes = String::from_utf8_lossy(&report.bytes);
        assert!(bytes.contains("/EmbeddedFile"), "the retry adds the media");
        assert!(!bytes.contains("/AcroForm"), "no widget over the drawn frame text");
        let text = crate::tests::extract_text(&report.bytes).concat();
        assert!(text.contains("my private text"), "the frame's text is drawn: {text:?}");
        assert!(report.warnings.iter().any(|w| w.contains("couldn't be added") && w.contains("frame text")), "{:?}", report.warnings);
    }
}
