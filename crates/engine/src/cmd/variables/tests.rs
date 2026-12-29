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

#[test]
fn deleting_a_variable_with_forward_delete_clears_its_visual_caret_side() {
    use designcraft_doc::TextVariableSide;

    let (mut s, p1, _) = running_heads();
    s.execute("text.select", &json!({"story": p1.0, "anchor": 0, "focus": 0})).unwrap();
    let selection = &mut s.doc_mut().unwrap().selection;
    let caret = selection.text.unwrap();
    selection.text_variable_caret = Some((caret, TextVariableSide::Before));
    assert_eq!(selection.text_variable_side(), Some(TextVariableSide::Before));

    s.execute("text.delete", &json!({"forward": true})).unwrap();

    let state = s.doc().unwrap();
    assert_eq!(state.selection.text, Some(caret));
    assert_eq!(state.selection.text_variable_caret, None);
    assert!(state.doc.story(p1).unwrap().text.starts_with('|'));
}

fn adjacent_variables() -> (Session, String) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    // Each value starts left-to-right and ends right-to-left, so the shared byte has two visual stops.
    s.execute("variables.define", &json!({"name": "Tag", "type": "custom", "text": "xאב"})).unwrap();
    let marker = var_char(s.doc().unwrap().doc.variable("Tag").unwrap()).unwrap();
    (s, format!("{marker}{marker}"))
}

fn click_before_variables(s: &mut Session, frame: &Value) -> designcraft_doc::TextSel {
    let d = &s.doc().unwrap().doc;
    let item = d.item(designcraft_doc::ItemId(frame.as_u64().unwrap())).unwrap();
    let cs = s.cache.get(d, item.text_frame().unwrap().story, None);
    let line = &cs.frames[0].lines[0];
    let glyph = line.glyphs.iter().find(|g| g.text_variable).unwrap();
    let p = d.text_xf(item) * designcraft_geom::Point::new(glyph.x + glyph.adv * 0.1, line.baseline);
    s.execute("text.placeCaret", &json!({"frame": frame, "point": [p.x, p.y]})).unwrap();
    let sel = &s.doc().unwrap().selection;
    assert_eq!(sel.text_variable_side(), Some(designcraft_doc::TextVariableSide::Before));
    sel.text.unwrap()
}

// Shortening the prefix by one marker puts the original caret between the two variables.
// Reusing the side picked before the first one would snap it to the start of the second.
fn check_caret_between_variables(s: &Session, caret: designcraft_doc::TextSel, expected: &str) {
    let st = s.doc().unwrap();
    assert_eq!(st.doc.story(caret.story).unwrap().text, expected);
    assert_eq!(st.selection.text, Some(caret));
    let cs = s.cache.get(&st.doc, caret.story, None);
    let x = |side| crate::compose::caret_with_variable_side(&cs, caret.focus, side).unwrap().1;
    assert!((x(None) - x(Some(designcraft_doc::TextVariableSide::Before))).abs() > 0.01);
    assert_eq!(x(st.selection.text_variable_side()), x(None));
    assert_eq!(st.selection.text_variable_caret, None);
}

#[test]
fn a_record_preview_clears_the_variable_side_when_the_marker_moves() {
    let (mut s, markers) = adjacent_variables();
    let text = format!("<<Name>>{markers}");
    let f = s.execute("frame.create", &json!({"rect": [72, 72, 400, 140], "content": "text", "text": text})).unwrap();
    let bytes = crate::cmd::base64_encode(b"Name\nAlice\n");
    s.execute("data.source.select", &json!({"name": "people.csv", "bytes": bytes})).unwrap();
    let caret = click_before_variables(&mut s, &f["id"]);

    s.execute("data.preview", &json!({"record": 1})).unwrap();

    check_caret_between_variables(&s, caret, &format!("Alice{markers}"));
    s.execute("data.preview.stop", &json!({})).unwrap();
    let st = s.doc().unwrap();
    assert_eq!(st.doc.story(caret.story).unwrap().text, text);
    assert_eq!(st.selection.text, Some(caret));
    assert_eq!(st.selection.text_variable_caret, None);
}

