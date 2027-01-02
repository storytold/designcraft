//! Running byte count of a document's undo and redo steps, so the history budget is checked in
//! O(1) per command instead of by rescanning every step ([`step_bytes`] is the from-scratch
//! reference it must always equal).
//!
//! A step's size is the story bytes only it keeps alive: the stories of its document that the next
//! state (the following step's document, the live document after the newest) does not share. So
//! only the newest step of each stack depends on the live document. The count follows the history
//! through the hooks on push, undo and redo; anything else that edits a history (rollback, a
//! document replaced, steps rewritten in place) is caught by comparing its shape with the one the
//! count was last made for, and the count is then rebuilt once from scratch.
//!
//! The count also remembers which live document the newest steps were sized against, and sizes
//! them again when the live document is another. It holds that document weakly: a preview's
//! document is dropped when the preview is replaced or cancelled, and a weak reference keeps its
//! allocation from being handed out again, so no later document can pass for it.

use std::sync::{Arc, Weak};

use designcraft_doc::Document;

use crate::{DocState, HistoryEntry, step_bytes};

#[cfg(test)]
thread_local! {
    /// How many step sizes were computed on this thread (a step size is one diff of two stories).
    pub(crate) static STEP_SIZES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many counts were rebuilt from scratch on this thread.
    pub(crate) static REBUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The story bytes `old` keeps alive that `next` does not share.
pub(crate) fn step_size(old: &Document, next: &Document) -> usize {
    #[cfg(test)]
    STEP_SIZES.with(|c| c.set(c.get() + 1));
    let mut bytes = 0;
    old.stories.any_diff(&next.stories, |_, old, new| {
        if let Some(old) = old
            && !new.is_some_and(|n| Arc::ptr_eq(old, n))
        {
            bytes += old.owned_bytes();
        }
        false
    });
    bytes
}

fn addr(e: Option<&HistoryEntry>) -> usize {
    e.map_or(0, |e| Arc::as_ptr(&e.doc) as usize)
}

/// What a count was made for: the history's size and ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Shape {
    undo_len: usize,
    redo_len: usize,
    undo_first: usize,
    undo_last: usize,
    redo_first: usize,
    redo_last: usize,
}

#[derive(Clone, Default)]
pub(crate) struct HistoryAcct {
    /// Size of each undo step, oldest first; parallel to `history.undo`.
    undo: Vec<usize>,
    /// Size of each redo step, parallel to `history.redo`.
    redo: Vec<usize>,
    undo_sum: usize,
    redo_sum: usize,
    shape: Shape,
    /// The live document the newest step of each stack is sized against. Weak, so that its
    /// address cannot be reused by another document while this is held ([`Weak::as_ptr`] of one
    /// that was never set points nowhere).
    live: Weak<Document>,
}

/// A cache of the history, not state of its own: a document's `Debug` (which tests compare)
/// must not depend on whether, or when, the count was made.
impl std::fmt::Debug for HistoryAcct {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HistoryAcct")
    }
}

impl HistoryAcct {
    fn set_undo(&mut self, i: usize, v: usize) {
        self.undo_sum = self.undo_sum - self.undo[i] + v;
        self.undo[i] = v;
    }

    fn set_redo(&mut self, i: usize, v: usize) {
        self.redo_sum = self.redo_sum - self.redo[i] + v;
        self.redo[i] = v;
    }
}

impl DocState {
    fn history_shape(&self) -> Shape {
        let h = &self.history;
        Shape {
            undo_len: h.undo.len(),
            redo_len: h.redo.len(),
            undo_first: addr(h.undo.first()),
            undo_last: addr(h.undo.last()),
            redo_first: addr(h.redo.first()),
            redo_last: addr(h.redo.last()),
        }
    }

    fn acct_set_live(&mut self) {
        self.history_acct.live = Arc::downgrade(&self.doc);
    }

    fn acct_rebuild(&mut self) {
        #[cfg(test)]
        REBUILDS.with(|c| c.set(c.get() + 1));
        let undo = step_bytes(&self.history.undo, &self.doc);
        let redo = step_bytes(&self.history.redo, &self.doc);
        let shape = self.history_shape();
        self.history_acct =
            HistoryAcct { undo_sum: undo.iter().sum(), redo_sum: redo.iter().sum(), undo, redo, shape, live: Arc::downgrade(&self.doc) };
    }

    /// Rebuild the count if the history is not the one it was made for. O(1) when it is.
    pub(crate) fn acct_validate(&mut self) {
        if self.history_acct.shape != self.history_shape() {
            self.acct_rebuild();
        }
    }

    /// The newest step of each stack is sized against the live document: size it again.
    fn acct_refresh_tops(&mut self) {
        if let Some(last) = self.history.undo.last() {
            let v = step_size(&last.doc, &self.doc);
            let i = self.history_acct.undo.len() - 1;
            self.history_acct.set_undo(i, v);
        }
        if let Some(last) = self.history.redo.last() {
            let v = step_size(&last.doc, &self.doc);
            let i = self.history_acct.redo.len() - 1;
            self.history_acct.set_redo(i, v);
        }
        self.acct_set_live();
    }

