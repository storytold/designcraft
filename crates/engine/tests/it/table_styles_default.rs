//! The default table style (`style.table.setDefault`) and the tables `table.insert` makes.

use designcraft_doc::StoryId;
use designcraft_engine::Session;
use serde_json::{Value, json};

/// The style of the table `table.insert` with `params` makes at the start of a new text frame.
fn inserted_style(s: &mut Session, params: Value) -> String {
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": ""})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &params).unwrap();
    s.doc().unwrap().doc.story(sid).unwrap().tables.values().next().unwrap().style.clone()
}

#[test]
fn the_default_table_style_applies_unless_the_insert_names_one() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid"})).unwrap();
    s.execute("style.table.setDefault", &json!({"name": "Grid"})).unwrap();
    assert_eq!(inserted_style(&mut s, json!({"rows": 2, "cols": 2})), "Grid");
    assert_eq!(inserted_style(&mut s, json!({"rows": 2, "cols": 2, "tableStyle": null})), "", "null is [Basic Table]");
}
