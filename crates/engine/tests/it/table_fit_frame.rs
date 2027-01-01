//! Tables can follow their text frame's width (Fit to Frame Width, #1025): the columns scale in
//! proportion to the measure, wider or narrower, and the option is saved with the document.
use designcraft_compose::table::hit_table_corner;
use designcraft_compose::{ComposeOptions, compose_story, find_cell, hit_border, placed_table_frags, table_column_at_x};
use designcraft_doc::StoryId;
use designcraft_engine::Session;
use serde_json::{Value, json};

/// A text frame from x 72 to `x1` (no insets, one column) holding a 1×2 table with natural
/// column widths 60 and 140 (200 pt in all).
fn table_in_frame(x1: f64) -> (Session, u64, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, x1, 400], "content": "text", "text": ""})).unwrap();
    let frame = r["id"].as_u64().unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
    s.execute("table.select", &json!({"story": sid, "rows": [0, 0], "cols": [0, 0]})).unwrap();
    s.execute("table.setColumnWidth", &json!({"width": 60})).unwrap();
    s.execute("table.select", &json!({"story": sid, "rows": [0, 0], "cols": [1, 1]})).unwrap();
    s.execute("table.setColumnWidth", &json!({"width": 140})).unwrap();
    (s, frame, sid)
}

fn table_id(s: &mut Session, sid: u64) -> u64 {
    s.execute("table.get", &json!({"story": sid})).unwrap()["table"].as_u64().unwrap()
}

/// The composed width of the table and of its two columns.
fn composed(s: &mut Session, sid: u64) -> (f64, f64, f64) {
    let tid = table_id(s, sid);
    let d = &s.doc().unwrap().doc;
    let cs = compose_story(d, StoryId(sid), &ComposeOptions::default());
    let (_, frag, a) = find_cell(&cs, tid, 0, 0).unwrap();
    let (_, _, b) = find_cell(&cs, tid, 0, 1).unwrap();
    (frag.rect.width(), a.rect.width(), b.rect.width())
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn fit_to_frame_width_scales_columns_with_the_frame_both_ways() {
    let (mut s, frame, sid) = table_in_frame(472.0); // a 400 pt measure
    // Off (the default): the narrower table keeps its natural width.
    let (w, a, b) = composed(&mut s, sid);
    assert!(close(w, 200.0) && close(a, 60.0) && close(b, 140.0), "{w} {a} {b}");
    assert_eq!(s.execute("table.get", &json!({"story": sid})).unwrap()["options"].get("fitToFrame"), None, "off is not reported");

    let r = s.execute("table.options", &json!({"story": sid, "fitToFrame": true})).unwrap();
    assert_eq!(r["options"]["fitToFrame"], json!(true));
    let (w, a, b) = composed(&mut s, sid);
    assert!(close(w, 400.0) && close(a, 120.0) && close(b, 280.0), "fills the measure in proportion: {w} {a} {b}");

    // The table follows the frame: wider …
    s.execute("transform.resize", &json!({"ids": [frame], "from": [72, 72, 472, 400], "to": [72, 72, 572, 400]})).unwrap();
    let (w, a, b) = composed(&mut s, sid);
    assert!(close(w, 500.0) && close(a, 150.0) && close(b, 350.0), "{w} {a} {b}");
    // … and narrower than its natural width.
    s.execute("transform.resize", &json!({"ids": [frame], "from": [72, 72, 572, 400], "to": [72, 72, 172, 400]})).unwrap();
    let (w, a, b) = composed(&mut s, sid);
    assert!(close(w, 100.0) && close(a, 30.0) && close(b, 70.0), "{w} {a} {b}");
    // The stored widths are untouched: they are the proportions.
    let t = s.execute("table.get", &json!({"story": sid})).unwrap();
    let widths: Vec<f64> = t["columns"].as_array().unwrap().iter().map(|c| c["width"].as_f64().unwrap()).collect();
    assert_eq!(widths, [60.0, 140.0]);
}

#[test]
fn fit_to_frame_width_is_saved_undone_and_validated() {
    let (mut s, _, sid) = table_in_frame(472.0);
    s.execute("table.options", &json!({"story": sid, "fitToFrame": true})).unwrap();
    let tid = table_id(&mut s, sid);

    let bytes = s.execute("file.serialize", &json!({})).unwrap();
    let mut reopened = Session::new();
    reopened.execute("file.openBytes", &json!({"name": "fit.designcraft", "base64": bytes["base64"]})).unwrap();
    assert_eq!(reopened.execute("table.get", &json!({"story": sid, "table": tid})).unwrap()["options"]["fitToFrame"], json!(true));
    let d = &reopened.doc().unwrap().doc;
    let cs = compose_story(d, StoryId(sid), &ComposeOptions::default());
    assert!(close(find_cell(&cs, tid, 0, 0).unwrap().1.rect.width(), 400.0));

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("table.get", &json!({"story": sid})).unwrap()["options"].get("fitToFrame"), None, "off is not reported");
    assert!(close(composed(&mut s, sid).0, 200.0));

    // Not a boolean: an error that changes nothing, not even the other options of the call.
    for bad in [json!("yes"), json!(1)] {
        assert!(s.execute("table.options", &json!({"story": sid, "repeatHeader": false, "fitToFrame": bad})).is_err(), "{bad}");
    }
    assert_eq!(s.execute("table.get", &json!({"story": sid})).unwrap()["options"]["repeatHeader"], json!(true));
    assert_eq!(s.execute("table.get", &json!({"story": sid})).unwrap()["options"].get("fitToFrame"), None, "off is not reported");
}

