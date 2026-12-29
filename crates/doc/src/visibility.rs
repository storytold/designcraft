//! Hidden spreads (Pages panel › Hide Spread): which pages exports, print and Presentation use.

use std::sync::Arc;

use crate::Document;

impl Document {
    /// `pages` (0-based, by position; every page of the document without a list) without those on
    /// hidden spreads, in the order given, and how many were left out. Every path that writes or
    /// shows pages for output takes its pages from here. A position past the last page stays in the
    /// list, for the caller's own range check.
    pub fn visible_pages(&self, pages: Option<&[usize]>) -> (Vec<usize>, usize) {
        let hidden: Vec<bool> = self.spreads.iter().flat_map(|sp| sp.pages.iter().map(|_| sp.hidden)).collect();
        let shown = |page: &usize| !hidden.get(*page).copied().unwrap_or(false);
        let (kept, asked) = match pages {
            Some(list) => (list.iter().copied().filter(shown).collect::<Vec<_>>(), list.len()),
            None => ((0..hidden.len()).filter(shown).collect(), hidden.len()),
        };
        let left_out = asked - kept.len();
        (kept, left_out)
    }

    /// The pages on hidden spreads (0-based, by position).
    pub fn hidden_pages(&self) -> Vec<usize> {
        self.spreads.iter().flat_map(|sp| sp.pages.iter().map(|_| sp.hidden)).enumerate().filter_map(|(i, hidden)| hidden.then_some(i)).collect()
    }

    /// Show every spread of a document that has only hidden ones (hand-edited, or from another
    /// app): nothing of it could be drawn, printed or exported. Returns the warning to report.
    pub fn show_spreads_if_all_hidden(&mut self) -> Option<String> {
        if self.spreads.is_empty() || self.spreads.iter().any(|sp| !sp.hidden) {
            return None;
        }
        for sp in &mut self.spreads {
            Arc::make_mut(sp).hidden = false;
        }
        Some("Every spread was hidden: all spreads were shown.".into())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::PageId;
    use crate::build::NewDocument;

    fn hide(d: &mut Document, hidden: &[bool]) {
        for (sp, h) in d.spreads.iter_mut().zip(hidden) {
            Arc::make_mut(sp).hidden = *h;
        }
    }

    proptest! {
        /// Checked against page ids, not positions: a typed order and repeats stay as asked, and
        /// the count is what was taken out.
        #[test]
        fn visible_pages_are_those_asked_for_that_no_hidden_spread_holds(
            pages in 1usize..14,
            facing in any::<bool>(),
            hidden in prop::collection::vec(any::<bool>(), 14),
            asked in prop::option::of(prop::collection::vec(0usize..14, 0..20)),
        ) {
            let mut d = Document::new(&NewDocument { pages, facing_pages: facing, ..Default::default() });
            hide(&mut d, &hidden);
            let asked: Option<Vec<usize>> = asked.map(|v| v.into_iter().map(|p| p % pages).collect());
            let off: Vec<PageId> = d.spreads.iter().filter(|sp| sp.hidden).flat_map(|sp| sp.pages.iter().map(|p| p.id)).collect();
            let mut want = Vec::new();
            let mut out = 0;
            for page in asked.clone().unwrap_or_else(|| (0..pages).collect()) {
                if off.contains(&d.page(page).unwrap().id) { out += 1 } else { want.push(page) }
            }
            prop_assert_eq!(d.visible_pages(asked.as_deref()), (want, out));
        }
    }

    #[test]
    fn a_document_with_only_hidden_spreads_is_shown_again() {
        let mut d = Document::new(&NewDocument { pages: 4, ..Default::default() });
        hide(&mut d, &[true, false, true]);
        assert_eq!(d.show_spreads_if_all_hidden(), None);
        assert!(d.spreads[0].hidden, "one visible spread is enough");
        hide(&mut d, &[true, true, true]);
        assert!(d.show_spreads_if_all_hidden().is_some());
        assert_eq!(d.visible_pages(None), (vec![0, 1, 2, 3], 0));
    }

    /// The flag is written only while set, so a document that hides nothing saves as before, and
    /// a file without it opens with every spread shown.
    #[test]
    fn the_hidden_flag_is_saved_only_while_set() {
        let mut d = Document::new(&NewDocument { pages: 4, ..Default::default() });
        assert!(!serde_json::to_string(&d.spreads).unwrap().contains("hidden"));
        hide(&mut d, &[false, true, false]);
        let back: Vec<Arc<crate::Spread>> = serde_json::from_str(&serde_json::to_string(&d.spreads).unwrap()).unwrap();
        assert_eq!(back.iter().map(|sp| sp.hidden).collect::<Vec<_>>(), [false, true, false]);
    }
}
