//! Taking what a view doesn't show out of the selection. Find Next goes on after what it found all the
//! same.

use designcraft_doc::{ItemId, Selection, SpreadId, SpreadRef, StoryId};

use crate::Session;

impl Session {
    /// Deselect the objects, guides, cells and anchored object on `spreads`, and with `caret` the
    /// text selection, whose moving end is on one of them. A page picked with the Page tool stays:
    /// the Pages panel still shows it. Returns whether the selection changed.
    pub fn deselect_on_spreads(&mut self, spreads: &[SpreadId], caret: bool) -> bool {
        let Some(st) = self.active() else { return false };
        let doc = st.doc.clone();
        let on = |r: SpreadRef| doc.spread(r).is_some_and(|sp| spreads.contains(&sp.id));
        let holds = |id: ItemId| doc.find(id).is_some_and(|loc| on(loc.spread));
        // Cells and an anchored object show wherever their story runs, so they go with all of it.
        let story_on = |id: StoryId| doc.story(id).is_some_and(|s| !s.frames.is_empty() && s.frames.iter().all(|f| holds(*f)));
        let mut next = st.selection.clone();
        next.items.retain(|id| !holds(*id));
        next.anchors.retain(|a| !holds(a.0));
        next.wrap_anchors.retain(|a| !holds(a.0));
        next.guides.retain(|g| !on(g.spread));
        next.key = next.key.filter(|id| !holds(*id));
        next.content &= !next.items.is_empty();
        next.cells = next.cells.filter(|c| !caret && !story_on(c.story));
        next.anchored = next.anchored.filter(|a| !story_on(a.story));
        if caret {
            next.text = None;
        }
        if next == st.selection {
            return false;
        }
        if caret && let Err(e) = self.end_composition() {
            log::warn!("ending the IME composition: {e}");
        }
        if let Some(i) = self.active {
            self.put_selection(i, next);
        }
        true
    }

    /// Give document `uid` back the selection `before`, in place of what a command selected that the
    /// window then didn't go to.
    pub fn give_back_selection(&mut self, uid: u64, before: Selection) {
        let Some(i) = self.docs.iter().position(|st| st.uid == uid) else { return };
        if self.active == Some(i)
            && let Err(e) = self.end_composition()
        {
            log::warn!("ending the IME composition: {e}");
        }
        self.put_selection(i, before);
    }

    fn put_selection(&mut self, i: usize, next: Selection) {
        let Some(st) = self.docs.get_mut(i) else { return };
        let text = self.find_context.as_mut().filter(|c| c.is_current(st));
        let object = self.object_found.as_mut().filter(|f| f.is_current(st));
        st.selection = next;
        st.bump_revision();
        if let Some(context) = text {
            context.selection_replaced(st);
        }
        if let Some(found) = object {
            found.selection_replaced(st);
        }
    }
}