#[test]
fn documents_without_the_option_load_with_it_off() {
    let o: designcraft_doc::TableOptions = serde_json::from_value(json!({"repeatHeader": true})).unwrap();
    assert!(!o.fit_to_frame);
    // Off is the default and is not written, so older readers see the same file.
    let v = serde_json::to_value(designcraft_doc::TableOptions::default()).unwrap();
    assert!(v.get("fitToFrame").is_none(), "{v}");
}

#[test]
fn applying_a_table_style_keeps_fit_to_frame_width() {
    let (mut s, _, sid) = table_in_frame(472.0);
    s.execute("table.options", &json!({"story": sid, "fitToFrame": true})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "border": {"weight": 2, "color": "[Black]"}})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data"})).unwrap();
    let o = &s.execute("table.get", &json!({"story": sid})).unwrap()["options"];
    assert_eq!((o["fitToFrame"].clone(), o["border"]["weight"].clone()), (json!(true), json!(2.0)));
}

/// The pointer meets the columns where they are drawn, and a border dragged by `delta` moves by `delta`.
#[test]
fn columns_of_a_fitted_table_are_hit_and_dragged_as_drawn() {
    let (mut s, _, sid) = table_in_frame(472.0);
    s.execute("table.options", &json!({"story": sid, "fitToFrame": true})).unwrap();
    let tid = table_id(&mut s, sid);
    // Drawn 120 and 280 wide, from 60 and 140.
    let border = |s: &Session, x: f64| {
        let d = &s.doc().unwrap().doc;
        let cs = compose_story(d, StoryId(sid), &ComposeOptions::default());
        let story = d.story(StoryId(sid)).unwrap();
        let rect = find_cell(&cs, tid, 0, 0).unwrap().1.rect;
        let at = designcraft_geom::Point::new(rect.x0 + x, rect.y0 + 5.0);
        let hit = hit_border(&cs, 0, &story.tables, at, 2.0).filter(|hit| hit.column).map(|hit| hit.index);
        (table_column_at_x(&story.tables[&tid], rect, at.x, false), hit)
    };
    assert_eq!(border(&s, 100.0), (Some(0), None), "past the width set, still the first column");
    assert_eq!(border(&s, 120.0).1, Some(0));
    assert_eq!(border(&s, 400.0).1, None, "the end edge stays at the frame's");

    s.execute("table.resizeBorder", &json!({"story": sid, "table": tid, "axis": "column", "index": 0, "delta": 40})).unwrap();
    let (w, a, b) = composed(&mut s, sid);
    assert!(close(w, 400.0) && close(a, 160.0) && close(b, 240.0), "{w} {a} {b}");
    let r = s.execute("table.resizeBorder", &json!({"story": sid, "table": tid, "axis": "column", "index": 0, "size": 100})).unwrap();
    assert!(close(r["size"].as_f64().unwrap(), 100.0), "{r}");
    let (w, a, b) = composed(&mut s, sid);
    assert!(close(w, 400.0) && close(a, 100.0) && close(b, 300.0), "{w} {a} {b}");
    assert!(s.execute("table.resizeBorder", &json!({"story": sid, "table": tid, "axis": "column", "index": 1, "delta": 10})).is_err());

    s.execute("table.options", &json!({"story": sid, "fitToFrame": false})).unwrap();
    s.execute("table.resizeBorder", &json!({"story": sid, "table": tid, "axis": "column", "index": 1, "delta": 10})).unwrap();
    assert!(close(composed(&mut s, sid).0, 210.0), "off, the end edge moves");
}

