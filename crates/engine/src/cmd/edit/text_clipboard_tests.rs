use super::*;

fn frame(s: &mut Session, text: &str) -> designcraft_doc::StoryId {
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": text})).unwrap();
    s.doc().unwrap().doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story
}

#[test]
fn paste_text_with_no_insertion_point_makes_a_text_frame() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let items = |s: &Session| s.doc().unwrap().doc.spreads[0].items.len();
    // Text from another app, nothing copied here: a new, selected text frame.
    let r = s.execute("edit.paste", &json!({"text": "From elsewhere\r\nSecond line"})).unwrap();
    let id = ItemId(r["id"].as_u64().unwrap());
    let d = s.doc().unwrap();
    assert_eq!(d.selection.items, vec![id]);
    assert!(d.selection.text.is_none(), "selected as an object");
    let it = d.doc.item(id).unwrap();
    assert_eq!(d.doc.story(it.text_frame().unwrap().story).unwrap().text, "From elsewhere\nSecond line");
    let page = &d.doc.spreads[0].pages[0];
    let (b, m) = (it.bounds(), page.margin_rect());
    assert!((b.width() - page.column_rects()[0].width()).abs() < 1e-6, "{b:?}");
    assert!(b.height() < m.height() / 2.0, "fits two lines: {b:?}");
    assert!((b.center().y - m.center().y).abs() < 1e-6, "{b:?}");
    assert!(!s.cache.get(&d.doc, it.text_frame().unwrap().story, None).is_overset());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(items(&s), 0, "one undo removes it");
    // Centred on `at`; hostile numbers are clamped.
    let r = s.execute("edit.paste", &json!({"text": "Here", "at": [200.0, 300.0]})).unwrap();
    let b = s.doc().unwrap().doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().bounds();
    assert!((b.center().x - 200.0).abs() < 1e-6 && (b.center().y - 300.0).abs() < 1e-6, "{b:?}");
    assert!(s.execute("edit.paste", &json!({"text": "Far", "at": [1e300, -1e300], "spread": 99})).is_err());
    s.execute("edit.paste", &json!({"text": "Far", "at": [1e300, -1e300]})).unwrap();
    // Copied objects paste when no text is given.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let rect = s.execute("frame.create", &json!({"rect": [72, 72, 200, 160]})).unwrap()["id"].clone();
    s.execute("selection.set", &json!({"ids": [rect]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let n = items(&s);
    let r = s.execute("edit.paste", &json!({})).unwrap();
    assert_eq!(r["ids"].as_array().unwrap().len(), 1);
    assert_eq!(items(&s), n + 1);
    assert!(s.doc().unwrap().doc.item(ItemId(r["ids"][0].as_u64().unwrap())).unwrap().text_frame().is_none());
    s.doc().unwrap().doc.check().unwrap();
}

/// Copying a rectangle, then text in another app, pasted the rectangle into the text (#212).
#[test]
fn paste_at_a_caret_prefers_other_apps_text_to_copied_objects() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let story = frame(&mut s, "ab");
    let rect = s.execute("frame.create", &json!({"rect": [72, 400, 200, 480]})).unwrap()["id"].clone();
    s.execute("selection.set", &json!({"ids": [rect]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("text.select", &json!({"story": story.0, "anchor": 2, "focus": 2})).unwrap();
    let r = s.execute("edit.paste", &json!({"text": "From elsewhere"})).unwrap();
    assert!(r.get("anchored").is_none(), "{r}");
    assert_eq!(s.doc().unwrap().doc.story(story).unwrap().text, "abFrom elsewhere");
    // While the system clipboard still holds the object copy, Paste comes without its text and pastes the objects.
    assert_eq!(s.execute("edit.paste", &json!({})).unwrap()["anchored"], 1);
    // With no insertion point too: the rectangle, not a text frame.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let id = ItemId(r["ids"][0].as_u64().unwrap());
    assert!(s.doc().unwrap().doc.item(id).unwrap().text_frame().is_none());
    s.doc().unwrap().doc.check().unwrap();
    // Paste without Formatting inserts the text given; empty text is no text.
    s.execute("text.select", &json!({"story": story.0, "anchor": 0, "focus": 0})).unwrap();
    assert!(s.execute("edit.pasteWithoutFormatting", &json!({"text": ""})).is_err());
}

/// Text frames, and groups holding one, paste at a caret as anchored objects. Other apps' text
/// still wins when the system clipboard holds it instead.
#[test]
fn copied_text_frames_paste_at_a_caret_as_anchored_objects() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let target = frame(&mut s, "ab");
    let copy_and_paste = |s: &mut Session, target: designcraft_doc::StoryId, ids: Value, text: Value| {
        s.execute("selection.set", &json!({"ids": ids})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("edit.paste", &json!({"text": text})).unwrap()
    };
    let chapter = s.execute("frame.create", &json!({"rect": [72, 400, 300, 480], "content": "text", "text": "Chapter 1"})).unwrap()["id"].clone();
    // Text from another app wins over the copied text frame.
    let r = copy_and_paste(&mut s, target, json!([chapter]), json!("From elsewhere"));
    assert!(r.get("anchored").is_none(), "{r}");
    assert_eq!(s.doc().unwrap().doc.story(target).unwrap().text, "From elsewhereab");
    // What the object copy put on the system clipboard still pastes the anchored frame.
    let r = s.execute("edit.paste", &json!({})).unwrap();
    assert_eq!(r["anchored"], 1);
    let d = s.doc().unwrap().doc.clone();
    assert_eq!(d.story(target).unwrap().text, format!("From elsewhere{}ab", designcraft_doc::OBJECT_MARK));
    let anchored = &d.story(target).unwrap().objects[0].item;
    let inner = anchored.text_frame().unwrap();
    assert_eq!(d.story(inner.story).unwrap().text, "Chapter 1");
    assert_eq!(d.story(inner.story).unwrap().frames, [anchored.id]);
    d.check().unwrap();

    // A group with a text frame inside, its copy still on the system clipboard.
    let target2 = frame(&mut s, "xy");
    let chapter2 = s.execute("frame.create", &json!({"rect": [72, 400, 300, 480], "content": "text", "text": "Chapter 2"})).unwrap()["id"].clone();
    let rect = s.execute("frame.create", &json!({"rect": [72, 500, 200, 560]})).unwrap()["id"].clone();
    let group = s.execute("object.group", &json!({"ids": [chapter2, rect]})).unwrap()["id"].clone();
    let r = copy_and_paste(&mut s, target2, json!([group]), Value::Null);
    assert_eq!(r["anchored"], 1);
    let d = s.doc().unwrap().doc.clone();
    assert_eq!(d.story(target2).unwrap().text, format!("{}xy", designcraft_doc::OBJECT_MARK));
    let group = &d.story(target2).unwrap().objects[0].item;
    let inner = group.children().iter().find_map(|i| i.text_frame()).unwrap();
    assert_eq!(d.story(inner.story).unwrap().text, "Chapter 2");
    d.check().unwrap();
}

#[test]
fn outside_text_never_pastes_markers() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    // Private-use characters from another app would read as footnote, table or variable markers.
    let dirty = "a\u{E00A}b\u{E009}c\u{E1FF}d\u{E200}";
    let r = s.execute("edit.paste", &json!({"text": dirty})).unwrap();
    let st = s.doc().unwrap().doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
    assert_eq!(s.doc().unwrap().doc.story(st).unwrap().text, "abcd\u{E200}");
    s.doc().unwrap().doc.check().unwrap();
    let b = frame(&mut s, "Target");
    s.execute("text.select", &json!({"story": b.0, "anchor": 6, "focus": 6})).unwrap();
    s.execute("edit.paste", &json!({"text": dirty})).unwrap();
    s.execute("edit.pasteWithoutFormatting", &json!({"text": dirty})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(b).unwrap().text, "Targetabcd\u{E200}abcd\u{E200}");
    assert!(s.execute("edit.paste", &json!({"text": "\u{E00A}"})).is_err());
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn copied_text_pasted_with_no_insertion_point_keeps_its_formatting() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = frame(&mut s, "Bold words\nSecond");
    s.execute("text.select", &json!({"story": a.0, "anchor": 0, "focus": 4})).unwrap();
    s.execute("type.bold", &json!({})).unwrap();
    s.execute("text.select", &json!({"story": a.0, "anchor": 11, "focus": 17})).unwrap();
    s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();
    s.execute("text.select", &json!({"story": a.0, "anchor": 0, "focus": 17})).unwrap();
    let copied = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let r = s.execute("edit.paste", &json!({"text": copied})).unwrap();
    let d = s.doc().unwrap();
    let st = d.doc.story(d.doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story).unwrap();
    assert_eq!(st.text, "Bold words\nSecond");
    assert_eq!(st.char_format_at(2).over.font_style.as_deref(), Some("Bold"));
    assert_eq!(st.char_format_at(7).over.font_style, None);
    assert_eq!(st.paras[1], d.doc.story(a).unwrap().paras[1]);
    d.doc.check().unwrap();
}

#[test]
fn formatted_copy_paste_and_plain_paste() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = frame(&mut s, "Bold words here.");
    let b = frame(&mut s, "Target: .");
    s.execute("text.select", &json!({"story": a.0, "anchor": 0, "focus": 4})).unwrap();
    s.execute("type.bold", &json!({})).unwrap();
    // A footnote inside the copied range travels with it.
    s.execute("text.select", &json!({"story": a.0, "anchor": 4, "focus": 4})).unwrap();
    s.execute("footnote.insert", &json!({"text": "n"})).unwrap();
    let fl = designcraft_doc::FOOTNOTE_REF.len_utf8();
    s.execute("text.select", &json!({"story": a.0, "anchor": 0, "focus": 10 + fl})).unwrap();
    let r = s.execute("edit.copy", &json!({})).unwrap();
    assert_eq!(r["text"], "Bold words");
    // Formatted paste when the system clipboard matches.
    s.execute("text.select", &json!({"story": b.0, "anchor": 8, "focus": 8})).unwrap();
    s.execute("edit.paste", &json!({"text": "Bold words"})).unwrap();
    let st = s.doc().unwrap().doc.story(b).unwrap().clone();
    assert_eq!(st.text, format!("Target: Bold{} words.", designcraft_doc::FOOTNOTE_REF));
    assert_eq!(st.char_format_at(9).over.font_style.as_deref(), Some("Bold"));
    assert_eq!(st.notes.len(), 1);
    assert_eq!(st.notes[0].text.text, "n");
    // Other text on the system clipboard pastes as plain text.
    s.execute("edit.paste", &json!({"text": "\"x\""})).unwrap();
    assert!(s.doc().unwrap().doc.story(b).unwrap().text.contains("\"x\""), "no smart quotes on paste");
    // Paste without formatting takes the insertion format.
    s.execute("text.select", &json!({"story": b.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("edit.pasteWithoutFormatting", &json!({})).unwrap();
    let st = s.doc().unwrap().doc.story(b).unwrap().clone();
    assert!(st.text.starts_with("Bold wordsTarget"), "{:?}", st.text);
    assert_eq!(st.char_format_at(1).over.font_style, None);
    // Cut removes and copies.
    s.execute("text.select", &json!({"story": b.0, "anchor": 0, "focus": 4})).unwrap();
    assert_eq!(s.execute("edit.cut", &json!({})).unwrap()["text"], "Bold");
    assert!(s.doc().unwrap().doc.story(b).unwrap().text.starts_with(" wordsTarget"));
    s.doc().unwrap().doc.check().unwrap();
}

fn note_clipboard_session() -> (Session, designcraft_doc::StoryId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let source = frame(&mut s, "aéz");
    s.execute("text.select", &json!({"story": source.0, "anchor": 1, "focus": 1})).unwrap();
    s.execute("endnote.insert", &json!({"text": "Citation A"})).unwrap();
    s.execute("note.new", &json!({"text": "Memo A", "author": "Ed"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(source).unwrap().text, "a\u{E00F}\u{E010}éz");
    s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": 10})).unwrap();
    s.execute("type.char", &json!({"attrs": {"fontStyle": "Bold"}})).unwrap();
    assert_eq!(s.execute("edit.copy", &json!({})).unwrap(), json!({"text": "aéz"}));
    (s, source)
}

fn assert_child_note_paste(
    s: &mut Session,
    source: designcraft_doc::StoryId,
    parent: designcraft_doc::StoryId,
    cell: designcraft_doc::CellAddr,
    endpoints: (usize, usize),
) {
    let before = s.doc().unwrap().doc.clone();
    let selected = s.doc().unwrap().selection.text.unwrap();
    assert_eq!((selected.story, selected.cell, selected.anchor, selected.focus), (parent, Some(cell), endpoints.0, endpoints.1));
    assert_eq!(selected.frame, None);
    let before_child = before.text_story(parent, Some(cell)).unwrap();
    assert_eq!(before_child.text, "L----R");
    let clipboard = s.text_clipboard.clone();
    let history = s.execute("document.history", &json!({})).unwrap();
    assert_eq!(history["redo"], json!([]));

    let result = s.execute("edit.paste", &json!({})).unwrap();
    let after = s.doc().unwrap().doc.clone();
    let child = after.text_story(parent, Some(cell)).unwrap();
    assert_eq!(child.text, "LaézR", "root-only note markers must not enter child text");
    assert_eq!(child.len(), 6);
    assert_eq!(result, json!({"pos": 5, "formatted": true}));
    assert_eq!(s.doc().unwrap().selection, Selection::text(designcraft_doc::TextSel { anchor: 5, focus: 5, ..selected }));
    assert!(child.endnotes.is_empty() && child.editorial.is_empty());
    for pos in [1, 2, 4] {
        let (_, format) = child.runs().find(|(range, _)| range.contains(&pos)).unwrap();
        assert_eq!(format.over.font_style.as_deref(), Some("Bold"));
    }
    // Inspect actual run coverage: char_format_at at a run boundary means the preceding run.
    for pos in [0, 5] {
        let (_, old_format) = before_child.runs().find(|(range, _)| range.contains(&pos)).unwrap();
        let (_, new_format) = child.runs().find(|(range, _)| range.contains(&pos)).unwrap();
        assert_eq!(new_format, old_format);
    }
    assert_eq!(after.story(parent).unwrap().text, before.story(parent).unwrap().text);
    assert_eq!(after.story(parent).unwrap().chars, before.story(parent).unwrap().chars);
    assert_eq!(after.story(source), before.story(source));
    assert_eq!(s.text_clipboard, clipboard);

    let mut pasted_history = history.clone();
    pasted_history["undo"].as_array_mut().unwrap().push(json!("Paste"));
    assert_eq!(s.execute("document.history", &json!({})).unwrap(), pasted_history);
    assert_eq!(s.execute("edit.undo", &json!({})).unwrap(), json!({"undone": "Paste"}));
    assert_eq!(s.doc().unwrap().doc, before);
    let mut undone_history = history;
    undone_history["redo"] = json!(["Paste"]);
    assert_eq!(s.execute("document.history", &json!({})).unwrap(), undone_history);
    // This filter does not change which selection Undo restores.
    assert_eq!(s.execute("edit.redo", &json!({})).unwrap(), json!({"redone": "Paste"}));
    assert_eq!(s.doc().unwrap().doc, after);
    assert_eq!(s.execute("document.history", &json!({})).unwrap(), pasted_history);
}

#[test]
fn formatted_child_paste_filters_endnotes_and_editorial_in_cells() {
    let (mut s, source) = note_clipboard_session();
    let parent = frame(&mut s, "PZ");
    s.execute("text.select", &json!({"story": parent.0, "anchor": 1, "focus": 1})).unwrap();
    let table_id = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "L----R"})).unwrap();
    s.execute("table.nextCell", &json!({})).unwrap();
    s.execute("text.insert", &json!({"text": "NEIGHBOR"})).unwrap();
    s.execute("table.prevCell", &json!({})).unwrap();
    s.execute("text.move", &json!({"dir": "storyStart"})).unwrap();
    s.execute("text.move", &json!({"dir": "right"})).unwrap();
    for _ in 0..4 {
        s.execute("text.move", &json!({"dir": "right", "extend": true})).unwrap();
    }
    let before_table = s.doc().unwrap().doc.story(parent).unwrap().tables[&table_id].clone();
    let cell = designcraft_doc::CellAddr { table: table_id, row: 0, col: 0 };
    assert_child_note_paste(&mut s, source, parent, cell, (1, 5));
    let table = &s.doc().unwrap().doc.story(parent).unwrap().tables[&table_id];
    assert_eq!(table.cell(0, 1).unwrap().text.text, "NEIGHBOR");
    let mut expected_table = (*before_table).clone();
    expected_table.cells[0].text = table.cells[0].text.clone();
    assert_eq!(table.as_ref(), &expected_table);

    // The same clipboard must still retain both markers when pasted into an ordinary root story.
    let root = frame(&mut s, "L----R");
    s.execute("text.select", &json!({"story": root.0, "anchor": 1, "focus": 5})).unwrap();
    assert_eq!(s.execute("edit.paste", &json!({})).unwrap(), json!({"pos": 11, "formatted": true}));
    assert_eq!(s.doc().unwrap().doc.story(root).unwrap().text, "La\u{E00F}\u{E010}ézR");
}

#[test]
fn formatted_child_paste_filters_endnotes_and_editorial_in_footnotes() {
    let (mut s, source) = note_clipboard_session();
    let parent = frame(&mut s, "PZ");
    let neighbor = s.execute("footnote.insert", &json!({"text": "NEIGHBOR"})).unwrap()["id"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": parent.0, "anchor": 1, "focus": 1})).unwrap();
    let target = s.execute("footnote.insert", &json!({"text": "L----R"})).unwrap()["id"].as_u64().unwrap();
    s.execute("text.move", &json!({"dir": "left"})).unwrap();
    for _ in 0..4 {
        s.execute("text.move", &json!({"dir": "left", "extend": true})).unwrap();
    }
    let before = s.doc().unwrap().doc.story(parent).unwrap().clone();
    assert_child_note_paste(&mut s, source, parent, designcraft_doc::CellAddr::footnote(target), (5, 1));
    let after = s.doc().unwrap().doc.story(parent).unwrap();
    assert_eq!(after.note(neighbor).unwrap().text.text, "NEIGHBOR");
    assert_eq!(after.note(neighbor), before.note(neighbor));
    assert_eq!(after.notes.iter().map(|note| note.id).collect::<Vec<_>>(), before.notes.iter().map(|note| note.id).collect::<Vec<_>>());
}

#[test]
fn change_case_keeps_runs() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = frame(&mut s, "the quick brown fox. jumps over straße");
    s.execute("text.select", &json!({"story": a.0, "anchor": 4, "focus": 9})).unwrap();
    s.execute("type.italic", &json!({})).unwrap();
    let len = s.doc().unwrap().doc.story(a).unwrap().len();
    s.execute("text.select", &json!({"story": a.0, "anchor": 0, "focus": len})).unwrap();
    s.execute("type.changeCase", &json!({"case": "title"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(a).unwrap().text, "The Quick Brown Fox. Jumps Over Straße");
    s.execute("type.changeCase", &json!({"case": "sentence"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(a).unwrap().text, "The quick brown fox. Jumps over straße");
    s.execute("type.changeCase", &json!({"case": "upper"})).unwrap();
    let st = s.doc().unwrap().doc.story(a).unwrap().clone();
    assert_eq!(st.text, "THE QUICK BROWN FOX. JUMPS OVER STRASSE");
    assert_eq!(st.char_format_at(5).over.font_style.as_deref(), Some("Italic"));
    assert_eq!(s.doc().unwrap().selection.text.unwrap().range(), 0..st.len());
    st.check().unwrap();
}

#[test]
fn change_case_leaves_georgian_without_initial_capitals() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = frame(&mut s, "ᲒᲐᲛᲐᲠᲯᲝᲑᲐ ᲛᲡᲝᲤᲚᲘᲝ. ᲐᲮᲐᲚᲘ word");
    let len = s.doc().unwrap().doc.story(a).unwrap().len();
    s.execute("text.select", &json!({"story": a.0, "anchor": 0, "focus": len})).unwrap();
    // Georgian has no title or sentence capitals: Mtavruli is only for all-caps text.
    s.execute("type.changeCase", &json!({"case": "title"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(a).unwrap().text, "გამარჯობა მსოფლიო. ახალი Word");
    s.execute("type.changeCase", &json!({"case": "sentence"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(a).unwrap().text, "გამარჯობა მსოფლიო. ახალი word");
    s.execute("type.changeCase", &json!({"case": "upper"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(a).unwrap().text, "ᲒᲐᲛᲐᲠᲯᲝᲑᲐ ᲛᲡᲝᲤᲚᲘᲝ. ᲐᲮᲐᲚᲘ WORD");
}

/// A footnote's or endnote's reference cut on its own pastes back with its note, as the system clipboard carries it: the
/// copy puts text there (an empty clipboard gives no paste at all), and pasting that text back restores the reference
/// and the note's text.
#[test]
fn a_note_reference_cut_on_its_own_pastes_back_with_its_note() {
    for (insert, mark) in [("footnote.insert", designcraft_doc::FOOTNOTE_REF), ("endnote.insert", designcraft_doc::ENDNOTE_REF)] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let sid = frame(&mut s, "Alpha beta.");
        s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 5})).unwrap();
        s.execute(insert, &json!({"text": "The note."})).unwrap();
        let notes = |s: &Session| {
            let st = &s.doc().unwrap().doc.stories[&sid];
            st.notes.iter().chain(st.endnotes.iter()).map(|n| n.text.text.clone()).collect::<Vec<_>>()
        };
        let body = |s: &Session| s.doc().unwrap().doc.stories[&sid].text.clone();
        let at = body(&s).find(mark).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at + mark.len_utf8()})).unwrap();
        let cut = s.execute("edit.cut", &json!({})).unwrap();
        assert_eq!(body(&s), "Alpha beta.", "{insert}: the reference is cut");
        assert!(notes(&s).is_empty(), "{insert}: and its note with it");
        let text = cut["text"].as_str().unwrap().to_string();
        assert!(!text.is_empty(), "{insert}: the system clipboard gets text, or Paste never comes");
        s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 5})).unwrap();
        s.execute("edit.paste", &json!({"text": text})).unwrap();
        assert!(body(&s).contains(mark), "{insert}: the reference is back: {:?}", body(&s));
        assert_eq!(notes(&s), vec!["The note.".to_string()], "{insert}: with its note's text");
    }
}

/// A copied note reference puts U+FFFC on the system clipboard as its stand-in, since it has no
/// plain text. Paste Without Formatting has nothing to insert: the stand-in is not text (#4146).
#[test]
fn paste_without_formatting_inserts_nothing_for_a_copied_note_reference() {
    for (insert, mark) in [("footnote.insert", designcraft_doc::FOOTNOTE_REF), ("endnote.insert", designcraft_doc::ENDNOTE_REF)] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let sid = frame(&mut s, "Alpha beta.");
        s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 5})).unwrap();
        s.execute(insert, &json!({"text": "The note."})).unwrap();
        let at = s.doc().unwrap().doc.stories[&sid].text.find(mark).unwrap();
        s.execute("text.select", &json!({"story": sid.0, "anchor": at, "focus": at + mark.len_utf8()})).unwrap();
        let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 5})).unwrap();
        let before = s.doc().unwrap().doc.stories[&sid].text.clone();
        assert!(s.execute("edit.pasteWithoutFormatting", &json!({"text": text})).is_err(), "{insert}: the stand-in is no text");
        assert_eq!(s.doc().unwrap().doc.stories[&sid].text, before, "{insert}: the story is unchanged");
        // Other text on the system clipboard still pastes.
        s.execute("edit.pasteWithoutFormatting", &json!({"text": "Gamma"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.stories[&sid].text, format!("AlphaGamma{mark} beta."), "{insert}: plain text from elsewhere pastes");
    }
}

