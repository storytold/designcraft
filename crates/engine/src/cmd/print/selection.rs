//! Which pages a print job holds: document pages or parent pages, without hidden and (when asked) blank ones, in jobs by
//! layout and by page size. `file.print`, its summary and its layout all take their jobs from [`visible_jobs`].

use std::sync::Arc;

use designcraft_compose::Cache;
use designcraft_doc::page_range::{PageNumbering, resolve_page_range};
use designcraft_doc::{Document, OutputKind};
use designcraft_geom::{Rect, format_measure};
use designcraft_pdf::{BlankCheck, PdfError, PdfOptions, page_sheets};
use serde_json::{Value, json};

use super::color::ColorMode;
use super::order::{JobPages, PageOrder};
use super::{bool_opt, given};
use crate::cmd::{bad, export, export_batch, str_param};
use crate::{Result, Session};

const PRINT: &str = "file.print";
const PAGE_SIZES: &str = "file.pageSizes";

/// The most names `parentPages` takes.
const MAX_PARENT_NAMES: usize = 1000;
/// Sizes closer than this, in points, are one size.
const SAME_SIZE: f64 = 0.01;

const SEPARATOR: &str = "`pages`: `;` separates impositions and only file.printBooklet takes it";
/// The refusal of a range with nothing in it, such as `,` or an empty list.
const NO_PAGE: &str = "`pages` names no page";
/// The refusal of a print whose pages are all on hidden spreads.
const ALL_HIDDEN: &str = export::ONLY_HIDDEN;
const ALL_BLANK: &str = "no pages to print: every page in the range is blank";
const ALL_BLANK_OR_HIDDEN: &str = "no pages to print: every page in the range is blank or on a hidden spread";
/// Said when one job holds pages of several sizes.
pub(super) const SIZES_DIFFER: &str = "The pages differ in size; the printer's scaling is applied to each";

/// The parameters a print of the active document runs with for `given`: stored settings and page names resolved. A given
/// parameter of the wrong type and a range that names no page are refused here; what else is wrong with one is left to the
/// command that reads it.
pub(super) fn params(s: &Session, given: &Value) -> Result<Value> {
    given::check_print_types(given)?;
    // The layout makes no PDF, which is what reads it otherwise.
    crate::flattener::resolve(s, PRINT, given.get("flatten"))?;
    if str_param(given, "pages").is_some_and(|text| text.contains(';')) {
        return Err(bad(PRINT, SEPARATOR));
    }
    let p = export::effective_params(s, PRINT, OutputKind::Print, given)?;
    if export::pages_param(PRINT, &p, s.doc()?.doc.page_count()).is_ok_and(|pages| pages.is_some_and(|pages| pages.is_empty())) {
        return Err(bad(PRINT, NO_PAGE));
    }
    Ok(p)
}

/// The document `p` prints from: `doc` with its form fields as artwork ([`designcraft_pdf::with_printed_fields`]), and with
/// `parentPages` those parent pages after its own ([`Document::with_parent_pages`]), which are then the pages to print.
pub(super) fn printed_document(doc: &Arc<Document>, p: &Value) -> Result<Arc<Document>> {
    let laid = with_parents(doc, p)?;
    Ok(designcraft_pdf::with_printed_fields(&laid).map_or(laid, Arc::new))
}

fn with_parents(doc: &Arc<Document>, p: &Value) -> Result<Arc<Document>> {
    let Some(parents) = parent_spreads(doc, p)? else { return Ok(doc.clone()) };
    let range = p.get("pages").is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|text| !text.trim().is_empty()));
    if range {
        return Err(bad(PRINT, "`pages` doesn't apply when printing parent pages"));
    }
    if p.get("layouts").is_some_and(|v| !v.is_null()) {
        return Err(bad(PRINT, "`layouts` doesn't apply when printing parent pages"));
    }
    Ok(Arc::new(doc.with_parent_pages(&parents)))
}

