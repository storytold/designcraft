//! Printing in parts for a printer short of memory: `pagesPerJob` and the job-size warning.

use std::ops::RangeInclusive;

#[cfg(not(target_arch = "wasm32"))]
use designcraft_doc::Document;
use serde_json::Value;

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

/// The most pages a job of a print limited to `limit` holds: single pages printed on both sides stay in pairs. A spread
/// counts all its pages, so spreads can fill any limit.
pub(super) fn most_pages(limit: usize, two_sided: bool, spreads: bool) -> usize {
    if two_sided && !spreads { (limit & !1).max(2) } else { limit }
}

/// The pages of `pages` (0-based, in print order) on each PDF page: one, or with `spreads` those of
/// one spread, which prints once, where the first of them comes.
#[cfg(not(target_arch = "wasm32"))]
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

/// The jobs that print `pages` with at most `per_job` pages each, in print order, titled after
/// `title` and the pages they hold; a spread stays whole, and with `two_sided` so do the two pages or
/// spreads on the sides of one sheet of paper, also when they alone have more pages. One job, as
/// given, when all fit.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn split(
    d: &Document,
    title: String,
    pages: Option<Vec<usize>>,
    per_job: Option<usize>,
    spreads: bool,
    two_sided: bool,
) -> Vec<(String, Option<Vec<usize>>)> {
    let Some(limit) = per_job else { return vec![(title, pages)] };
    let limit = most_pages(limit, two_sided, spreads);
    let all = pages.clone().unwrap_or_else(|| (0..d.page_count()).collect());
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for sides in sheets(d, &all, spreads).chunks(if two_sided { 2 } else { 1 }) {
        let sheet = sides.concat();
        match groups.last_mut() {
            Some(group) if group.len() + sheet.len() <= limit => group.extend(sheet),
            _ => groups.push(sheet),
        }
    }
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
                for spreads in [false, true] {
                    for (limit, two_sided) in (1..=12).flat_map(|limit| [(limit, false), (limit, true)]) {
                        let jobs = split(&d, "T".into(), Some(pages.clone()), Some(limit), spreads, two_sided);
                        let sent: Vec<usize> = jobs.iter().flat_map(|(_, group)| group.clone().unwrap()).collect();
                        let context = format!("{pages:?} spreads {spreads} limit {limit} two-sided {two_sided}: {jobs:?}");
                        if two_sided {
                            // Every job but the last ends with the back of a sheet, so no page moves to another side.
                            let sides = |group: &Option<Vec<usize>>| sheets(&d, group.as_ref().unwrap(), spreads).len();
                            assert!(jobs.iter().rev().skip(1).all(|(_, group)| sides(group) % 2 == 0), "{context}");
                        }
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
                            let most = if two_sided { (limit - limit % 2).max(2) } else { limit };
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