/// Formatted text copied from another document brings the text variables it names: a name this
/// document lacks comes in as a copy of the source's definition, a name it has keeps its own
/// definition, and the pasted instance markers follow.
#[test]
fn pasted_text_adopts_text_variables_from_another_document() {
    use designcraft_doc::vars::var_char;
    for into_frame in [true, false] {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("variables.define", &json!({"name": "Greeting", "type": "custom", "text": "Hello"})).unwrap();
        s.execute("variables.define", &json!({"name": "Shared", "type": "custom", "text": "Source Shared"})).unwrap();
        let d = &s.doc().unwrap().doc;
        let (g, sh) = (d.variable("Greeting").unwrap(), d.variable("Shared").unwrap());
        let source = frame(&mut s, &format!("A{}B{}C", var_char(g).unwrap(), var_char(sh).unwrap()));
        let len = s.doc().unwrap().doc.story(source).unwrap().len();
        s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
        let copied = s.execute("edit.copy", &json!({})).unwrap();
        assert_eq!(copied["text"], "ABC");

        s.execute("file.new", &json!({})).unwrap();
        s.execute("variables.define", &json!({"name": "Other", "type": "custom", "text": "Wrong"})).unwrap();
        s.execute("variables.define", &json!({"name": "Another", "type": "custom", "text": "Wrong too"})).unwrap();
        s.execute("variables.define", &json!({"name": "Shared", "type": "custom", "text": "Target Shared"})).unwrap();
        let before = s.doc().unwrap().doc.text_variables.clone();
        let target = if into_frame {
            s.execute("selection.set", &json!({"ids": []})).unwrap();
            let r = s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap();
            s.doc().unwrap().doc.item(ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story
        } else {
            let sid = frame(&mut s, "X");
            s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 1})).unwrap();
            s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap();
            sid
        };
        let d = &s.doc().unwrap().doc;
        let names: Vec<&str> = d.text_variables.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names.iter().filter(|n| **n == "Greeting").count(), 1, "into a new frame: {into_frame}");
        assert_eq!(names.iter().filter(|n| **n == "Shared").count(), 1);
        let g = d.variable("Greeting").unwrap();
        let sh = d.variable("Shared").unwrap();
        assert_eq!(d.variable_value(g, Some(0)).as_deref(), Some("Hello"));
        assert_eq!(d.variable_value(sh, Some(0)).as_deref(), Some("Target Shared"), "a name this document has keeps its definition");
        assert_eq!(d.variable_value(d.variable("Other").unwrap(), Some(0)).as_deref(), Some("Wrong"));
        let want = format!("A{}B{}C", var_char(g).unwrap(), var_char(sh).unwrap());
        assert_eq!(d.story(target).unwrap().text, want, "into a new frame: {into_frame}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.text_variables, before, "undo takes the adopted variables away");
    }
}

