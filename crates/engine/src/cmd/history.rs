//! History panel: every undo state, as a list the panel can jump, trim, and branch from.
//!
//! `document.history` stays `{undo, redo}` label arrays. The panel reads `document.history.states`.

use std::sync::Arc;

use designcraft_doc::{Document, Selection};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc};
use crate::{DocState, HistoryEntry, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            noundo "edit.history.go",
            "Go to History State",
            [],
            None,
            "{index: integer}",
            settled,
            |s, p| go(s, p)
        ),
        cmd!(
            noundo "edit.history.delete",
            "Delete History State",
            [],
            None,
            "{index: integer from 1 (the state to delete; it and every later state go; the starting state 0 can't be deleted)}",
            settled,
            |s, p| delete_state(s, p)
        ),
        cmd!(noundo "edit.history.clear", "Clear History", [], None, "{}", settled, |s, _| clear(s)),
        cmd!(
            noundo "edit.history.newDocument",
            "New Document from History State",
            [],
            None,
            "{index?: integer (default: the current state)}",
            settled,
            |s, p| new_document(s, p)
        ),
        cmd!(query "document.history.states", "History States", [], None, "{}", has_doc, |s, _| states(s)),
    ]
}

/// History can't move under an open preview: cancelling it would put back a document the undo
/// stack no longer describes. A selection-only tool gesture is settled by `execute` instead.
fn settled(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.active().is_some_and(|st| st.interaction.is_some()) && !s.has_selection_interaction() {
        return Err("a change is in progress: finish or cancel it first".into());
    }
    Ok(())
}

/// One undo step, shared with Edit › Undo and the History panel. A multi-step jump calls this
/// directly, so checkpoint cleanup waits until the jump ends.
pub(crate) fn undo_once(s: &mut Session) -> Result<String> {
    let label = undo_step(s)?;
    discard_clean_checkpoints(s);
    Ok(label)
}

fn undo_step(s: &mut Session) -> Result<String> {
    let (uid, label, undo_entry) = {
        let st = s.doc_mut()?;
        let last = st.history.undo.last().ok_or_else(|| bad("edit.undo", "nothing to undo"))?;
        let mut doc = last.doc.clone();
        let saved_zero_point = (st.saved_doc.settings.zero_point, st.saved_doc.settings.zero_point_locked);
        let was_saved = Arc::ptr_eq(&doc, &st.saved_doc);
        super::rulers::keep_zero_point(&st.doc, &mut doc);
        super::file::keep_font_scope(&st.doc, &mut doc);
        super::file::keep_title(&st.doc, &mut doc);
        // Carrying the current fonts, title or guides over may have cloned the snapshot; the saved
        // document stays the state it names, so undoing back to it leaves the document saved. The
        // ruler zero point and its lock are saved settings: a carried change to them is not in
        // the saved file and keeps the document dirty.
        let zero_point_saved = (doc.settings.zero_point, doc.settings.zero_point_locked) == saved_zero_point;
        if was_saved && zero_point_saved && !Arc::ptr_eq(&doc, &st.saved_doc) {
            st.saved_doc = doc.clone();
        }
        let Some(e) = st.history.undo.pop() else {
            return Err(bad("edit.undo", "nothing to undo"));
        };
        let label = e.label.clone();
        let prev_doc = st.doc.clone();
        st.history.redo.push(HistoryEntry { label: label.clone(), doc: prev_doc.clone(), selection: st.selection.clone() });
        st.doc = doc;
        st.record_removed_pages(&prev_doc);
        st.selection = e.selection.clone();
        st.bump_revision();
        (st.uid, label, e)
    };
    s.guard_record_undo(uid, undo_entry);
    // The restored selection may hold a graphic the Free Transform tool can't work on.
    if s.tool_id() == "freeTransform" {
        s.free_transform_frame();
    }
    // Pending typing overrides belong to the current edit state, not a restored snapshot.
    s.typing_format = None;
    Ok(label)
}

/// One redo step, shared with Edit › Redo and the History panel. A multi-step jump calls this
/// directly, so checkpoint cleanup waits until the jump ends.
pub(crate) fn redo_once(s: &mut Session) -> Result<String> {
    let label = redo_step(s)?;
    discard_clean_checkpoints(s);
    Ok(label)
}

