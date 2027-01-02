//! Page ranges (`ii-iv`, `SecA:2-SecA:4`, `SecA`, `+7`, `1-3, 5`) read and written as the page
//! box names pages: a document's sections and page names on craft-pages' range reader
//! ([`craft_pages::print_range::PageResolver`]), with DesignCraft's own limits, `all` and messages.
//!
//! With [`PageNumbering::Section`] a reference is, by precedence: `+n`, the n-th page of the
//! document; `Prefix:N`, the page numbered N in the section with that prefix (whether or not the
//! section shows its prefix); a page name; a section prefix alone, the whole section; a position.
//! Names and prefixes match without case. A range end that names a repeated page name takes the
//! first such page at or after the range start; `Prefix:N-` stops at the end of that section.
//! Pages come out in the order named, each once. With [`PageNumbering::Absolute`] pages are
//! positions only (`+n` too).
//!
//! A prefix used by several sections names the first of them, in `Prefix:N` and alone; the later
//! sections' pages are reached by their shown names or `+n`.
//!
//! Range text is read up to [`MAX_RANGE_CHARS`] characters, or up to the most that
//! [`format_page_range`] can write for the document when that is more: its page count times the
//! longest page name or `+n` form plus two for the `, ` between runs. So every range the writer
//! produces reads back, however scattered the selection.

use std::ops::RangeInclusive;

use craft_pages::Subset;
use craft_pages::print_range::{AbsoluteMarker, PageGroup, PageNames, PageResolver, RangeError, RangeRules};

use crate::{Document, Section};

/// The longest range text read for a document whose pages take fewer characters to write, in
/// characters.
pub const MAX_RANGE_CHARS: usize = 10_000;

/// How a range names pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageNumbering {
    /// By position: `3` is the third page.
    #[default]
    Absolute,
    /// As the page box shows them: section page names, `Prefix:N`, whole sections by prefix, and
    /// `+n` for the n-th page.
    Section,
}

/// Why a range names no pages. Each variant holds the whole message.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PageRangeError {
    /// A number that is 0 or too large to read, or a part with nothing on either side of its `-`.
    #[error("{0}")]
    Bad(String),
    /// A reference that names no page or section.
    #[error("{0}")]
    NoPage(String),
    /// A range whose start comes after its end.
    #[error("{0}")]
    Backwards(String),
    /// Text over the length limit for the document, which the variant holds.
    #[error("a page range has at most {0} characters")]
    TooLong(usize),
}

/// Why a range names no pages, as the input or limit involved rather than a message, for callers
/// that word the refusal themselves (translated). [`PageRangeError`] is the same refusal in
/// DesignCraft's English words.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PageRangeFault {
    /// The number or part that is 0, too large to read, or has nothing on either side of its `-`;
    /// or the whole text when craft-pages gave no part.
    Bad(String),
    /// The reference that names no page or section.
    NoPage(String),
    /// An absolute page number outside the document.
    OutOfRange(usize),
    /// The range part whose start comes after its end.
    Backwards(String),
    /// Text over the length limit for the document, which the variant holds.
    TooLong(usize),
}

impl From<PageRangeFault> for PageRangeError {
    fn from(fault: PageRangeFault) -> Self {
        match fault {
            PageRangeFault::Bad(t) => Self::Bad(format!("bad page range `{t}`")),
            PageRangeFault::NoPage(t) => Self::NoPage(format!("page `{t}` does not exist")),
            PageRangeFault::OutOfRange(n) => Self::NoPage(format!("page {n} does not exist")),
            PageRangeFault::Backwards(part) => Self::Backwards(format!("range `{part}` runs backwards")),
            PageRangeFault::TooLong(limit) => Self::TooLong(limit),
        }
    }
}

/// The pages `text` names (0-based) in a document of `count` pages, in the order named, each once.
/// Trimmed empty text or `all` (any case) is every page. `doc` gives the section names; without
/// it, or with [`PageNumbering::Absolute`], pages are positions only.
pub fn resolve_page_range(doc: Option<&Document>, text: &str, count: usize, numbering: PageNumbering) -> Result<Vec<usize>, PageRangeError> {
    resolve_page_range_detailed(doc, text, count, numbering).map_err(PageRangeError::from)
}