/// The parent spreads `parentPages` names, in the document's order; `None` to print document pages.
fn parent_spreads(doc: &Document, p: &Value) -> Result<Option<Vec<usize>>> {
    let names = match p.get("parentPages") {
        None | Some(Value::Null | Value::Bool(false)) => return Ok(None),
        Some(Value::Bool(true)) => None,
        Some(Value::Array(names)) if names.is_empty() => {
            return Err(bad(PRINT, "`parentPages` is empty; use true for all or leave it out"));
        }
        Some(Value::Array(names)) if names.len() > MAX_PARENT_NAMES => {
            return Err(bad(PRINT, format!("too many `parentPages` (at most {MAX_PARENT_NAMES})")));
        }
        Some(v) => {
            let lower = |name: &Value| Some(name.as_str()?.trim().to_lowercase());
            let names: Option<Vec<String>> = v.as_array().and_then(|names| names.iter().map(lower).collect());
            Some(names.ok_or_else(|| bad(PRINT, "`parentPages` must be true, false or a list of parent page names"))?)
        }
    };
    if doc.parents.is_empty() {
        return Err(bad(PRINT, "`parentPages`: the document has no parent pages"));
    }
    let Some(names) = names else { return Ok(Some((0..doc.parents.len()).collect())) };
    let labels: Vec<String> =
        doc.parents.iter().map(|sp| sp.parent.as_ref().map(|parent| parent.label().trim().to_lowercase()).unwrap_or_default()).collect();
    if let Some(at) = names.iter().position(|name| !labels.contains(name)) {
        let typed = p["parentPages"][at].as_str().unwrap_or_default();
        return Err(bad(PRINT, format!("`parentPages`: no parent page `{typed}`")));
    }
    Ok(Some((0..labels.len()).filter(|&i| names.contains(&labels[i])).collect()))
}

/// The number (from 1) by which a print reports page `abs`: its place in the document, or among the parent pages it prints.
pub(super) fn position(doc: &Document, abs: usize) -> usize {
    let parents = doc.laid_parent_pages();
    if parents.contains(&abs) { abs - parents.start + 1 } else { abs + 1 }
}

/// A job's title and its 0-based pages in print order (`None`: every page of the document as it is).
pub(super) type JobList = Vec<(String, Option<Vec<usize>>)>;

/// The jobs of a print, before they are cut into groups of `pagesPerJob`.
pub(super) struct Jobs {
    pub(super) list: JobList,
    /// How many pages were left out because their spread is hidden.
    pub(super) skipped_hidden: usize,
    /// The pages (0-based) left out because they are blank, in the order asked for.
    pub(super) skipped_blank: Vec<usize>,
    /// How many different sizes the printed pages have.
    pub(super) sizes: usize,
    /// Whether one job holds pages of several sizes.
    pub(super) mixed: bool,
}

/// The jobs `p` asks for, on the document [`printed_document`] gives for it. Pages on hidden spreads leave first, then with
/// `printBlankPages: false` blank ones, then those `sequence` doesn't take. A layout with none left, whichever of these took
/// them, is no job, and a print without a job is refused. So is one with a page larger than a PDF page can be.
/// `separateSizes` makes a job for each size.
pub(super) fn visible_jobs(d: &Document, cache: &Cache, p: &Value, opts: &PdfOptions, order: &PageOrder) -> Result<Jobs> {
    let keep_blank = keeps_blank(p)?;
    let by_size = bool_opt(PRINT, p, "separateSizes", false)?;
    let scoped = opts.scope.document(d);
    let mut check = BlankCheck::new(&scoped, cache);
    let parents = d.laid_parent_pages();
    let parents: Option<Vec<usize>> = (!parents.is_empty()).then(|| parents.collect());
    let mut out = Jobs { list: Vec::new(), skipped_hidden: 0, skipped_blank: Vec::new(), sizes: 0, mixed: false };
    let mut sizes: Vec<PageSize> = Vec::new();
    let mut unmatched = false;
    for (title, pages) in layout_jobs(d, p)? {
        let base = pages.as_deref().or(parents.as_deref()).or(opts.pages.as_deref());
        let job = order.job_pages(d, base, |page| !keep_blank && prints_blank(&mut check, &scoped, page, opts));
        unmatched |= job.unmatched;
        let empty = job.is_empty();
        let JobPages { pages, hidden, blank, .. } = job;
        out.skipped_hidden += hidden;
        out.skipped_blank.extend(blank);
        if empty {
            continue;
        }
        let groups = page_sizes(d, pages.as_deref(), opts.spreads);
        for group in &groups {
            if !sizes.iter().any(|size| size.is(group.width, group.height)) {
                sizes.push(PageSize { pages: Vec::new(), ..*group });
            }
        }
        if by_size && groups.len() > 1 {
            out.list.extend(groups.into_iter().map(|group| (format!("{title} - {}", group.label(d)), Some(group.pages))));
        } else {
            out.mixed |= groups.len() > 1;
            out.list.push((title, pages));
        }
    }
    if out.list.is_empty() && unmatched {
        return Err(order.no_match(!out.skipped_blank.is_empty()));
    }
    out.sizes = sizes.len();
    for (_, pages) in &out.list {
        if let Err(e @ PdfError::PageTooLarge) = page_sheets(d, &PdfOptions { pages: pages.clone(), ..opts.clone() }) {
            return Err(bad(PRINT, e.to_string()));
        }
    }
    match (out.list.is_empty(), out.skipped_blank.is_empty(), out.skipped_hidden) {
        (true, false, 0) => Err(bad(PRINT, ALL_BLANK)),
        (true, false, _) => Err(bad(PRINT, ALL_BLANK_OR_HIDDEN)),
        (true, true, 1..) => Err(bad(PRINT, ALL_HIDDEN)),
        _ => Ok(out),
    }
}

