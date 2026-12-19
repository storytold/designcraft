//! `story.marks` reads the markers of one table cell of a story.
use designcraft_doc::{ANCHOR_MARK, CellAddr, FOOTNOTE_REF, INDEX_MARK, ParaFormat, Story, StoryId, Table, XREF_MARK};
use designcraft_engine::Session;
use serde_json::{Value, json};

fn kinds(r: &Value) -> Vec<&str> {
    r["points"].as_array().unwrap().iter().map(|p| p["kind"].as_str().unwrap()).collect()
}

#[test]
fn story_marks_on_a_cell_lists_that_cells_markers_only() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Host"})).unwrap();
    let sid = StoryId(frame["story"].as_u64().unwrap());
    let table = s
        .edit(|d, _| {
            let id = d.alloc();
            let mut table = Table::new(id, 2, 2, 0, 0, 200.0);
            table.cell_mut(0, 1).unwrap().text = Story::with_text(StoryId(0), &format!("Cell{INDEX_MARK} and{XREF_MARK}"), ParaFormat::default());
            table.cell_mut(1, 0).unwrap().text = Story::with_text(StoryId(0), &format!("Next{ANCHOR_MARK}"), ParaFormat::default());
            let st = d.story_mut(sid).unwrap();
            st.insert(0, &format!("{FOOTNOTE_REF}{INDEX_MARK}"));
            let end = st.len();
            st.insert_table(end, table);
            Ok(id)
        })
        .unwrap();

    let in_cell = s.execute("story.marks", &json!({"story": sid.0, "table": table, "row": 0, "col": 1})).unwrap();
    let in_host = s.execute("story.marks", &json!({"story": sid.0})).unwrap();
    assert_eq!(kinds(&in_cell), ["index", "xref"], "the cell's markers, in text order: {in_cell}");
    assert!(kinds(&in_host).contains(&"footnote") && !kinds(&in_host).contains(&"xref"), "the host's markers stay the host's: {in_host}");

    // A column past the last one names no cell, not the first cell of the next row.
    assert!(s.execute("story.marks", &json!({"story": sid.0, "table": table, "row": 0, "col": 2})).is_err());

    let cell = CellAddr { table, row: 0, col: 1 };
    let text = s.doc().unwrap().doc.text_story(sid, Some(cell)).unwrap().text.clone();
    for p in in_cell["points"].as_array().unwrap() {
        let pos = p["pos"].as_u64().unwrap() as usize;
        assert!(text[pos..].starts_with(&[INDEX_MARK, XREF_MARK][..]), "positions count from the start of the cell: {p}");
    }
}
