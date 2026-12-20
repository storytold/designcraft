//! Duplicating whole rows or columns (Alt-drag) and pasting copied ones before or after others.

use designcraft_doc::{AnchorPosition, AnchoredObject, ItemId, StoryId, Table};
use designcraft_engine::Session;
use serde_json::{Value, json};

/// A text frame holding a table of `header` header rows, `body` body rows and `cols` columns;
/// cell (r, c) reads "<tag>r,c". Returns the story, table and frame.
fn with_table(s: &mut Session, tag: &str, y: f64, header: usize, body: usize, cols: usize) -> (u64, u64, u64) {
    let r = s.execute("frame.create", &json!({"rect": [36, y, 500, y + 300.0], "content": "text", "text": ""})).unwrap();
    let (fid, sid) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": body, "cols": cols, "headerRows": header})).unwrap()["table"].as_u64().unwrap();
    for r in 0..header + body {
        for c in 0..cols {
            s.execute("table.setCell", &json!({"story": sid, "table": tid, "row": r, "col": c, "text": format!("{tag}{r},{c}")})).unwrap();
        }
    }
    (sid, tid, fid)
}

fn new_doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

fn table(s: &Session, sid: u64, tid: u64) -> Table {
    (**s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables.get(&tid).unwrap()).clone()
}

fn text(t: &Table, r: usize, c: usize) -> String {
    t.cell(r, c).unwrap().text.text.clone()
}

fn select(s: &mut Session, sid: u64, tid: u64, what: &str, index: usize) {
    let key = if what == "row" { "row" } else { "col" };
    s.execute("table.select", &json!({"story": sid, "table": tid, "what": what, (key): index})).unwrap();
}

/// Drag the selected whole rows from the centre of cell `from` to the centre of cell `to`.
fn drop_cells(s: &mut Session, sid: u64, fid: u64, from: (usize, usize), to: (usize, usize), copy: bool) -> Result<Value, String> {
    let doc = s.doc().unwrap().doc.clone();
    let cs = s.cache.get(&doc, StoryId(sid), None);
    let point = |(row, col): (usize, usize)| {
        let cell = cs.frames[0].tables[0].cells.iter().find(|c| c.row == row && c.col == col).unwrap();
        let p = doc.text_xf(doc.item(ItemId(fid)).unwrap()) * cell.rect.center();
        [p.x, p.y]
    };
    s.execute("table.dropCells", &json!({"frame": fid, "from": point(from), "to": point(to), "copy": copy})).map_err(|e| e.to_string())
}