/// Variables in a pasted footnote are remapped like the story text.
#[test]
fn pasted_text_variables_in_a_note_are_remapped() {
    use designcraft_doc::vars::var_char;
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "Note Var", "type": "custom", "text": "Note value"})).unwrap();
    let i = s.doc().unwrap().doc.variable("Note Var").unwrap();
    let source = frame(&mut s, "ab");
    s.execute("text.select", &json!({"story": source.0, "anchor": 1, "focus": 1})).unwrap();
    s.execute("footnote.insert", &json!({"text": format!("note {}", var_char(i).unwrap())})).unwrap();
    let len = s.doc().unwrap().doc.story(source).unwrap().len();
    s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
    let copied = s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "Other", "type": "custom", "text": "Wrong"})).unwrap();
    let target = frame(&mut s, "");
    s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap();
    let d = &s.doc().unwrap().doc;
    let ni = d.variable("Note Var").expect("the note's variable came along");
    let st = d.story(target).unwrap();
    assert_eq!(st.notes.len(), 1);
    assert_eq!(st.notes[0].text.text, format!("note {}", var_char(ni).unwrap()));
    assert_eq!(d.variable_value(ni, Some(0)).as_deref(), Some("Note value"));
}

/// A pasted running header uses the destination's style when it has one, brings the source's
/// named style when it lacks it, and shows no text when neither document defines the style.
#[test]
fn pasted_running_header_adopts_or_uses_its_named_style() {
    use designcraft_doc::vars::var_char;
    for (dest_style, source_style, want_style, want_text) in [
        (None, Some("Italic"), Some("Italic"), "[Destination]"),
        (Some("Bold"), Some("Italic"), Some("Bold"), "[Destination]"),
        (None, None, None, "[]"),
    ] {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        if let Some(f) = source_style {
            s.execute("style.paragraph.create", &json!({"name": "Heading", "chars": {"fontStyle": f}})).unwrap();
        }
        s.execute("variables.define", &json!({"name": "Head", "type": "runningHeader", "style": "Heading"})).unwrap();
        let i = s.doc().unwrap().doc.variable("Head").unwrap();
        let source = frame(&mut s, &format!("[{}]", var_char(i).unwrap()));
        let len = s.doc().unwrap().doc.story(source).unwrap().len();
        s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
        let copied = s.execute("edit.copy", &json!({})).unwrap();

        s.execute("file.new", &json!({})).unwrap();
        if let Some(f) = dest_style {
            s.execute("style.paragraph.create", &json!({"name": "Heading", "chars": {"fontStyle": f}})).unwrap();
        }
        let target = frame(&mut s, "");
        s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert!(d.variable("Head").is_some(), "the running header came along");
        assert_eq!(d.styles.para("Heading").and_then(|st| st.chars.font_style.clone()).as_deref(), want_style);
        if want_style.is_none() {
            assert!(d.styles.para("Heading").is_none(), "no style is made up for a missing one");
        }
        // A paragraph in the named style on the target page gives the running header its text.
        let heading = frame(&mut s, "Destination");
        if s.doc().unwrap().doc.styles.para("Heading").is_some() {
            let hlen = s.doc().unwrap().doc.story(heading).unwrap().len();
            s.execute("text.select", &json!({"story": heading.0, "anchor": 0, "focus": hlen})).unwrap();
            s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
        }
        let d = s.doc().unwrap().doc.clone();
        let shown: String = s
            .cache
            .get(&d, target, Some(0))
            .frames
            .iter()
            .flat_map(|f| &f.lines)
            .flat_map(|l| &l.glyphs)
            .filter(|g| g.visible && g.adv > 0.0)
            .map(|g| g.rendered_char)
            .collect();
        assert_eq!(shown, want_text, "style {want_style:?}");
    }
}