fn redo_step(s: &mut Session) -> Result<String> {
    let (uid, label, redo_entry) = {
        let st = s.doc_mut()?;
        let last = st.history.redo.last().ok_or_else(|| bad("edit.redo", "nothing to redo"))?;
        let mut doc = last.doc.clone();
        let saved_zero_point = (st.saved_doc.settings.zero_point, st.saved_doc.settings.zero_point_locked);
        let was_saved = Arc::ptr_eq(&doc, &st.saved_doc);
        super::rulers::keep_zero_point(&st.doc, &mut doc);
        super::file::keep_font_scope(&st.doc, &mut doc);
        super::file::keep_title(&st.doc, &mut doc);
        // Carrying the current fonts, title or guides over may have cloned the snapshot; the saved
        // document stays the state it names, so redoing back to it leaves the document saved. The
        // ruler zero point and its lock are saved settings: a carried change to them is not in
        // the saved file and keeps the document dirty.
        let zero_point_saved = (doc.settings.zero_point, doc.settings.zero_point_locked) == saved_zero_point;
        if was_saved && zero_point_saved && !Arc::ptr_eq(&doc, &st.saved_doc) {
            st.saved_doc = doc.clone();
        }
        let Some(e) = st.history.redo.pop() else {
            return Err(bad("edit.redo", "nothing to redo"));
        };
        let label = e.label.clone();
        let prev_doc = st.doc.clone();
        st.history.undo.push(HistoryEntry { label: label.clone(), doc: prev_doc.clone(), selection: st.selection.clone() });
        st.doc = doc;
        st.record_removed_pages(&prev_doc);
        st.selection = e.selection.clone();
        st.bump_revision();
        (st.uid, label, e)
    };
    s.guard_record_redo(uid, redo_entry);
    if s.tool_id() == "freeTransform" {
        s.free_transform_frame();
    }
    s.typing_format = None;
    Ok(label)
}

/// A document undo or redo returned to its saved state has no unsaved work to recover: drop the
/// checkpoints written while it was dirty, and stop background writes of them. The recovery
/// timer only writes while some document is dirty, so it would not revisit a clean document.
fn discard_clean_checkpoints(s: &mut Session) {
    let Some(index) = s.active_index() else { return };
    if s.doc().is_ok_and(|st| !st.is_dirty()) {
        let recovery_dir = s.recovery_dir.clone();
        crate::recovery::discard_document(s, index, recovery_dir.as_deref());
    }
}

fn go(s: &mut Session, p: &Value) -> Result<Value> {
    let index = state_of(s, "edit.history.go", p)?;
    s.stop_data_preview();
    let current = s.doc()?.history.undo.len();
    if index < current {
        for _ in index..current {
            undo_step(s)?;
        }
    } else if index > current {
        for _ in current..index {
            redo_step(s)?;
        }
    }
    // Only the state the jump ends at decides whether the checkpoints are stale: a jump that
    // passes through the saved state and ends dirty keeps its checkpoint.
    discard_clean_checkpoints(s);
    Ok(json!({"index": index}))
}

fn delete_state(s: &mut Session, p: &Value) -> Result<Value> {
    let index = state_of(s, "edit.history.delete", p)?;
    s.stop_data_preview();
    let current = s.doc()?.history.undo.len();
    let target = index - 1;
    let uid = s.doc()?.uid;
    s.guard_save_doc_history(uid);
    if current > target {
        for _ in target..current {
            undo_step(s)?;
        }
        s.doc_mut()?.history.redo.clear();
        discard_clean_checkpoints(s);
    } else if current == target {
        s.doc_mut()?.history.redo.clear();
    } else {
        let keep = target - current;
        let redo = &mut s.doc_mut()?.history.redo;
        let drop_n = redo.len().saturating_sub(keep);
        redo.drain(0..drop_n);
    }
    let index = s.doc()?.history.undo.len();
    Ok(json!({"index": index}))
}

fn clear(s: &mut Session) -> Result<Value> {
    s.stop_data_preview();
    let uid = s.doc()?.uid;
    s.guard_save_doc_history(uid);
    let st = s.doc_mut()?;
    if st.history.undo.is_empty() && st.history.redo.is_empty() {
        return Ok(json!({"cleared": true}));
    }
    if st.history.undo.is_empty() && st.history.origin.is_none() {
        st.history.redo.clear();
        return Ok(json!({"cleared": true}));
    }
    let label = st.history.undo.last().map(|e| e.label.clone()).or_else(|| st.history.origin.clone()).unwrap_or_else(|| "New".to_string());
    st.history.origin = Some(label);
    st.history.undo.clear();
    st.history.redo.clear();
    Ok(json!({"cleared": true}))
}

