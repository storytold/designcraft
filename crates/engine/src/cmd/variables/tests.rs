use super::*;

fn shown_on_parent(s: &Session, d: &designcraft_doc::Document, sid: designcraft_doc::StoryId) -> usize {
    let cs = s.cache.get(d, sid, None);
    cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum()
}

/// A parent-page page-number marker follows Numbering & Section Options: changing a section's
/// start number renames its pages without changing their index or the number of sections, and
/// the marker composed for a page shows the new name.
#[test]
fn parent_page_number_follows_section_renumbering() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
    let marker = designcraft_doc::story::PAGE_NUMBER.to_string();
    let r = s
        .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 30, 500, 60], "content": "text", "text": marker}))
        .unwrap();
    let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, marker);
    let shown = |s: &Session, page: usize| -> usize {
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, sid, Some(page));
        cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum()
    };
    assert_eq!(shown(&s, 2), 1, "page 3");
    s.execute("layout.section", &json!({"page": 1, "startNumber": 100})).unwrap();
    assert_eq!(s.doc().unwrap().doc.page_name(2), "102");
    assert_eq!(shown(&s, 2), 3, "page 102 after renumbering");
}

/// A section marker character shows the marker text of the section of the page it is composed
/// for: on each document page a parent-page frame is shown on, and in a frame on a document
/// page. A section without marker text shows nothing; the parent page itself shows "Section".
#[test]
fn section_marker_shows_the_pages_section_marker() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4, "facingPages": false})).unwrap();
    s.execute("layout.section", &json!({"page": 3, "startNumber": 1, "marker": "Intro"})).unwrap();
    let marker = designcraft_doc::story::SECTION_MARKER.to_string();
    let r = s
        .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 30, 500, 60], "content": "text", "text": marker}))
        .unwrap();
    let parent = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    let sp = s.doc().unwrap().doc.page_loc(3).unwrap().0;
    let r = s.execute("frame.create", &json!({"spread": sp, "rect": [72, 200, 400, 260], "content": "text", "text": marker})).unwrap();
    let own = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    let shown = |s: &Session, sid, page: Option<usize>| -> usize {
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, sid, page);
        cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum()
    };
    assert_eq!(shown(&s, parent, Some(0)), 0, "the first section has no marker");
    assert_eq!(shown(&s, parent, Some(2)), "Intro".len());
    assert_eq!(shown(&s, parent, Some(3)), "Intro".len());
    assert_eq!(shown(&s, own, None), "Intro".len(), "a frame on a document page");
    assert_eq!(shown(&s, parent, None), "Section".len(), "the parent page itself");
    // Editing the marker recomposes.
    s.execute("layout.section", &json!({"page": 3, "marker": "Appendix"})).unwrap();
    assert_eq!(shown(&s, parent, Some(2)), "Appendix".len());
    assert_eq!(shown(&s, own, None), "Appendix".len());
}

/// Two sections that both number from 1 repeat page names ("1, 2, 1, 2"). A parent-page running
/// header is composed for the page it is shown on, not the first page with that name.
#[test]
fn running_header_on_parent_page_with_repeated_page_numbers() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 4, "facingPages": false})).unwrap();
    s.execute("layout.section", &json!({"page": 3, "startNumber": 1})).unwrap();
    let names: Vec<String> = (0..4).map(|i| s.doc().unwrap().doc.page_name(i)).collect();
    assert_eq!(names, ["1", "2", "1", "2"]);
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    // The only heading is on the third page (the second section's page 1).
    let sp = s.doc().unwrap().doc.page_loc(2).unwrap().0;
    let r = s.execute("frame.create", &json!({"spread": sp, "rect": [72, 200, 400, 260], "content": "text", "text": "Epsilon"})).unwrap();
    let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 1})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
    s.execute("variables.define", &json!({"name": "Chapter Head", "type": "runningHeader", "style": "Heading"})).unwrap();
    let r = s
        .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 30, 500, 60], "content": "text", "text": ""}))
        .unwrap();
    let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("variables.insert", &json!({"name": "Chapter Head"})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let shown = |page: usize| -> usize {
        let cs = s.cache.get(&d, sid, Some(page));
        cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum()
    };
    assert_eq!(shown(0), 0, "no heading on or before the first page");
    assert_eq!(shown(2), "Epsilon".len(), "the third page (named 1) shows its own heading");
    assert_eq!(shown(3), "Epsilon".len(), "the fourth page (named 2) carries it");
}

/// Three pages with "Alpha" in the Heading style on page 1 and "Epsilon" on page 3, a
/// `Chapter Head` running header on Heading, and a text frame on pages 1 and 3 that each hold
/// "<head>|<head>" (two instances). Returns the two frames' stories.
fn running_heads() -> (Session, designcraft_doc::StoryId, designcraft_doc::StoryId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    let frame = |s: &mut Session, page: usize, y: f64, text: &str| {
        let sp = s.doc().unwrap().doc.page_loc(page).unwrap().0;
        let r = s.execute("frame.create", &json!({"spread": sp, "rect": [72, y, 400, y + 60.0], "content": "text", "text": text})).unwrap();
        s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story
    };
    for (page, text) in [(0, "Alpha"), (2, "Epsilon")] {
        let sid = frame(&mut s, page, 200.0, text);
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 1})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
    }
    s.execute("variables.define", &json!({"name": "Chapter Head", "type": "runningHeader", "style": "Heading"})).unwrap();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let both = format!("{c}|{c}");
    let (p1, p3) = (frame(&mut s, 0, 400.0, &both), frame(&mut s, 2, 400.0, &both));
    (s, p1, p3)
}