/// When the target document has no free variable index, the paste is refused and the document is
/// unchanged.
#[test]
fn pasted_text_variable_with_no_free_index_refuses_the_paste() {
    use designcraft_doc::vars::{TextVariable, VAR_MAX, VarKind, var_char};
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "Overflow", "type": "custom", "text": "plain value"})).unwrap();
    let i = s.doc().unwrap().doc.variable("Overflow").unwrap();
    let source = frame(&mut s, &format!("[{}]", var_char(i).unwrap()));
    let len = s.doc().unwrap().doc.story(source).unwrap().len();
    s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
    let copied = s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    s.edit(|d, _| {
        d.text_variables = (0..VAR_MAX).map(|k| TextVariable::new(&format!("V{k}"), VarKind::Custom { text: format!("value {k}") })).collect();
        Ok(())
    })
    .unwrap();
    let target = frame(&mut s, "");
    s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    let error = s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap_err();
    assert!(error.to_string().contains("text variable"), "{error}");
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.text_variables, before.text_variables);
    assert_eq!(d.story(target).unwrap().text, "");
}

/// A new definition must not land on an index that another story's marker already names: the
/// paste is refused, and that marker stays unbound.
#[test]
fn pasted_text_variable_refuses_to_bind_a_stray_marker_in_another_story() {
    use designcraft_doc::vars::var_char;
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "New", "type": "custom", "text": "new value"})).unwrap();
    let i = s.doc().unwrap().doc.variable("New").unwrap();
    let source = frame(&mut s, &format!("[{}]", var_char(i).unwrap()));
    let len = s.doc().unwrap().doc.story(source).unwrap().len();
    s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
    let copied = s.execute("edit.copy", &json!({})).unwrap();

    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "Old", "type": "custom", "text": "old value"})).unwrap();
    let free = s.doc().unwrap().doc.text_variables.len();
    // A marker for the next free index, with no definition (a base paste could leave one).
    let stray = frame(&mut s, "S");
    s.execute("text.select", &json!({"story": stray.0, "anchor": 1, "focus": 1})).unwrap();
    s.execute("text.insert", &json!({"text": var_char(free).unwrap().to_string(), "raw": true})).unwrap();
    let target = frame(&mut s, "");
    s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    let error = s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap_err();
    assert!(error.to_string().contains("another story"), "{error}");
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.text_variables, before.text_variables, "no definition fills the stray marker's index");
    assert_eq!(d.story(target).unwrap().text, "", "the paste changes nothing");
    assert_eq!(d.story(stray).unwrap().text, format!("S{}", var_char(free).unwrap()));
    assert_eq!(d.variable_value(free, Some(0)), None, "the stray marker stays unbound");
}

