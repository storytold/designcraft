//! Find/Change codes: marker codes, the clipboard in Change to, and codes Change to refuses.
use designcraft_doc::{CellAddr, Selection, Story, StoryId, TextSel};
use designcraft_engine::Session;
use serde_json::json;

fn session(text: &str) -> (Session, StoryId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let sid = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": text})).unwrap()["story"].as_u64().unwrap();
    (s, StoryId(sid))
}

fn story(s: &Session, sid: StoryId) -> Story {
    s.doc().unwrap().doc.story(sid).unwrap().clone()
}

fn count(s: &mut Session, find: &str) -> usize {
    s.execute("find.find", &json!({"find": find})).unwrap().as_array().unwrap().len()
}

#[test]
fn marker_codes_find_their_markers_and_changing_one_removes_its_object() {
    let (mut s, sid) = session("Body text here.");
    // Later positions first, so each insert leaves the earlier positions where they were.
    s.execute("text.select", &json!({"story": sid.0, "anchor": 14, "focus": 14})).unwrap();
    s.execute("index.addReference", &json!({"topic": "Text"})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 4, "focus": 4})).unwrap();
    s.execute("footnote.insert", &json!({"text": "A note."})).unwrap();
    let rect = s.execute("frame.create", &json!({"rect": [10, 10, 20, 20], "content": "unassigned"})).unwrap()["id"].clone();
    s.execute("anchored.insert", &json!({"ids": [rect], "story": sid.0, "pos": 0})).unwrap();
    for code in ["^F", "^I", "^a"] {
        assert_eq!(count(&mut s, code), 1, "{code}");
    }

    let before = story(&s, sid);
    let r = s.execute("find.change", &json!({"find": "^a", "change": ""})).unwrap();
    assert_eq!(r["count"], 1);
    let after = story(&s, sid);
    assert!(after.objects.len() < before.objects.len(), "the anchored object went with its marker");
    assert_eq!(count(&mut s, "^a"), 0);
    assert_eq!((count(&mut s, "^F"), count(&mut s, "^I")), (1, 1), "the other markers stay");
    s.execute("edit.undo", &json!({})).unwrap();
    let undone = story(&s, sid);
    assert_eq!((undone.text, undone.objects.len()), (before.text, before.objects.len()), "undo brings the object back");
}

#[test]
fn clipboard_code_puts_the_copy_into_each_match() {
    let (mut s, sid) = session("Bold x and x.");
    s.execute("find.change", &json!({"find": "Bold", "change": "", "attrs": {"fontStyle": "Italic", "underline": true}})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 4})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let copied = story(&s, sid).format_after(0).clone();
    assert_ne!(copied, story(&s, sid).format_after(5).clone(), "the copy is formatted unlike the text it replaces");

    let r = s.execute("find.change", &json!({"find": "x", "change": "^c"})).unwrap();
    assert_eq!(r["count"], 2);
    let st = story(&s, sid);
    let copies: Vec<usize> = st.text.match_indices("Bold").map(|(i, _)| i).skip(1).collect();
    assert_eq!(copies.len(), 2, "{:?}", st.text);
    for at in copies {
        assert_eq!(st.format_after(at), &copied, "a copy at {at} keeps the copied formatting");
    }

    // Text on the system clipboard that isn't the copy made here goes in as that plain text.
    s.execute("edit.undo", &json!({})).unwrap();
    let r = s.execute("find.change", &json!({"find": "x", "change": "^c", "clipboard": "plain"})).unwrap();
    assert_eq!(r["count"], 2);
    let st = story(&s, sid);
    assert_eq!((st.text.matches("plain").count(), st.text.matches("Bold").count()), (2, 1), "{:?}", st.text);
    let at = st.text.find("plain").unwrap();
    assert_ne!(st.format_after(at), &copied);
}

#[test]
fn change_to_refuses_find_only_codes_and_changes_nothing() {
    let (mut s, sid) = session("a b");
    for (grep, change) in [(false, "^v"), (true, "~F")] {
        let e = s.execute("find.change", &json!({"find": "a", "change": change, "grep": grep})).unwrap_err().to_string();
        assert!(e.contains("can only be used in Find what"), "{change}: {e}");
    }
    assert_eq!(story(&s, sid).text, "a b");
}

fn tree_table_ids(st: &Story) -> Vec<u64> {
    st.tables.values().flat_map(|t| std::iter::once(t.id).chain(t.cells.iter().flat_map(|c| tree_table_ids(&c.text)))).collect()
}

