//! Table style levels: style edits keep cell overrides and directly applied cell styles.

use designcraft_doc::{Cell, StoryId};
use designcraft_engine::Session;
use serde_json::json;

const CYAN: &str = "C=100 M=0 Y=0 K=0";

/// A new document with a `rows` × 2 table at the start of a text frame; the session, the story
/// and the table.
fn with_table(rows: u64) -> (Session, u64, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = made["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": rows, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    (s, sid, table)
}

fn cell(s: &Session, sid: u64, table: u64, r: usize, c: usize) -> Cell {
    s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(r, c).unwrap().clone()
}

/// The core precedence rule through the command users meet: a value set on the cell beats its
/// style, and what the cell does not override follows an edit of the style.
#[test]
fn a_style_edit_keeps_cell_overrides_and_passes_on_the_rest() {
    let (mut s, sid, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]", "insets": 6})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "table": table})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "fill": "[Paper]"})).unwrap();
    let before = cell(&s, sid, table, 0, 0);

    s.execute("style.cell.edit", &json!({"name": "Shaded", "fill": CYAN, "insets": 9})).unwrap();
    let (own, other) = (cell(&s, sid, table, 0, 0), cell(&s, sid, table, 1, 1));
    assert_eq!(own.fill, "[Paper]", "the cell keeps its own fill");
    assert_eq!(other.fill, CYAN, "a cell without an override takes the new fill");
    assert_ne!(own.insets, before.insets, "the insets were not overridden and follow the edit");
    assert_eq!(own.insets, other.insets);
}

/// A cell style applied to a cell directly sits above the region styles of the table style, so
/// an edit of the table's body region leaves it, while the body cells follow the new region.
#[test]
fn a_table_style_edit_keeps_a_directly_applied_cell_style() {
    let (mut s, sid, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Paper]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Wide Body", "fill": CYAN})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Note", "fill": "[Black]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Note", "table": table, "row": 0, "col": 0})).unwrap();

    s.execute("style.table.edit", &json!({"name": "Data", "body": "Wide Body"})).unwrap();
    let (direct, body) = (cell(&s, sid, table, 0, 0), cell(&s, sid, table, 1, 1));
    assert_eq!((direct.style.as_str(), direct.fill.as_str()), ("Note", "[Black]"), "the direct style stays");
    assert_eq!((body.style.as_str(), body.fill.as_str()), ("Wide Body", CYAN), "region cells follow the region");
}
