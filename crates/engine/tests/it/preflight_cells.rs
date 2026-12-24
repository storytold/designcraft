//! Preflight and export warnings name a table cell whose fixed row height cuts what it holds.
use designcraft_doc::ItemId;
use designcraft_engine::Session;
use serde_json::{Value, json};

/// Two pages; a one-cell table holding `text` in a frame on page 1, its row exactly `height` high.
fn session(text: &str, height: f64) -> (Session, u64, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [20, 20, 280, 180], "content": "text", "text": ""})).unwrap();
    let sid = frame["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setCell", &json!({"story": sid, "table": tid, "row": 0, "col": 0, "text": text})).unwrap();
    s.execute("table.setRowHeight", &json!({"story": sid, "table": tid, "row": 0, "height": height, "mode": "exactly"})).unwrap();
    (s, sid, tid)
}

fn overset(s: &mut Session) -> Vec<Value> {
    let report = s.execute("preflight.run", &json!({})).unwrap();
    report["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "overset").cloned().collect()
}

fn warnings(s: &mut Session, params: Value) -> Vec<String> {
    let out = s.execute("file.exportPdf", &params).unwrap();
    out["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str().map(str::to_string)).collect()
}

#[test]
fn a_cut_table_cell_is_reported_until_its_row_holds_it() {
    let (mut s, sid, tid) = session("First line\nSecond line\nThird line\nFourth line", 24.0);
    let cell = format!("cell 0,0 of table {tid}");

    let issues = overset(&mut s);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0]["severity"], "error");
    assert_eq!(issues[0]["page"], 0);
    let message = issues[0]["message"].as_str().unwrap();
    assert!(message.contains(&cell) && message.contains("character"), "{message}");

    let w = warnings(&mut s, json!({}));
    assert!(w.iter().any(|w| w.starts_with("page 1:") && w.contains(&cell)), "{w:?}");
    // The cell is on page 1, so an export of page 2 alone is missing nothing.
    let w = warnings(&mut s, json!({"pages": "2"}));
    assert!(!w.iter().any(|w| w.contains(&cell)), "{w:?}");

    s.execute("table.setRowHeight", &json!({"story": sid, "table": tid, "row": 0, "height": 100.0, "mode": "exactly"})).unwrap();
    assert!(overset(&mut s).is_empty());
    let w = warnings(&mut s, json!({}));
    assert!(!w.iter().any(|w| w.contains(&cell)), "{w:?}");
}

/// The cell's own text fits; only its footnote is left out.
#[test]
fn a_cut_footnote_in_a_table_cell_is_reported() {
    let (mut s, sid, tid) = session("Reference.", 24.0);
    assert!(overset(&mut s).is_empty());
    s.edit(|d, _| {
        let story = d.story_mut(designcraft_doc::StoryId(sid)).unwrap();
        let cell = story.find_table_mut(tid).unwrap().cell_mut(0, 0).unwrap();
        cell.text.insert_note(5, "A footnote with more text than the row has room for.", Default::default());
        Ok(())
    })
    .unwrap();

    let issues = overset(&mut s);
    assert_eq!(issues.len(), 1, "{issues:?}");
    let message = issues[0]["message"].as_str().unwrap();
    assert!(message.contains(&format!("cell 0,0 of table {tid}")) && message.contains("footnote"), "{message}");
    assert!(!message.contains("character"), "{message}");
    let w = warnings(&mut s, json!({}));
    assert!(w.iter().any(|w| w.contains("footnote")), "{w:?}");
}

/// Only the empty last paragraph is cut. The footnote's reference is hidden, so no row height shows it.
#[test]
fn a_hidden_footnote_in_a_low_cell_is_not_reported() {
    let (mut s, sid, tid) = session("Reference.\n", 24.0);
    s.edit(|d, _| {
        d.conditions.push(designcraft_doc::Condition { name: "Hidden".into(), color: [0, 0, 0], visible: false });
        let story = d.story_mut(designcraft_doc::StoryId(sid)).unwrap();
        let cell = story.find_table_mut(tid).unwrap().cell_mut(0, 0).unwrap();
        cell.text.insert_note(5, "A hidden footnote.", Default::default());
        let end = 5 + designcraft_doc::FOOTNOTE_REF.len_utf8();
        cell.text.format_chars(5..end, |f| f.over.conditions = Some(vec!["Hidden".into()]));
        Ok(())
    })
    .unwrap();
    assert!(overset(&mut s).is_empty());
    let w = warnings(&mut s, json!({}));
    assert!(!w.iter().any(|w| w.contains("footnote")), "{w:?}");
}