/// The jobs by layout: each one's title and its 0-based pages (`None`: the pages `p` names). `layouts` prints their pages, in
/// one job or a job each.
fn layout_jobs(d: &Document, p: &Value) -> Result<JobList> {
    Ok(match p.get("layouts") {
        None | Some(Value::Null) => vec![(d.title.clone(), None)],
        Some(v) => {
            let names: Vec<String> = serde_json::from_value(v.clone()).map_err(|_| bad(PRINT, "`layouts` is a list of layout names"))?;
            // The parameter is named before the layout, whose name could be another parameter's.
            if let Some(gone) = names.iter().find(|name| !d.layouts().iter().any(|l| l.name == **name)) {
                return Err(bad(PRINT, format!("`layouts`: no layout `{gone}`")));
            }
            let groups = export_batch::layout_pages(PRINT, d, &names)?;
            if p.get("separateJobs").and_then(Value::as_bool).unwrap_or(false) {
                groups.into_iter().map(|(name, pages)| (format!("{} - {name}", d.title), Some(pages))).collect()
            } else {
                vec![(d.title.clone(), Some(groups.into_iter().flat_map(|(_, p)| p).collect()))]
            }
        }
    })
}

/// Whether `p` prints plates, which take every page and no guides.
fn separates(p: &Value) -> Result<bool> {
    Ok(ColorMode::resolve(PRINT, p)? == ColorMode::Separations)
}

fn keeps_blank(p: &Value) -> Result<bool> {
    Ok(bool_opt(PRINT, p, "printBlankPages", true)? || separates(p)?)
}

/// What a print of plates says about the keys it leaves aside.
pub(super) fn plate_warnings(p: &Value, opts: &PdfOptions) -> Result<Vec<&'static str>> {
    let mut out = Vec::new();
    if separates(p)? {
        if !bool_opt(PRINT, p, "printBlankPages", true)? {
            out.push("`printBlankPages` is ignored when printing separations: every page prints");
        }
        if opts.guides != Default::default() {
            out.push("`guides` is ignored when printing separations");
        }
    }
    Ok(out)
}

/// Whether nothing prints on page `abs` of `d`, or with [`PdfOptions::spreads`] on any page of its spread, which prints
/// whole: neither on the page nor, when the slug prints, in the slug area outside the bleed. Something in the bleed alone
/// doesn't count.
fn prints_blank(check: &mut BlankCheck<'_>, d: &Document, abs: usize, opts: &PdfOptions) -> bool {
    // A page that has no sheet is refused later.
    let Some(sheet) = page_sheets(d, &PdfOptions { pages: Some(vec![abs]), ..opts.clone() }).ok().and_then(|sheets| sheets.into_iter().next()) else {
        return false;
    };
    let pages = d.spreads.get(sheet.spread).map(|spread| spread.pages.as_slice()).unwrap_or_default();
    let first = d.first_page_of_spread(sheet.spread);
    let mut counted: Vec<Rect> = sheet.pages.iter().filter_map(|page| pages.get(page.checked_sub(first)?)).map(|page| page.bounds()).collect();
    let (bleed, slug) = (sheet.bleed, sheet.slug.unwrap_or(sheet.bleed));
    counted.extend([
        Rect::new(slug.x0, slug.y0, slug.x1, bleed.y0),
        Rect::new(slug.x0, bleed.y1, slug.x1, slug.y1),
        Rect::new(slug.x0, slug.y0, bleed.x0, slug.y1),
        Rect::new(bleed.x1, slug.y0, slug.x1, slug.y1),
    ]);
    check.is_blank(sheet.spread, slug, &counted)
}

