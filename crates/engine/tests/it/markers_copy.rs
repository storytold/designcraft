//! Hyperlinks refuse cell text, and copied threaded frames keep their notes and index markers.
use designcraft_doc::{CellAddr, Selection, StoryId, TextSel};
use designcraft_engine::Session;
use serde_json::json;

fn frame(s: &mut Session, text: &str) -> (u64, u64) {
    let r = s.execute("frame.create", &json!({"rect":[72,72,300,300],"content":"text","text":text,"caret":false})).unwrap();
    (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap())
}

#[test]
fn hyperlink_on_cell_text_fails_and_changes_nothing() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let (_, sid) = frame(&mut s, "Host text");
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 0, "text": "Cell words"})).unwrap();
    let table = *s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables.keys().next().unwrap();
    let cell = CellAddr { table, row: 0, col: 0 };
    s.doc_mut().unwrap().selection = Selection::text(TextSel { story: StoryId(sid), anchor: 0, focus: 4, frame: None, cell: Some(cell) });
    let before = serde_json::to_value(&s.doc().unwrap().doc).unwrap();
    let undo = s.doc().unwrap().history.undo.len();

    let err = s.execute("hyperlink.create", &json!({"url": "https://example.com"})).unwrap_err();
    assert!(err.to_string().contains("not supported yet"), "{err}");
    assert_eq!(serde_json::to_value(&s.doc().unwrap().doc).unwrap(), before);
    assert_eq!(s.doc().unwrap().history.undo.len(), undo);
}

#[test]
fn copied_threaded_frames_keep_footnote_and_index_payloads() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let (a, sid) = frame(&mut s, "The heron stands in the reeds.");
    let (b, _) = frame(&mut s, "");
    s.execute("text.thread", &json!({"from": a, "to": b})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 9, "focus": 9})).unwrap();
    s.execute("footnote.insert", &json!({"text": "A heron is a wading bird."})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("index.addReference", &json!({"topic": "Birds > Herons"})).unwrap();

    s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();

    let d = &s.doc().unwrap().doc;
    d.check().unwrap();
    let original = d.story(StoryId(sid)).unwrap();
    let copies: Vec<_> = d.stories.values().filter(|st| st.id != original.id && !st.notes.is_empty()).collect();
    assert_eq!(copies.len(), 1, "one pasted story holds the notes");
    let copy = copies[0];
    let note_texts = |st: &designcraft_doc::Story| st.notes.iter().map(|n| n.text.text.clone()).collect::<Vec<_>>();
    let topics = |st: &designcraft_doc::Story| st.index_refs.iter().map(|r| r.topics.clone()).collect::<Vec<_>>();
    assert_eq!(note_texts(copy), note_texts(original));
    assert_eq!(topics(copy), topics(original));
    assert!(!topics(copy).is_empty());
}