#[test]
fn a_body_row_enters_the_header_only_as_a_copy() {
    let mut s = new_doc();
    let (sid, tid, fid) = with_table(&mut s, "", 36.0, 1, 2, 2);
    let body_row = 2;
    select(&mut s, sid, tid, "row", body_row);
    let before = table(&s, sid, tid);

    assert!(drop_cells(&mut s, sid, fid, (body_row, 0), (0, 0), false).is_err(), "a move can't take a body row into the header");
    assert_eq!(table(&s, sid, tid), before, "the refused move changes nothing");

    drop_cells(&mut s, sid, fid, (body_row, 0), (0, 0), true).unwrap();
    let after = table(&s, sid, tid);
    assert!(after.header_rows() > before.header_rows(), "the copy is a header row");
    let copied = text(&before, body_row, 0);
    assert!((0..after.header_rows()).any(|r| text(&after, r, 0) == copied), "a header row holds the body row's text");
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn a_duplicated_row_gets_new_ids_for_its_anchored_frames() {
    let mut s = new_doc();
    let (sid, tid, fid) = with_table(&mut s, "", 36.0, 0, 3, 2);
    let rect = s.execute("frame.create", &json!({"rect": [400, 500, 440, 540]})).unwrap()["id"].as_u64().unwrap();
    s.edit(|d, _| {
        let item = (*d.take_item(ItemId(rect))?).clone();
        let t = d.story_mut(StoryId(sid)).unwrap().table_mut(tid).unwrap();
        t.cell_mut(0, 0).unwrap().text.insert_object(0, AnchoredObject::new(item, AnchorPosition::default()));
        Ok(())
    })
    .unwrap();
    select(&mut s, sid, tid, "row", 0);

    drop_cells(&mut s, sid, fid, (0, 0), (2, 0), true).unwrap();
    let t = table(&s, sid, tid);
    let ids: Vec<ItemId> = t.cells.iter().flat_map(|c| c.text.objects.iter().map(|o| o.item.id)).collect();
    assert_eq!(ids.len(), 2, "the original and its copy");
    assert_ne!(ids[0], ids[1], "the copy has an id of its own");
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn rows_pasted_onto_a_column_turn_into_columns() {
    let mut s = new_doc();
    let (sid, tid, _) = with_table(&mut s, "", 36.0, 0, 3, 2);
    s.execute("table.select", &json!({"story": sid, "table": tid, "what": "row", "rows": [0, 1]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    select(&mut s, sid, tid, "column", 0);
    let before = table(&s, sid, tid);

    s.execute("table.pasteAfter", &json!({})).unwrap();
    let after = table(&s, sid, tid);
    assert_eq!(after.ncols(), before.ncols() + 2, "one column per copied row");
    for k in 0..2 {
        for j in 0..before.ncols() {
            assert_eq!(text(&after, j, 1 + k), text(&before, k, j), "copied row {k} runs down new column {k}");
        }
    }
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn paste_before_pads_a_short_copy_and_refuses_a_long_one() {
    let mut s = new_doc();
    let (narrow_sid, narrow, _) = with_table(&mut s, "narrow ", 36.0, 0, 2, 2);
    let (wide_sid, wide, _) = with_table(&mut s, "wide ", 400.0, 0, 2, 3);

    select(&mut s, narrow_sid, narrow, "row", 0);
    s.execute("edit.copy", &json!({})).unwrap();
    select(&mut s, wide_sid, wide, "row", 1);
    let before = table(&s, wide_sid, wide);
    s.execute("table.pasteBefore", &json!({})).unwrap();
    let after = table(&s, wide_sid, wide);
    assert_eq!(after.nrows(), before.nrows() + 1);
    let copied = table(&s, narrow_sid, narrow);
    let pasted = (0..after.nrows()).find(|&r| text(&after, r, 0) == text(&copied, 0, 0)).expect("the pasted row");
    assert_eq!(text(&after, pasted, 1), text(&copied, 0, 1));
    assert!(text(&after, pasted, 2).is_empty(), "the cell the copy lacks is empty");

    s.execute("table.merge", &json!({"story": wide_sid, "table": wide, "rows": [0, 1], "col": 0})).unwrap();
    let merged = table(&s, wide_sid, wide);
    let inside = json!({"story": wide_sid, "table": wide, "rows": [1, 1]});
    assert!(s.execute("table.pasteBefore", &inside).is_err(), "a paste inside a merged area is refused");
    assert_eq!(table(&s, wide_sid, wide), merged, "and changes nothing");

    select(&mut s, wide_sid, wide, "row", 0);
    s.execute("edit.copy", &json!({})).unwrap();
    select(&mut s, narrow_sid, narrow, "row", 0);
    let narrow_before = table(&s, narrow_sid, narrow);
    assert!(s.execute("table.pasteBefore", &json!({})).is_err(), "a row wider than the table is refused");
    assert_eq!(table(&s, narrow_sid, narrow), narrow_before, "and changes nothing");
}

/// A drag from text in one cell into the next selects cells but keeps the first cell's text range. When the cells are
/// a whole row, Copy still keeps it for Table › Paste After.
#[test]
fn a_whole_row_selected_by_a_drag_from_cell_text_pastes_after() {
    let mut s = new_doc();
    let (sid, tid, fid) = with_table(&mut s, "t ", 36.0, 0, 2, 2);
    let doc = s.doc().unwrap().doc.clone();
    let cs = s.cache.get(&doc, StoryId(sid), None);
    let point = |row: usize, col: usize, fx: f64| {
        let cell = cs.frames[0].tables[0].cells.iter().find(|c| c.row == row && c.col == col).unwrap();
        let r = cell.rect;
        let p = doc.text_xf(doc.item(ItemId(fid)).unwrap()) * designcraft_geom::Point::new(r.x0 + (r.x1 - r.x0) * fx, r.center().y);
        json!([p.x, p.y])
    };
    s.execute("text.placeCaret", &json!({"frame": fid, "point": point(0, 0, 0.9)})).unwrap();
    s.execute("text.extendTo", &json!({"frame": fid, "point": point(0, 0, 0.02)})).unwrap();
    s.execute("text.extendTo", &json!({"frame": fid, "point": point(0, 1, 0.5)})).unwrap();
    let sel = s.doc().unwrap().selection.clone();
    assert!(sel.cells.is_some() && sel.text.is_some_and(|t| !t.is_caret()), "cells beside a text range: {sel:?}");
    s.execute("edit.copy", &json!({})).unwrap();
    select(&mut s, sid, tid, "row", 1);
    let before = table(&s, sid, tid).nrows();
    s.execute("table.pasteAfter", &json!({})).unwrap();
    assert_eq!(table(&s, sid, tid).nrows(), before + 1);
}
