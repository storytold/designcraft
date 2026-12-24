//! `table.layout` follows a table through threaded frames, as composition places it.
use designcraft_doc::ItemId;
use designcraft_engine::Session;
use serde_json::{Value, json};

#[test]
fn table_layout_follows_a_table_through_threaded_frames() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let id = |v: Value| v["id"].as_u64().unwrap();
    let f1 = id(s.execute("frame.create", &json!({"rect": [72, 72, 320, 200], "content": "text", "text": ""})).unwrap());
    let f2 = id(s.execute("frame.create", &json!({"rect": [72, 320, 320, 700], "content": "text", "text": ""})).unwrap());
    let sid = s.execute("text.thread", &json!({"from": f1, "to": f2})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 16, "cols": 3, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    let out = s.execute("table.layout", &json!({"story": sid, "table": tid})).unwrap();

    // Each frame's bounds on the page, to check the rects against.
    let bounds = |f: u64| {
        let d = &s.doc().unwrap().doc;
        let b = d.item_at(&d.find(ItemId(f)).unwrap()).unwrap().bounds();
        let x = d.spreads[0].pages[0].x;
        (b.x0 - x, b.y0, b.x1 - x, b.y1)
    };
    let inside = |rect: &Value, f: u64| {
        let (x0, y0, x1, y1) = bounds(f);
        let r: Vec<f64> = rect.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let e = 0.01;
        r[0] >= x0 - e && r[1] >= y0 - e && r[0] + r[2] <= x1 + e && r[1] + r[3] <= y1 + e && r[2] > 0.0 && r[3] > 0.0
    };

    let rows = out["rows"].as_array().unwrap();
    let in_frame = |f: u64| rows.iter().filter(|r| r["frame"] == f).collect::<Vec<_>>();
    let (first, second) = (in_frame(f1), in_frame(f2));
    assert!(!first.is_empty() && !second.is_empty(), "the table flows into both frames: {out}");
    assert!(second.iter().any(|r| r["kind"] == "body"), "body rows continue in the second frame");
    // The second frame starts with a repeated copy of the header row.
    assert_eq!(second[0]["kind"], "header");
    assert_eq!(second[0]["repeated"], true);
    assert!(first.iter().all(|r| r["repeated"] == false), "nothing repeats before the table breaks");
    // Every row is placed once outside the repeated copies, in story order.
    let placed: Vec<u64> = rows.iter().filter(|r| r["repeated"] == false).map(|r| r["row"].as_u64().unwrap()).collect();
    assert_eq!(placed, (0..placed.len() as u64).collect::<Vec<_>>(), "rows in story order, each once");
    assert!(out["overset"].as_array().unwrap().is_empty());

    for (f, rs) in [(f1, &first), (f2, &second)] {
        assert!(rs.iter().all(|r| inside(&r["rect"], f)), "rows inside frame {f}: {rs:?}");
        // Rows stack downwards in the frame.
        assert!(rs.windows(2).all(|w| w[0]["rect"][1].as_f64() < w[1]["rect"][1].as_f64()));
    }
    let cells = out["cells"].as_array().unwrap();
    assert!(cells.iter().any(|c| c["frame"] == f2 && c["repeated"] == true), "the repeated header's cells are reported");
    assert!(cells.iter().all(|c| inside(&c["rect"], c["frame"].as_u64().unwrap())), "cells inside their frames");
    // The default table draws a stroke on every side of every cell.
    assert!(cells.iter().all(|c| ["top", "left", "bottom", "right"].iter().all(|k| c["edges"][k]["weight"].as_f64() > Some(0.0))));
}