/// A footnote chain `depth` levels deep whose leaf holds `leaf`.
fn nested_note(depth: usize, leaf: &str) -> designcraft_doc::Story {
    use designcraft_doc::{FOOTNOTE_REF, Footnote, ParaFormat, Story, StoryId};
    let mut st = Story::with_text(StoryId(0), leaf, ParaFormat::default());
    for _ in 0..depth {
        let mut outer = Story::with_text(StoryId(0), &FOOTNOTE_REF.to_string(), ParaFormat::default());
        outer.notes = vec![std::sync::Arc::new(Footnote { id: 1, text: st })];
        st = outer;
    }
    st
}

/// A variable scan that cannot reach every nesting level refuses the paste: a stray marker in a
/// footnote deeper than the scan limit must not receive a pasted definition.
#[test]
fn deeply_nested_stray_marker_is_not_bound_by_pasting_a_variable() {
    use designcraft_doc::vars::var_char;
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "New", "type": "custom", "text": "new value"})).unwrap();
    let i = s.doc().unwrap().doc.variable("New").unwrap();
    let source = frame(&mut s, &format!("[{}]", var_char(i).unwrap()));
    let len = s.doc().unwrap().doc.story(source).unwrap().len();
    s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
    let copied = s.execute("edit.copy", &json!({})).unwrap();

    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "Old", "type": "custom", "text": "old value"})).unwrap();
    let free = s.doc().unwrap().doc.text_variables.len();
    let stray_id = s
        .edit(|d, _| {
            let sid = designcraft_doc::StoryId(d.alloc());
            let mut st = nested_note(33, &var_char(free).unwrap().to_string());
            st.id = sid;
            d.stories.insert(sid, std::sync::Arc::new(st));
            Ok(sid)
        })
        .unwrap();
    let target = frame(&mut s, "");
    s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    let error = s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap_err();
    assert!(error.to_string().contains("nest"), "{error}");
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.text_variables, before.text_variables, "no variable is adopted");
    assert_eq!(d.story(target).unwrap().text, "", "the paste changes nothing");
    assert_eq!(d.variable_value(free, Some(0)), None, "the deep stray marker stays unbound");
    assert_eq!(d.story(stray_id).unwrap().text, designcraft_doc::FOOTNOTE_REF.to_string());
}

