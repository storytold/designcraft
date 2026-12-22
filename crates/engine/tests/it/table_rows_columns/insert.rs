//! Inserting rows and columns: the formatting source and the limits of the track commands.

use designcraft_doc::{Document, MAX_TABLE_COLS};
use designcraft_engine::Session;
use serde_json::{Value, json};

/// A document with a `rows` × `cols` table at the insertion point; returns the session and the table id.
fn table_session(rows: u64, cols: u64) -> (Session, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 536, 700], "content": "text", "caret": true})).unwrap();
    let t = s.execute("table.insert", &json!({"rows": rows, "cols": cols})).unwrap();
    (s, t["table"].as_u64().unwrap())
}

/// The fill of cell (`row`, `col`), as `table.get` reports it.
fn fill(s: &mut Session, table: u64, row: u64, col: u64) -> Value {
    let t = s.execute("table.get", &json!({"table": table})).unwrap();
    t["cells"].as_array().unwrap().iter().find(|c| c["row"] == row && c["col"] == col).map(|c| c["fill"].clone()).unwrap()
}

fn doc(s: &Session) -> Document {
    Document::clone(&s.doc().unwrap().doc)
}

#[test]
fn inserted_tracks_copy_the_caret_track_not_its_neighbour() {
    // Row 1 is filled, row 2 is not; Insert Row Below from row 1 puts the new row between them.
    let (mut s, tid) = table_session(3, 3);
    s.execute("table.setCell", &json!({"table": tid, "rows": [1, 1], "cols": [0, 2], "fill": "[Black]"})).unwrap();
    s.execute("table.select", &json!({"table": tid, "row": 1, "col": 1})).unwrap();
    s.execute("table.insertRowBelow", &json!({})).unwrap();
    let (caret_row, new_row, neighbour) = (fill(&mut s, tid, 1, 0), fill(&mut s, tid, 2, 0), fill(&mut s, tid, 3, 0));
    assert_ne!(caret_row, neighbour);
    assert_eq!(new_row, caret_row);

    // Column 1 is filled, column 2 is not; Insert Column Right from column 1.
    let (mut s, tid) = table_session(3, 3);
    s.execute("table.setCell", &json!({"table": tid, "rows": [0, 2], "cols": [1, 1], "fill": "[Black]"})).unwrap();
    s.execute("table.select", &json!({"table": tid, "row": 0, "col": 1})).unwrap();
    s.execute("table.insertColumnRight", &json!({})).unwrap();
    let (caret_col, new_col, neighbour) = (fill(&mut s, tid, 0, 1), fill(&mut s, tid, 0, 2), fill(&mut s, tid, 0, 3));
    assert_ne!(caret_col, neighbour);
    assert_eq!(new_col, caret_col);
}

#[test]
fn track_commands_refuse_junk_and_leave_the_table_unchanged() {
    // Two body rows, so a sort has rows to move, and as many columns as a table holds.
    let (mut s, tid) = table_session(2, 200);
    loop {
        let t = s.execute("table.get", &json!({"table": tid, "cells": false})).unwrap();
        let n = t["columns"].as_array().unwrap().len();
        if n >= MAX_TABLE_COLS {
            break;
        }
        s.execute("table.insertColumn", &json!({"table": tid, "where": "right", "count": (MAX_TABLE_COLS - n).min(1000)})).unwrap();
    }
    let junk = [
        ("table.insertRow", json!({"table": tid, "count": 0})),
        ("table.insertRow", json!({"table": tid, "count": 1.5})),
        ("table.insertRow", json!({"table": tid, "count": -2})),
        // Past the table's column limit.
        ("table.insertColumn", json!({"table": tid, "where": "right", "count": 1})),
        // JSON has no NaN or infinity: a client sending them sends null.
        ("table.dragTracks", json!({"table": tid, "axis": "column", "index": 0, "delta": f64::NAN})),
        ("table.dragTracks", json!({"table": tid, "axis": "column", "index": MAX_TABLE_COLS, "delta": 12})),
        ("table.resizeTable", json!({"table": tid, "dx": f64::INFINITY})),
        ("table.sortRows", json!({"table": tid, "column": MAX_TABLE_COLS})),
    ];
    for (id, params) in junk {
        let before = doc(&s);
        assert!(s.execute(id, &params).is_err(), "{id} {params} should be refused");
        assert!(doc(&s) == before, "{id} {params} changed the document");
    }
}
