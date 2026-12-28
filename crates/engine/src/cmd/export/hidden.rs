//! Pages on hidden spreads, which exports that write page by page or spread by spread leave out.

use super::{Result, Value, bad, json};

/// Why an export of pages that are all on hidden spreads is refused.
pub(crate) const ONLY_HIDDEN: &str = "every page of the range is on a hidden spread";

/// `pages` (0-based; every page of `d` without a list) for a path that writes them: without those
/// on hidden spreads, and how many that leaves out. Command `id` refuses when it leaves none.
pub(crate) fn without_hidden(id: &str, d: &designcraft_doc::Document, pages: Option<Vec<usize>>) -> Result<(Option<Vec<usize>>, usize)> {
    match d.visible_pages(pages.as_deref()) {
        (_, 0) => Ok((pages, 0)),
        (kept, _) if kept.is_empty() => Err(bad(id, ONLY_HIDDEN)),
        (kept, skipped) => Ok((Some(kept), skipped)),
    }
}

/// The PDF options of `p` ([`super::options`]) for `d`, on the pages that are not on hidden spreads,
/// and how many pages that leaves out.
pub(crate) fn visible_options(d: &designcraft_doc::Document, p: &Value) -> Result<(super::PdfOptions, usize)> {
    let mut opts = super::options(p, d.page_count())?;
    let (pages, skipped) = without_hidden("file.exportPdf", d, opts.pages.take())?;
    opts.pages = pages;
    Ok((opts, skipped))
}

/// The page (0-based) that command `id` writes as one image: `page`, refused on a hidden spread;
/// without one, the first page that is not on a hidden spread.
pub fn image_page(id: &str, d: &designcraft_doc::Document, page: Option<usize>) -> Result<usize> {
    let (pages, _) = without_hidden(id, d, page.map(|p| vec![p]))?;
    Ok(pages.and_then(|v| v.first().copied()).unwrap_or(0))
}

/// `result` of an export, saying how many pages on hidden spreads were left out, if any.
pub(crate) fn with_skipped(mut result: Value, skipped: usize) -> Value {
    if skipped > 0 {
        result["skippedHidden"] = json!(skipped);
    }
    result
}
