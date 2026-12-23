use designcraft_engine::Session;
use serde_json::{Value, json};

/// The tags in column 2, top to bottom.
fn tags(s: &Session) -> Vec<String> {
    let d = &s.doc().unwrap().doc;
    let t = d.stories.values().flat_map(|st| st.tables.values()).next().unwrap();
    (0..t.nrows()).map(|r| t.cell(r, 2).unwrap().text.text.clone()).collect()
}

fn at(tags: &[String], tag: &str) -> usize {
    tags.iter().position(|t| t == tag).unwrap()
}

#[test]
fn sort_orders_numbers_then_text_then_empty_and_is_stable() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 700], "content": "text", "text": ""})).unwrap();
    s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
    let t = s.execute("table.insert", &json!({"rows": 7, "cols": 3, "headerRows": 1})).unwrap();
    // Sort key, Then By key, tag. As text "10" < "1a" < "2" and the empty key comes first.
    let rows =
        [("Key", "Then", "head"), ("10", "", "p"), ("b", "2", "q"), ("", "", "r"), ("1a", "", "s"), ("B", "1", "t"), ("2", "", "u"), ("b", "2", "v")];
    for (r, cells) in rows.iter().enumerate() {
        for (c, text) in [cells.0, cells.1, cells.2].into_iter().enumerate() {
            s.execute("table.setCell", &json!({"rows": [r, r], "cols": [c, c], "text": text})).unwrap();
        }
    }
    let table = json!({"story": t["story"], "table": t["table"]});
    let with = |extra: Value| {
        let mut p = table.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };

    s.execute("table.sortRows", &with(json!({"column": 0, "thenBy": 1}))).unwrap();
    let after = tags(&s);
    assert_eq!(at(&after, "head"), 0, "the header row stays");
    assert!(at(&after, "u") < at(&after, "p"), "2 before 10: numbers by value");
    assert!(at(&after, "p") < at(&after, "s"), "numbers before text");
    assert!(["s", "t", "q", "v"].iter().all(|x| at(&after, x) < at(&after, "r")), "the empty key last");
    assert!(at(&after, "t") < at(&after, "q"), "B and b tie; Then By decides");
    assert!(at(&after, "q") < at(&after, "v"), "equal keys keep their order");

    // Two selected body rows: only they move.
    let (a, b) = (at(&after, "u"), at(&after, "p"));
    s.execute("table.select", &with(json!({"rows": [a, b], "what": "row"}))).unwrap();
    s.execute("table.sortRows", &json!({"column": 0, "descending": true})).unwrap();
    let sel = tags(&s);
    assert!(at(&sel, "p") < at(&sel, "u"), "the selected rows sorted");
    for (r, tag) in after.iter().enumerate().filter(|(r, _)| *r < a.min(b) || *r > a.max(b)) {
        assert_eq!(&sel[r], tag, "row {r} outside the selection stays");
    }
}
