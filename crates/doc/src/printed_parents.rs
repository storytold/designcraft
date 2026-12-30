//! Parent pages as output (File › Print › Print Parent Pages): a copy of the document in which chosen parent spreads
//! stand after its own, so everything that prints pages prints them.
//!
//! The copy counts the spreads laid this way ([`Document::laid_parents`]), which tells their pages apart from the
//! document's own: they take their name from the parent, and text on them reads as it does on the parent page itself. A
//! spread's [`ParentInfo`] alone doesn't tell, as a damaged file can have one on an ordinary spread.

use std::ops::Range;
use std::sync::Arc;

use crate::{Document, ParentInfo};

impl Document {
    /// This document with its parent spreads `parents` (indices into `parents`; one that doesn't exist is left out) laid
    /// after its own spreads, in the order given. The document's own pages keep their positions, names and count.
    pub fn with_parent_pages(&self, parents: &[usize]) -> Document {
        let mut out = self.clone();
        for parent in parents.iter().filter_map(|&i| self.parents.get(i)) {
            let mut spread = (**parent).clone();
            let info =
                spread.parent.get_or_insert_with(|| ParentInfo { prefix: "A".into(), name: "Parent".into(), based_on: None, color_label: None });
            let base = info.based_on;
            spread.hidden = false;
            // The parent it is based on shows behind it, as a page's parent does.
            for page in &mut spread.pages {
                page.parent = base;
            }
            out.spreads.push(Arc::new(spread));
            out.laid_parents += 1;
        }
        out
    }

    /// The pages (0-based) [`Self::with_parent_pages`] laid after the document's own; empty in any other document.
    pub fn laid_parent_pages(&self) -> Range<usize> {
        let count = self.page_count();
        let laid: usize = self.spreads.iter().rev().take(self.laid_parents).map(|sp| sp.pages.len()).sum();
        count - laid..count
    }

    /// Whether [`Self::with_parent_pages`] laid spread `si`.
    pub fn is_laid_parent(&self, si: usize) -> bool {
        si < self.spreads.len() && si >= self.spreads.len().saturating_sub(self.laid_parents)
    }

    /// The parent whose page [`Self::with_parent_pages`] laid at `abs`.
    pub fn laid_parent(&self, abs: usize) -> Option<&ParentInfo> {
        // Every other document leaves here, without a walk over its spreads.
        if self.laid_parents == 0 {
            return None;
        }
        let (si, _) = self.page_loc(abs)?;
        self.spreads.get(si).filter(|_| self.is_laid_parent(si))?.parent.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::NewDocument;
    use crate::{Item, ItemId, Margins, Shape, SpreadRef};

    /// A parent page laid out for print shows what the parent page shows, with what it is based on behind it, and the
    /// document's own pages stay as they were.
    #[test]
    fn laid_parents_show_their_bases_and_leave_the_pages_alone() {
        let mut d = Document::new(&NewDocument { pages: 5, facing_pages: true, ..Default::default() });
        let base = d.parents[0].id;
        d.add_parent("B", "Chapter", 1, 12.0, Margins::uniform(36.0));
        Arc::make_mut(&mut d.parents[1]).parent.as_mut().unwrap().based_on = Some(base);
        for parent in 0..2 {
            let id = ItemId(d.alloc());
            let path = designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(10.0, 10.0, 50.0, 50.0));
            d.insert_item(SpreadRef::Parent(parent), Item::new(id, d.default_layer(), Shape::Rectangle, path), None).unwrap();
        }
        let names = |d: &Document| (0..5).map(|p| d.page_name(p)).collect::<Vec<_>>();
        let laid = d.with_parent_pages(&[1, 0, 9]);
        assert_eq!(names(&laid), names(&d));
        assert_eq!(laid.laid_parent_pages(), 5..9, "two parents of two pages");
        assert!(d.laid_parent_pages().is_empty() && d.laid_parent(0).is_none() && laid.laid_parent(4).is_none());
        assert_eq!((laid.page_name(5), laid.page_name(8)), ("B-Chapter".to_owned(), "A-Parent".to_owned()));
        let at = d.spreads.len();
        for (laid_at, parent) in [(at, 1), (at + 1, 0)] {
            for page in 0..2 {
                let shown = |d: &Document, sr| d.shown_parent_items(sr, page).iter().map(|s| s.item.id).collect::<Vec<_>>();
                assert_eq!(shown(&laid, SpreadRef::Doc(laid_at)), shown(&d, SpreadRef::Parent(parent)));
            }
            assert_eq!(laid.spreads[laid_at].items.len(), 1);
        }
        // A damaged file's ordinary spread that says it is a parent stays one of the document's.
        let info = d.parents[0].parent.clone();
        Arc::make_mut(d.spreads.last_mut().unwrap()).parent = info;
        assert!(d.laid_parent_pages().is_empty() && d.laid_parent(4).is_none());
        assert_eq!(d.with_parent_pages(&[1]).laid_parent_pages(), 5..7);
    }
}
