//! Printing in parts for a printer short of memory: `pagesPerJob` and the job-size warning.

use std::ops::RangeInclusive;

use designcraft_doc::Document;
use designcraft_pdf::PdfOptions;
use serde_json::Value;

use super::paper::{SheetKeys, Sheets};
use super::separation::Film;
use super::{bitmap, build_job, color::ColorMode};
use crate::Result;
use crate::cmd::bad;

/// `pagesPerJob`'s range.
const PAGES_PER_JOB: RangeInclusive<usize> = 1..=999;

/// A job larger than this gets a warning.
#[cfg(not(target_arch = "wasm32"))]
const LARGE_JOB: usize = 64 << 20;

/// The most pages one job may hold, `None` for no limit.
pub(crate) fn pages_per_job(id: &str, p: &Value) -> Result<Option<usize>> {
    match p.get("pagesPerJob") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_f64().filter(|n| n.fract() == 0.0 && *n >= 0.0).map(|n| n as u64))
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| PAGES_PER_JOB.contains(n))
            .map(Some)
            .ok_or_else(|| bad(id, format!("`pagesPerJob` is a whole number from {} to {}", PAGES_PER_JOB.start(), PAGES_PER_JOB.end()))),
    }
}

/// Checks the keys of command `id`'s parameters `p` that depend on the rest of `job`, and gives the resolution to print
/// pages as bitmaps at and the most pages a job may hold, if set.
pub(crate) fn check(id: &str, p: &Value, job: &craft_print::Job) -> Result<(Option<f64>, Option<usize>)> {
    let bitmap = bitmap::resolution(id, p)?;
    if bitmap.is_some() {
        bitmap::check_mode(id, ColorMode::resolve(id, p)?)?;
    }
    let per_job = pages_per_job(id, p)?;
    check_copies(id, per_job, job)?;
    Ok((bitmap, per_job))
}

/// Refuses page groups with copies that must come out as whole sets.
fn check_copies(id: &str, per_job: Option<usize>, job: &craft_print::Job) -> Result<()> {
    if per_job.is_some() && job.copies > 1 && job.collate {
        return Err(bad(id, "`pagesPerJob` can't be combined with several collated copies; the sets would interleave"));
    }
    Ok(())
}

/// Refuses the bitmap and page-group settings in `p` that `file.print` would refuse, also for its
/// copies and colours, for the Print dialog.
pub fn check_print_parts(p: &Value) -> Result<()> {
    const ID: &str = "file.print";
    check(ID, p, &build_job(ID, p, String::new(), None)?).map(drop)
}

/// Whether `job` asks for two pages on each sheet of paper. The printer's own default isn't known.
pub(super) fn two_sided(job: &craft_print::Job) -> bool {
    matches!(job.duplex, Some(craft_print::Duplex::LongEdge | craft_print::Duplex::ShortEdge))
}

/// The pages of `pages` (0-based, in print order) on each PDF page: one, or with `spreads` those of
/// one spread, which prints once, where the first of them comes.
pub(super) fn sheets(d: &Document, pages: &[usize], spreads: bool) -> Vec<Vec<usize>> {
    if !spreads {
        return pages.iter().map(|&page| vec![page]).collect();
    }
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut at = std::collections::HashMap::new();
    for &page in pages {
        let sheet = *at.entry(d.page_loc(page).map(|(spread, _)| spread)).or_insert(out.len());
        match out.get_mut(sheet) {
            Some(on_it) => on_it.push(page),
            None => out.push(vec![page]),
        }
    }
    out
}

/// What decides which pages of a job share a sheet of paper.
pub(super) struct Sharing<'a> {
    pub(super) keys: &'a SheetKeys,
    /// The sheets the engine makes, `None` when it makes none or the paper isn't known.
    pub(super) sheets: Option<&'a Sheets<'a>>,
    pub(super) opts: &'a PdfOptions,
    pub(super) film: Film,
}

impl Sharing<'_> {
    /// The jobs that print `pages` with at most `per_job` pages each, in print order, titled after `title` and the pages
    /// they hold. A spread stays whole, and so does a sheet of paper, with the thumbnails or tiles on it and with both its
    /// sides, also when it alone has more pages; the last back of a job can stay blank. The job as given when that is one.
    pub(super) fn split(&self, d: &Document, title: String, pages: Option<Vec<usize>>, per_job: Option<usize>) -> Vec<(String, Option<Vec<usize>>)> {
        let Some(limit) = per_job else { return vec![(title, pages)] };
        let all = pages.clone().unwrap_or_else(|| (0..d.page_count()).collect());
        let printed = sheets(d, &all, self.opts.spreads);
        let groups = match self.sheets.filter(|_| self.keys.tiles_share_paper()) {
            Some(paper) => {
                tiled_groups(&printed, limit, |pages| paper.sides(d, &PdfOptions { pages: Some(pages.concat()), ..self.opts.clone() }, self.film))
            }
            None => even_groups(&printed, limit, self.keys.pages_per_paper(), self.opts.spreads),
        };
        if groups.len() < 2 {
            return vec![(title, pages)];
        }
        let name = |page: Option<&usize>| page.map(|&page| d.page_name(page)).unwrap_or_default();
        groups
            .into_iter()
            .map(|group| {
                let range = match group.len() {
                    1 => format!("page {}", name(group.first())),
                    _ => format!("pages {} to {}", name(group.first()), name(group.last())),
                };
                (format!("{title} ({range})"), Some(group))
            })
            .collect()
    }
}