/// [`resolve_page_range`] with a refusal that holds the input or limit, not a message.
pub fn resolve_page_range_detailed(doc: Option<&Document>, text: &str, count: usize, numbering: PageNumbering) -> Result<Vec<usize>, PageRangeFault> {
    let names = Names::new(doc, count, numbering);
    let t = names.checked(text, count)?;
    if t.is_empty() || t.eq_ignore_ascii_case("all") {
        return Ok((0..count).collect());
    }
    if count == 0 {
        return Err(PageRangeFault::NoPage(t.to_owned()));
    }
    // A lone `-` is every page by position, as callers have always read it; a section range
    // names a page on at least one side.
    if numbering == PageNumbering::Section
        && let Some(part) = t.split([',', ';']).map(str::trim).find(|p| *p == "-")
    {
        return Err(PageRangeFault::Bad(part.to_owned()));
    }
    match names.resolver(count).select(Some(t), Subset::All, false) {
        // Only empty parts (`,,`): nothing named.
        Err(RangeError::NoPages) => Ok(Vec::new()),
        r => r.map_err(|e| fault(e, t)),
    }
}

/// The pages one reference names (0-based), without ranges: one page, or a whole section for a
/// bare prefix. The page box resolves what is typed in it with this, so it and ranges agree.
pub fn resolve_page_reference(
    doc: Option<&Document>,
    text: &str,
    count: usize,
    numbering: PageNumbering,
) -> Result<RangeInclusive<usize>, PageRangeError> {
    let names = Names::new(doc, count, numbering);
    let t = names.checked(text, count)?;
    names.resolver(count).reference(t).map_err(|e| PageRangeError::from(fault(e, t)))
}

/// The range text naming the 0-based `pages` of `doc` (any order, repeats allowed): sorted runs
/// of consecutive pages, `first-last` or one page, joined by `, `. With
/// [`PageNumbering::Section`] pages are written by name, runs break at section starts, and a page
/// whose name would read as another page is written `+n`. [`resolve_page_range`] reads the text
/// back as the sorted pages, each once. A lone page named `all` (any case, spaces around it) is
/// written `+n`, so it doesn't read back as every page.
pub fn format_page_range(doc: &Document, pages: &[usize], numbering: PageNumbering) -> String {
    format_page_ranges(doc, [pages], numbering).pop().unwrap_or_default()
}

/// [`format_page_range`] for each of `ranges`, naming the document's pages once for all of them.
pub fn format_page_ranges<'a>(doc: &Document, ranges: impl IntoIterator<Item = &'a [usize]>, numbering: PageNumbering) -> Vec<String> {
    let count = doc.page_count();
    let names = Names::new(Some(doc), count, numbering);
    let resolver = names.resolver(count);
    let written = |pages: &[usize]| {
        let text = resolver.format(pages);
        match pages.iter().min() {
            Some(page) if text.trim().eq_ignore_ascii_case("all") => format!("+{}", page + 1),
            _ => text,
        }
    };
    ranges.into_iter().map(written).collect()
}

fn rules() -> RangeRules {
    RangeRules {
        absolute: AbsoluteMarker::Plus,
        ignore_case: true,
        end_after_start: true,
        each_page_once: true,
        refuse_backwards: true,
        ..RangeRules::default()
    }
}

/// What a range may call a document's pages, for one numbering.
#[derive(Default)]
struct Names {
    labels: Vec<String>,
    groups: Vec<PageGroup>,
}

impl Names {
    fn new(doc: Option<&Document>, count: usize, numbering: PageNumbering) -> Self {
        match (doc, numbering) {
            (Some(doc), PageNumbering::Section) => Self::sections(doc, count),
            _ => Self::default(),
        }
    }

    /// Each page's name ([`Document::page_name`]) and each section as a group named by its prefix,
    /// numbered as its pages show their numbers, computed in one pass over the pages. Sections
    /// sharing a prefix each get a group under it; craft-pages reads a group name as the first
    /// group with it, so the prefix names the first of those sections.
    fn sections(doc: &Document, count: usize) -> Self {
        let numbers = doc.page_numbers(count);
        let mut sections: Vec<&Section> = doc.sections.iter().filter(|s| s.start < count).collect();
        // Stable: of sections starting on one page the last wins, as in `Document::section_of`.
        sections.sort_by_key(|s| s.start);
        let mut kept: Vec<&Section> = Vec::with_capacity(sections.len());
        for s in sections {
            if kept.last().is_some_and(|k| k.start == s.start) {
                kept.pop();
            }
            kept.push(s);
        }
        // Pages before the first section are named by position.
        let mut labels: Vec<String> = (1..=count).map(|n| n.to_string()).collect();
        let mut groups = Vec::with_capacity(kept.len());
        for (i, sec) in kept.iter().enumerate() {
            let end = kept.get(i + 1).map_or(count, |next| next.start);
            let shown: Vec<String> = numbers.get(sec.start..end).unwrap_or_default().iter().map(|&n| sec.style.format(n)).collect();
            for (label, number) in labels.iter_mut().skip(sec.start).zip(&shown) {
                *label = if sec.include_prefix { format!("{}{number}", sec.prefix) } else { number.clone() };
            }
            groups.push(PageGroup { name: sec.prefix.trim_end_matches(':').to_string(), first: sec.start, numbers: shown });
        }
        Names { labels, groups }
    }

