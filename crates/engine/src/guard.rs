//! Last-resort guard: a panic that escapes a command —
//! any edit, import or export, from the UI, the CLI, MCP or the control channel — becomes an
//! error, and the document is kept as it was before the command (and saved for crash recovery
//! when a recovery directory is set). It is a safety net: commands still must not panic.

use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::Value;

use crate::{EngineError, Result, Session};

/// Text of a panic payload (`panic!` with a literal or a formatted message).
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(ToString::to_string)
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

/// Log every panic (message and location) before it unwinds, then run the previous hook.
/// Installed once per process, when the first [`Session`] is made.
pub fn install_panic_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let at = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
            log::error!("panic{at}: {}", panic_message(info.payload()));
            previous(info);
        }));
    });
}

/// Rollback record for a document's [`crate::History`] mutated while [`Session::guarded`] is live.
pub(crate) enum HistoryRollback {
    /// One undo entry pushed via [`Session::record_undo_entry`].
    Pushed { uid: u64, evicted: Option<Box<crate::HistoryEntry>>, old_redo: Vec<crate::HistoryEntry> },
    /// Full history snapshot saved before an arbitrary history rewrite or document removal.
    Snapshot { uid: u64, history: crate::History },
}

impl Session {
    /// Record a `push_undo` rollback if a [`Self::guarded`] call is active.
    pub(crate) fn guard_record_push(&mut self, uid: u64, evicted: Option<crate::HistoryEntry>, old_redo: Vec<crate::HistoryEntry>) {
        if let Some(frame) = self.guard_history.last_mut() {
            frame.push(HistoryRollback::Pushed { uid, evicted: evicted.map(Box::new), old_redo });
        }
    }

    /// Snapshot the active document's history before an arbitrary rewrite (`edit.undo`,
    /// `edit.redo`, `script.run`) while [`Self::guarded`] is active.
    pub(crate) fn guard_save_active_history(&mut self) {
        if self.guard_history.is_empty() {
            return;
        }
        if let Some(st) = self.active() {
            let (uid, history) = (st.uid, st.history.clone());
            if let Some(frame) = self.guard_history.last_mut() {
                frame.push(HistoryRollback::Snapshot { uid, history });
            }
        }
    }

    /// Preserve a removed or replaced document's history without cloning while [`Self::guarded`]
    /// is active.
    pub(crate) fn guard_save_removed_history(&mut self, uid: u64, history: crate::History) {
        if let Some(frame) = self.guard_history.last_mut() {
            frame.push(HistoryRollback::Snapshot { uid, history });
        }
    }

    /// Run command `id` (`f`) inside the guard.
    pub(crate) fn guarded(&mut self, id: &str, f: impl FnOnce(&mut Session) -> Result<Value>) -> Result<Value> {
        // The whole command transaction: every open document with its selection, which one is
        // active, and the journal (nested commands journal too). Undo histories are restored via
        // `guard_history` so normal commands don't clone up to 1,000 HistoryEntry values per step.
        let mut docs: Vec<crate::DocState> = self.docs.iter().map(crate::DocState::clone_without_history).collect();
        let active = self.active;
        let journal = self.journal.len();
        let in_undo_step = self.in_undo_step;
        self.guard_history.push(Vec::new());
        match catch_unwind(AssertUnwindSafe(|| f(self))) {
            Ok(r) => {
                if let Some(frame) = self.guard_history.pop()
                    && let Some(parent) = self.guard_history.last_mut()
                {
                    parent.extend(frame);
                }
                r
            }
            Err(payload) => {
                let msg = panic_message(payload.as_ref());
                let frame = self.guard_history.pop().unwrap_or_default();
                let mut live: std::collections::HashMap<u64, crate::History> = self.docs.drain(..).map(|d| (d.uid, d.history)).collect();
                for d in &mut docs {
                    if let Some(h) = live.remove(&d.uid) {
                        d.history = h;
                    }
                }
                for entry in frame.into_iter().rev() {
                    match entry {
                        HistoryRollback::Pushed { uid, evicted, old_redo } => {
                            if let Some(d) = docs.iter_mut().find(|d| d.uid == uid) {
                                d.history.undo.pop();
                                if let Some(old) = evicted {
                                    d.history.undo.insert(0, *old);
                                }
                                d.history.redo = old_redo;
                            }
                        }
                        HistoryRollback::Snapshot { uid, history } => {
                            if let Some(d) = docs.iter_mut().find(|d| d.uid == uid) {
                                d.history = history;
                            }
                        }
                    }
                }
                // Keep the documents as they were before the command: a nested edit that
                // succeeded before the panic is rolled back with its history entry, a document
                // opened or switched by the command is gone, and redo it cleared is back.
                self.docs = docs;
                self.active = active;
                self.journal.truncate(journal);
                if let Some(st) = self.active_mut() {
                    st.interaction = None;
                    st.bump_revision();
                }
                if let Some(dir) = self.recovery_dir.clone()
                    && let Err(e) = crate::recovery::save(self, &dir)
                {
                    log::error!("crash recovery save after `{id}` failed: {e}");
                }
                // The command never got to say that it is done; a command that ran it goes on.
                self.in_undo_step = in_undo_step;
                log::error!("command `{id}` panicked: {msg}");
                Err(EngineError::Internal(id.to_string(), msg))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn a_panicking_command_is_an_error_and_keeps_the_document() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [36, 36, 200, 200], "content": "text", "text": "keep me"})).unwrap();
        let before = s.active().unwrap().doc.clone();
        // A command that edits the document and then panics half way.
        let err = s
            .guarded("test.panic", |s| {
                s.execute("frame.create", &json!({"rect": [36, 236, 200, 400]}))?;
                panic!("boom");
            })
            .unwrap_err();
        assert!(err.to_string().contains("test.panic") && err.to_string().contains("boom"), "{err}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&st.doc, &before), "the document is the one from before the command");
        // The session keeps working.
        s.execute("frame.create", &json!({"rect": [36, 236, 200, 400]})).unwrap();
    }

