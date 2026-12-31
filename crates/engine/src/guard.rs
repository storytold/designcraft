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
    Pushed { uid: u64, pushed: Box<crate::PushedUndo> },
    /// One undo entry popped from `undo` and pushed to `redo` by `edit.undo`.
    Undone { uid: u64, entry: Box<crate::HistoryEntry> },
    /// One redo entry popped from `redo` and pushed to `undo` by `edit.redo`.
    Redone { uid: u64, entry: Box<crate::HistoryEntry> },
    /// Full history snapshot saved before an arbitrary history rewrite or document removal.
    Snapshot { uid: u64, history: crate::History },
}

impl HistoryRollback {
    fn uid(&self) -> u64 {
        match self {
            HistoryRollback::Pushed { uid, .. }
            | HistoryRollback::Undone { uid, .. }
            | HistoryRollback::Redone { uid, .. }
            | HistoryRollback::Snapshot { uid, .. } => *uid,
        }
    }
}

/// Per-nesting-level rollback log for [`Session::guarded`].
///
/// Tracks which documents existed when the frame opened and which already have a full earliest
/// `Snapshot`: entries for newly opened documents or after a `Snapshot` are discarded so nested
/// loops (such as `script.run`) keep retained memory O(1) per document.
pub(crate) struct GuardFrame {
    known_uids: Vec<u64>,
    snapshotted: Vec<u64>,
    entries: Vec<HistoryRollback>,
    #[cfg(not(target_arch = "wasm32"))]
    disk_baselines: std::collections::HashMap<u64, crate::disk_version::DiskVersion>,
}

impl GuardFrame {
    fn new(docs: &[crate::DocState]) -> Self {
        Self {
            known_uids: docs.iter().map(|d| d.uid).collect(),
            snapshotted: Vec::new(),
            entries: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            disk_baselines: docs.iter().filter_map(|doc| Some((doc.uid, doc.disk_version.clone()?))).collect(),
        }
    }

    fn needs(&self, uid: u64) -> bool {
        self.known_uids.contains(&uid) && !self.snapshotted.contains(&uid)
    }

    fn push(&mut self, entry: HistoryRollback) {
        let uid = entry.uid();
        if !self.needs(uid) {
            return;
        }
        if matches!(entry, HistoryRollback::Snapshot { .. }) {
            self.snapshotted.push(uid);
        }
        self.entries.push(entry);
    }

    fn merge_from(&mut self, child: GuardFrame) {
        for entry in child.entries {
            self.push(entry);
        }
    }
}