/// Convert Variable to Text turns the selected instance into the value it shows on its own
/// page (Epsilon on page 3, not page 1's Alpha); the other instance and the variable stay.
#[test]
fn convert_variable_to_text_uses_the_instances_page() {
    let (mut s, p1, p3) = running_heads();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let second = c.len_utf8() + 1;
    s.execute("text.select", &json!({"story": p3.0, "anchor": second, "focus": second + c.len_utf8()})).unwrap();
    s.execute("variables.convertToText", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.story(p3).unwrap().text, format!("{c}|Epsilon"), "only the selected instance");
    assert_eq!(d.story(p1).unwrap().text, format!("{c}|{c}"));
    assert!(d.variable("Chapter Head").is_some(), "the variable stays defined");
    let t = s.doc().unwrap().selection.text.unwrap();
    assert_eq!((t.anchor, t.focus), (second, second + "Epsilon".len()), "the converted text stays selected");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(p3).unwrap().text, format!("{c}|{c}"), "one undo step");
}

/// The menu item is enabled only for a selection that holds an instance: not a caret, not
/// text without one.
#[test]
fn convert_variable_to_text_needs_a_selected_instance() {
    let (mut s, p1, _) = running_heads();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let bar = c.len_utf8();
    let enabled = |s: &Session| (crate::find_command("variables.convertToText").unwrap().enabled)(s).is_ok();
    for (anchor, focus) in [(0, 0), (bar, bar + 1)] {
        s.execute("text.select", &json!({"story": p1.0, "anchor": anchor, "focus": focus})).unwrap();
        assert!(!enabled(&s), "{anchor}..{focus}");
    }
    s.execute("text.select", &json!({"story": p1.0, "anchor": 0, "focus": bar})).unwrap();
    assert!(enabled(&s));
}

/// A story threaded from a frame on page 1, which holds only "Lead", to a frame on page 3,
/// where the caret is left at the end of "Body". A cell's or a note's own byte 0 read in this
/// story is on page 1, its anchor on page 3.
fn threaded(s: &mut Session) -> designcraft_doc::StoryId {
    let sp1 = s.doc().unwrap().doc.page_loc(0).unwrap().0;
    let sp3 = s.doc().unwrap().doc.page_loc(2).unwrap().0;
    let r = s.execute("frame.create", &json!({"spread": sp1, "rect": [72, 500, 400, 520], "content": "text", "text": "Lead\nBody"})).unwrap();
    let from = r["id"].as_u64().unwrap();
    s.execute("text.thread", &json!({"from": from, "rect": [72, 500, 400, 700], "spread": sp3})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let sid = d.item(designcraft_doc::ItemId(from)).unwrap().text_frame().unwrap().story;
    let cs = s.cache.get(&d, sid, None);
    let page = |pos| designcraft_compose::vars::page_of(&d, &cs, pos);
    assert_eq!((page(0), page("Lead\nB".len())), (Some(0), Some(2)), "Lead on page 1, Body on page 3");
    s.execute("text.select", &json!({"story": sid.0, "anchor": "Lead\nBody".len(), "focus": "Lead\nBody".len()})).unwrap();
    sid
}

/// An instance selected in a table cell becomes the value on the page the cell is placed on.
#[test]
fn convert_variable_to_text_in_a_table_cell() {
    let (mut s, ..) = running_heads();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let sid = threaded(&mut s);
    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 0, "text": c.to_string()})).unwrap();
    let table = *s.doc().unwrap().doc.story(sid).unwrap().tables.keys().next().unwrap();
    let cell = designcraft_doc::CellAddr { table, row: 0, col: 0 };
    s.doc_mut().unwrap().selection =
        designcraft_doc::Selection::text(designcraft_doc::TextSel { story: sid, anchor: 0, focus: c.len_utf8(), frame: None, cell: Some(cell) });
    s.execute("variables.convertToText", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.text_story(sid, Some(cell)).unwrap().text, "Epsilon");
}

/// An instance selected in a footnote becomes the value on the page of the note's reference.
#[test]
fn convert_variable_to_text_in_a_footnote() {
    let (mut s, ..) = running_heads();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let sid = threaded(&mut s);
    s.execute("footnote.insert", &json!({"text": c.to_string()})).unwrap();
    let id = s.doc().unwrap().doc.story(sid).unwrap().notes[0].id;
    let note = designcraft_doc::CellAddr::footnote(id);
    let at = s.doc().unwrap().doc.text_story(sid, Some(note)).unwrap().text.find(c).unwrap();
    s.doc_mut().unwrap().selection = designcraft_doc::Selection::text(designcraft_doc::TextSel {
        story: sid,
        anchor: at,
        focus: at + c.len_utf8(),
        frame: None,
        cell: Some(note),
    });
    s.execute("variables.convertToText", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    let text = &d.text_story(sid, Some(note)).unwrap().text;
    assert!(!text.contains(c) && text.ends_with("Epsilon"), "{text:?}");
}

/// Text Variables › Convert to Text turns every instance of the variable into the value on
/// its page, in table cells, footnotes and endnotes on the page of their anchor, and keeps the
/// variable.
#[test]
fn convert_all_instances_to_text() {
    let (mut s, p1, p3) = running_heads();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let sid = threaded(&mut s);
    let at_end = |s: &mut Session| {
        let n = s.doc().unwrap().doc.story(sid).unwrap().len();
        s.execute("text.select", &json!({"story": sid.0, "anchor": n, "focus": n})).unwrap();
    };
    s.execute("footnote.insert", &json!({"text": c.to_string()})).unwrap();
    at_end(&mut s);
    s.execute("endnote.insert", &json!({"text": c.to_string()})).unwrap();
    at_end(&mut s);
    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 0, "text": c.to_string()})).unwrap();
    s.execute("variables.convertAllToText", &json!({"name": "Chapter Head"})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.story(p1).unwrap().text, "Alpha|Alpha");
    assert_eq!(d.story(p3).unwrap().text, "Epsilon|Epsilon");
    let st = d.story(sid).unwrap();
    assert_eq!(st.tables.values().next().unwrap().cells[0].text.text, "Epsilon", "table cell");
    assert!(st.notes[0].text.text.ends_with("Epsilon"), "footnote: {:?}", st.notes[0].text.text);
    assert!(st.endnotes[0].text.text.ends_with("Epsilon"), "endnote: {:?}", st.endnotes[0].text.text);
    assert!(d.variable("Chapter Head").is_some(), "the variable stays defined");
}

