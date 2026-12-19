//! A table style sets row heights through the paragraph style its body cell style names.
use designcraft_compose::{ComposeOptions, compose_story};
use designcraft_doc::StoryId;
use designcraft_engine::Session;
use serde_json::json;

/// The composed height of the table's first row.
fn first_row_height(s: &Session, sid: u64) -> f64 {
    let cs = compose_story(&s.doc().unwrap().doc, StoryId(sid), &ComposeOptions::default());
    let frag = cs.frames.iter().flat_map(|f| &f.tables).next().expect("the table is placed");
    let &(_, top, bottom) = frag.rows.first().expect("the table has a row");
    bottom - top
}

#[test]
fn a_cell_style_s_paragraph_style_sets_the_row_height() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 600], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    let plain = first_row_height(&s, sid);

    // An empty cell's line takes its height from its paragraph mark, so a larger type size in
    // the paragraph style is what reaches the row.
    s.execute("style.paragraph.create", &json!({"name": "Tall", "chars": {"size": 30}})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Tall Body", "paragraphStyle": "Tall"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Tall Rows", "body": "Tall Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Tall Rows"})).unwrap();
    let styled = first_row_height(&s, sid);

    assert!(styled > plain, "a body row under the table style is {styled} pt, not taller than the {plain} pt row without it");
}