/// A table that runs on in a narrower frame fills that one too, and its rows are as tall as they need to be there.
#[test]
fn a_fitted_table_fills_each_frame_it_runs_through() {
    let (mut s, frame, sid) = table_in_frame(472.0);
    let tid = table_id(&mut s, sid);
    let next = s.execute("frame.create", &json!({"rect": [72, 420, 172, 780], "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
    s.execute("text.thread", &json!({"from": frame, "to": next})).unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "fitToFrame": true})).unwrap();
    s.execute("table.insertRow", &json!({"story": sid, "table": tid, "row": 0, "col": 0, "where": "below"})).unwrap();
    s.execute("table.setCell", &json!({"story": sid, "table": tid, "row": 1, "col": 1, "text": "one two three four five six seven"})).unwrap();
    // each frame: the table's width, its last column's, and its last row's height
    let drawn = |s: &Session| -> Vec<(f64, f64, f64)> {
        let cs = compose_story(&s.doc().unwrap().doc, StoryId(sid), &ComposeOptions::default());
        assert_eq!(cs.overset_at, None);
        let parts = cs.frames.iter().flat_map(|f| &f.tables);
        parts.map(|t| (t.rect.width(), t.cells.last().unwrap().rect.width(), t.rows.last().map(|r| r.2 - r.1).unwrap())).collect()
    };
    let whole = drawn(&s);
    assert!(whole.len() == 1 && close(whole[0].0, 400.0), "{whole:?}");
    // the first row fills the first frame, so the second one runs on
    s.execute("table.setRowHeight", &json!({"story": sid, "table": tid, "rows": [0, 0], "height": 320, "mode": "exactly"})).unwrap();
    let parts = drawn(&s);
    assert!(parts.len() == 2 && close(parts[0].0, 400.0), "{parts:?}");
    assert!(close(parts[1].0, 100.0) && close(parts[1].1, 70.0), "the narrow frame: {parts:?}");
    assert!(parts[1].2 > whole[0].2 + 1.0, "more lines in a narrower column: {parts:?} after {whole:?}");
    // a border dragged in the narrow frame moves by what the pointer does
    let drag = json!({"frame": next, "story": sid, "table": tid, "axis": "column", "index": 0, "delta": 10});
    s.execute("table.resizeBorder", &drag).unwrap();
    assert!(close(drawn(&s)[1].1, 60.0), "{:?}", drawn(&s));
    // off, it runs past the narrow frame as any table does
    s.execute("table.options", &json!({"story": sid, "table": tid, "fitToFrame": false})).unwrap();
    assert!(drawn(&s).iter().all(|part| close(part.0, 200.0)), "{:?}", drawn(&s));
}