/// A row too low for any line loses nothing when its cell is empty.
#[test]
fn an_empty_cell_in_a_low_row_is_not_reported() {
    let (mut s, _, _) = session("", 3.0);
    assert!(overset(&mut s).is_empty());
    let w = warnings(&mut s, json!({}));
    assert!(!w.iter().any(|w| w.contains("cell")), "{w:?}");
}

/// A header cell that repeats is cut in every frame: an export warns about each exported page, and
/// preflight lists the cell once with all of them.
#[test]
fn a_cut_repeated_header_is_reported_for_each_exported_page() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false})).unwrap();
    let first = s.execute("frame.create", &json!({"rect": [20, 20, 280, 120], "content": "text", "text": ""})).unwrap();
    let second = s.execute("frame.create", &json!({"spread": 1, "rect": [20, 20, 280, 180], "content": "text", "text": ""})).unwrap();
    let sid = s.execute("text.thread", &json!({"from": first["id"], "to": second["id"]})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 4, "cols": 1, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setCell", &json!({"story": sid, "table": tid, "row": 0, "col": 0, "text": "Header\nIts second line"})).unwrap();
    for (row, height) in [(0, 24.0), (1, 30.0), (2, 30.0), (3, 30.0), (4, 30.0)] {
        s.execute("table.setRowHeight", &json!({"story": sid, "table": tid, "row": row, "height": height, "mode": "exactly"})).unwrap();
    }

    let issues = overset(&mut s);
    assert_eq!(issues.len(), 1, "{issues:?}");
    let cell = format!("cell 0,0 of table {tid}");
    assert!(issues[0]["message"].as_str().unwrap().contains(&format!("{cell} on pages 1, 2:")), "{issues:?}");
    for page in ["1", "2"] {
        let w = warnings(&mut s, json!({"pages": page}));
        assert!(w.iter().any(|w| w.starts_with(&format!("page {page}:")) && w.contains(&cell)), "page {page}: {w:?}");
    }
    let w: Vec<String> = warnings(&mut s, json!({})).into_iter().filter(|w| w.contains(&cell)).collect();
    assert_eq!(w.len(), 2, "{w:?}");
    for page in ["page 1:", "page 2:"] {
        assert!(w.iter().any(|w| w.starts_with(page)), "{page} {w:?}");
    }
}

/// Hidden text after the cut is lost in no row height, so it isn't counted.
#[test]
fn hidden_text_after_the_cut_is_not_counted() {
    let (mut s, sid, tid) = session("First line\nshown hidden", 24.0);
    s.edit(|d, _| {
        d.conditions.push(designcraft_doc::Condition { name: "Hidden".into(), color: [0, 0, 0], visible: false });
        let story = d.story_mut(designcraft_doc::StoryId(sid)).unwrap();
        let cell = story.find_table_mut(tid).unwrap().cell_mut(0, 0).unwrap();
        let hidden = cell.text.text.find(" hidden").unwrap()..cell.text.text.len();
        cell.text.format_chars(hidden, |f| f.over.conditions = Some(vec!["Hidden".into()]));
        Ok(())
    })
    .unwrap();
    let issues = overset(&mut s);
    assert_eq!(issues.len(), 1, "{issues:?}");
    let message = issues[0]["message"].as_str().unwrap();
    let count = format!(" {} character(s)", "shown".len());
    assert!(message.contains(&count), "{message}");
    let w = warnings(&mut s, json!({}));
    assert!(w.iter().any(|w| w.contains(&count)), "{w:?}");
}

/// The page number takes a second line from page 10 on, which the row has no room for. The parent
/// page's own marker fits.
#[test]
fn a_parent_page_cell_is_checked_on_the_pages_that_show_it() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 12, "facingPages": false})).unwrap();
    let parent = json!({"kind": "parent", "index": 0});
    let frame = s.execute("frame.create", &json!({"spread": parent, "rect": [20, 20, 280, 180], "content": "text", "text": ""})).unwrap();
    let sid = frame["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    // Without insets the column is as wide as the text of a frame that fits one digit only.
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1, "width": 112})).unwrap()["table"].as_u64().unwrap();
    let text = format!("Continued on page {}", designcraft_doc::story::PAGE_NUMBER);
    s.execute("table.setCell", &json!({"story": sid, "table": tid, "row": 0, "col": 0, "text": text})).unwrap();
    s.edit(|d, _| {
        let story = d.story_mut(designcraft_doc::StoryId(sid)).unwrap();
        story.find_table_mut(tid).unwrap().cell_mut(0, 0).unwrap().insets = [0.0; 4];
        Ok(())
    })
    .unwrap();
    s.execute("table.setRowHeight", &json!({"story": sid, "table": tid, "row": 0, "height": 18.0, "mode": "exactly"})).unwrap();

    let issues = overset(&mut s);
    assert_eq!(issues.len(), 1, "one for the cell: {issues:?}");
    assert_eq!(issues[0]["item"], frame["id"]);
    let message = issues[0]["message"].as_str().unwrap();
    assert!(message.contains(&format!("cell 0,0 of table {tid} on pages 10, 11, 12:")), "{message}");
    let w = warnings(&mut s, json!({}));
    assert!(w.iter().any(|w| w.starts_with("pages 10, 11, 12:") && w.contains("cell 0,0")), "{w:?}");
}