fn change_caption_source(gesture: bool) {
    let (mut s, markers) = adjacent_variables();
    let source = s.execute("frame.create", &json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].clone();
    s.execute("object.altText", &json!({"ids": [source], "text": "Alice"})).unwrap();
    let template = format!("{{altText}}{markers}");
    let caption = s.execute("object.caption", &json!({"ids": [source], "text": template, "live": true})).unwrap();
    let caret = click_before_variables(&mut s, &caption["ids"][0]);
    let original = s.doc().unwrap().selection.clone();

    let params = json!({"ids": [source], "text": "Al"});
    if gesture {
        // Cancelling an edit that removed the first marker restores its side too.
        s.begin_interaction("Typing").unwrap();
        s.preview("text.delete", json!({"forward": true})).unwrap();
        assert_eq!(s.doc().unwrap().selection.text_variable_caret, None);
        s.cancel_interaction();
        assert_eq!(s.doc().unwrap().selection, original);

        s.begin_interaction("Alt Text").unwrap();
        s.preview("object.altText", params).unwrap();
        // The caption text stays put until commit.
        assert_eq!(s.doc().unwrap().selection.text_variable_side(), Some(designcraft_doc::TextVariableSide::Before));
        s.commit_interaction().unwrap();
    } else {
        s.execute("object.altText", &params).unwrap();
    }

    let updated = format!("Al{markers}");
    check_caret_between_variables(&s, caret, &updated);
    s.execute("edit.undo", &json!({})).unwrap();
    let st = s.doc().unwrap();
    assert_eq!(st.doc.story(caret.story).unwrap().text, format!("Alice{markers}"));
    assert_eq!(st.selection, original);
    s.execute("edit.redo", &json!({})).unwrap();
    check_caret_between_variables(&s, caret, &updated);
}

#[test]
fn a_live_caption_clears_the_variable_side_when_the_marker_moves() {
    change_caption_source(false);
}

