use designcraft_doc::StoryId;
use designcraft_engine::Session;
use serde_json::json;

#[test]
fn redefine_copies_the_changed_attribute_to_every_cell_using_the_style() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = made["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "table": table})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "fill": "[Paper]"})).unwrap();

    let done = s.execute("style.cell.redefine", &json!({"table": table, "row": 0, "col": 0})).unwrap();
    assert_eq!(done["attrs"], json!(["fill"]));
    let doc = &s.doc().unwrap().doc;
    let t = &doc.story(StoryId(sid)).unwrap().tables[&table];
    let (source, other) = (t.cell(0, 0).unwrap(), t.cell(1, 1).unwrap());
    assert_eq!(other.style, "Shaded");
    assert_eq!(other.fill, source.fill);
}