    /// The longest range text read for a document of `count` pages: [`MAX_RANGE_CHARS`], or the
    /// most [`format_page_range`] can write when that is more. Each page takes at most its longest
    /// form (a name, or `+n`, which is also as long as any position) and two characters after it
    /// (`-` or `, `).
    fn max_chars(&self, count: usize) -> usize {
        let plus = count.to_string().len() + 1;
        let longest = self.labels.iter().map(|l| l.chars().count()).max().unwrap_or(0).max(plus);
        MAX_RANGE_CHARS.max(count.saturating_mul(longest + 2))
    }

    /// `text` trimmed, unless it is over the length limit for a document of `count` pages.
    fn checked<'t>(&self, text: &'t str, count: usize) -> Result<&'t str, PageRangeFault> {
        let limit = self.max_chars(count);
        if text.chars().nth(limit).is_some() {
            return Err(PageRangeFault::TooLong(limit));
        }
        Ok(text.trim())
    }

    fn resolver(&self, count: usize) -> PageResolver<'_> {
        PageResolver::new(count, PageNames { labels: &self.labels, groups: &self.groups }, rules())
    }
}

/// craft-pages' refusal of range `text`, as the input it names.
fn fault(e: RangeError, text: &str) -> PageRangeFault {
    match e {
        RangeError::NotAPage(t) => PageRangeFault::NoPage(t),
        RangeError::OutOfRange(n, _) => PageRangeFault::OutOfRange(n),
        RangeError::BadNumber(t) => PageRangeFault::Bad(t),
        RangeError::Backwards(part) => PageRangeFault::Backwards(part),
        RangeError::NoPages => PageRangeFault::NoPage(text.to_owned()),
        _ => PageRangeFault::Bad(text.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NumberStyle;
    use crate::build::NewDocument;
    use proptest::prelude::*;

    fn section(start: usize, style: NumberStyle, prefix: &str, start_number: Option<u32>, include_prefix: bool) -> Section {
        Section { start, start_number, style, prefix: prefix.into(), marker: String::new(), include_prefix, layout: None }
    }

    /// Front matter i–iv, a section "SecA:" numbered 1–5 that doesn't show its prefix, then an
    /// unprefixed section numbered 1–3: pages 1, 2 and 3 are each named twice.
    fn sectioned() -> Document {
        let mut d = Document::new(&NewDocument { pages: 12, facing_pages: false, ..NewDocument::default() });
        d.sections = vec![
            section(0, NumberStyle::LowerRoman, "", Some(1), false),
            section(4, NumberStyle::Arabic, "SecA:", Some(1), false),
            section(9, NumberStyle::Arabic, "", Some(1), false),
        ];
        d
    }

    /// The forms of FND-OUT-S11 select the pages the page box shows under those names: the precedence
    /// of `+n`, `Prefix:N`, names, whole sections and positions, and a section range ending with it.
    #[test]
    fn section_ranges_resolve_as_the_page_box_names_pages() {
        let d = sectioned();
        let n = d.page_count();
        let section = |t: &str| resolve_page_range(Some(&d), t, n, PageNumbering::Section);
        let absolute = |t: &str| resolve_page_range(Some(&d), t, n, PageNumbering::Absolute);

        assert_eq!(section("ii-iv"), Ok(vec![1, 2, 3]));
        assert_eq!(section("SecA:2-SecA:4"), Ok(vec![5, 6, 7]));
        assert_eq!(section("seca:3-"), Ok(vec![6, 7, 8]), "stops at the end of SecA, before the next section");
        assert_eq!(section("SecA"), Ok((4..=8).collect()));
        assert_eq!(section("+1"), Ok(vec![0]));
        assert_ne!(section("3"), absolute("3"), "a page name under section numbering, a position under absolute");
        assert_eq!(absolute("3"), Ok(vec![2]));
        assert!(matches!(section("iv-ii"), Err(PageRangeError::Backwards(_))));
        assert!(matches!(section("SecZ:1"), Err(PageRangeError::NoPage(_))));
        assert!(absolute("ii").is_err(), "names don't resolve in absolute numbering");
        for refused in ["0", "+0", "--,,-", "99999999999999999999999"] {
            assert!(section(refused).is_err() && absolute(refused).is_err(), "accepted {refused:?}");
        }
        assert!(section("-").is_err());
        assert_eq!(absolute("-"), Ok((0..n).collect()), "existing calls read a lone `-` as every page");
        for every in ["", "  ", "ALL"] {
            assert_eq!(section(every), Ok((0..n).collect()), "{every:?}");
        }
        let long = "1,".repeat(MAX_RANGE_CHARS / 2) + "1";
        assert!(matches!(section(&long), Err(PageRangeError::TooLong(_))));

        // Every other page of a large document writes out longer than the small document's limit,
        // and still reads back.
        let big = Document::new(&NewDocument { pages: 5_000, facing_pages: false, ..NewDocument::default() });
        let every_other: Vec<usize> = (0..big.page_count()).step_by(2).collect();
        let text = format_page_range(&big, &every_other, PageNumbering::Absolute);
        assert!(text.chars().count() > long.chars().count(), "{} characters", text.chars().count());
        assert_eq!(resolve_page_range(Some(&big), &text, big.page_count(), PageNumbering::Absolute), Ok(every_other));
    }

    /// The public error keeps a finished message in each variant, as before; the detailed resolver
    /// holds the input, and the two agree on every refusal.
    #[test]
    fn a_refusal_is_a_message_and_also_the_input_it_names() {
        let d = sectioned();
        let n = d.page_count();
        let cases = [
            ("0", "bad page range `0`"),
            ("SecZ:1", "page `SecZ:1` does not exist"),
            ("iv-ii", "range `iv-ii` runs backwards"),
            ("-", "bad page range `-`"),
        ];
        for (text, message) in cases {
            let e = resolve_page_range(Some(&d), text, n, PageNumbering::Section).unwrap_err();
            assert_eq!(e.to_string(), message, "{text:?}");
            let fault = resolve_page_range_detailed(Some(&d), text, n, PageNumbering::Section).unwrap_err();
            assert_eq!(PageRangeError::from(fault), e, "{text:?}");
        }
        let out = resolve_page_range(None, "99", 3, PageNumbering::Absolute).unwrap_err();
        assert_eq!(out, PageRangeError::NoPage("page 99 does not exist".into()));
        assert_eq!(resolve_page_range_detailed(None, "99", 3, PageNumbering::Absolute), Err(PageRangeFault::OutOfRange(99)));
    }

    /// A page the page box names `ALL` is written so it reads back as that page alone, not as
    /// every page.
    #[test]
    fn a_page_named_all_reads_back_as_itself() {
        for prefix in ["AL", " AL"] {
            let mut d = Document::new(&NewDocument { pages: 3, facing_pages: false, ..NewDocument::default() });
            d.sections = vec![section(0, NumberStyle::UpperLetters, prefix, Some(12), true)];
            let text = format_page_range(&d, &[0], PageNumbering::Section);
            assert_eq!(resolve_page_range(Some(&d), &text, d.page_count(), PageNumbering::Section), Ok(vec![0]), "{text:?}");
        }
    }

    fn style() -> impl Strategy<Value = NumberStyle> {
        prop_oneof![Just(NumberStyle::Arabic), Just(NumberStyle::LowerRoman), Just(NumberStyle::UpperLetters), Just(NumberStyle::ArabicLeadingZero),]
    }

    fn layout() -> impl Strategy<Value = (Document, Vec<usize>)> {
        let sec = (0usize..30, style(), prop::sample::select(vec!["", "P", "SecA:", "B-", "x"]), prop::option::of(1u32..4), any::<bool>());
        (1usize..30, prop::collection::vec(sec, 0..5), prop::collection::vec(any::<bool>(), 30)).prop_map(|(pages, secs, picked)| {
            let mut d = Document::new(&NewDocument { pages, facing_pages: false, ..NewDocument::default() });
            d.sections = secs.into_iter().map(|(start, st, prefix, number, show)| section(start % pages, st, prefix, number, show)).collect();
            let selected = picked.iter().take(pages).enumerate().filter(|(_, on)| **on).map(|(p, _)| p).collect();
            (d, selected)
        })
    }

    proptest! {
        /// A selection written out reads back as the same pages in both numberings, across
        /// repeated page names and section starts (FND-OUT-S13).
        #[test]
        fn a_formatted_range_reads_back_as_its_pages((d, pages) in layout()) {
            prop_assume!(!pages.is_empty());
            for numbering in [PageNumbering::Section, PageNumbering::Absolute] {
                let text = format_page_range(&d, &pages, numbering);
                prop_assert_eq!(resolve_page_range(Some(&d), &text, d.page_count(), numbering), Ok(pages.clone()), "{:?} {}", numbering, text);
            }
        }
    }
}