impl Session {
    /// A later panic cannot undo a completed filesystem write. Update baselines in every
    /// enclosing frame whose document still refers to that destination.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn guard_record_disk_write(&mut self, uid: u64, written: &crate::disk_version::DiskVersion) {
        for frame in &mut self.guard_history {
            if let Some(baseline) = frame.disk_baselines.get_mut(&uid) {
                baseline.refresh_after_write(written);
            }
        }
    }

    /// Record a `push_undo` rollback if a [`Self::guarded`] call is active.
    pub(crate) fn guard_record_push(&mut self, uid: u64, pushed: crate::PushedUndo) {
        if let Some(frame) = self.guard_history.last_mut()
            && frame.needs(uid)
        {
            frame.push(HistoryRollback::Pushed { uid, pushed: Box::new(pushed) });
        }
    }

    /// Record an O(1) inverse for `edit.undo` if a [`Self::guarded`] call is active.
    pub(crate) fn guard_record_undo(&mut self, uid: u64, entry: crate::HistoryEntry) {
        if let Some(frame) = self.guard_history.last_mut()
            && frame.needs(uid)
        {
            frame.push(HistoryRollback::Undone { uid, entry: Box::new(entry) });
        }
    }

    /// Record an O(1) inverse for `edit.redo` if a [`Self::guarded`] call is active.
    pub(crate) fn guard_record_redo(&mut self, uid: u64, entry: crate::HistoryEntry) {
        if let Some(frame) = self.guard_history.last_mut()
            && frame.needs(uid)
        {
            frame.push(HistoryRollback::Redone { uid, entry: Box::new(entry) });
        }
    }

    /// Snapshot document `uid`'s history before an arbitrary rewrite (`script.run`,
    /// `poll_link_checks`) while [`Self::guarded`] is active. No-op if this frame already holds an
    /// earlier snapshot for `uid` or `uid` was created inside this frame.
    pub(crate) fn guard_save_doc_history(&mut self, uid: u64) {
        if !self.guard_history.last().is_some_and(|f| f.needs(uid)) {
            return;
        }
        if let Some(history) = self.docs.iter().find(|d| d.uid == uid).map(|d| d.history.clone())
            && let Some(frame) = self.guard_history.last_mut()
        {
            frame.push(HistoryRollback::Snapshot { uid, history });
        }
    }

    /// Snapshot every open document's history before a multi-step script (`script.run`) while
    /// [`Self::guarded`] is active, so nested steps cannot grow the frame beyond O(1) per document.
    pub(crate) fn guard_save_all_histories(&mut self) {
        if self.guard_history.is_empty() {
            return;
        }
        let uids: Vec<u64> = self.docs.iter().map(|d| d.uid).collect();
        for uid in uids {
            self.guard_save_doc_history(uid);
        }
    }

    /// Preserve a removed or replaced document's history without cloning while [`Self::guarded`]
    /// is active.
    pub(crate) fn guard_save_removed_history(&mut self, uid: u64, history: crate::History) {
        if let Some(frame) = self.guard_history.last_mut()
            && frame.needs(uid)
        {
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
        let script_depth = self.script_depth;
        self.guard_history.push(GuardFrame::new(&self.docs));
        match catch_unwind(AssertUnwindSafe(|| f(self))) {
            Ok(r) => {
                if let Some(frame) = self.guard_history.pop()
                    && let Some(parent) = self.guard_history.last_mut()
                {
                    parent.merge_from(frame);
                }
                // The document snapshots restore pending pushes on panic. Only the
                // outermost return consumes them, including edits retained on Err.
                if self.guard_history.is_empty() && self.docs.iter().any(|d| d.history_pushed) {
                    self.enforce_history_budget();
                }
                r
            }
            Err(payload) => {
                let msg = panic_message(payload.as_ref());
                let frame = self.guard_history.pop();
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(frame) = &frame {
                    for doc in &mut docs {
                        if let Some(baseline) = frame.disk_baselines.get(&doc.uid)
                            && doc.disk_version.as_ref() != Some(baseline)
                        {
                            // The restored in-memory document can now differ from the bytes we wrote.
                            doc.disk_version = Some(baseline.clone());
                            if !doc.is_dirty() {
                                doc.saved_doc = std::sync::Arc::new((*doc.doc).clone());
                                doc.bump_revision();
                            }
                        }
                    }
                }
                let entries = frame.map(|f| f.entries).unwrap_or_default();
                // The document goes back as it was, but ids the command handed out stay taken.
                let mut live: std::collections::HashMap<u64, (crate::History, u64)> =
                    self.docs.drain(..).map(|d| (d.uid, (d.history, d.doc.id_base()))).collect();
                for d in &mut docs {
                    if let Some((h, taken)) = live.remove(&d.uid) {
                        d.history = h;
                        d.doc.id_floor.raise(taken);
                    }
                }
                for entry in entries.into_iter().rev() {
                    match entry {
                        HistoryRollback::Pushed { uid, pushed } => {
                            if let Some(d) = docs.iter_mut().find(|d| d.uid == uid) {
                                let crate::PushedUndo { evicted, old_redo, origin } = *pushed;
                                d.history.undo.pop();
                                d.history.undo.splice(0..0, evicted);
                                d.history.redo = old_redo;
                                d.history.origin = origin;
                            }
                        }
                        HistoryRollback::Undone { uid, entry } => {
                            if let Some(d) = docs.iter_mut().find(|d| d.uid == uid) {
                                d.history.redo.pop();
                                d.history.undo.push(*entry);
                            }
                        }
                        HistoryRollback::Redone { uid, entry } => {
                            if let Some(d) = docs.iter_mut().find(|d| d.uid == uid) {
                                d.history.undo.pop();
                                d.history.redo.push(*entry);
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
                if let Some(dir) = self.recovery_dir.clone() {
                    if let Err(e) = crate::recovery::save(self, &dir) {
                        log::error!("crash recovery save after `{id}` failed: {e}");
                    }
                    // That save wrote every document as it stands, a preview in another tab
                    // included, without recording the revisions: no checkpoint is known to match
                    // any revision, so the next tick writes again.
                    for document in &mut self.docs {
                        document.recovery_revisions.clear();
                    }
                }
                // The command never got to say that it is done; a command that ran it goes on.
                self.in_undo_step = in_undo_step;
                self.script_depth = script_depth;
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

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn panic_rolls_back_edits_but_retains_the_version_of_bytes_already_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("guarded.designcraft");
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.saveAs", &json!({"path":path})).unwrap();
        let before = s.doc().unwrap().doc.clone();
        let original_bytes = std::fs::read(&path).unwrap();
        let error = s
            .guarded("test.saveThenPanic", |s| {
                s.execute("frame.create", &json!({"rect":[25,25,100,100]}))?;
                s.execute("file.save", &json!({}))?;
                panic!("after writing");
            })
            .unwrap_err();
        assert!(error.to_string().contains("after writing"));
        assert!(std::sync::Arc::ptr_eq(&s.doc().unwrap().doc, &before));
        assert_ne!(std::fs::read(&path).unwrap(), original_bytes);
        let needs_save = s.doc().unwrap().is_dirty();
        s.execute("file.save", &json!({})).unwrap();
        assert!(needs_save);
        assert!(!s.doc().unwrap().is_dirty());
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

    /// A limit lowered below the undo count drops several entries in one push; a panic after it
    /// puts every one back, with the history's origin.
    #[test]
    fn a_panicking_command_restores_every_entry_a_lowered_limit_dropped() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        for x in [10, 60, 110] {
            s.execute("frame.create", &json!({"rect": [x, 10, x + 40, 50]})).unwrap();
        }
        let before: Vec<_> = s.active().unwrap().history.undo.iter().map(|e| e.doc.clone()).collect();
        s.active_mut().unwrap().history.limit = 1;
        let err = s
            .guarded("test.evict.many", |s| {
                s.execute("frame.create", &json!({"rect": [160, 10, 200, 50]}))?;
                assert!(s.active().unwrap().history.origin.is_some(), "the push dropped entries");
                panic!("boom");
            })
            .unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
        let st = s.active().unwrap();
        assert_eq!(st.history.undo.len(), before.len());
        assert!(st.history.undo.iter().zip(&before).all(|(e, d)| std::sync::Arc::ptr_eq(&e.doc, d)));
        assert!(st.history.origin.is_none());
    }

    /// Alternating `edit.undo` / `edit.redo` inside a `script.run`-style outer guard keeps the
    /// outer `GuardFrame` O(1) per pre-existing document and still rolls back cleanly on panic.
    #[test]
    fn alternating_undo_redo_inside_script_keeps_guard_log_bounded_and_rolls_back() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 50, 50]})).unwrap();
        s.execute("frame.create", &json!({"rect": [60, 10, 100, 50]})).unwrap();
        let undo_before: Vec<_> = s.active().unwrap().history.undo.iter().map(|e| e.doc.clone()).collect();

        let err = s
            .guarded("test.script.undo_redo", |s| {
                s.guard_save_all_histories();
                for _ in 0..250 {
                    s.execute("edit.undo", &json!({}))?;
                    s.execute("edit.redo", &json!({}))?;
                }
                assert_eq!(s.guard_history[0].entries.len(), 1, "outer frame retains only the single initial snapshot");
                s.execute("edit.undo", &json!({}))?;
                panic!("boom");
            })
            .unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
        let st = s.active().unwrap();
        assert_eq!(st.history.undo.len(), undo_before.len());
        for (a, b) in st.history.undo.iter().zip(&undo_before) {
            assert!(std::sync::Arc::ptr_eq(&a.doc, b));
        }
        assert!(st.history.redo.is_empty());
    }

    /// Standalone `edit.undo` and `edit.redo` record O(1) inverse ops and roll back cleanly on panic.
    #[test]
    fn panicking_after_undo_and_redo_rolls_back_via_inverse_ops() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 50, 50]})).unwrap();
        s.execute("frame.create", &json!({"rect": [60, 10, 100, 50]})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        let undo_before: Vec<_> = s.active().unwrap().history.undo.iter().map(|e| e.doc.clone()).collect();
        let redo_before: Vec<_> = s.active().unwrap().history.redo.iter().map(|e| e.doc.clone()).collect();

        let err = s
            .guarded("test.undo_redo.panic", |s| {
                s.execute("edit.redo", &json!({}))?;
                s.execute("edit.undo", &json!({}))?;
                s.execute("edit.undo", &json!({}))?;
                panic!("boom");
            })
            .unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
        let st = s.active().unwrap();
        assert_eq!(st.history.undo.len(), undo_before.len());
        assert_eq!(st.history.redo.len(), redo_before.len());
        for (a, b) in st.history.undo.iter().zip(&undo_before) {
            assert!(std::sync::Arc::ptr_eq(&a.doc, b));
        }
        for (a, b) in st.history.redo.iter().zip(&redo_before) {
            assert!(std::sync::Arc::ptr_eq(&a.doc, b));
        }
    }
}