/// A caret in a table cell or a footnote after an instance stays after the value Convert to
/// Text writes there, so typing lands after it.
#[test]
fn convert_all_keeps_the_caret_in_a_cell_or_a_footnote() {
    for footnote in [false, true] {
        let (mut s, ..) = running_heads();
        let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
        let sid = threaded(&mut s);
        let text = format!("{c}|");
        let at = if footnote {
            s.execute("footnote.insert", &json!({"text": text})).unwrap();
            designcraft_doc::CellAddr::footnote(s.doc().unwrap().doc.story(sid).unwrap().notes[0].id)
        } else {
            s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
            s.execute("table.setCell", &json!({"row": 0, "col": 0, "text": text})).unwrap();
            let table = *s.doc().unwrap().doc.story(sid).unwrap().tables.keys().next().unwrap();
            designcraft_doc::CellAddr { table, row: 0, col: 0 }
        };
        let n = s.doc().unwrap().doc.text_story(sid, Some(at)).unwrap().text.len();
        s.doc_mut().unwrap().selection =
            designcraft_doc::Selection::text(designcraft_doc::TextSel { story: sid, anchor: n, focus: n, frame: None, cell: Some(at) });
        s.execute("variables.convertAllToText", &json!({"name": "Chapter Head"})).unwrap();
        s.execute("text.insert", &json!({"text": "x"})).unwrap();
        let text = &s.doc().unwrap().doc.text_story(sid, Some(at)).unwrap().text;
        assert!(text.ends_with("Epsilon|x"), "footnote {footnote}: {text:?}");
    }
}

/// #4638: a one-column, 8-row table in a frame threaded from page 1 to page 3, each cell
/// holding an instance of `Chapter Head`; its rows split across the two pages. Returns the
/// story and the table.
fn table_across_pages(s: &mut Session) -> (designcraft_doc::StoryId, u64) {
    table_across_pages_in(s, [72, 400, 400, 440])
}