/// A repeated header is taller in a narrower frame: a border drag starts from the row as drawn in the frame it is in.
#[test]
fn a_repeated_header_is_dragged_from_its_height_in_that_frame() {
    let (mut s, frame, sid) = table_in_frame(472.0);
    let tid = table_id(&mut s, sid);
    let mut add = |from: u64, rect: Value| {
        let id = s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.thread", &json!({"from": from, "to": id})).unwrap();
        id
    };
    let next = add(frame, json!([72, 420, 172, 780]));
    let empty = add(next, json!([200, 420, 300, 780]));
    let at = |row: u64| json!({"story": sid, "table": tid, "row": row, "col": 1, "text": "one two three four five six seven"});
    s.execute("table.setCell", &at(0)).unwrap();
    s.execute("table.insertRow", &json!({"story": sid, "table": tid, "row": 0, "col": 0, "where": "below", "count": 14})).unwrap();
    s.execute("table.setRowHeight", &json!({"story": sid, "table": tid, "rows": [1, 14], "height": 24, "mode": "exactly"})).unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "repeatHeader": true, "fitToFrame": true})).unwrap();
    s.execute("table.convertRowsToHeader", &json!({"story": sid, "table": tid, "rows": [0, 0]})).unwrap();
    // the header's height in each frame
    let header = |s: &Session| -> Vec<f64> {
        let cs = compose_story(&s.doc().unwrap().doc, StoryId(sid), &ComposeOptions::default());
        let rows = cs.frames.iter().flat_map(|f| &f.tables).flat_map(|t| t.rows.iter().chain(&t.repeated_rows));
        rows.filter(|r| r.0 == 0).map(|r| r.2 - r.1).collect()
    };
    let before = header(&s);
    assert!(before.len() == 2 && before[1] > before[0] + 12.0, "taller in the narrow frame: {before:?}");
    let drag = |frame: u64, axis: &str| json!({"frame": frame, "story": sid, "table": tid, "axis": axis, "index": 0, "delta": 10});
    s.execute("table.resizeBorder", &drag(frame, "row")).unwrap();
    assert!(close(header(&s)[0], before[0] + 10.0), "{:?} after {before:?}", header(&s));
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("table.resizeBorder", &drag(next, "row")).unwrap();
    assert!(close(header(&s)[1], before[1] + 10.0), "{:?} after {before:?}", header(&s));
    s.execute("edit.undo", &json!({})).unwrap();
    // an Alt-drag measures the row there too: 40 pt is less than the header's own height, so one row that tall is added,
    // and not copies of it as its height in the wide frame would give
    assert!(before[0] * 1.5 < 40.0 && 40.0 < before[1], "{before:?}");
    let alt = json!({"frame": next, "story": sid, "table": tid, "axis": "row", "index": 0, "delta": 40});
    assert_eq!(s.execute("table.dragTracks", &alt).unwrap()["added"], 1);
    assert!(close(s.doc().unwrap().doc.story(StoryId(sid)).unwrap().find_table(tid).unwrap().rows[1].height, 40.0));
    s.execute("edit.undo", &json!({})).unwrap();
    // a frame that shows no part of the table: the column is measured where the table is first drawn
    let r = s.execute("table.resizeBorder", &drag(empty, "column")).unwrap();
    assert!(close(r["size"].as_f64().unwrap(), 130.0), "{r}");
}