fn new_document(s: &mut Session, p: &Value) -> Result<Value> {
    let index = state_of(s, "edit.history.newDocument", p)?;
    s.stop_data_preview();
    let (doc, selection, fonts) = {
        let st = s.doc()?;
        let (mut doc, selection) = snapshot(st, index).ok_or_else(|| bad("edit.history.newDocument", "history state is out of range"))?;
        super::file::keep_font_scope(&st.doc, &mut doc);
        (doc, selection, st.fonts.clone())
    };
    s.untitled += 1;
    let mut inner = (*doc).clone();
    inner.title = format!("Untitled-{}", s.untitled);
    let mut state = DocState::new(inner, None);
    state.selection = selection;
    state.fonts = fonts;
    state.saved_doc = Arc::new((*state.doc).clone());
    let i = s.add_document(state);
    Ok(json!({"documentIndex": i}))
}

fn states(s: &Session) -> Result<Value> {
    let st = s.doc()?;
    let current = st.history.undo.len();
    let (base_label, base_kind) = baseline(st);
    let mut rows = Vec::with_capacity(current.saturating_add(st.history.redo.len()).saturating_add(1));
    rows.push(json!({
        "index": 0,
        "label": base_label,
        "kind": base_kind,
        "current": current == 0,
        "future": false,
    }));
    for (i, entry) in st.history.undo.iter().enumerate() {
        let index = i + 1;
        rows.push(json!({
            "index": index,
            "label": entry.label,
            "kind": "action",
            "current": index == current,
            "future": false,
        }));
    }
    let redo_len = st.history.redo.len();
    for step in 1..=redo_len {
        let Some(entry) = st.history.redo.get(redo_len - step) else { continue };
        let index = current + step;
        rows.push(json!({
            "index": index,
            "label": entry.label,
            "kind": "action",
            "current": false,
            "future": true,
        }));
    }
    Ok(json!({"current": current, "states": rows}))
}

/// The history state `p` names for `edit.history.go`, `edit.history.delete` or `edit.history.newDocument`, refused
/// when it can't be gone to, deleted or copied; `None` for every other command. The dispatcher asks before it ends a
/// data-merge preview, so a refused call leaves the preview showing.
pub(crate) fn requested_state(s: &Session, id: &str, p: &Value) -> Result<Option<usize>> {
    if !matches!(id, "edit.history.go" | "edit.history.delete" | "edit.history.newDocument") {
        return Ok(None);
    }
    let (current, max) = lengths(s)?;
    let index = if id == "edit.history.newDocument" { optional_index(id, p, current)? } else { required_index(id, p)? };
    if id == "edit.history.delete" && index == 0 {
        return Err(bad(id, "the first history state stays"));
    }
    if index > max {
        return Err(bad(id, "history state is out of range"));
    }
    Ok(Some(index))
}

/// [`requested_state`] for one of its commands.
fn state_of(s: &Session, id: &str, p: &Value) -> Result<usize> {
    requested_state(s, id, p)?.ok_or_else(|| bad(id, "index must be a state number"))
}

/// The current state's index and the last one.
fn lengths(s: &Session) -> Result<(usize, usize)> {
    let st = s.doc()?;
    Ok((st.history.undo.len(), st.history.undo.len().saturating_add(st.history.redo.len())))
}

fn baseline(st: &DocState) -> (String, &'static str) {
    if let Some(label) = &st.history.origin {
        return (label.clone(), "action");
    }
    if let Some(name) = st.path.as_deref().and_then(|p| std::path::Path::new(p).file_name()) {
        return (name.to_string_lossy().into_owned(), "file");
    }
    ("New".to_string(), "new")
}

/// Document and selection at `index` without moving the current state.
fn snapshot(st: &DocState, index: usize) -> Option<(Arc<Document>, Selection)> {
    let current = st.history.undo.len();
    let max = current.saturating_add(st.history.redo.len());
    if index > max {
        return None;
    }
    if index == current {
        return Some((st.doc.clone(), st.selection.clone()));
    }
    if index < current {
        let entry = st.history.undo.get(index)?;
        return Some((entry.doc.clone(), entry.selection.clone()));
    }
    let step = index - current;
    let entry = st.history.redo.get(st.history.redo.len().checked_sub(step)?)?;
    Some((entry.doc.clone(), entry.selection.clone()))
}

