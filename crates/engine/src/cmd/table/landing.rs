//! Tables copied into a document, in pasted text or in the stories of pasted objects: the table
//! and cell styles they need come along, and their cells move to the styles they land on.

use std::collections::BTreeSet;
use std::sync::Arc;

use designcraft_doc::{AdoptedStyles, CopiedTables, Document, Item, Story, StoryId, Styles};

/// One copy from `src` into another place. [`Self::begin`] brings the table and cell styles;
/// [`Self::settle`] goes after the copy's text styles and swatches came.
pub(crate) struct TableLanding<'a> {
    src: &'a Document,
    /// The document's styles before the copy, when table or cell styles came along.
    before: Option<Arc<Styles>>,
    /// A sentence for each shortcut of a style that came along with the tables that was not kept.
    pub(crate) dropped: Vec<String>,
}

/// The tables a copy from `src` brings: those of its text `slice`, and of the stories its `items`
/// and the items anchored in either show.
#[derive(Default)]
pub(crate) struct Copied<'a> {
    pub(crate) slice: Option<&'a Story>,
    pub(crate) items: Vec<&'a Item>,
}

impl<'a> TableLanding<'a> {
    /// Brings from `src` the table and cell styles the copied tables use that `d` has none of
    /// that name for, with the styles, lists and swatches those name. Tables already in `d` keep
    /// their values, also where they named a style that comes
    /// ([`crate::cmd::load_styles::adopt_used`]).
    pub(crate) fn begin(d: &mut Document, src: &'a Document, copied: &Copied) -> Self {
        let mut landing = Self { src, before: None, dropped: Vec::new() };
        if Arc::ptr_eq(&d.styles, &src.styles) {
            return landing;
        }
        let mut names = Names::default();
        if let Some(st) = copied.slice {
            names.text_of(src, st);
        }
        for it in &copied.items {
            it.walk(&mut |i| {
                if let Some(st) = i.text_frame().and_then(|tf| src.story(tf.story)) {
                    names.text_of(src, st);
                }
            });
        }
        let (cell, table): (Vec<String>, Vec<String>) = (names.cell.into_iter().collect(), names.table.into_iter().collect());
        if !cell.is_empty() || !table.is_empty() {
            let before = Arc::clone(&d.styles);
            // The one refusal is a style based on itself in `src`: the tables and cells then keep
            // their looks without the definitions.
            landing.dropped = crate::cmd::load_styles::adopt_used(d, src, &[], &[], &cell, &table, "edit.paste").unwrap_or_default();
            landing.before = Some(before).filter(|before| !Arc::ptr_eq(before, &d.styles));
        }
        landing
    }

    /// The styles `d` had before [`Self::begin`] brought any.
    pub(crate) fn styles_before(&self, d: &Document) -> Arc<Styles> {
        Arc::clone(self.before.as_ref().unwrap_or(&d.styles))
    }

    /// Moves the copied tables, in `slice` (its own tables as `top` says) and in the stories
    /// `stories` of `d` made for the copy, to the styles here. `adopted` is what the copy's text
    /// and objects brought. Returns `src`'s styles with their swatches named as here, for a caller
    /// that settles copied cells itself.
    pub(crate) fn settle(
        self,
        d: &mut Document,
        mut adopted: AdoptedStyles,
        slice: Option<(&mut Story, CopiedTables)>,
        stories: impl IntoIterator<Item = StoryId>,
    ) -> Arc<Styles> {
        // The styles that came along name the copied hidden swatches under the names those took
        // here, those the cells override included.
        if let Some(before) = &self.before {
            d.adopt_swatches_of_styles_since(self.src, before, &mut adopted);
        }
        let from = adopted.source_styles(&self.src.styles);
        let here = Arc::clone(&d.styles);
        if let Some((st, top)) = slice {
            here.land_copied_tables(st, &from, top);
        }
        if !Arc::ptr_eq(&here, &from) {
            for sid in stories {
                // The document holds the only reference to a story just copied.
                if let Some(st) = d.story_mut(sid) {
                    here.land_copied_tables(st, &from, CopiedTables::Whole);
                }
            }
        }
        from
    }
}

/// The table styles copied tables name and the cell styles their cells do not get from those:
/// direct ones, and the names unlinked cells keep.
#[derive(Default)]
struct Names {
    table: BTreeSet<String>,
    cell: BTreeSet<String>,
}

impl Names {
    /// Those of `st` and of the stories its anchored text frames show in `src`.
    fn text_of(&mut self, src: &Document, st: &Story) {
        self.story(st, 0);
        for st in src.anchored_stories(st).values() {
            self.story(st, 0);
        }
    }

    fn story(&mut self, st: &Story, depth: usize) {
        // Tables nest at most 8 deep; the bound only stops a malformed story.
        if depth > 16 {
            return;
        }
        for t in st.tables.values() {
            if !t.style.is_empty() && !self.table.contains(&t.style) {
                self.table.insert(t.style.clone());
            }
            for c in &t.cells {
                let name = if c.unlinked { Some(c.style.as_str()).filter(|n| !n.is_empty()) } else { c.direct_style() };
                if let Some(name) = name.filter(|n| !self.cell.contains(*n)) {
                    self.cell.insert(name.to_string());
                }
                self.story(&c.text, depth + 1);
            }
        }
        for note in st.notes.iter().chain(&st.endnotes) {
            self.story(&note.text, depth + 1);
        }
    }
}