#[test]
fn committing_a_caption_change_clears_the_variable_side_when_the_marker_moves() {
    change_caption_source(true);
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

/// An instance selected in a table cell becomes the value on the page of the table's anchor.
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

/// Every instance in the active document's stories, their cells and notes, as `name=value` of the
/// variable it shows, sorted.
fn instances(s: &Session) -> Vec<String> {
    let d = &s.doc().unwrap().doc;
    let mut out = Vec::new();
    for st in d.stories.values() {
        st.as_ref().clone().for_each_text_mut(&mut |t| {
            for i in t.text.chars().filter_map(designcraft_doc::vars::var_index) {
                let name = d.text_variables.get(i).map_or("?", |v| v.name.as_str());
                out.push(format!("{name}={}", d.variable_value(i, None).unwrap_or_default()));
            }
        });
    }
    out.sort();
    out
}

fn define(s: &mut Session, name: &str, text: &str) {
    s.execute("variables.define", &json!({"name": name, "type": "custom", "text": text})).unwrap();
}

/// Text that goes into another document shows the variables it showed: the ones of the same name
/// and type there, else its own, however it gets there. Definition and text are one Undo step.
#[test]
fn copied_text_keeps_its_variables_in_another_document() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let names: Vec<String> = s.doc().unwrap().doc.text_variables.iter().map(|v| v.name.clone()).collect();
    // At different indices in the two documents, and more variables in the source.
    for name in &names {
        s.execute("variables.delete", &json!({"name": name})).unwrap();
    }
    for (name, text) in [("Own", "from A"), ("Shared", "A's"), ("Clash", "text"), ("Unused", "no")] {
        define(&mut s, name, text);
    }
    let source = s.doc().unwrap().doc.clone();
    let marker = |name: &str| var_char(source.variable(name).unwrap()).unwrap();
    let text = format!("{}{}{}{}", marker("Shared"), marker("Own"), marker("Clash"), marker("Own"));
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": text})).unwrap();
    let (frame, story) = (r["id"].clone(), r["story"].clone());
    let r = s.execute("frame.create", &json!({"rect": [72, 220, 300, 400], "content": "text"})).unwrap();
    let grid = r["story"].clone();
    s.execute("text.select", &json!({"story": grid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].clone();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "text": text})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [320, 72, 500, 200], "content": "text", "text": "Host"})).unwrap();
    let host = r["story"].clone();
    let r = s.execute("frame.create", &json!({"rect": [320, 220, 500, 300], "content": "text", "text": text})).unwrap();
    s.execute("anchored.insert", &json!({"ids": [r["id"]], "story": host, "pos": 0})).unwrap();
    let mark = designcraft_doc::OBJECT_MARK.len_utf8();
    let cell = json!({"table": table, "rows": [0, 0], "cols": [0, 0]});
    let cases = [
        ("story text", "text.select", json!({"story": story, "anchor": 0, "focus": text.len()}), "edit.paste", 1),
        ("story text, no caret", "text.select", json!({"story": story, "anchor": 0, "focus": text.len()}), "edit.paste", 1),
        ("cells over cells", "table.select", cell.clone(), "edit.paste", 1),
        ("cells at a caret", "table.select", cell, "edit.paste", 1),
        ("rows", "table.select", json!({"table": table, "rows": [0, 0], "cols": [0, 1]}), "table.pasteAfter", 1),
        ("an anchored frame", "text.select", json!({"story": host, "anchor": 0, "focus": mark}), "edit.paste", 1),
        ("an object", "selection.set", json!({"ids": [frame]}), "edit.paste", 1),
        ("an object into text", "selection.set", json!({"ids": [frame]}), "edit.paste", 1),
        ("a page", "edit.deselectAll", json!({}), "layout.pages.copyFromDocument", 3),
    ];
    for (case, select, params, paste, times) in cases {
        s.set_active(0);
        s.execute(select, &params).unwrap_or_else(|e| panic!("{case}: {e}"));
        // The system clipboard's text, which pastes the copy with no insertion point.
        let copied = if times == 1 { s.execute("edit.copy", &json!({})).unwrap()["text"].clone() } else { json!(null) };
        s.execute("file.new", &json!({})).unwrap();
        define(&mut s, "Shared", "B's");
        s.execute("variables.define", &json!({"name": "Clash", "type": "chapterNumber"})).unwrap();
        if !matches!(case, "story text, no caret" | "an object" | "a page") {
            let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 400], "content": "text"})).unwrap();
            s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
            if matches!(case, "cells over cells" | "rows") {
                s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
                s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
            }
        }
        let before = s.doc().unwrap().doc.clone();
        let p = match (times, copied) {
            (3, _) => json!({"document": 0, "pages": [0]}),
            (_, text) if paste == "edit.paste" && text.is_string() => json!({"text": text}),
            _ => json!({}),
        };
        s.execute(paste, &p).unwrap_or_else(|e| panic!("{case}: {e}"));
        let mut want = ["Clash 2=text", "Own=from A", "Own=from A", "Shared=B's"].repeat(times);
        want.sort_unstable();
        assert_eq!(instances(&s), want, "{case}");
        let count = s.doc().unwrap().doc.text_variables.len();
        assert_eq!(count, before.text_variables.len() + 2, "{case}: only what the text shows comes along");
        s.doc().unwrap().doc.check().unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        let undone = &s.doc().unwrap().doc;
        assert_eq!((&undone.text_variables, &undone.stories), (&before.text_variables, &before.stories), "{case}: undone");
        s.execute("edit.redo", &json!({})).unwrap();
        // Again: the definitions that came along are there now.
        s.execute(paste, &p).unwrap();
        assert_eq!(s.doc().unwrap().doc.text_variables.len(), count, "{case}: pasted twice");
        s.execute("file.close", &json!({})).unwrap();
    }
}

