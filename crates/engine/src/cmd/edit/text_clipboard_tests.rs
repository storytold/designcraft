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

/// A document with the text "Question. Answer." and the hidden red condition "Answers", put on part
/// of it by `tag`, and another document with the frame "ab", which is the active one. The whole
/// text (or with `object` its frame) is on the clipboard. Returns the frame's story.
fn conditional_copy(object: bool, tag: impl Fn(&mut Session, designcraft_doc::StoryId)) -> (Session, designcraft_doc::StoryId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let from = frame(&mut s, "Question. Answer.");
    s.edit(|d, _| {
        for (name, visible) in [("Answers", false), ("Unused", true)] {
            d.conditions.push(designcraft_doc::Condition { name: name.into(), color: [200, 0, 0], visible });
        }
        Ok(())
    })
    .unwrap();
    tag(&mut s, from);
    if object {
        let id = s.doc().unwrap().doc.spreads[0].items[0].id;
        s.execute("selection.set", &json!({"ids": [id.0]})).unwrap();
    } else {
        let len = s.doc().unwrap().doc.story(from).unwrap().len();
        s.execute("text.select", &json!({"story": from.0, "anchor": 0, "focus": len})).unwrap();
    }
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    let to = frame(&mut s, "ab");
    (s, to)
}

fn answers() -> Option<Vec<String>> {
    Some(vec!["Answers".into()])
}

/// Put "Answers" on the second sentence.
fn tag_text(s: &mut Session, story: designcraft_doc::StoryId) {
    s.edit(|d, _| {
        d.story_mut(story).unwrap().format_chars(10..17, |f| f.over.conditions = answers());
        Ok(())
    })
    .unwrap();
}

