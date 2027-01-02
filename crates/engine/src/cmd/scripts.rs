//! Window › Utilities › Scripts: run a command script (see [`crate::script`]) as one undo step.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{CommandSpec, always, bad, cmd, str_param};
use crate::Result;

fn run(s: &mut crate::Session, p: &Value) -> Result<Value> {
    let text = str_param(p, "text").ok_or_else(|| bad("script.run", "`text` required"))?;
    let steps = crate::script::parse(text).map_err(|e| bad("script.run", e))?;
    // The steps record undo entries of their own while the script runs (one of them may be
    // Undo); they collapse into this command's single one. A step that fails rolls the
    // successful prefix back (document, selection and history), so a half-run script never
    // strands edits that can't be undone (#709).
    s.guard_save_all_histories();
    s.in_undo_step = false;
    #[cfg(not(target_arch = "wasm32"))]
    let before_disk_version = s.active().and_then(|d| d.disk_version.clone());
    let before = s.active().map(|d| {
        (
            d.uid,
            d.doc.clone(),
            d.selection.clone(),
            d.history.clone(),
            d.saved_doc.clone(),
            d.saved_mark,
            d.page_removal_seq,
            d.page_removed_floor,
            Arc::clone(&d.page_removed_at),
            Arc::clone(&d.pasteboard_bounds),
        )
    });
    let report = s.run_script(&steps);
    if let Some(st) = s.active_mut()
        && let Some((uid, doc, selection, history, saved_doc, saved_mark, page_removal_seq, page_removed_floor, page_removed_at, pasteboard_bounds)) =
            &before
        && st.uid == *uid
    {
        if report.failed.is_some() {
            st.doc.keep_ids_taken();
            st.doc = Arc::clone(doc);
            st.selection = selection.clone();
            st.history = history.clone();
            // Undo and redo can replace the saved snapshot with a snapshot of the same saved
            // state (a carried font scope or title), and syncing user dictionaries replaces it
            // without changing the saved file. The rollback restores the document from before
            // the script, so its saved snapshot comes back too. A save during the script changed
            // the file on disk, which the rollback does not undo, so its snapshot stays. An own-file
            // saveACopy also changes the disk baseline without a save; a revert then read that
            // baseline, and the restored document stays dirty relative to it.
            let disk_baseline_same = {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    st.disk_version == before_disk_version
                }
                #[cfg(target_arch = "wasm32")]
                {
                    true
                }
            };
            if st.saved_mark == *saved_mark && disk_baseline_same {
                st.saved_doc = Arc::clone(saved_doc);
            }
            st.page_removal_seq = *page_removal_seq;
            st.page_removed_floor = *page_removed_floor;
            st.page_removed_at = Arc::clone(page_removed_at);
            if !Arc::ptr_eq(&st.pasteboard_bounds, pasteboard_bounds) && *st.pasteboard_bounds != **pasteboard_bounds {
                st.pasteboard_bounds = Arc::clone(pasteboard_bounds);
                st.pasteboard_revision = st.pasteboard_revision.wrapping_add(1);
            }
            st.bump_revision();
        } else if st.history.undo.len() > history.undo.len() {
            st.history.undo.truncate(history.undo.len());
        }
    }
    let out = json!({"results": report.results, "steps": steps.len()});
    match report.failed {
        Some((i, c, e)) => Err(bad("script.run", format!("step {i} ({c}): {e}"))),
        None => Ok(out),
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "script.run",
        "Run Script",
        [],
        None,
        "{text} — command script lines (`command.id {json}`, JSON lines or a JSON array; `$N.path` refers to earlier results) → {results, steps}",
        always,
        run
    )]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn scripts_run_as_one_undo_step() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = "frame.create {\"rect\": [72, 72, 200, 200]}\nobject.fill {\"swatch\": \"[Black]\", \"ids\": [\"$0.id\"]}\nframe.create {\"rect\": [300, 72, 400, 200]}";
        let r = s.execute("script.run", &json!({"text": text})).unwrap();
        assert_eq!(r["steps"], 3);
        let count = |s: &Session| s.doc().unwrap().doc.spreads[0].items.len();
        assert_eq!(count(&s), 2);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(count(&s), 0, "one undo removes the whole script's work");
        assert!(s.execute("script.run", &json!({"text": "nope.command"})).is_err());
    }

    /// A step that loads a test font into the active document, for script text.
    fn script_font(family: &str) -> String {
        let font = crate::cmd::base64_encode(&designcraft_fonts::testing::font_with(family, &['H', 'e', 'l', 'o']).unwrap());
        format!("font.loadDocumentFonts {{\"files\": [{{\"path\": \"Document Fonts/f.ttf\", \"base64\": \"{font}\"}}]}}")
    }

    /// A failed script that undoes back to the saved state with loaded document fonts restores
    /// the saved snapshot of the document it puts back, so the document stays saved.
    #[test]
    fn a_failed_script_restores_the_saved_snapshot_of_a_font_carrying_undo() {
        const FAMILY: &str = "Script Rollback Font Family";
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        assert!(!s.doc().unwrap().is_dirty(), "a new document is saved");
        let text = format!("frame.create {{\"rect\": [10, 10, 100, 100]}}\n{}\nedit.undo\nnope.command", script_font(FAMILY));
        let err = s.execute("script.run", &json!({"text": text})).unwrap_err();
        assert!(err.to_string().contains("nope.command"), "{err}");
        let st = s.doc().unwrap();
        assert_eq!(st.doc.spreads[0].items.len(), 0, "the edit is rolled back");
        assert!(!st.is_dirty(), "the rolled-back document is the saved state again");
        assert!(std::sync::Arc::ptr_eq(&st.doc, &st.saved_doc));
    }

    /// A failed script restores a dirty document; a later standalone undo back to the saved
    /// state leaves it saved, even after the script loaded document fonts and undid.
    #[test]
    fn a_standalone_undo_after_a_failed_script_reaches_the_saved_state() {
        const FAMILY: &str = "Script Undo Rollback Font Family";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.designcraft");
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 100, 100]})).unwrap();
        assert!(s.doc().unwrap().is_dirty());
        let text = format!("{}\nedit.undo\nnope.command", script_font(FAMILY));
        assert!(s.execute("script.run", &json!({"text": text})).is_err());
        assert!(s.doc().unwrap().is_dirty(), "the failed script restores the dirty document");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!s.doc().unwrap().is_dirty(), "undo back to the saved state leaves the document saved");
    }

    /// A failed script restores a dirty document; a later standalone redo back to the saved
    /// state leaves it saved, even after the script loaded document fonts and redid.
    #[test]
    fn a_standalone_redo_after_a_failed_script_reaches_the_saved_state() {
        const FAMILY: &str = "Script Redo Rollback Font Family";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.designcraft");
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        s.execute("frame.create", &json!({"rect": [10, 10, 100, 100]})).unwrap();
        s.execute("frame.create", &json!({"rect": [20, 20, 60, 60]})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc().unwrap().is_dirty());
        let text = format!("{}\nedit.redo\nnope.command", script_font(FAMILY));
        assert!(s.execute("script.run", &json!({"text": text})).is_err());
        assert!(s.doc().unwrap().is_dirty(), "the failed script restores the dirty document");
        s.execute("edit.redo", &json!({})).unwrap();
        assert!(!s.doc().unwrap().is_dirty(), "redo back to the saved state leaves the document saved");
    }

    /// A script that fails after a successful step leaves the document and its history exactly as
    /// they were: the half-run prefix is not stranded without an undo entry (#709).
    #[test]
    fn a_failed_script_rolls_the_successful_prefix_back() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let count = |s: &Session| s.doc().unwrap().doc.spreads[0].items.len();
        let err = s.execute("script.run", &json!({"text": "frame.create {\"rect\": [72, 72, 200, 200]}\nnope.command"})).unwrap_err();
        assert!(err.to_string().contains("step 1") && err.to_string().contains("nope.command"), "{err}");
        assert_eq!(count(&s), 0, "the successful prefix is rolled back");
        assert!(s.execute("edit.undo", &json!({})).is_err(), "nothing was left to undo");
        // The session keeps working and its undo history is as it was.
        s.execute("frame.create", &json!({"rect": [72, 72, 200, 200]})).unwrap();
        assert_eq!(count(&s), 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(count(&s), 0);
    }

    /// A script that saves, edits again, reverts and then fails restores the document from
    /// before the script, which is dirty relative to the file the script saved.
    #[test]
    fn a_failed_script_after_a_save_revert_leaves_the_restored_document_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.designcraft");
        let save = json!({"path": path.to_string_lossy()}).to_string();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = format!(
            "frame.create {{\"rect\": [10, 10, 100, 100]}}\nfile.save {save}\nframe.create {{\"rect\": [20, 20, 60, 60]}}\nfile.revert {{}}\nnope.command"
        );
        let err = s.execute("script.run", &json!({"text": text})).unwrap_err();
        assert!(err.to_string().contains("nope.command"), "{err}");
        let st = s.doc().unwrap();
        assert_eq!(st.doc.spreads[0].items.len(), 0, "the script's edits are rolled back");
        assert!(st.is_dirty(), "the file kept the save the script made, so the restored document is dirty");
    }

    /// An own-file Save a Copy changes the file on disk. A later revert inside the script reads
    /// that file, and a failed script restores the earlier document as dirty to that baseline.
    #[test]
    fn a_failed_script_after_an_own_file_copy_revert_leaves_the_restored_document_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.designcraft");
        let save = json!({"path": path.to_string_lossy()}).to_string();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        let text = format!(
            "frame.create {{\"rect\": [10, 10, 100, 100]}}\nfile.saveACopy {save}\nframe.create {{\"rect\": [20, 20, 60, 60]}}\nfile.revert {{}}\nnope.command"
        );
        let err = s.execute("script.run", &json!({"text": text})).unwrap_err();
        assert!(err.to_string().contains("nope.command"), "{err}");
        let st = s.doc().unwrap();
        assert_eq!(st.doc.spreads[0].items.len(), 0, "the script's edits are rolled back");
        assert!(st.is_dirty(), "the own-file copy changed the disk baseline, so the restored document is dirty");
    }

    #[test]
    fn a_failed_script_restores_pasteboard_bounds() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let base_pb = s.doc().unwrap().canvas_layout().slots[0].pasteboard;
        let created = s.execute("frame.create", &json!({"rect": [100, 900, 200, 1200]})).unwrap();
        let id = created["id"].as_u64().unwrap();

        s.execute("layout.parents.edit", &json!({"on": true})).unwrap();
        s.execute("layout.parents.edit", &json!({"on": false})).unwrap();
        let grown_pb = s.doc().unwrap().canvas_layout().slots[0].pasteboard;
        assert!(grown_pb.height() > base_pb.height());
        let rev_before = s.doc().unwrap().pasteboard_revision;

        s.execute("selection.set", &json!({"ids": [id]})).unwrap();
        let err = s.execute("script.run", &json!({"text": "edit.clear {}\nnope.command"})).unwrap_err();
        assert!(err.to_string().contains("step 1"), "{err}");

        let st = s.doc().unwrap();
        assert_eq!(st.doc.spreads[0].items.len(), 1);
        assert_eq!(st.canvas_layout().slots[0].pasteboard, grown_pb);
        assert_ne!(st.pasteboard_revision, rev_before);

        s.execute("script.run", &json!({"text": "edit.clear {}"})).unwrap();
        let st = s.doc().unwrap();
        assert_eq!(st.doc.spreads[0].items.len(), 0);
        assert_eq!(st.canvas_layout().slots[0].pasteboard, base_pb);

        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().canvas_layout().slots[0].pasteboard, grown_pb);
    }
}