/// Copy a table whose first cell holds a nested table, then paste it into a new story. Returns
/// that story and the pasted table.
fn paste_a_copied_nested_table(s: &mut Session, host: StoryId) -> (StoryId, u64) {
    s.execute("text.select", &json!({"story": host.0, "anchor": 4})).unwrap();
    let src = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    s.execute("table.selectTable", &json!({"table": src})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let sid = StoryId(s.execute("frame.create", &json!({"rect": [36, 320, 336, 760], "content": "text"})).unwrap()["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    let outer = *story(s, sid).tables.keys().next().unwrap();
    (sid, outer)
}

fn type_in_cell(s: &mut Session, sid: StoryId, table: u64, col: usize, text: &str) {
    let text_sel = TextSel { cell: Some(CellAddr { table, row: 0, col }), ..TextSel::caret(sid, 0) };
    s.doc_mut().unwrap().selection = Selection { text: Some(text_sel), ..Default::default() };
    s.execute("text.insert", &json!({"text": text})).unwrap();
}

#[test]
fn clipboard_tables_changed_into_sibling_cells_get_ids_of_their_own_in_the_tree() {
    let (mut s, host) = session("Host");
    let (sid, _) = paste_a_copied_nested_table(&mut s, host);
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    // Each empty cell's own story would hand its copy the same ids.
    type_in_cell(&mut s, sid, table, 0, "x");
    type_in_cell(&mut s, sid, table, 1, "x");
    let before = tree_table_ids(&story(&s, sid)).len();
    let r = s.execute("find.change", &json!({"find": "x", "change": "^c"})).unwrap();
    assert_eq!(r["count"], 2);

    let mut ids = tree_table_ids(&story(&s, sid));
    let all = ids.len();
    assert_eq!(all, before + 4, "each copy went in with its nested table: {ids:?}");
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all, "every table id in the story's tree is its own");
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn a_clipboard_change_that_would_nest_tables_too_deep_is_refused() {
    let (mut s, host) = session("Host");
    let (sid, _) = paste_a_copied_nested_table(&mut s, host);
    // Each table goes into the first cell of the one before: chain[k] is k + 1 deep.
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0})).unwrap();
    let chain: Vec<u64> = (0..7).map(|_| s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap()).collect();
    // The copy is two deep, so in a cell of a table 7 deep its nested table would be 9 deep.
    type_in_cell(&mut s, sid, chain[6], 1, "x");
    let before = serde_json::to_value(story(&s, sid)).unwrap();
    let err = s.execute("find.change", &json!({"find": "x", "change": "^c"})).unwrap_err().to_string();
    assert!(err.contains("tables nest at most 8 deep"), "{err}");
    assert_eq!(serde_json::to_value(story(&s, sid)).unwrap(), before, "the refused change changed nothing");
}

/// All Documents: a later document whose match would nest the copy too deep refuses the Change
/// before an earlier document changes.
#[test]
fn an_all_documents_clipboard_change_too_deep_in_a_later_document_changes_none() {
    let (mut s, host) = session("Host x");
    paste_a_copied_nested_table(&mut s, host);
    s.execute("file.new", &json!({})).unwrap();
    let deep = StoryId(s.execute("frame.create", &json!({"rect": [36, 36, 336, 760], "content": "text"})).unwrap()["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": deep.0, "anchor": 0})).unwrap();
    let chain: Vec<u64> = (0..7).map(|_| s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap()).collect();
    type_in_cell(&mut s, deep, chain[6], 1, "x");
    s.execute("file.activate", &json!({"index": 0})).unwrap();
    let before = serde_json::to_value(story(&s, host)).unwrap();
    let err = s.execute("find.change", &json!({"find": "x", "change": "^c", "scope": "allDocuments"})).unwrap_err().to_string();
    assert!(err.contains("tables nest at most 8 deep"), "{err}");
    assert_eq!(serde_json::to_value(story(&s, host)).unwrap(), before, "the first document is left as it was");
}

#[test]
fn a_clipboard_change_in_a_footnote_leaves_the_tables_out() {
    let (mut s, host) = session("Host");
    paste_a_copied_nested_table(&mut s, host);
    s.execute("text.select", &json!({"story": host.0, "anchor": 2})).unwrap();
    s.execute("footnote.insert", &json!({"text": "x"})).unwrap();
    let r = s.execute("find.change", &json!({"find": "x", "change": "^c"})).unwrap();
    assert_eq!(r["count"], 1);
    assert_eq!(r["clipboardObjectsLeftOut"], true, "{r}");
    s.doc().unwrap().doc.check().unwrap();
    let st = story(&s, host);
    assert!(st.notes.iter().all(|n| n.text.tables.is_empty()), "footnote text holds no table");
}