    /// An undoable command that panics is no longer running: the next command records its own
    /// undo step.
    #[test]
    fn a_panicking_command_does_not_swallow_later_undo_steps() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let panicked = s.guarded("test.panic", |s| {
            s.in_undo_step = true;
            panic!("boom");
        });
        assert!(panicked.is_err());
        s.execute("frame.create", &json!({"rect": [36, 36, 200, 200]})).unwrap();
        assert_eq!(s.active().unwrap().history.undo.len(), 1);
    }

    /// A command that panics inside an undoable one leaves that one running: what it runs next
    /// is still part of its undo step.
    #[test]
    fn a_panic_in_a_command_run_by_another_leaves_the_outer_undo_step() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        // An undoable command that runs one that panics, carries on and runs another.
        s.guarded("test.outer", |s| {
            s.in_undo_step = true;
            assert!(s.guarded("test.panic", |_| panic!("boom")).is_err());
            let made = s.execute("frame.create", &json!({"rect": [36, 36, 200, 200]}));
            s.in_undo_step = false;
            made
        })
        .unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.doc.spreads[0].items.len(), 1);
        assert_eq!(st.history.undo.len(), 0, "the frame is left to the outer command's step");
    }

    /// A nested edit that succeeded before the panic is rolled back with its history entry, and
    /// the redo it cleared is back (#742).
    #[test]
    fn a_panicking_command_restores_history_with_the_document() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [36, 36, 200, 200]})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        let (undo, redo) = {
            let h = &s.active().unwrap().history;
            (h.undo.len(), h.redo.len())
        };
        assert_eq!(redo, 1, "there is redo to lose");
        let err = s
            .guarded("test.panic", |s| {
                s.execute("frame.create", &json!({"rect": [36, 236, 200, 400]}))?;
                panic!("boom");
            })
            .unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
        let st = s.active().unwrap();
        assert_eq!(st.history.undo.len(), undo, "the nested edit's undo entry is gone with the edit");
        assert_eq!(st.history.redo.len(), redo, "the redo the nested edit cleared is back");
        assert_eq!(st.doc.spreads[0].items.len(), 0, "the document is the one from before the command");
    }

    /// A command that opens another document and then panics leaves none of it behind (#742).
    #[test]
    fn a_panicking_command_restores_the_document_set() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let err = s
            .guarded("test.panic", |s| {
                s.execute("file.new", &json!({}))?;
                assert_eq!(s.docs.len(), 2);
                panic!("boom");
            })
            .unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
        assert_eq!(s.docs.len(), 1, "the document the command opened is gone");
        assert_eq!(s.active, Some(0), "the document from before the command is active");
    }

    /// When a nested edit pushes past `history.limit` and evicts the oldest entry, a subsequent
    /// panic restores both the evicted oldest entry and any cleared redo stack.
    #[test]
    fn a_panicking_command_restores_evicted_history_entry_and_closed_doc() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.active_mut().unwrap().history.limit = 2;
        s.execute("frame.create", &json!({"rect": [10, 10, 50, 50]})).unwrap();
        s.execute("frame.create", &json!({"rect": [60, 10, 100, 50]})).unwrap();
        s.execute("frame.create", &json!({"rect": [110, 10, 150, 50]})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [160, 10, 200, 50]})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        // Now history.undo is at capacity (2) or 1; ensure it is at capacity 2 with redo present.
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.active().unwrap().history.undo.len(), 2);
        let first_doc = s.active().unwrap().history.undo[0].doc.clone();
        let second_doc = s.active().unwrap().history.undo[1].doc.clone();

        let err = s
            .guarded("test.evict.panic", |s| {
                s.execute("frame.create", &json!({"rect": [210, 10, 250, 50]}))?;
                s.execute("edit.undo", &json!({}))?;
                s.close_document(0);
                panic!("boom");
            })
            .unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
        let st = s.active().unwrap();
        assert_eq!(st.history.undo.len(), 2);
        assert!(std::sync::Arc::ptr_eq(&st.history.undo[0].doc, &first_doc));
        assert!(std::sync::Arc::ptr_eq(&st.history.undo[1].doc, &second_doc));
        assert!(st.history.redo.is_empty());
    }
}