/// Pages of one size.
#[derive(Clone, Debug, PartialEq)]
pub struct PageSize {
    /// In points.
    pub width: f64,
    pub height: f64,
    /// The pages (0-based) in the order given.
    pub pages: Vec<usize>,
}

impl PageSize {
    fn is(&self, width: f64, height: f64) -> bool {
        (self.width - width).abs() <= SAME_SIZE && (self.height - height).abs() <= SAME_SIZE
    }

    /// `8.5 x 11 in`, in the ruler unit of `d`.
    pub fn label(&self, d: &Document) -> String {
        let unit = d.settings.horizontal_units;
        let (width, height) = (format_measure(self.width, unit), format_measure(self.height, unit));
        // Picas and ciceros have their letter inside the number.
        let width = if unit.suffix().starts_with(' ') { width.trim_end_matches(unit.suffix()) } else { &width };
        format!("{width} x {height}")
    }
}

/// The 0-based `pages` of `d` (every page without a list) by size, in the order each size first comes. With `spreads` a page
/// counts by its spread: the size its pages share, or when they differ the spread's own outline.
pub fn page_sizes(d: &Document, pages: Option<&[usize]>, spreads: bool) -> Vec<PageSize> {
    // One walk over the pages; looking each one up would walk the spreads again.
    let sizes: Vec<(f64, f64)> = d
        .spreads
        .iter()
        .flat_map(|spread| {
            let first = spread.pages.first().map_or((0.0, 0.0), |page| (page.width, page.height));
            let shared = spread.pages.iter().all(|page| (page.width - first.0).abs() <= SAME_SIZE && (page.height - first.1).abs() <= SAME_SIZE);
            let outline = spread.bounds();
            let whole = if shared { first } else { (outline.width(), outline.height()) };
            spread.pages.iter().map(move |page| if spreads { whole } else { (page.width, page.height) })
        })
        .collect();
    let all: Vec<usize>;
    let pages = match pages {
        Some(pages) => pages,
        None => {
            all = (0..sizes.len()).collect();
            &all
        }
    };
    let mut out: Vec<PageSize> = Vec::new();
    for &page in pages {
        let Some(&(width, height)) = sizes.get(page) else { continue };
        match out.iter_mut().find(|size| size.is(width, height)) {
            Some(size) => size.pages.push(page),
            None => out.push(PageSize { width, height, pages: vec![page] }),
        }
    }
    out
}

/// The 0-based pages a typed print range names in `doc`, or why `file.print` refuses it.
pub fn print_range(doc: &Document, text: &str, numbering: PageNumbering) -> std::result::Result<Vec<usize>, String> {
    if text.contains(';') {
        return Err(SEPARATOR.to_owned());
    }
    let pages = resolve_page_range(Some(doc), text, doc.page_count(), numbering).map_err(|e| e.to_string())?;
    if pages.is_empty() { Err(NO_PAGE.to_owned()) } else { Ok(pages) }
}

/// `file.pageSizes`.
pub(super) fn sizes(s: &mut Session, p: &Value) -> Result<Value> {
    if str_param(p, "pages").is_some_and(|text| text.contains(';')) {
        return Err(bad(PAGE_SIZES, SEPARATOR));
    }
    let p = &export::page_numbering(s, PAGE_SIZES, p)?;
    let spreads = bool_opt(PAGE_SIZES, p, "spreads", false)?;
    let d = &s.doc()?.doc;
    let pages = export::pages_param(PAGE_SIZES, p, d.page_count())?;
    if pages.as_ref().is_some_and(Vec::is_empty) {
        return Err(bad(PAGE_SIZES, NO_PAGE));
    }
    let mut sizes = page_sizes(d, pages.as_deref(), spreads);
    for size in &mut sizes {
        if spreads {
            for page in &mut size.pages {
                *page = d.page_loc(*page).map_or(*page, |(si, _)| d.first_page_of_spread(si));
            }
        }
        size.pages.sort_unstable();
        size.pages.dedup();
    }
    let sizes: Vec<Value> = sizes
        .into_iter()
        .map(|size| json!({"width": size.width, "height": size.height, "pages": size.pages.iter().map(|page| page + 1).collect::<Vec<_>>()}))
        .collect();
    Ok(json!({"sizes": sizes}))
}