/// The same table with the page 1 frame given by `rect`.
fn table_across_pages_in(s: &mut Session, rect: [i32; 4]) -> (designcraft_doc::StoryId, u64) {
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let sp1 = s.doc().unwrap().doc.page_loc(0).unwrap().0;
    let sp3 = s.doc().unwrap().doc.page_loc(2).unwrap().0;
    let r = s.execute("frame.create", &json!({"spread": sp1, "rect": rect, "content": "text", "text": ""})).unwrap();
    let from = r["id"].as_u64().unwrap();
    s.execute("text.thread", &json!({"from": from, "rect": [72, 400, 400, 720], "spread": sp3})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let sid = d.item(designcraft_doc::ItemId(from)).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 8, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    for row in 0..8 {
        s.execute("table.setCell", &json!({"story": sid.0, "table": table, "row": row, "col": 0, "text": c.to_string()})).unwrap();
    }
    (sid, table)
}

/// The page `table.layout` places each row on, as `table.layout` reports it (0-based); a
/// repeated row shows on several pages and is left out.
fn row_pages(s: &mut Session, sid: designcraft_doc::StoryId, table: u64) -> std::collections::HashMap<usize, usize> {
    let layout = s.execute("table.layout", &json!({"story": sid.0, "table": table})).unwrap();
    let mut pages = std::collections::HashMap::new();
    for cell in layout["cells"].as_array().unwrap() {
        if cell["repeated"] == false {
            pages.insert(cell["row"].as_u64().unwrap() as usize, cell["page"].as_u64().unwrap() as usize);
        }
    }
    pages
}

/// #4638: Convert All to Text writes each table cell's value for the page the cell is placed
/// on. A row that continues in a frame on a later page shows that page's running header.
#[test]
fn convert_all_uses_the_page_each_table_cell_is_placed_on() {
    let (mut s, ..) = running_heads();
    let (sid, table) = table_across_pages(&mut s);
    let row_page = row_pages(&mut s, sid, table);
    assert!(row_page.values().any(|&p| p == 0) && row_page.values().any(|&p| p == 2), "the table splits across pages: {row_page:?}");
    s.execute("variables.convertAllToText", &json!({"name": "Chapter Head"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let t = d.story(sid).unwrap().tables.get(&table).unwrap();
    for (row, page) in row_page {
        let want = if page == 0 { "Alpha" } else { "Epsilon" };
        assert_eq!(t.cells[row].text.text, want, "row {row} on page {page}");
    }
}

/// #4638: Convert Variable to Text on a cell placed on a later page writes the value that cell
/// shows there (page 3's Epsilon), as Convert All to Text does; it does not use the table
/// anchor's page 1 value.
#[test]
fn convert_variable_to_text_uses_the_page_each_table_cell_is_placed_on() {
    let (mut s, ..) = running_heads();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let (sid, table) = table_across_pages(&mut s);
    let row_page = row_pages(&mut s, sid, table);
    let row = *row_page.iter().find(|&(_, &page)| page == 2).unwrap().0;
    let cell = designcraft_doc::CellAddr { table, row, col: 0 };
    s.doc_mut().unwrap().selection =
        designcraft_doc::Selection::text(designcraft_doc::TextSel { story: sid, anchor: 0, focus: c.len_utf8(), frame: None, cell: Some(cell) });
    s.execute("variables.convertToText", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.text_story(sid, Some(cell)).unwrap().text, "Epsilon", "row {row} on page 3");
    let other = *row_page.iter().find(|&(_, &page)| page == 0).unwrap().0;
    let other = designcraft_doc::CellAddr { table, row: other, col: 0 };
    assert_eq!(d.text_story(sid, Some(other)).unwrap().text, c.to_string(), "a cell on page 1 is not converted");
}

/// #4638 review: the instance selected in the repeated footer copy on page 1 converts to the
/// value that copy shows (page 1's Alpha), not the value of the row's own page (page 3's
/// Epsilon). A table-cell selection whose frame does not hold the cell falls back to the cell's
/// own page, as in `convert_variable_to_text_uses_the_page_each_table_cell_is_placed_on`.
#[test]
fn convert_variable_to_text_uses_the_selected_copy_of_a_repeated_footer_row() {
    let (mut s, ..) = running_heads();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let (sid, table) = table_across_pages_in(&mut s, [72, 300, 400, 420]);
    s.execute("table.options", &json!({"story": sid.0, "table": table, "footerRows": 1, "repeatFooter": true})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let cs = s.cache.get(&d, sid, None);
    let frame = cs
        .frames
        .iter()
        .find(|ft| ft.tables.iter().any(|frag| frag.table == table && frag.cells.iter().any(|cell| cell.row == 7 && cell.repeated)))
        .unwrap()
        .frame;
    let cell = designcraft_doc::CellAddr { table, row: 7, col: 0 };
    s.doc_mut().unwrap().selection = designcraft_doc::Selection::text(designcraft_doc::TextSel {
        story: sid,
        anchor: 0,
        focus: c.len_utf8(),
        frame: Some(frame),
        cell: Some(cell),
    });
    s.execute("variables.convertToText", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.text_story(sid, Some(cell)).unwrap().text, "Alpha", "the page 1 copy");
}

/// #4638: a cell on a later page that holds a nested table shows that page's running header
/// in the nested cells; Convert All to Text writes that value there too.
#[test]
fn convert_all_uses_the_page_a_nested_table_in_a_later_cell_shows() {
    let (mut s, ..) = running_heads();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let (sid, table) = table_across_pages(&mut s);
    let row = 7;
    let nested = s
        .edit(|d, _| {
            let id = d.alloc();
            let mut nested = designcraft_doc::Table::new(id, 1, 1, 0, 0, 60.0);
            nested.cells[0] = designcraft_doc::Cell::with_text(&c.to_string(), Default::default());
            d.story_mut(sid).unwrap().table_mut(table).unwrap().cells[row].text.insert_table(0, nested);
            Ok(id)
        })
        .unwrap();
    assert_eq!(row_pages(&mut s, sid, table).get(&row), Some(&2), "the cell stays on page 3");
    s.execute("variables.convertAllToText", &json!({"name": "Chapter Head"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let st = d.story(sid).unwrap();
    let outer = &st.tables.get(&table).unwrap().cells[row].text;
    assert_eq!(outer.tables.get(&nested).unwrap().cells[0].text.text, "Epsilon");
}

/// #4638: a table in a text frame anchored in a host story on page 3 shows page 3's running
/// header; Convert All to Text writes that value, not page 1's.
#[test]
fn convert_all_uses_the_page_an_anchored_table_frame_is_placed_on() {
    use designcraft_doc::{AnchoredObject, ParaFormat, SpreadRef};
    let (mut s, ..) = running_heads();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    let sid = threaded(&mut s);
    let (anchored, table) = s
        .edit(|d, _| {
            let layer = d.default_layer();
            let (id, story) =
                d.add_text_frame(SpreadRef::Doc(0), designcraft_geom::Rect::new(0.0, 0.0, 120.0, 80.0), layer, "", ParaFormat::default()).unwrap();
            let item = d.item(id).unwrap().clone();
            let st = d.stories.get(&story).unwrap().clone();
            d.remove_item(id).unwrap();
            d.stories.insert(story, st);
            let at = "Lead\n".len();
            d.story_mut(sid).unwrap().insert_object(at, AnchoredObject { item, position: Default::default(), caption_id: None });
            let table = d.alloc();
            let mut t = designcraft_doc::Table::new(table, 1, 1, 0, 0, 60.0);
            t.cells[0] = designcraft_doc::Cell::with_text(&c.to_string(), ParaFormat::default());
            d.story_mut(story).unwrap().insert_table(0, t);
            Ok((story, table))
        })
        .unwrap();
    s.execute("variables.convertAllToText", &json!({"name": "Chapter Head"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let t = d.story(anchored).unwrap().tables.get(&table).unwrap();
    assert_eq!(t.cells[0].text.text, "Epsilon");
}

/// #4638 review: a table in a frame across the spine shows the running header of the page
/// composition sets the frame on (the page under the frame's center), so Convert All to Text
/// writes that value for its cells too, not the value of the page under each cell.
#[test]
fn convert_all_matches_the_page_a_frame_across_the_spine_composes_for() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": true})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    let heading = |s: &mut Session, rect: [f64; 4], text: &str| {
        let r = s.execute("frame.create", &json!({"spread": 1, "rect": rect, "content": "text", "text": text})).unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 1})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
    };
    // Pages 2 and 3 meet at x = 612: "Beta" on the left page, "Epsilon" on the right.
    heading(&mut s, [72.0, 20.0, 400.0, 60.0], "Beta");
    heading(&mut s, [684.0, 20.0, 1000.0, 60.0], "Epsilon");
    s.execute("variables.define", &json!({"name": "Chapter Head", "type": "runningHeader", "style": "Heading"})).unwrap();
    let c = var_char(s.doc().unwrap().doc.variable("Chapter Head").unwrap()).unwrap();
    // The frame's center is on page 3 (right), the narrow table on page 2 (left).
    let f = s.execute("frame.create", &json!({"spread": 1, "rect": [400, 72, 900, 400], "content": "text", "text": ""})).unwrap();
    let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setColumnWidth", &json!({"cols": [0, 1], "width": 50})).unwrap();
    for row in 0..2 {
        for col in 0..2 {
            s.execute("table.setCell", &json!({"story": sid.0, "table": table, "row": row, "col": col, "text": c.to_string()})).unwrap();
        }
    }
    let layout = s.execute("table.layout", &json!({"story": sid.0, "table": table})).unwrap();
    assert!(layout["cells"].as_array().unwrap().iter().all(|cell| cell["page"] == 1), "{layout}");
    s.execute("variables.convertAllToText", &json!({"name": "Chapter Head"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let t = d.story(sid).unwrap().tables.get(&table).unwrap();
    for cell in &t.cells {
        assert_eq!(cell.text.text, "Epsilon", "the frame's page, not the cell's");
    }
}

/// #4638 review: a footer row that repeats shows the same cell on page 1 and page 3, but the
/// cell text holds one value: the value for the page the row is set on in its own right (the
/// last fragment, page 3's Epsilon), not the repeated copy on page 1 (Alpha).
#[test]
fn convert_all_uses_the_page_a_repeated_footer_row_is_set_on() {
    let (mut s, ..) = running_heads();
    // A taller page 1 frame holds body rows beside the repeated footer row.
    let (sid, table) = table_across_pages_in(&mut s, [72, 300, 400, 420]);
    s.execute("table.options", &json!({"story": sid.0, "table": table, "footerRows": 1, "repeatFooter": true})).unwrap();
    let layout = s.execute("table.layout", &json!({"story": sid.0, "table": table})).unwrap();
    let repeated: Vec<_> = layout["cells"].as_array().unwrap().iter().filter(|c| c["row"] == 7 && c["repeated"] == true).collect();
    assert!(!repeated.is_empty(), "the footer row repeats on page 1: {layout}");
    assert_eq!(row_pages(&mut s, sid, table).get(&7), Some(&2), "the footer row is set on page 3");
    s.execute("variables.convertAllToText", &json!({"name": "Chapter Head"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let t = d.story(sid).unwrap().tables.get(&table).unwrap();
    assert_eq!(t.cells[7].text.text, "Epsilon");
    assert_eq!(t.cells[0].text.text, "Alpha", "a row on page 1");
}

/// #4638 review: a cell merged under an owner is not placed and shows nothing; its stored
/// value takes the owner's page (page 3's Epsilon), not the table anchor's page 1 value.
#[test]
fn convert_all_uses_the_owners_page_for_a_cell_merged_under_it() {
    let (mut s, ..) = running_heads();
    let (sid, table) = table_across_pages(&mut s);
    s.edit(|d, _| {
        let t = d.story_mut(sid).unwrap().table_mut(table).unwrap();
        t.cells[6].row_span = 2;
        Ok(())
    })
    .unwrap();
    assert_eq!(row_pages(&mut s, sid, table).get(&6), Some(&2), "the merged cell starts on page 3");
    s.execute("variables.convertAllToText", &json!({"name": "Chapter Head"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let t = d.story(sid).unwrap().tables.get(&table).unwrap();
    assert_eq!(t.cells[6].text.text, "Epsilon", "the owner cell");
    assert_eq!(t.cells[7].text.text, "Epsilon", "the cell merged under it");
}

/// Deleting a variable flattens its instances in table cells too and moves the instances of
/// later variables down, so cells keep showing the same text.
#[test]
fn delete_variable_reaches_table_cells() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "A", "type": "custom", "text": "Alpha"})).unwrap();
    let b = s.execute("variables.define", &json!({"name": "B", "type": "custom", "text": "Beta"})).unwrap()["index"].as_u64().unwrap() as usize;
    let a = s.doc().unwrap().doc.variable("A").unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": ""})).unwrap();
    let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
    let text = format!("{}|{}", var_char(a).unwrap(), var_char(b).unwrap());
    s.execute("table.setCell", &json!({"row": 0, "col": 0, "text": text})).unwrap();
    s.execute("variables.delete", &json!({"name": "A"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let t = d.story(sid).unwrap().tables.values().next().unwrap();
    let nb = d.variable("B").unwrap();
    assert_eq!(t.cells[0].text.text, format!("Alpha|{}", var_char(nb).unwrap()));
}

/// A custom variable whose text holds its own instance marker: deleting it puts that text in
/// once per instance, without the value's own marker, and ends (the text put in isn't searched
/// for instances again).
#[test]
fn delete_variable_whose_value_holds_its_marker_ends() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "A", "type": "custom", "text": "a"})).unwrap();
    let a = s.doc().unwrap().doc.variable("A").unwrap();
    let marker = var_char(a).unwrap();
    s.execute("variables.define", &json!({"name": "A", "type": "custom", "text": format!("<{marker}>")})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": format!("x{marker}y{marker}z")})).unwrap();
    let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    // A link on the last "z": its range follows the text put in (without the marker).
    let z = format!("x{marker}y{marker}").len();
    s.execute("text.select", &json!({"story": sid.0, "anchor": z, "focus": z + 1})).unwrap();
    s.execute("hyperlink.create", &json!({"url": "https://example.org"})).unwrap();
    s.execute("variables.delete", &json!({"name": "A"})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.stories.values().next().unwrap().text, "x<>y<>z");
    let designcraft_doc::HyperlinkSource::Text { start, end, .. } = &d.hyperlinks[0].source else { panic!("a text link") };
    assert_eq!((*start, *end), (6, 7));
}

/// Deleting a variable flattens its instances in footnotes and endnotes too and moves the
/// instances of later variables down.
#[test]
fn delete_variable_reaches_notes() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "A", "type": "custom", "text": "Alpha"})).unwrap();
    let b = s.execute("variables.define", &json!({"name": "B", "type": "custom", "text": "Beta"})).unwrap()["index"].as_u64().unwrap() as usize;
    let a = s.doc().unwrap().doc.variable("A").unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "x"})).unwrap();
    let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    let text = format!("{}|{}", var_char(a).unwrap(), var_char(b).unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 1, "focus": 1})).unwrap();
    s.execute("footnote.insert", &json!({"text": text})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("endnote.insert", &json!({"text": text})).unwrap();
    s.execute("variables.delete", &json!({"name": "A"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let st = d.story(sid).unwrap();
    let want = format!("Alpha|{}", var_char(d.variable("B").unwrap()).unwrap());
    assert_eq!(st.notes[0].text.text, want);
    assert_eq!(st.endnotes[0].text.text, want);
}

#[test]
fn running_header_on_parent_page_follows_headings() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 3, "facingPages": false})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    // Headings on pages 1 and 3 (page 2 carries page 1's).
    for (page, text) in [(0, "Alpha"), (2, "Epsilon")] {
        let sp = s.doc().unwrap().doc.page_loc(page).unwrap().0;
        let r = s.execute("frame.create", &json!({"spread": sp, "rect": [72, 200, 400, 260], "content": "text", "text": text})).unwrap();
        let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 1})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
    }
    s.execute("variables.define", &json!({"name": "Chapter Head", "type": "runningHeader", "style": "Heading"})).unwrap();
    s.execute("variables.define", &json!({"name": "Total", "type": "custom", "text": "of "})).unwrap();
    // A header frame on the parent with "<running header> · <page> / <last page>".
    let r = s
        .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 30, 500, 60], "content": "text", "text": ""}))
        .unwrap();
    let fid = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
    let sid = s.doc().unwrap().doc.item(fid).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("variables.insert", &json!({"name": "Chapter Head"})).unwrap();
    s.execute("text.insert", &json!({"text": " · "})).unwrap();
    s.execute("variables.insert", &json!({"name": "Last Page Number"})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    assert!(matches!(d.find(fid).unwrap().spread, designcraft_doc::SpreadRef::Parent(0)));
    // Visible glyphs of the header composed for each page: "Alpha · 3" vs "Epsilon · 3".
    let shown = |page: usize| -> usize {
        let cs = s.cache.get(&d, sid, Some(page));
        cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum()
    };
    let (p1, p2, p3) = (shown(0), shown(1), shown(2));
    assert_eq!(p1, p2, "page 2 carries page 1's header");
    assert_eq!(p3, p1 + 2, "Epsilon is two letters longer than Alpha");
    let idx = s.cache.running_index(&d);
    assert_eq!(idx.value("Heading", false, Default::default(), 0), "Alpha");
    assert_eq!(idx.value("Heading", false, Default::default(), 1), "Alpha");
    assert_eq!(idx.value("Heading", false, Default::default(), 2), "Epsilon");
    let list = s.execute("variables.list", &json!({})).unwrap();
    assert!(list.as_array().unwrap().iter().any(|v| v["name"] == "Last Page Number" && v["value"] == "3"));
    // On the parent page itself the header shows which variable it holds, not a blank. Text with
    // no page that isn't on a parent shows the variable's text before and after, as before.
    let head = d.variable("Chapter Head").unwrap();
    assert_eq!(crate::compose::vars::values_shown(&d, None, true, Some(&idx))[head], "<Chapter Head>");
    assert_eq!(crate::compose::vars::values_shown(&d, None, false, Some(&idx))[head], "");
    assert_eq!(crate::compose::vars::values(&d, None, Some(&idx))[head], "", "values() is the no-parent case");
    assert_eq!(crate::compose::vars::values_shown(&d, Some(2), true, Some(&idx))[head], "Epsilon", "composed for a page: its entry");
    assert!(shown_on_parent(&s, &d, sid) > p1, "the parent shows <Chapter Head>, longer than Alpha");
    // Deleting a variable flattens its instances to text.
    s.execute("variables.delete", &json!({"name": "Last Page Number"})).unwrap();
    assert!(s.doc().unwrap().doc.story(sid).unwrap().text.ends_with(" · 3"));
}