/// A copy outlives the deletion of its variable, changes nothing where the variable is at home,
/// and is refused by a document with no room for its variable.
#[test]
fn copied_variables_after_a_delete_at_home_and_in_a_full_document() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    define(&mut s, "Own", "from A");
    let c = var_char(s.doc().unwrap().doc.variable("Own").unwrap()).unwrap().to_string();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": c})).unwrap();
    s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": c.len()})).unwrap();
    let copied = json!({"text": s.execute("edit.copy", &json!({})).unwrap()["text"]});
    s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
    let variables = s.doc().unwrap().doc.text_variables.clone();
    s.execute("edit.paste", &copied).unwrap();
    assert_eq!(s.doc().unwrap().doc.text_variables, variables, "the same document");
    assert_eq!(instances(&s), ["Own=from A", "Own=from A"]);
    s.execute("variables.delete", &json!({"name": "Own"})).unwrap();

    s.execute("file.new", &json!({})).unwrap();
    s.execute("edit.paste", &copied).unwrap();
    assert_eq!(instances(&s), ["Own=from A"], "deleted at home since");

    s.execute("file.new", &json!({})).unwrap();
    let free = designcraft_doc::vars::VAR_MAX - s.doc().unwrap().doc.text_variables.len();
    for i in 0..free {
        define(&mut s, &format!("V{i}"), "v");
    }
    let before = s.doc().unwrap().doc.clone();
    let refused = s.execute("edit.paste", &copied).unwrap_err().to_string();
    assert!(refused.contains("Own"), "{refused}");
    assert_eq!(*s.doc().unwrap().doc, *before, "nothing was pasted");
}

/// Variables whose names differ by a number keep their own values where another type has one or
/// both names, whichever was defined first, and the document pasted into stays as it is.
#[test]
fn copied_variables_with_numbered_names_keep_their_values() {
    let values = [("A", "one"), ("A 2", "two"), ("A 3", "three")];
    for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2]] {
        for clash in [vec![], vec!["A"], vec!["A 2"], vec!["A", "A 2"], vec!["A", "A 2", "A 3"]] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            for i in order {
                define(&mut s, values[i].0, values[i].1);
            }
            let d = s.doc().unwrap().doc.clone();
            let text: String = values.iter().map(|(name, _)| var_char(d.variable(name).unwrap()).unwrap()).collect();
            let r = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": text})).unwrap();
            s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": text.len()})).unwrap();
            let copied = json!({"text": s.execute("edit.copy", &json!({})).unwrap()["text"]});
            s.execute("file.new", &json!({})).unwrap();
            for name in &clash {
                s.execute("variables.define", &json!({"name": name, "type": "chapterNumber"})).unwrap();
            }
            let before = s.doc().unwrap().doc.clone();
            let shown = |s: &Session| {
                let mut v: Vec<String> = instances(s).iter().map(|x| x.split_once('=').unwrap().1.to_string()).collect();
                v.sort();
                v
            };
            let case = format!("defined {order:?}, taken {clash:?}");
            s.execute("edit.paste", &copied).unwrap();
            assert_eq!(shown(&s), ["one", "three", "two"], "{case}");
            let after = s.doc().unwrap().doc.text_variables.clone();
            assert_eq!(after.len(), before.text_variables.len() + 3, "{case}");
            assert_eq!(after[..before.text_variables.len()], before.text_variables[..], "{case}");
            let mut names: Vec<&str> = after.iter().map(|v| v.name.as_str()).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), after.len(), "{case}: every name once");
            for (name, value) in values.iter().filter(|(name, _)| !clash.contains(name)) {
                let v = &after[s.doc().unwrap().doc.variable(name).unwrap()];
                assert_eq!(v.kind, VarKind::Custom { text: (*value).into() }, "{case}: {name} keeps its name");
            }
            s.execute("edit.paste", &copied).unwrap();
            assert_eq!(s.doc().unwrap().doc.text_variables, after, "{case}: pasted twice");
            assert_eq!(shown(&s), ["one", "one", "three", "three", "two", "two"], "{case}: pasted twice");
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("edit.undo", &json!({})).unwrap();
            let undone = &s.doc().unwrap().doc;
            assert_eq!((&undone.text_variables, &undone.stories), (&before.text_variables, &before.stories), "{case}: undone");
        }
    }
}