fn required_index(cmd: &str, p: &Value) -> Result<usize> {
    match p.get("index") {
        Some(n) => parse_index(cmd, n),
        _ => Err(bad(cmd, "index must be a state number")),
    }
}

fn optional_index(cmd: &str, p: &Value, current: usize) -> Result<usize> {
    match p.get("index") {
        None | Some(Value::Null) => Ok(current),
        Some(n) => parse_index(cmd, n),
    }
}

fn parse_index(cmd: &str, n: &Value) -> Result<usize> {
    let Some(u) = n.as_u64() else {
        return Err(bad(cmd, "index must be a state number"));
    };
    usize::try_from(u).map_err(|_| bad(cmd, "index is out of range"))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::Session;

    fn items(s: &Session) -> usize {
        s.doc().unwrap().doc.spreads[0].items.len()
    }

    fn states(s: &mut Session) -> Value {
        s.execute("document.history.states", &json!({})).unwrap()
    }

    fn labels(v: &Value) -> Vec<String> {
        v["states"].as_array().unwrap().iter().map(|row| row["label"].as_str().unwrap().to_string()).collect()
    }

    fn frame(s: &mut Session) {
        s.execute("frame.create", &json!({"rect": [36.0, 36.0, 136.0, 136.0]})).unwrap();
    }

    #[test]
    fn a_new_document_has_one_state_named_new() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let v = states(&mut s);
        assert_eq!(v["current"], 0);
        assert_eq!(labels(&v), ["New"]);
        assert_eq!(v["states"][0]["kind"], "new");
        assert_eq!(v["states"][0]["current"], true);
        assert_eq!(v["states"][0]["future"], false);
        assert_eq!(s.execute("document.history", &json!({})).unwrap(), json!({"undo": [], "redo": []}));
    }

    #[test]
    fn two_frames_list_new_then_each_action_and_undo_stays_one_step() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        frame(&mut s);
        let v = states(&mut s);
        assert_eq!(labels(&v), ["New", "Create Frame", "Create Frame"]);
        assert_eq!(v["current"], 2);
        assert_eq!(v["states"][2]["current"], true);
        assert_eq!(items(&s), 2);
        assert_eq!(s.execute("document.history", &json!({})).unwrap(), json!({"undo": ["Create Frame", "Create Frame"], "redo": []}));
        assert_eq!(s.execute("edit.undo", &json!({})).unwrap(), json!({"undone": "Create Frame"}));
        assert_eq!(s.doc().unwrap().history.undo.len(), 1);
        assert_eq!(s.doc().unwrap().history.redo.len(), 1);
        assert_eq!(items(&s), 1);
    }

    #[test]
    fn go_moves_between_states_and_rejects_a_missing_one() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        frame(&mut s);
        s.execute("edit.history.go", &json!({"index": 1})).unwrap();
        let v = states(&mut s);
        assert_eq!(v["current"], 1);
        assert_eq!(items(&s), 1);
        assert_eq!(v["states"][2]["future"], true);
        s.execute("edit.history.go", &json!({"index": 0})).unwrap();
        assert_eq!(states(&mut s)["current"], 0);
        assert_eq!(items(&s), 0);
        let err = s.execute("edit.history.go", &json!({"index": 9})).unwrap_err();
        assert!(err.to_string().contains("out of range"), "{err}");
        assert_eq!(items(&s), 0);
        assert_eq!(s.doc().unwrap().history.undo.len(), 0);
    }

    #[test]
    fn history_stays_put_while_a_preview_is_open() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        frame(&mut s);
        s.execute("edit.preview", &json!({"label": "Move", "command": "transform.move", "params": {"dx": 10.0, "dy": 0.0}})).unwrap();
        for (id, params) in [
            ("edit.history.go", json!({"index": 0})),
            ("edit.history.delete", json!({"index": 1})),
            ("edit.history.clear", json!({})),
            ("edit.history.newDocument", json!({})),
        ] {
            assert!(s.execute(id, &params).is_err(), "{id} runs under an open preview");
        }
        s.execute("edit.cancelPreview", &json!({})).unwrap();
        assert_eq!(items(&s), 2);
        assert_eq!(states(&mut s)["current"], 2);
        s.execute("edit.history.go", &json!({"index": 0})).unwrap();
        assert_eq!(items(&s), 0, "the cancelled preview left the undo stack describing the document");
    }

    /// A state out of range is refused before the dispatcher ends a data-merge preview, so the preview stays.
    #[test]
    fn a_refused_history_state_leaves_the_data_merge_preview() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        s.execute("data.source.select", &json!({"bytes": crate::cmd::base64_encode(b"Name\nAda\nGrace\n"), "name": "people.csv"})).unwrap();
        s.execute("data.preview", &json!({"record": 1})).unwrap();
        for (id, params) in [
            ("edit.history.go", json!({"index": 9})),
            ("edit.history.delete", json!({"index": 0})),
            ("edit.history.newDocument", json!({"index": 9})),
        ] {
            assert!(s.execute(id, &params).is_err(), "{id} refuses {params}");
            assert!(s.doc().unwrap().preview_stash.is_some(), "{id}: the preview stays");
        }
        assert_eq!(s.documents().len(), 1);
    }

    #[test]
    fn delete_refuses_the_first_state_and_drops_the_current_state_onward() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        frame(&mut s);
        let err = s.execute("edit.history.delete", &json!({"index": 0})).unwrap_err();
        assert!(err.to_string().contains("first history state"), "{err}");
        assert_eq!(items(&s), 2);
        assert_eq!(s.doc().unwrap().history.undo.len(), 2);
        s.execute("edit.history.delete", &json!({"index": 2})).unwrap();
        let v = states(&mut s);
        assert_eq!(v["current"], 1);
        assert_eq!(labels(&v), ["New", "Create Frame"]);
        assert!(s.doc().unwrap().history.redo.is_empty());
        assert_eq!(items(&s), 1);
    }

    #[test]
    fn delete_of_a_future_state_truncates_redo_without_moving() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        frame(&mut s);
        s.execute("edit.history.go", &json!({"index": 0})).unwrap();
        assert_eq!(items(&s), 0);
        s.execute("edit.history.delete", &json!({"index": 2})).unwrap();
        let v = states(&mut s);
        assert_eq!(v["current"], 0);
        assert_eq!(items(&s), 0);
        assert_eq!(s.doc().unwrap().history.redo.len(), 1);
        assert_eq!(labels(&v), ["New", "Create Frame"]);
        assert_eq!(v["states"][1]["future"], true);
    }

    #[test]
    fn clear_keeps_the_document_and_names_the_remaining_state() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        frame(&mut s);
        s.execute("edit.history.clear", &json!({})).unwrap();
        let v = states(&mut s);
        assert_eq!(items(&s), 2);
        assert_eq!(labels(&v), ["Create Frame"]);
        assert_eq!(v["states"][0]["kind"], "action");
        assert_eq!(v["current"], 0);
        assert!(s.doc().unwrap().history.undo.is_empty());
        assert!(s.doc().unwrap().history.redo.is_empty());
    }

    #[test]
    fn clear_of_an_undone_document_with_no_origin_stays_new() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.history.clear", &json!({})).unwrap();
        let v = states(&mut s);
        assert_eq!(labels(&v), ["New"]);
        assert_eq!(v["states"][0]["kind"], "new");
        assert!(s.doc().unwrap().history.origin.is_none());
        assert!(s.doc().unwrap().history.redo.is_empty());
        assert_eq!(items(&s), 0);
    }

    #[test]
    fn new_document_copies_one_state_and_leaves_the_source_alone() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        frame(&mut s);
        let untitled = s.untitled;
        let made = s.execute("edit.history.newDocument", &json!({"index": 1})).unwrap();
        assert_eq!(made["documentIndex"], 1);
        assert_eq!(s.active_index(), Some(1));
        assert_eq!(s.untitled, untitled + 1);
        let new_doc = &s.documents()[1];
        assert_eq!(new_doc.title(), "Untitled-2");
        assert!(new_doc.is_dirty());
        assert!(new_doc.path.is_none());
        assert!(new_doc.history.undo.is_empty());
        assert!(new_doc.history.redo.is_empty());
        assert!(new_doc.fonts.is_none());
        assert_eq!(new_doc.doc.spreads[0].items.len(), 1);
        let source = &s.documents()[0];
        assert_eq!(source.history.undo.len(), 2);
        assert!(source.history.redo.is_empty());
        assert_eq!(source.doc.spreads[0].items.len(), 2);
    }

    #[test]
    fn a_bad_new_document_index_does_not_take_an_untitled_number() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let untitled = s.untitled;
        assert!(s.execute("edit.history.newDocument", &json!({"index": 4})).is_err());
        assert_eq!(s.untitled, untitled);
        assert_eq!(s.documents().len(), 1);
    }

    #[test]
    fn the_limit_names_the_dropped_state_and_never_empties_undo() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.doc_mut().unwrap().history.limit = 1;
        frame(&mut s);
        frame(&mut s);
        frame(&mut s);
        assert_eq!(s.doc().unwrap().history.undo.len(), 1);
        assert_eq!(s.doc().unwrap().history.origin.as_deref(), Some("Create Frame"));
        let v = states(&mut s);
        assert_eq!(v["states"][0]["label"], "Create Frame");
        assert_eq!(v["states"][0]["kind"], "action");
        assert_ne!(v["states"][0]["label"], "New");
        s.doc_mut().unwrap().history.limit = 0;
        frame(&mut s);
        assert_eq!(s.doc().unwrap().history.undo.len(), 1);
    }

    #[test]
    fn a_saved_path_names_the_first_state_until_history_is_trimmed() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.doc_mut().unwrap().path = Some("/tmp/Sample.designcraft".into());
        let v = states(&mut s);
        assert_eq!(v["states"][0]["label"], "Sample.designcraft");
        assert_eq!(v["states"][0]["kind"], "file");
    }

    #[test]
    fn hostile_indexes_are_rejected() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        for (cmd, value) in [
            ("edit.history.go", json!({"index": -1})),
            ("edit.history.go", json!({"index": 1.5})),
            ("edit.history.go", json!({"index": u64::MAX})),
            ("edit.history.go", json!({})),
            ("edit.history.delete", json!({})),
            ("edit.history.delete", json!({"index": -1})),
            ("edit.history.delete", json!({"index": 1.5})),
        ] {
            assert!(s.execute(cmd, &value).is_err(), "{cmd} {value}");
        }
        assert_eq!(s.doc().unwrap().history.undo.len(), 1);
        assert_eq!(items(&s), 1);
    }

    #[test]
    fn delete_of_the_current_state_when_it_is_the_last_removes_only_it() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        frame(&mut s);
        frame(&mut s);
        s.execute("edit.history.go", &json!({"index": 2})).unwrap();
        s.execute("edit.history.delete", &json!({"index": 2})).unwrap();
        let v = states(&mut s);
        assert_eq!(labels(&v), ["New", "Create Frame"]);
        assert_eq!(v["current"], 1);
        assert_eq!(items(&s), 1);
    }

    /// A saved document stays dirty when undo or redo restores the saved snapshot but carries a
    /// ruler zero point or lock that is not in the saved file.
    #[test]
    fn carried_zero_point_change_keeps_the_document_dirty_after_undo_and_redo() {
        let dir = std::env::temp_dir().join(format!("dc-history-zero-point-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.designcraft");

        // Undo back to the saved snapshot with a moved zero point.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        frame(&mut s);
        s.execute("view.zeroPoint", &json!({"at": [72, 36]})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(items(&s), 0, "the frame is undone");
        assert_eq!(s.doc().unwrap().doc.settings.zero_point, [72.0, 36.0], "the zero point stays");
        assert!(s.doc().unwrap().is_dirty(), "the carried zero point is not in the saved file");

        // Redo back to the saved snapshot with the zero point locked.
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        frame(&mut s);
        frame(&mut s);
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("view.lockZeroPoint", &json!({"on": true})).unwrap();
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(items(&s), 1, "one frame is redone");
        assert!(s.doc().unwrap().doc.settings.zero_point_locked, "the zero point stays locked");
        assert!(s.doc().unwrap().is_dirty(), "the carried lock is not in the saved file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_document_from_a_future_state_and_redo_rows_keep_their_order() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        frame(&mut s);
        frame(&mut s);
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        let v = states(&mut s);
        assert_eq!(v["current"], 0);
        assert_eq!(v["states"][1]["future"], true);
        assert_eq!(v["states"][2]["future"], true);
        s.execute("edit.history.newDocument", &json!({"index": 2})).unwrap();
        assert_eq!(s.documents()[1].doc.spreads[0].items.len(), 2);
        assert_eq!(s.documents()[0].doc.spreads[0].items.len(), 0);
    }
}