/// Columns set narrower than the smallest a drag leaves: that limit is for the width drawn, not for the one set.
#[test]
fn narrow_columns_of_a_fitted_table_follow_the_drag() {
    let (mut s, _, sid) = table_in_frame(472.0);
    let all = json!({"story": sid, "rows": [0, 0], "cols": [0, 1]});
    s.execute("table.select", &all).unwrap();
    s.execute("table.setColumnWidth", &json!({"width": 3})).unwrap();
    s.execute("table.splitVertically", &json!({"story": sid, "rows": [0, 0], "cols": [0, 0]})).unwrap();
    s.execute("table.options", &json!({"story": sid, "fitToFrame": true})).unwrap();
    // 1.5, 1.5 and 3 pt, drawn 100, 100 and 200 wide
    let widths = |s: &Session| -> Vec<f64> {
        let cs = compose_story(&s.doc().unwrap().doc, StoryId(sid), &ComposeOptions::default());
        cs.frames[0].tables[0].cells.iter().map(|c| c.rect.width()).collect()
    };
    let drawn = |s: &Session, want: [f64; 3]| {
        let got = widths(s);
        assert!(got.len() == 3 && got.iter().zip(want).all(|(a, b)| close(*a, b)), "{got:?}, not {want:?}");
    };
    drawn(&s, [100.0, 100.0, 200.0]);
    let r = s.execute("table.resizeBorder", &json!({"story": sid, "axis": "column", "index": 0, "delta": 16})).unwrap();
    assert!(close(r["size"].as_f64().unwrap(), 116.0), "{r}");
    drawn(&s, [116.0, 84.0, 200.0]);
    // dragged past the next border, 3 pt of that column are left
    s.execute("table.resizeBorder", &json!({"story": sid, "axis": "column", "index": 0, "delta": 500})).unwrap();
    drawn(&s, [197.0, 3.0, 200.0]);
}

/// Resize Table leaves the width to the frame, and the corner that drags both sizes is not offered. An Alt-dragged column
/// takes its share of the frame's width.
#[test]
fn the_width_of_a_fitted_table_is_only_the_frames() {
    let (mut s, _, sid) = table_in_frame(472.0);
    let tid = table_id(&mut s, sid);
    let corner = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        let cs = compose_story(d, StoryId(sid), &ComposeOptions::default());
        let rect = find_cell(&cs, tid, 0, 1).unwrap().1.rect;
        hit_table_corner(&cs, 0, &d.story(StoryId(sid)).unwrap().tables, designcraft_geom::Point::new(rect.x1, rect.y1), 2.0).is_some()
    };
    assert!(corner(&s));
    s.execute("table.options", &json!({"story": sid, "fitToFrame": true})).unwrap();
    assert!(!corner(&s));
    let size = |extra: Value| {
        let mut p = json!({"story": sid, "table": tid});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    assert!(s.execute("table.resizeTable", &size(json!({"dx": 20, "dy": 5}))).is_err());
    let r = s.execute("table.resizeTable", &size(json!({"height": 90, "proportional": true}))).unwrap();
    assert!(close(r["width"].as_f64().unwrap(), 200.0) && close(r["height"].as_f64().unwrap(), 90.0), "{r}");

    // 100 pt as drawn beside columns drawn 120 and 280 wide
    s.execute("table.dragTracks", &size(json!({"axis": "column", "index": 0, "delta": 100}))).unwrap();
    let cs = compose_story(&s.doc().unwrap().doc, StoryId(sid), &ComposeOptions::default());
    let widths: Vec<f64> = cs.frames[0].tables[0].cells.iter().map(|c| c.rect.width() * 500.0 / 400.0).collect();
    assert!(widths.len() == 3 && widths.iter().zip([120.0, 100.0, 280.0]).all(|(a, b)| close(*a, b)), "{widths:?}");
}

/// A proportional height change leaves a fitted table's columns as they are set, so their smallest width doesn't limit it.
#[test]
fn narrow_columns_do_not_hold_back_the_height_of_a_fitted_table() {
    let (mut s, _, sid) = table_in_frame(472.0);
    s.execute("table.setColumnWidth", &json!({"story": sid, "cols": [0, 1], "width": 3})).unwrap();
    s.execute("table.setRowHeight", &json!({"story": sid, "rows": [0, 0], "height": 40, "mode": "exactly"})).unwrap();
    s.execute("table.options", &json!({"story": sid, "fitToFrame": true})).unwrap();
    let r = s.execute("table.resizeTable", &json!({"story": sid, "height": 20, "proportional": true})).unwrap();
    assert!(close(r["height"].as_f64().unwrap(), 20.0), "{r}");
    let tid = table_id(&mut s, sid);
    let t = s.doc().unwrap().doc.story(StoryId(sid)).unwrap().find_table(tid).unwrap();
    assert!(close(t.rows[0].height, 20.0) && t.columns.iter().all(|c| close(c.width, 3.0)), "{:?} {:?}", t.rows, t.columns);
}