/// A running header reads a page in text order: in a two-column frame the right column's
/// headings come after the left column's, even when they sit higher on the page. (The first
/// and last were picked by height, so a dictionary page's header named its left column's last
/// entry, which sits lowest, instead of the right column's.)
#[test]
fn running_header_reads_columns_in_text_order() {
    use designcraft_doc::story::COLUMN_BREAK;
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    // Left column: a line, Alpha, a line, Beta (low). Right column: Gamma (at the top), a line.
    let text = format!("x\nAlpha\nx\nBeta{COLUMN_BREAK}\nGamma\ny");
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 472, 400], "content": "text", "text": text})).unwrap();
    s.execute("object.textFrameOptions", &json!({"ids": [r["id"]], "columns": 2, "gutter": 20})).unwrap();
    let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    for word in ["Alpha", "Beta", "Gamma"] {
        let at = text.find(word).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at + word.len()})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
    }
    s.execute("variables.define", &json!({"name": "Entry", "type": "runningHeader", "style": "Heading"})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let cs = s.cache.get(&d, sid, None);
    let y = |word: &str| crate::compose::caret(&cs, text.find(word).unwrap()).unwrap().2;
    assert!(y("Gamma") < y("Beta") && y("Gamma") < y("Alpha"), "Gamma heads the right column, above the left column's headings");
    let idx = s.cache.running_index(&d);
    assert_eq!(idx.value("Heading", false, designcraft_doc::vars::Use::FirstOnPage, 0), "Alpha");
    assert_eq!(idx.value("Heading", false, designcraft_doc::vars::Use::LastOnPage, 0), "Gamma");
}
/// Stories on one page are ordered by where each one's text starts there: a story whose first
/// heading sits low in its first column comes after another story's heading above it, even
/// though its later column starts higher still.
#[test]
fn running_header_orders_stories_by_their_first_heading() {
    use designcraft_doc::story::COLUMN_BREAK;
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    // Story A, two columns: filler, then Alpha low in column 1; Gamma at the top of column 2.
    let a_text = format!("{}Alpha{COLUMN_BREAK}\nGamma\ny", "x\n".repeat(8));
    let a = s.execute("frame.create", &json!({"rect": [72, 72, 300, 400], "content": "text", "text": a_text})).unwrap();
    s.execute("object.textFrameOptions", &json!({"ids": [a["id"]], "columns": 2, "gutter": 12})).unwrap();
    // Story B beside it: Beta between Gamma's height and Alpha's.
    let b_text = "Beta".to_string();
    let b = s.execute("frame.create", &json!({"rect": [320, 120, 560, 160], "content": "text", "text": b_text})).unwrap();
    let story =
        |s: &Session, id: &Value| s.doc().unwrap().doc.item(designcraft_doc::ItemId(id.as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    let (sa, sb) = (story(&s, &a["id"]), story(&s, &b["id"]));
    for (sid, text, word) in [(sa, &a_text, "Alpha"), (sa, &a_text, "Gamma"), (sb, &b_text, "Beta")] {
        let at = text.find(word).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at + word.len()})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
    }
    s.execute("variables.define", &json!({"name": "Entry", "type": "runningHeader", "style": "Heading"})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let y = |sid, text: &str, word: &str| {
        let cs = s.cache.get(&d, sid, None);
        let (fi, _, b, ..) = crate::compose::caret(&cs, text.find(word).unwrap()).unwrap();
        d.item(cs.frames[fi].frame).unwrap().bounds().y0 + b
    };
    let (ya, yg, yb) = (y(sa, &a_text, "Alpha"), y(sa, &a_text, "Gamma"), y(sb, &b_text, "Beta"));
    assert!(yg < yb && yb < ya, "Gamma {yg} above Beta {yb} above Alpha {ya}");
    let idx = s.cache.running_index(&d);
    assert_eq!(idx.value("Heading", false, designcraft_doc::vars::Use::FirstOnPage, 0), "Beta");
    assert_eq!(idx.value("Heading", false, designcraft_doc::vars::Use::LastOnPage, 0), "Gamma");
}

/// #2093: a Custom variable whose text arrives as a number (the dialog types a typed `2026` as
/// one) shows those digits; it showed nothing at all before.
#[test]
fn a_custom_variable_defined_with_a_number_shows_its_digits() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "Year", "type": "custom", "text": 2026})).unwrap();
    s.execute("variables.define", &json!({"name": "Half", "type": "custom", "text": 0.5})).unwrap();
    s.execute("variables.define", &json!({"name": "Word", "type": "custom", "text": "year"})).unwrap();
    s.execute("variables.define", &json!({"name": "Flag", "type": "custom", "text": true})).unwrap();
    // Anything else is refused, and a variable of that name keeps its text; no text is empty text.
    assert!(s.execute("variables.define", &json!({"name": "Year", "type": "custom", "text": {"y": 2026}})).is_err());
    assert!(s.execute("variables.define", &json!({"name": "Year", "type": "custom", "text": [2026]})).is_err());
    s.execute("variables.define", &json!({"name": "Blank", "type": "custom"})).unwrap();
    let list = s.execute("variables.list", &json!({})).unwrap();
    let value = |name: &str| list.as_array().unwrap().iter().find(|v| v["name"] == name).unwrap()["value"].as_str().unwrap().to_string();
    assert_eq!((value("Year"), value("Half"), value("Word")), ("2026".to_string(), "0.5".to_string(), "year".to_string()));
    assert_eq!((value("Flag"), value("Blank")), ("true".to_string(), String::new()));
    // Inserted into a story, the instance composes as four digits.
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": ""})).unwrap();
    let sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("variables.insert", &json!({"name": "Year"})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    assert_eq!(shown_on_parent(&s, &d, sid), 4, "2026 shows");
}

