use designcraft_engine::Session;
use serde_json::{Value, json};

/// A text frame (`h` pt tall) holding a table of `rows` Exactly-40 pt rows and three 80 pt
/// columns: an Exactly row's composed height is its stored height, so `table.get` shows both.
fn table_in_frame(h: f64, rows: u64) -> (Session, Value, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [72, 72, 472, 72.0 + h], "content": "text", "text": ""})).unwrap();
    s.execute("text.select", &json!({"story": f["story"], "anchor": 0, "focus": 0})).unwrap();
    let t = s.execute("table.insert", &json!({"rows": rows, "cols": 3, "width": 240})).unwrap();
    let table = t["table"].as_u64().unwrap();
    s.execute("table.setRowHeight", &json!({"table": table, "rows": [0, rows - 1], "height": 40, "mode": "exactly"})).unwrap();
    (s, f, table)
}

/// Summed column widths and summed stored row heights.
fn totals(s: &mut Session, table: u64) -> (f64, f64) {
    let t = s.execute("table.get", &json!({"table": table, "cells": false})).unwrap();
    let sum = |key: &str, field: &str| t[key].as_array().unwrap().iter().map(|v| v[field].as_f64().unwrap()).sum::<f64>();
    (sum("columns", "width"), sum("rows", "height"))
}

#[test]
fn resize_table_scales_both_totals() {
    let (mut s, _, table) = table_in_frame(500.0, 3);
    let (w0, h0) = totals(&mut s, table);
    s.execute("table.resizeTable", &json!({"table": table, "dx": 30, "dy": 15})).unwrap();
    let (w1, h1) = totals(&mut s, table);
    assert!(w1 > w0 && h1 > h0, "both grow: {w0}×{h0} → {w1}×{h1}");

    // Proportional: one factor for both, though the drag asked for different ones.
    s.execute("table.resizeTable", &json!({"table": table, "dx": 60, "dy": 5, "proportional": true})).unwrap();
    let (w2, h2) = totals(&mut s, table);
    assert!(w2 > w1, "{w1} → {w2}");
    assert!((w2 / w1 - h2 / h1).abs() < 1e-9, "same factor: {} vs {}", w2 / w1, h2 / h1);

    // A table split across two threaded frames has no single corner to drag.
    let (mut s, first, table) = table_in_frame(100.0, 6);
    let second = s.execute("frame.create", &json!({"rect": [72, 300, 472, 700], "content": "text", "text": ""})).unwrap();
    s.execute("text.thread", &json!({"from": first["id"], "to": second["id"]})).unwrap();
    assert!(s.execute("table.resizeTable", &json!({"table": table, "dx": 30, "dy": 15})).is_err());
}