/// A pasted marker deeper than the scan limit refuses the paste instead of keeping its source
/// index, which can name another variable here.
#[test]
fn deeply_nested_pasted_variable_marker_is_not_left_at_its_source_index() {
    use designcraft_doc::vars::var_char;
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "New", "type": "custom", "text": "new value"})).unwrap();
    let source = frame(&mut s, "x");
    s.edit(|d, _| {
        let st = d.story_mut(source).unwrap();
        let frames = st.frames.clone();
        *st = nested_note(33, &var_char(0).unwrap().to_string());
        st.id = source;
        st.frames = frames;
        Ok(())
    })
    .unwrap();
    let len = s.doc().unwrap().doc.story(source).unwrap().len();
    s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
    let copied = s.execute("edit.copy", &json!({})).unwrap();

    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "Old", "type": "custom", "text": "old value"})).unwrap();
    let target = frame(&mut s, "");
    s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    let error = s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap_err();
    assert!(error.to_string().contains("nest"), "{error}");
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.text_variables, before.text_variables);
    assert_eq!(d.story(target).unwrap().text, "", "the paste changes nothing");
}

/// With no free variable index, a page-dependent variable cannot come along, so the paste fails
/// instead of writing empty or wrong text.
#[test]
fn pasted_page_dependent_variable_with_no_free_index_refuses_the_paste() {
    use designcraft_doc::vars::{TextVariable, VAR_MAX, VarKind, var_char};
    for (define, kind) in [
        (json!({"name": "Head", "type": "runningHeader", "style": "Heading"}), "running header"),
        (json!({"name": "Section Last", "type": "lastPageNumber", "section": true}), "section last page"),
    ] {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("variables.define", &define).unwrap();
        let i = s.doc().unwrap().doc.variable(define["name"].as_str().unwrap()).unwrap();
        let source = frame(&mut s, &format!("[{}]", var_char(i).unwrap()));
        let len = s.doc().unwrap().doc.story(source).unwrap().len();
        s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
        let copied = s.execute("edit.copy", &json!({})).unwrap();
        s.execute("file.new", &json!({})).unwrap();
        s.edit(|d, _| {
            d.text_variables = (0..VAR_MAX).map(|k| TextVariable::new(&format!("V{k}"), VarKind::Custom { text: format!("value {k}") })).collect();
            Ok(())
        })
        .unwrap();
        let target = frame(&mut s, "");
        s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        let before = s.doc().unwrap().doc.text_variables.clone();
        assert!(s.execute("edit.paste", &json!({"text": copied["text"]})).is_err(), "{kind}: the value needs its page");
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.text_variables, before, "{kind}: the paste changes nothing");
        assert_eq!(d.story(target).unwrap().text, "", "{kind}: the paste changes nothing");
    }
}