/// Text pasted into another document brings the conditions it uses, with their colour and whether
/// they are hidden: on the text, in a footnote, in a table cell and in a character style. One undo
/// takes them away.
#[test]
fn text_pasted_into_another_document_brings_its_conditions() {
    type Tag = fn(&mut Session, designcraft_doc::StoryId);
    let cases: [(&str, Tag); 4] = [
        ("text", tag_text),
        ("footnote", |s, story| {
            s.execute("text.select", &json!({"story": story.0, "anchor": 9, "focus": 9})).unwrap();
            s.execute("footnote.insert", &json!({"text": "Note"})).unwrap();
            s.edit(|d, _| {
                let note = &mut d.story_mut(story).unwrap().notes[0];
                std::sync::Arc::make_mut(note).text.format_chars(0..2, |f| f.over.conditions = answers());
                Ok(())
            })
            .unwrap();
        }),
        ("cell", |s, story| {
            s.execute("text.select", &json!({"story": story.0, "anchor": 9, "focus": 9})).unwrap();
            s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
            s.edit(|d, _| {
                let table = d.story_mut(story).unwrap().tables.values_mut().next().unwrap();
                let text = &mut std::sync::Arc::make_mut(table).cells[0].text;
                text.insert(0, "Cell");
                text.format_chars(0..2, |f| f.over.conditions = answers());
                Ok(())
            })
            .unwrap();
        }),
        ("style", |s, story| {
            s.execute("style.character.create", &json!({"name": "Key", "chars": {"conditions": ["Answers"]}})).unwrap();
            s.edit(|d, _| {
                d.story_mut(story).unwrap().format_chars(10..17, |f| f.style = "Key".into());
                Ok(())
            })
            .unwrap();
        }),
    ];
    for (name, tag) in cases {
        let (mut s, to) = conditional_copy(false, tag);
        s.execute("text.select", &json!({"story": to.0, "anchor": 1, "focus": 1})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        let conditions = &s.doc().unwrap().doc.conditions;
        assert_eq!(conditions.iter().map(|c| (c.name.as_str(), c.color, c.visible)).collect::<Vec<_>>(), [("Answers", [200, 0, 0], false)], "{name}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc().unwrap().doc.conditions.is_empty(), "{name}: undone with the paste");
    }
}

/// A text frame pasted into another document, on the page or at a caret, brings them too.
#[test]
fn a_text_frame_pasted_into_another_document_brings_its_conditions() {
    for caret in [false, true] {
        let (mut s, to) = conditional_copy(true, tag_text);
        if caret {
            s.execute("text.select", &json!({"story": to.0, "anchor": 1, "focus": 1})).unwrap();
        }
        s.execute("edit.paste", &json!({})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.conditions.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Answers"], "at a caret: {caret}");
        assert!(d.conditions_hide(&["Answers".to_string()]), "the text stays hidden");
    }
}

/// A condition of that name in the document pasted into stays as it is.
#[test]
fn pasted_text_takes_the_condition_the_document_has() {
    let (mut s, to) = conditional_copy(false, tag_text);
    s.execute("condition.new", &json!({"name": "Answers"})).unwrap();
    let own = s.doc().unwrap().doc.conditions.clone();
    s.execute("text.select", &json!({"story": to.0, "anchor": 1, "focus": 1})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.conditions, own);
    assert!(d.story(to).unwrap().runs().any(|(_, f)| f.over.conditions == answers()), "the text is under it");
}

/// Text of the document pasted into that already carries the condition's name, without a
/// definition (an earlier paste left it so), stays shown: the pasted definition comes in shown, not
/// hidden as in the document it comes from. Without such text it comes hidden.
#[test]
fn a_pasted_hidden_condition_does_not_hide_text_here_that_already_names_it() {
    for named in [false, true] {
        let (mut s, to) = conditional_copy(false, tag_text);
        if named {
            s.edit(|d, _| {
                d.story_mut(to).unwrap().format_chars(0..2, |f| f.over.conditions = answers());
                Ok(())
            })
            .unwrap();
            assert!(s.doc().unwrap().doc.conditions.is_empty());
        }
        s.execute("text.select", &json!({"story": to.0, "anchor": 1, "focus": 1})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(d.conditions.iter().map(|c| (c.name.as_str(), c.visible)).collect::<Vec<_>>(), [("Answers", named)], "named here: {named}");
        assert_eq!(d.conditions_hide(&["Answers".to_string()]), !named, "named here: {named}");
    }
}

/// The paragraph style "Answer text", under the condition "Answers".
fn answer_style() -> designcraft_doc::ParagraphStyle {
    let chars = designcraft_doc::CharAttrs { conditions: answers(), ..Default::default() };
    designcraft_doc::ParagraphStyle {
        name: "Answer text".into(),
        based_on: None,
        next_style: None,
        para: Default::default(),
        chars,
        shortcut: String::new(),
    }
}

/// A hidden condition of the paragraph style a pasted table's cell style names comes hidden, also
/// where the pasted text is under it itself: that style came with the table, so it is no use of the
/// name here. A style of that name here before the paste is one, and the condition comes shown.
#[test]
fn a_pasted_table_brings_the_hidden_condition_of_its_cell_style_hidden() {
    for (object, caret) in [(false, true), (true, true), (true, false)] {
        for (tagged, here) in [(false, false), (true, false), (true, true)] {
            let (mut s, to) = conditional_copy(object, |s, story| {
                s.execute("text.select", &json!({"story": story.0, "anchor": 9, "focus": 9})).unwrap();
                s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
                s.edit(|d, _| {
                    let cell =
                        designcraft_doc::CellStyle { name: "Answer cell".into(), paragraph_style: Some("Answer text".into()), ..Default::default() };
                    let styles = d.styles_mut();
                    styles.paragraph.push(answer_style());
                    styles.cell.push(cell);
                    let table = d.story_mut(story).unwrap().tables.values_mut().next().unwrap();
                    std::sync::Arc::make_mut(table).cells[0].set_style("Answer cell", true);
                    Ok(())
                })
                .unwrap();
                if tagged {
                    tag_text(s, story);
                }
            });
            if here {
                s.edit(|d, _| {
                    d.styles_mut().paragraph.push(answer_style());
                    Ok(())
                })
                .unwrap();
            }
            if caret {
                s.execute("text.select", &json!({"story": to.0, "anchor": 1, "focus": 1})).unwrap();
            }
            s.execute("edit.paste", &json!({})).unwrap();
            let d = &s.doc().unwrap().doc;
            let at = format!("object: {object}, at a caret: {caret}, on the text too: {tagged}, style here: {here}");
            assert!(d.styles.para("Answer text").is_some(), "{at}");
            assert_eq!(d.conditions.iter().map(|c| (c.name.as_str(), c.visible)).collect::<Vec<_>>(), [("Answers", here)], "{at}");
        }
    }
}

/// Change to the clipboard in footnote text leaves the copied tables out, and so the conditions
/// only their cells are under.
#[test]
fn a_change_in_footnote_text_brings_no_condition_of_a_table_left_out() {
    for (find, brought) in [("x", false), ("b", true)] {
        let (mut s, to) = conditional_copy(false, |s, story| {
            s.execute("text.select", &json!({"story": story.0, "anchor": 9, "focus": 9})).unwrap();
            s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
            s.edit(|d, _| {
                let table = d.story_mut(story).unwrap().tables.values_mut().next().unwrap();
                let text = &mut std::sync::Arc::make_mut(table).cells[0].text;
                text.insert(0, "Cell");
                text.format_chars(0..4, |f| f.over.conditions = answers());
                Ok(())
            })
            .unwrap();
        });
        s.execute("text.select", &json!({"story": to.0, "anchor": 1, "focus": 1})).unwrap();
        s.execute("footnote.insert", &json!({"text": "x"})).unwrap();
        let r = s.execute("find.change", &json!({"find": find, "change": "^c", "scope": "document"})).unwrap();
        assert_eq!(r["count"], 1, "{find}: {r}");
        assert_eq!(!s.doc().unwrap().doc.conditions.is_empty(), brought, "{find}: {r}");
        s.doc().unwrap().doc.check().unwrap();
    }
}