/// #3258: saving under a new name updates the `File Name` text variable (and its cached
/// composition) on both document pages and parent pages, keeps it across undo, leaves it alone
/// when Save As fails, and picks up a renamed file on open.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn file_name_variable_updates_on_save_as_including_parent_pages() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    assert_eq!(s.doc().unwrap().doc.title, "Untitled-1");

    let parent_frame = s
        .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [72, 30, 500, 60], "content": "text", "text": ""}))
        .unwrap();
    let parent_sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(parent_frame["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": parent_sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("variables.insert", &json!({"name": "File Name"})).unwrap();

    let doc_frame = s.execute("frame.create", &json!({"rect": [72, 100, 500, 140], "content": "text", "text": ""})).unwrap();
    let doc_sid = s.doc().unwrap().doc.item(designcraft_doc::ItemId(doc_frame["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    s.execute("text.select", &json!({"story": doc_sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("variables.insert", &json!({"name": "File Name"})).unwrap();

    let visible_glyphs = |s: &Session, sid, page: Option<usize>| -> usize {
        let d = s.doc().unwrap().doc.clone();
        let cs = s.cache.get(&d, sid, page);
        cs.frames.iter().flat_map(|f| f.lines.iter()).map(|l| l.glyphs.iter().filter(|g| g.visible && g.adv > 0.0).count()).sum()
    };
    let listed = |s: &mut Session| -> String {
        let list = s.execute("variables.list", &json!({})).unwrap();
        list.as_array().unwrap().iter().find(|v| v["name"] == "File Name").unwrap()["value"].as_str().unwrap().to_string()
    };

    // Warm the composition cache before Save As on document, parent-on-page, and parent spread.
    assert_eq!(listed(&mut s), "Untitled-1");
    assert_eq!(visible_glyphs(&s, doc_sid, None), "Untitled-1".len());
    assert_eq!(visible_glyphs(&s, parent_sid, Some(0)), "Untitled-1".len());
    assert_eq!(visible_glyphs(&s, parent_sid, None), "Untitled-1".len());

    // Save As updates the title, bumps revision, and invalidates cached compositions.
    let rev_before = s.doc().unwrap().revision;
    let saved_path = dir.path().join("CatalogEdition.designcraft");
    s.execute("file.saveAs", &json!({"path": saved_path.to_string_lossy()})).unwrap();
    assert_eq!(s.doc().unwrap().doc.title, "CatalogEdition");
    assert!(!s.doc().unwrap().is_dirty());
    assert_ne!(s.doc().unwrap().revision, rev_before, "canvas and thumbnails must redraw");
    assert_eq!(listed(&mut s), "CatalogEdition");
    assert_eq!(visible_glyphs(&s, doc_sid, None), "CatalogEdition".len());
    assert_eq!(visible_glyphs(&s, parent_sid, Some(0)), "CatalogEdition".len());
    assert_eq!(visible_glyphs(&s, parent_sid, None), "CatalogEdition".len());

    // A failed Save As leaves the current title and File Name variable intact.
    let missing = dir.path().join("missing/Other.designcraft");
    assert!(s.execute("file.saveAs", &json!({"path": missing.to_string_lossy()})).is_err());
    assert_eq!(s.doc().unwrap().doc.title, "CatalogEdition");
    assert_eq!(listed(&mut s), "CatalogEdition");

    // Save As under another name (including .idml) updates it again.
    let idml_path = dir.path().join("Issue.idml");
    s.execute("file.saveAs", &json!({"path": idml_path.to_string_lossy()})).unwrap();
    assert_eq!(s.doc().unwrap().doc.title, "Issue");
    assert_eq!(listed(&mut s), "Issue");
    assert_eq!(visible_glyphs(&s, doc_sid, None), "Issue".len());
    assert_eq!(visible_glyphs(&s, parent_sid, Some(0)), "Issue".len());

    // Undoing an edit made before Save As keeps the saved file name instead of reverting to Untitled-1.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.title, "Issue");
    assert_eq!(listed(&mut s), "Issue");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.title, "Issue");

    // Reopening a file renamed on disk reflects its current file name.
    let renamed = dir.path().join("RenamedBook.designcraft");
    std::fs::rename(&saved_path, &renamed).unwrap();
    let mut reopened = Session::new();
    reopened.execute("file.open", &json!({"path": renamed.to_string_lossy()})).unwrap();
    assert_eq!(reopened.doc().unwrap().doc.title, "RenamedBook");
    assert_eq!(listed(&mut reopened), "RenamedBook");
}
