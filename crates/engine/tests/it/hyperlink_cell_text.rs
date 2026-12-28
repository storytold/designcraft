//! Hyperlinks refuse text in table cells.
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