/// A refused paste rolls back a variable that filled the last free slot before the error.
#[test]
fn failed_paste_that_fills_a_slot_adds_no_variable() {
    use designcraft_doc::vars::{TextVariable, VAR_MAX, VarKind, var_char};
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("variables.define", &json!({"name": "New Custom", "type": "custom", "text": "value"})).unwrap();
    s.execute("variables.define", &json!({"name": "Head", "type": "runningHeader", "style": "Heading"})).unwrap();
    let d = &s.doc().unwrap().doc;
    let (a, b) = (d.variable("New Custom").unwrap(), d.variable("Head").unwrap());
    let source = frame(&mut s, &format!("{}{}", var_char(a).unwrap(), var_char(b).unwrap()));
    let len = s.doc().unwrap().doc.story(source).unwrap().len();
    s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
    let copied = s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    s.edit(|d, _| {
        d.text_variables = (0..VAR_MAX - 1).map(|k| TextVariable::new(&format!("V{k}"), VarKind::Custom { text: format!("value {k}") })).collect();
        Ok(())
    })
    .unwrap();
    let target = frame(&mut s, "");
    s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
    let before = s.doc().unwrap().doc.text_variables.clone();
    assert!(s.execute("edit.paste", &json!({"text": copied["text"]})).is_err(), "the document has no room for the second variable");
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.text_variables, before, "the custom variable that filled the last slot is rolled back");
    assert_eq!(d.story(target).unwrap().text, "", "the paste changes nothing");
}