/// The groups of a job each of whose sheets of paper takes `per_paper` of its `printed` pages. Single pages are counted in
/// whole sheets, so the limit is rounded down to whole ones, at least one. A spread counts all its pages, so spreads can fill any
/// limit.
fn even_groups(printed: &[Vec<usize>], limit: usize, per_paper: usize, spreads: bool) -> Vec<Vec<usize>> {
    let limit = if spreads { limit } else { (limit - limit % per_paper).max(per_paper) };
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for on_paper in printed.chunks(per_paper) {
        let on_paper = on_paper.concat();
        match groups.last_mut() {
            Some(group) if group.len() + on_paper.len() <= limit => group.extend(on_paper),
            _ => groups.push(on_paper),
        }
    }
    groups
}

/// The groups of a job whose tiles are on both sides of the paper. `sides` says on how many sides each page of a job goes.
/// That depends on the other pages of the job too: the first one can decide how the paper stands, the largest one its size.
fn tiled_groups(mut printed: &[Vec<usize>], limit: usize, sides: impl Fn(&[Vec<usize>]) -> Option<Vec<usize>>) -> Vec<Vec<usize>> {
    let mut groups = Vec::new();
    while !printed.is_empty() {
        let (group, rest) = printed.split_at(tiled_end(printed, limit, &sides).clamp(1, printed.len()));
        groups.push(group.concat());
        printed = rest;
    }
    groups
}

/// How many pages, or spreads when those print, past the limit a job may hold to end on the back of its last sheet of paper.
const PAST_LIMIT: usize = 4;

/// How many of the pages `printed` the next job holds: the most within `limit` that end on the back of a sheet of paper, else
/// the fewest just beyond it. Where none of those ends on a back, the job ends at the limit and leaves the last back blank: a
/// sheet then holds less, but none is parted. A job with more sheets than one can have would be refused, so it takes fewer
/// pages.
fn tiled_end(printed: &[Vec<usize>], limit: usize, sides: &impl Fn(&[Vec<usize>]) -> Option<Vec<usize>>) -> usize {
    let on_sides = |end: usize| printed.get(..end).and_then(sides);
    let counts = printed.iter().scan(0, |held, page| {
        *held += page.len();
        Some(*held)
    });
    let mut most = counts.take_while(|held| *held <= limit).count().max(1);
    let taken = loop {
        match on_sides(most) {
            Some(taken) => break taken,
            // A page that can't be planned by itself is refused, with the reason, when its job is made.
            None if most == 1 => return 1,
            None => most /= 2,
        }
    };
    if most == printed.len() {
        return most;
    }
    let on_back = |end: usize| on_sides(end).is_some_and(|taken| taken.iter().sum::<usize>().is_multiple_of(2));
    let mut ends: Vec<usize> = taken
        .iter()
        .enumerate()
        .scan(0, |side, (page, sides)| {
            *side += sides;
            Some((page + 1, *side))
        })
        .filter(|(_, side)| side.is_multiple_of(2))
        .map(|(end, _)| end)
        .collect();
    ends.reverse();
    let within = ends.into_iter().find(|&end| end == most || on_back(end));
    within.or_else(|| (most + 1..=most.saturating_add(PAST_LIMIT).min(printed.len())).find(|&end| on_back(end))).unwrap_or(most)
}

/// `title` as far as every queue shows it when `reserved` more ASCII characters follow: Windows keeps 100 characters of a
/// job's title, CUPS 255 bytes.
#[cfg(not(target_arch = "wasm32"))]
fn shown_title(title: &str, reserved: usize) -> &str {
    let (chars, bytes) = (100usize.saturating_sub(reserved), 255usize.saturating_sub(reserved));
    let end = title.char_indices().take(chars).map(|(at, c)| at + c.len_utf8()).take_while(|end| *end <= bytes).last();
    title.get(..end.unwrap_or(0)).unwrap_or_default()
}

/// Tells the jobs apart when a queue would show two with the same title, as when two sections both start at page 1 or a
/// long title pushes the pages out of view: every title then ends in its job's number, within what the queues show.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn tell_apart(jobs: &mut [(String, Option<Vec<usize>>)]) {
    let distinct = jobs.iter().map(|(title, _)| shown_title(title, 0)).collect::<std::collections::HashSet<_>>().len();
    if distinct == jobs.len() {
        return;
    }
    let count = jobs.len();
    for (i, (title, _)) in jobs.iter_mut().enumerate() {
        let number = format!(" - job {} of {count}", i + 1);
        *title = shown_title(title, number.len()).trim_end().to_owned() + &number;
    }
}

