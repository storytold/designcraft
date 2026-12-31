//! Which pages of a job print and in what order: `sequence` and `reverseOrder`.

use designcraft_doc::Document;
use serde_json::Value;

use super::bool_opt;
use crate::Result;
use crate::cmd::bad;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageSequence {
    All,
    Odd,
    Even,
}

impl PageSequence {
    fn matches(self, zero_based_page: usize) -> bool {
        match self {
            Self::All => true,
            Self::Odd => zero_based_page.is_multiple_of(2),
            Self::Even => !zero_based_page.is_multiple_of(2),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Odd => "odd",
            Self::Even => "even",
        }
    }
}

/// What [`PageOrder::job_pages`] leaves of a job's pages.
pub(super) struct JobPages {
    /// The pages (0-based) in print order, possibly none; `None`: the whole document as it is.
    pub(super) pages: Option<Vec<usize>>,
    /// How many pages were left out because their spread is hidden.
    pub(super) hidden: usize,
    /// The other pages left out because they are blank.
    pub(super) blank: Vec<usize>,
    /// There are pages to print, but `sequence` takes none of them.
    pub(super) unmatched: bool,
}

impl JobPages {
    /// Whether nothing is left to print, whatever took the pages.
    pub(super) fn is_empty(&self) -> bool {
        self.pages.as_ref().is_some_and(Vec::is_empty)
    }
}

pub(crate) struct PageOrder {
    sequence: PageSequence,
    reverse_order: bool,
}

impl PageOrder {
    pub(crate) fn parse(id: &str, p: &Value, spreads: bool) -> Result<Self> {
        let sequence = match p.get("sequence") {
            None | Some(Value::Null) => PageSequence::All,
            Some(Value::String(s)) => match s.as_str() {
                "all" => PageSequence::All,
                "odd" => PageSequence::Odd,
                "even" => PageSequence::Even,
                _ => return Err(bad(id, format!("unknown `sequence` `{s}` (all, odd, even)"))),
            },
            Some(_) => return Err(bad(id, "`sequence` must be a string (all, odd, even)")),
        };
        if spreads && sequence != PageSequence::All {
            return Err(bad(id, format!("`sequence` \"{}\" cannot be combined with `spreads`", sequence.label())));
        }
        let reverse_order = bool_opt(id, p, "reverseOrder", false)?;
        Ok(Self { sequence, reverse_order })
    }

    /// `sequence` as the Print dialog names it.
    pub(super) fn sequence_label(&self) -> &'static str {
        match self.sequence {
            PageSequence::All => "All Pages",
            PageSequence::Odd => "Odd Pages Only",
            PageSequence::Even => "Even Pages Only",
        }
    }

    pub(super) fn reversed(&self) -> bool {
        self.reverse_order
    }

    /// The pages of a job that asks for `base` (0-based; every page without a list), in print order, without those on hidden
    /// spreads and those `is_blank`. Odd and even go by a page's place among the document's visible pages, whatever `base`
    /// asks for and blank ones counted, so leaving a blank page out moves no other page; parent pages laid out to print are
    /// counted among themselves.
    pub(super) fn job_pages(&self, d: &Document, base: Option<&[usize]>, mut is_blank: impl FnMut(usize) -> bool) -> JobPages {
        let (visible, hidden_in_all) = d.visible_pages(None);
        let (shown, hidden) = d.visible_pages(base);
        let (blank, shown): (Vec<usize>, Vec<usize>) = shown.into_iter().partition(|&page| is_blank(page));
        let parents = d.laid_parent_pages();
        let pages = if hidden_in_all == 0 && blank.is_empty() && parents.is_empty() {
            self.take(base, d.page_count(), |page| page)
        } else {
            // The visible pages are in document order.
            let position = |page| if page >= parents.start { page - parents.start } else { visible.partition_point(|&before| before < page) };
            self.take(Some(&shown), d.page_count(), position)
        };
        let left_out = shown.is_empty() && (hidden > 0 || !blank.is_empty());
        let mut out = JobPages { pages, hidden, blank, unmatched: false };
        out.unmatched = out.is_empty() && !left_out;
        out
    }

    /// The sheets or pages `base` (0-based; all `count` without a list) in print order, odd and even
    /// by their own positions. `None` is all of them, unchanged.
    pub(crate) fn apply(&self, base: Option<&[usize]>, count: usize) -> Result<Option<Vec<usize>>> {
        let taken = self.take(base, count, |at| at);
        if taken.as_ref().is_some_and(Vec::is_empty) { Err(self.no_match(false)) } else { Ok(taken) }
    }

    /// The refusal when `sequence` takes no page. `blank` says that blank pages were left out before.
    pub(super) fn no_match(&self, blank: bool) -> crate::EngineError {
        let left_out = if blank { "; blank pages are left out" } else { "" };
        bad("file.print", format!("no pages match {}{left_out}", self.sequence_label()))
    }

    /// The pages of `base` that `sequence` takes by `position` (0-based), in print order. `None`
    /// is every page, unchanged.
    fn take(&self, base: Option<&[usize]>, page_count: usize, position: impl Fn(usize) -> usize) -> Option<Vec<usize>> {
        if base.is_none() && self.sequence == PageSequence::All && !self.reverse_order {
            return None;
        }
        let taken = |&page: &usize| self.sequence.matches(position(page));
        let mut pages: Vec<usize> = match base {
            Some(list) => list.iter().copied().filter(taken).collect(),
            None => (0..page_count).filter(taken).collect(),
        };
        if self.reverse_order {
            pages.reverse();
        }
        Some(pages)
    }
}