/// A formatted paste of a running-header variable into a story that holds headings keeps the
/// story's unchanged headings in the document-wide running-header index.
#[test]
fn pasting_a_running_header_into_a_heading_story_keeps_its_headings_indexed() {
    use designcraft_doc::vars::var_char;
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    // Source document: the running header at index 0.
    s.execute("variables.define", &json!({"name": "Head", "type": "runningHeader", "style": "Heading"})).unwrap();
    let i = s.doc().unwrap().doc.variable("Head").unwrap();
    let source = frame(&mut s, &var_char(i).unwrap().to_string());
    let len = s.doc().unwrap().doc.story(source).unwrap().len();
    s.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": len})).unwrap();
    let copied = s.execute("edit.copy", &json!({})).unwrap();

    // Destination: another variable comes first, so source index 0 names that one here.
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    s.execute("variables.define", &json!({"name": "Other", "type": "custom", "text": "o"})).unwrap();
    s.execute("variables.define", &json!({"name": "Head", "type": "runningHeader", "style": "Heading"})).unwrap();
    let target = frame(&mut s, "Title\nEnd");
    s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 5})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
    // Paste the running header into the second paragraph, apart from the heading.
    s.execute("text.select", &json!({"story": target.0, "anchor": 6, "focus": 6})).unwrap();
    s.execute("edit.paste", &json!({"text": copied["text"]})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let head = d.variable("Head").unwrap();
    assert!(d.story(target).unwrap().text.contains(&var_char(head).unwrap().to_string()), "the pasted marker names Head");
    assert_eq!(s.cache.running_index(&d).value("Heading", false, Default::default(), 0), "Title");
}

/// A heading after a running-header marker in the same story does not get the page of the
/// provisional composition (which shows the header with no text); the heading before the marker
/// still does. A header that gets longer can wrap a line and move later text to another page.
#[test]
fn headings_after_a_running_header_marker_stay_out_of_the_index() {
    use designcraft_doc::vars::Use;
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    s.execute("variables.define", &json!({"name": "Head", "type": "runningHeader", "style": "Heading"})).unwrap();
    let target = frame(&mut s, "Title\n\nLater");
    s.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 5})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
    s.execute("text.select", &json!({"story": target.0, "anchor": 7, "focus": 12})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Heading"})).unwrap();
    // Put the running header in the second paragraph, between the two headings.
    s.execute("text.select", &json!({"story": target.0, "anchor": 6, "focus": 6})).unwrap();
    s.execute("variables.insert", &json!({"name": "Head"})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let index = s.cache.running_index(&d);
    assert_eq!(index.value("Heading", false, Use::FirstOnPage, 0), "Title");
    assert_eq!(index.value("Heading", false, Use::LastOnPage, 0), "Title", "Later is not indexed");
}
