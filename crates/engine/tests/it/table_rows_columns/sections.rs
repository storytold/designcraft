use designcraft_doc::CellRange;
use designcraft_engine::Session;
use serde_json::json;

fn selected(s: &Session) -> CellRange {
    s.doc().unwrap().selection.cells.unwrap().range
}

#[test]
fn section_selections_split_the_rows_without_gap_or_overlap() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
    s.execute("text.select", &json!({"story": f["story"], "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 3, "cols": 3, "headerRows": 2, "footerRows": 1})).unwrap();
    let t = s.execute("table.get", &json!({"cells": false})).unwrap();
    let (nr, nc) = (t["rows"].as_array().unwrap().len(), t["columns"].as_array().unwrap().len());

    let mut times_covered = vec![0; nr];
    for what in ["header", "body", "footer"] {
        s.execute("table.select", &json!({"what": what})).unwrap();
        let r = selected(&s);
        assert!(r.c0 == 0 && r.c1 + 1 == nc, "{what} selects every column: {r:?}");
        for n in times_covered.iter_mut().take(r.r1 + 1).skip(r.r0) {
            *n += 1;
        }
    }
    assert!(times_covered.iter().all(|&n| n == 1), "each row is in exactly one section: {times_covered:?}");

    s.execute("table.options", &json!({"footerRows": 0})).unwrap();
    s.execute("table.select", &json!({"what": "body"})).unwrap();
    let before = selected(&s);
    assert!(s.execute("table.select", &json!({"what": "footer"})).is_err(), "no footer rows to select");
    assert_eq!(selected(&s), before, "the refused selection leaves the old one");
}

#[test]
fn select_header_columns_covers_every_row_of_those_columns_only() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
    s.execute("text.select", &json!({"story": f["story"], "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 3, "cols": 4, "headerRows": 1, "headerColumns": 2, "headerColumnsSide": "right"})).unwrap();
    let enabled = |s: &Session| s.commands().into_iter().find(|c| c.id == "table.selectHeaderColumns").is_some_and(|c| c.enabled);
    assert!(enabled(&s), "a table with header columns enables the item");

    s.execute("table.selectHeaderColumns", &json!({})).unwrap();
    let r = selected(&s);
    let nr = s.execute("table.get", &json!({"cells": false})).unwrap()["rows"].as_array().unwrap().len();
    assert_eq!((r.r0, r.r1 + 1), (0, nr), "every row, header rows included: {r:?}");
    assert_eq!((r.c0, r.c1), (2, 3), "the two header columns at the right edge: {r:?}");

    s.execute("table.options", &json!({"headerColumns": 0})).unwrap();
    assert!(!enabled(&s), "no header columns: the item is greyed out");
    assert!(s.execute("table.selectHeaderColumns", &json!({})).is_err());
}