/// A new text frame at `rect` on `spread`: its id and its story.
fn text_frame(s: &mut Session, spread: Value, rect: [f64; 4]) -> (u64, u64) {
    let frame = s.execute("frame.create", &json!({"spread": spread, "rect": rect, "content": "text", "text": ""})).unwrap();
    (frame["id"].as_u64().unwrap(), frame["story"].as_u64().unwrap())
}

/// A frame anchored in a parent page's text is drawn on the pages that show the parent page: an
/// export without them has no cell to warn about.
#[test]
fn a_cut_cell_in_a_frame_anchored_on_a_parent_page_is_reported_for_the_pages_that_show_it() {
    let (mut s, _, tid) = session("First line\nSecond line", 24.0);
    let anchored = s.doc().unwrap().doc.spreads[0].items[0].id;
    let (host, host_story) = text_frame(&mut s, json!({"kind": "parent", "index": 0}), [10.0, 10.0, 290.0, 190.0]);
    s.execute("anchored.insert", &json!({"ids": [anchored.0], "story": host_story, "pos": 0})).unwrap();
    s.edit(|d, _| Ok(d.apply_parent(&[1], None)?)).unwrap();

    let cell = format!("cell 0,0 of table {tid}");
    let w = warnings(&mut s, json!({"pages": "2"}));
    assert!(!w.iter().any(|w| w.contains(&cell)), "{w:?}");
    let issues = overset(&mut s);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0]["item"], host);
    assert!(issues[0]["message"].as_str().unwrap().contains(&format!("{cell} on page 1:")), "{issues:?}");
    let w = warnings(&mut s, json!({"pages": "1"}));
    assert!(w.iter().any(|w| w.starts_with("page 1:") && w.contains(&cell)), "{w:?}");
}

/// A thread between a document page and a parent page, either way round, repeats the header in both
/// frames: preflight lists the cell once with both pages, and each export names its own page only.
#[test]
fn a_cut_header_in_a_document_and_a_parent_page_frame_is_listed_once() {
    for parent_first in [false, true] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 300, "height": 200, "pages": 2, "facingPages": false})).unwrap();
        // The parent page shows on page 2 only.
        s.edit(|d, _| Ok(d.apply_parent(&[0], None)?)).unwrap();
        let parent = json!({"kind": "parent", "index": 0});
        let (first, second) = if parent_first { (parent, json!(0)) } else { (json!(0), parent) };
        let (from, _) = text_frame(&mut s, first, [20.0, 20.0, 280.0, 120.0]);
        let (to, _) = text_frame(&mut s, second, [20.0, 20.0, 280.0, 180.0]);
        // `text.thread` refuses such a thread, but an opened file can hold one.
        s.edit(|d, _| Ok(d.thread(ItemId(from), ItemId(to))?)).unwrap();
        let story = s.doc().unwrap().doc.item(ItemId(from)).unwrap().text_frame().unwrap().story;
        let sid = story.0;
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
        let tid = s.execute("table.insert", &json!({"rows": 4, "cols": 1, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
        s.execute("table.setCell", &json!({"story": sid, "table": tid, "row": 0, "col": 0, "text": "Header\nIts second line"})).unwrap();
        for (row, height) in [(0, 24.0), (1, 30.0), (2, 30.0), (3, 30.0), (4, 30.0)] {
            s.execute("table.setRowHeight", &json!({"story": sid, "table": tid, "row": row, "height": height, "mode": "exactly"})).unwrap();
        }

        let cell = format!("cell 0,0 of table {tid}");
        let issues = overset(&mut s);
        assert_eq!(issues.len(), 1, "parent first: {parent_first}: {issues:?}");
        assert!(issues[0]["message"].as_str().unwrap().contains(&format!("{cell} on pages 1, 2:")), "{issues:?}");
        for page in ["1", "2"] {
            let w: Vec<String> = warnings(&mut s, json!({"pages": page})).into_iter().filter(|w| w.contains(&cell)).collect();
            assert!(w.len() == 1 && w[0].starts_with(&format!("page {page}:")), "parent first: {parent_first}, page {page}: {w:?}");
        }
    }
}