/// The warning for the largest job of a print, `bytes` long and one of `jobs`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn size_warning(bytes: usize, jobs: usize) -> Option<String> {
    let job = if jobs > 1 { "The largest job" } else { "This job" };
    (bytes > LARGE_JOB).then(|| {
        format!(
            "{job} is {} MB. If the printer stops or leaves out graphics, print fewer pages at a time or set Send Data to Optimized Subsampling.",
            bytes >> 20
        )
    })
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    use super::*;
    use designcraft_doc::build::NewDocument;
    use serde_json::json;

    /// Windows shows 100 characters of a title and CUPS 255 bytes: the job's number is within both, whatever the title's
    /// length and alphabet, and titles that differ within them stay.
    #[test]
    fn jobs_are_told_apart_within_what_a_queue_shows() {
        for letter in ["a", "é", "漢", "𠮷"] {
            for length in [0, 10, 50, 61, 80, 85, 99, 100, 101, 400] {
                let title = letter.repeat(length);
                let mut jobs: Vec<_> = (1..=12).map(|page| (format!("{title} (page {page})"), None)).collect();
                let before = jobs.clone();
                tell_apart(&mut jobs);
                let shown = |title: &str| {
                    let mut out = String::new();
                    for c in title.chars().take(100) {
                        if out.len() + c.len_utf8() > 255 {
                            break;
                        }
                        out.push(c);
                    }
                    out
                };
                let distinct: std::collections::HashSet<String> = jobs.iter().map(|(title, _)| shown(title)).collect();
                assert_eq!(distinct.len(), jobs.len(), "{length} x {letter}: {jobs:?}");
                let fits = before.iter().all(|(title, _)| shown(title) == *title);
                assert!(!fits || jobs == before, "{length} x {letter}");
            }
        }
    }

    /// Every order and group size against a separate statement of what a split is.
    #[test]
    fn groups_hold_every_sheet_once_in_print_order() {
        for facing_pages in [false, true] {
            let d = Document::new(&NewDocument { pages: 11, facing_pages, ..Default::default() });
            let forward: Vec<usize> = (0..11).collect();
            for pages in [forward.clone(), forward.iter().rev().copied().collect(), vec![4, 1, 9, 2], vec![7]] {
                for (spreads, two_sided, on_side) in [false, true].into_iter().flat_map(|spreads| {
                    [(false, 1), (true, 1), (false, 2), (true, 2), (false, 4), (true, 4)].map(|(two_sided, on_side)| (spreads, two_sided, on_side))
                }) {
                    let thumbnails = (on_side > 1).then(|| json!({"perSheet": on_side}));
                    let duplex = if two_sided { "longEdge" } else { "off" };
                    let keys = SheetKeys::parse("file.print", &json!({"duplex": duplex, "thumbnails": thumbnails})).unwrap();
                    let opts = PdfOptions { spreads, ..Default::default() };
                    let sharing = Sharing { keys: &keys, sheets: None, opts: &opts, film: Film::default() };
                    let on_paper = on_side * if two_sided { 2 } else { 1 };
                    for limit in 1..=12 {
                        let jobs = sharing.split(&d, "T".into(), Some(pages.clone()), Some(limit));
                        let sent: Vec<usize> = jobs.iter().flat_map(|(_, group)| group.clone().unwrap()).collect();
                        let context = format!("{pages:?} spreads {spreads} limit {limit} two-sided {two_sided}, {on_side} a side: {jobs:?}");
                        // Every job but the last fills its sheets of paper, so no page moves to another place.
                        let printed = |group: &Option<Vec<usize>>| sheets(&d, group.as_ref().unwrap(), spreads).len();
                        assert!(jobs.iter().rev().skip(1).all(|(_, group)| printed(group) % on_paper == 0), "{context}");
                        if spreads {
                            // A spread is on one sheet, so in one job, and all pages are sent.
                            let (mut sorted, mut want) = (sent.clone(), pages.clone());
                            sorted.sort_unstable();
                            want.sort_unstable();
                            assert_eq!(sorted, want, "{context}");
                            for spread in 0..d.spreads.len() {
                                let holding = jobs.iter().filter(|(_, group)| group.iter().flatten().any(|&p| d.page_loc(p).unwrap().0 == spread));
                                assert!(holding.count() <= 1, "{context}");
                            }
                        } else {
                            assert_eq!(sent, pages, "{context}");
                            let most = (limit - limit % on_paper).max(on_paper);
                            assert!(jobs.iter().all(|(_, group)| group.as_ref().unwrap().len() <= most), "{context}");
                            assert_eq!(jobs.len(), pages.len().div_ceil(most), "{context}");
                        }
                        let titles: std::collections::HashSet<_> = jobs.iter().map(|(title, _)| title).collect();
                        assert_eq!(titles.len(), jobs.len(), "each job can be told apart: {context}");
                    }
                }
            }
        }
    }
}