    /// Make the count current: valid for the history, and for the live document.
    pub(crate) fn acct_sync(&mut self) {
        self.acct_validate();
        if !std::ptr::eq(self.history_acct.live.as_ptr(), Arc::as_ptr(&self.doc)) {
            self.acct_refresh_tops();
        }
    }

    /// Bytes of all undo and redo steps; call [`Self::acct_sync`] first.
    pub(crate) fn acct_total(&self) -> usize {
        self.history_acct.undo_sum + self.history_acct.redo_sum
    }

    pub(crate) fn acct_undo_bytes(&self) -> usize {
        self.history_acct.undo_sum
    }

    /// The address of the live document the count was last made against (nothing real before any).
    pub(crate) fn acct_live(&self) -> usize {
        self.history_acct.live.as_ptr() as usize
    }

    /// After `push_undo` of a step whose document is `entry_doc` (an address), which dropped the
    /// redo steps and, if `evicted`, the oldest step. [`Self::acct_validate`] ran before the push
    /// and `live_before` is [`Self::acct_live`] from before it.
    pub(crate) fn acct_after_push(&mut self, evicted: bool, live_before: usize) {
        let n = self.history.undo.len();
        let a = &mut self.history_acct;
        if evicted && !a.undo.is_empty() {
            a.undo_sum -= a.undo.remove(0);
        }
        a.undo.push(0);
        a.redo.clear();
        a.redo_sum = 0;
        if a.undo.len() != n {
            return self.acct_rebuild();
        }
        let u = &self.history.undo;
        // The step below the new one was sized against the state the new step records. It is the
        // same state unless something changed the document without recording a step.
        if n >= 2 && live_before != addr(u.last()) {
            let v = step_size(&u[n - 2].doc, &u[n - 1].doc);
            a.set_undo(n - 2, v);
        }
        let v = step_size(&u[n - 1].doc, &self.doc);
        a.set_undo(n - 1, v);
        let shape = self.history_shape();
        self.history_acct.shape = shape;
        self.acct_set_live();
    }

    /// After `edit.undo` moved the newest undo step (whose document was at `popped`) to the redo
    /// stack and put a document in place: [`Self::acct_sync`] ran before.
    pub(crate) fn acct_after_undo(&mut self, popped: usize) {
        let a = &mut self.history_acct;
        a.undo_sum -= a.undo.pop().unwrap_or(0);
        a.redo.push(0);
        if a.undo.len() != self.history.undo.len() || a.redo.len() != self.history.redo.len() {
            return self.acct_rebuild();
        }
        let n = a.redo.len();
        let v = step_size(&self.history.redo[n - 1].doc, &self.doc);
        a.set_redo(n - 1, v);
        if let Some(last) = self.history.undo.last()
            && Arc::as_ptr(&self.doc) as usize != popped
        {
            let v = step_size(&last.doc, &self.doc);
            let i = a.undo.len() - 1;
            a.set_undo(i, v);
        }
        let shape = self.history_shape();
        self.history_acct.shape = shape;
        self.acct_set_live();
    }

    /// [`Self::acct_after_undo`] for `edit.redo`.
    pub(crate) fn acct_after_redo(&mut self, popped: usize) {
        let a = &mut self.history_acct;
        a.redo_sum -= a.redo.pop().unwrap_or(0);
        a.undo.push(0);
        if a.undo.len() != self.history.undo.len() || a.redo.len() != self.history.redo.len() {
            return self.acct_rebuild();
        }
        let n = a.undo.len();
        let v = step_size(&self.history.undo[n - 1].doc, &self.doc);
        a.set_undo(n - 1, v);
        if let Some(last) = self.history.redo.last()
            && Arc::as_ptr(&self.doc) as usize != popped
        {
            let v = step_size(&last.doc, &self.doc);
            let i = a.redo.len() - 1;
            a.set_redo(i, v);
        }
        let shape = self.history_shape();
        self.history_acct.shape = shape;
        self.acct_set_live();
    }

    /// Drop the oldest undo step; returns its bytes. [`Self::acct_sync`] ran before.
    pub(crate) fn acct_evict_front(&mut self) -> usize {
        self.history.origin = Some(self.history.undo.remove(0).label);
        let freed = self.history_acct.undo.remove(0);
        self.history_acct.undo_sum -= freed;
        self.history_acct.shape = self.history_shape();
        freed
    }

    /// The count against a from-scratch recount, for tests: `(undo, redo)` sizes per step.
    #[cfg(test)]
    pub(crate) fn acct_is_exact(&self) -> bool {
        let a = &self.history_acct;
        a.undo == step_bytes(&self.history.undo, &self.doc)
            && a.redo == step_bytes(&self.history.redo, &self.doc)
            && a.undo_sum == a.undo.iter().sum::<usize>()
            && a.redo_sum == a.redo.iter().sum::<usize>()
    }
}