/// A table in a cell fills the cell, also after its border is dragged; in text turned a quarter it doesn't stretch the row
/// its lines run along.
#[test]
fn a_fitted_table_in_a_cell_fills_the_cell() {
    let (mut s, frame, sid) = table_in_frame(472.0);
    let outer = table_id(&mut s, sid);
    let caret = s.execute("text.placeCaret", &json!({"frame": frame, "point": [172, 78]})).unwrap();
    assert_eq!(caret["cell"]["col"], 1, "{caret}");
    let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 2, "width": 60})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": inner, "fitToFrame": true})).unwrap();
    // the outer cell's room, and the inner table's column widths
    let drawn = |s: &Session| {
        let cs = compose_story(&s.doc().unwrap().doc, StoryId(sid), &ComposeOptions::default());
        let cell = cs.frames[0].tables[0].cells[1].clone();
        let parts = placed_table_frags(&cs.frames[0], inner);
        (cell.clip, parts[0].0.cells.iter().map(|c| c.rect.width()).collect::<Vec<f64>>())
    };
    let (room, cols) = drawn(&s);
    assert!(close(cols[0], room.width() / 2.0) && close(cols[1], room.width() / 2.0), "{cols:?} in {room:?}");
    s.execute("table.resizeBorder", &json!({"story": sid, "table": inner, "axis": "column", "index": 0, "delta": 10})).unwrap();
    let (_, moved) = drawn(&s);
    assert!(close(moved[0], cols[0] + 10.0) && close(moved[1], cols[1] - 10.0), "{moved:?} after {cols:?}");

    s.execute("table.setCell", &json!({"story": sid, "table": outer, "row": 0, "col": 1, "rotation": 90})).unwrap();
    let (room, cols) = drawn(&s);
    assert!(room.height() < 70.0, "as long as the widths set, not as the row may grow: {room:?}");
    assert!((cols.iter().sum::<f64>() - room.height()).abs() < 0.1, "{cols:?} in {room:?}");
}

/// Keep All Lines moves a table on whole to the first column that holds it, judged at the height it has there.
#[test]
fn a_kept_fitted_table_is_measured_in_the_column_it_moves_to() {
    let (mut s, frame, sid) = table_in_frame(472.0);
    let tid = table_id(&mut s, sid);
    let mut last = frame;
    for rect in [json!([72, 420, 112, 480]), json!([200, 420, 500, 780])] {
        let id = s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.thread", &json!({"from": last, "to": id})).unwrap();
        last = id;
    }
    s.execute("table.options", &json!({"story": sid, "table": tid, "fitToFrame": true})).unwrap();
    s.execute("table.insertRow", &json!({"story": sid, "table": tid, "row": 0, "col": 0, "where": "below"})).unwrap();
    s.execute("table.setCell", &json!({"story": sid, "table": tid, "row": 1, "col": 1, "text": "one two three four five six seven"})).unwrap();
    s.execute("transform.resize", &json!({"ids": [frame], "from": [72, 72, 472, 400], "to": [72, 72, 472, 82]})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("type.para", &json!({"keepAllLines": true})).unwrap();
    let cs = compose_story(&s.doc().unwrap().doc, StoryId(sid), &ComposeOptions::default());
    let at: Vec<(usize, f64)> = cs.frames.iter().enumerate().flat_map(|(i, f)| f.tables.iter().map(move |t| (i, t.rect.width()))).collect();
    // the first row alone would fit the 40 pt frame; the second is too high there
    assert!(at.len() == 1 && at[0].0 == 2 && close(at[0].1, 300.0), "{at:?}");
}
