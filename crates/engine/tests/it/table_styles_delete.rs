use designcraft_doc::{Cell, StoryId};
use designcraft_engine::Session;
use serde_json::json;

/// A table whose first cell uses a cell style setting fill and insets, with the insets
/// overridden on the cell; the cell before and after deleting that style, with `preserveFormatting`
/// when given.
fn cell_after_delete(preserve: Option<bool>) -> (Cell, Cell) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]", "insets": 9})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded"})).unwrap();
    s.execute("table.setCell", &json!({"insets": 2})).unwrap();
    let cell = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables.values().next().unwrap().cell(0, 0).unwrap().clone();
    let before = cell(&s);
    let mut p = json!({"name": "Shaded"});
    if let Some(keep) = preserve {
        p["preserveFormatting"] = json!(keep);
    }
    s.execute("style.cell.delete", &p).unwrap();
    (before, cell(&s))
}

#[test]
fn delete_without_preserve_formatting_strips_only_unoverridden_attributes() {
    let (before, kept) = cell_after_delete(None);
    assert_eq!(before.style, "Shaded");
    assert_eq!(kept.fill, before.fill, "by default the cell keeps the style's fill");
    assert_eq!(kept.insets, before.insets, "and its own insets");
    assert!(kept.style.is_empty());

    let (before, stripped) = cell_after_delete(Some(false));
    assert_ne!(stripped.fill, before.fill, "the fill came from the style and goes");
    assert_eq!(stripped.insets, before.insets, "the overridden insets stay");
    assert!(stripped.style.is_empty());
}
