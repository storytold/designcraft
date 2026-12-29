use designcraft_doc::{Hyperlink, HyperlinkDest, HyperlinkSource, StoryId, TABLE_ANCHOR};

use super::*;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    s
}

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap_or_else(|e| panic!("{command} {p}: {e}"))
}

/// A text frame `y` down the page: its id and its story.
fn frame(s: &mut Session, y: f64, text: &str) -> (u64, StoryId) {
    let r = run(s, "frame.create", json!({"rect": [72, y, 500, y + 90.0], "content": "text", "text": text}));
    (r["id"].as_u64().unwrap(), StoryId(r["story"].as_u64().unwrap()))
}

fn text(s: &Session, sid: StoryId) -> String {
    s.doc().unwrap().doc.story(sid).unwrap().text.clone()
}

/// Select `what` in the story.
fn select(s: &mut Session, sid: StoryId, what: &str) {
    let at = text(s, sid).find(what).unwrap();
    run(s, "text.select", json!({"story": sid.0, "anchor": at, "focus": at + what.len()}));
}

fn select_all(s: &mut Session, sid: StoryId) {
    let end = text(s, sid).len();
    run(s, "text.select", json!({"story": sid.0, "anchor": 0, "focus": end}));
}

fn caret(s: &mut Session, sid: StoryId, at: usize) {
    run(s, "text.select", json!({"story": sid.0, "anchor": at, "focus": at}));
}

fn link(s: &mut Session, sid: StoryId, what: &str, url: &str) {
    select(s, sid, what);
    run(s, "hyperlink.create", json!({"url": url}));
}

fn add(s: &mut Session, source: HyperlinkSource, dest: HyperlinkDest) {
    s.edit(|d, _| {
        let id = d.alloc();
        d.hyperlinks.push(Hyperlink { id, name: "link".into(), source: source.clone(), dest: dest.clone(), visible: false });
        Ok(Value::Null)
    })
    .unwrap();
}

/// The story's linked text with where each link goes, in text order.
fn links(s: &Session, sid: StoryId) -> Vec<(String, String)> {
    let d = &s.doc().unwrap().doc;
    d.check().unwrap();
    let ids: std::collections::HashSet<u64> = d.hyperlinks.iter().map(|h| h.id).collect();
    assert_eq!(ids.len(), d.hyperlinks.len(), "each link has an id of its own");
    let on = |h: &Hyperlink| match h.source {
        HyperlinkSource::Text { story, start, end } if story == sid => Some((start, end, h.dest.label())),
        _ => None,
    };
    let mut found: Vec<_> = d.hyperlinks.iter().filter_map(on).collect();
    found.sort();
    found.into_iter().map(|(a, b, dest)| (d.story(sid).unwrap().text[a..b].to_string(), dest)).collect()
}

fn pair(text: &str, dest: &str) -> (String, String) {
    (text.into(), dest.into())
}

const URL: &str = "https://example.com/more";

#[test]
fn copied_or_cut_text_keeps_its_links_where_it_is_pasted() {
    for command in ["edit.copy", "edit.cut"] {
        let mut s = session();
        let (_, from) = frame(&mut s, 72.0, "Read more here");
        let (_, to) = frame(&mut s, 200.0, "Zwölf: ");
        link(&mut s, from, "more", URL);
        // The copied part of a link is what is linked in the copy.
        select(&mut s, from, "ore he");
        run(&mut s, command, json!({}));
        let end = text(&s, to).len();
        caret(&mut s, to, end);
        run(&mut s, "edit.paste", json!({}));
        run(&mut s, "edit.paste", json!({}));
        assert_eq!(text(&s, to), "Zwölf: ore heore he");
        assert_eq!(links(&s, to), [pair("ore", URL), pair("ore", URL)], "{command}");
        assert_eq!(links(&s, from), [pair(if command == "edit.cut" { "m" } else { "more" }, URL)]);
        // Without an insertion point the text gets a frame, and its links there.
        run(&mut s, "edit.deselectAll", json!({}));
        let r = run(&mut s, "edit.paste", json!({"text": "ore he"}));
        assert_eq!(links(&s, StoryId(r["story"].as_u64().unwrap())), [pair("ore", URL)], "{command}");
    }
}

#[test]
fn text_dragged_to_a_copy_keeps_its_links() {
    let mut s = session();
    let (fid, sid) = frame(&mut s, 72.0, "Read more here");
    link(&mut s, sid, "more", URL);
    let at = |s: &Session, b: usize| {
        let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
        let l = &cs.frames[0].lines[0];
        let g = l.glyphs.iter().find(|g| g.byte == b).unwrap();
        json!([g.x + g.adv * 0.25, l.baseline - 3.0])
    };
    select(&mut s, sid, "more ");
    let press = at(&s, 6);
    run(&mut s, "text.placeCaret", json!({"frame": fid, "point": press}));
    let drop = at(&s, 0);
    run(&mut s, "text.release", json!({"frame": fid, "point": drop, "moved": true, "copy": true}));
    assert_eq!(text(&s, sid), "more Read more here");
    assert_eq!(links(&s, sid), [pair("more", URL), pair("more", URL)]);

    // With a table, which starts a paragraph where the text goes.
    let (fid, sid) = frame(&mut s, 200.0, "Some words\n\nRead more");
    caret(&mut s, sid, "Some words\n".len());
    run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    link(&mut s, sid, "more", URL);
    link(&mut s, sid, "words", "https://example.com/words");
    let all = text(&s, sid);
    let from = all.find(TABLE_ANCHOR).unwrap();
    run(&mut s, "text.select", json!({"story": sid.0, "anchor": from, "focus": all.len()}));
    let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
    let at = |b: usize| {
        let (l, g) = cs.frames[0].lines.iter().find_map(|l| Some((l, l.glyphs.iter().find(|g| g.byte == b)?))).unwrap();
        json!([g.x + g.adv * 0.25, l.baseline - 3.0])
    };
    run(&mut s, "text.placeCaret", json!({"frame": fid, "point": at(all.find("more").unwrap() + 1)}));
    run(&mut s, "text.release", json!({"frame": fid, "point": at("Some ".len()), "moved": true, "copy": true}));
    assert_eq!(links(&s, sid), [pair("more", URL), pair("words", "https://example.com/words"), pair("more", URL)], "{:?}", text(&s, sid));
}

/// A point of the frame where a click puts the caret as `there` says.
fn point(s: &mut Session, frame: u64, y: f64, there: impl Fn(&designcraft_doc::TextSel) -> bool) -> Value {
    let points = (0..90).step_by(3).flat_map(|dy| (0..430).step_by(3).map(move |dx| json!([72.5 + f64::from(dx), y + 0.5 + f64::from(dy)])));
    let found = points.into_iter().find(|p| {
        run(s, "edit.deselectAll", json!({}));
        run(s, "text.placeCaret", json!({"frame": frame, "point": p}));
        s.doc().unwrap().selection.text.is_some_and(|t| there(&t))
    });
    found.expect("a point there")
}

/// A return parts a table from the one it is dropped at: the links after it move with their text.
#[test]
fn links_move_with_their_text_when_a_table_is_dropped_next_to_another_one() {
    let mut s = session();
    let (fid, sid) = frame(&mut s, 72.0, "Some\n\nRead more");
    caret(&mut s, sid, "Some\n".len());
    run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    link(&mut s, sid, "more", URL);
    let table = text(&s, sid).find(TABLE_ANCHOR).unwrap();
    let press = point(&mut s, fid, 72.0, |t| t.cell.is_none() && t.focus == table + 5);
    let drop = point(&mut s, fid, 72.0, |t| t.cell.is_none() && t.focus == table + TABLE_ANCHOR.len_utf8());
    run(&mut s, "text.select", json!({"story": sid.0, "anchor": table, "focus": table + 7}));
    run(&mut s, "text.placeCaret", json!({"frame": fid, "point": press}));
    run(&mut s, "text.release", json!({"frame": fid, "point": drop, "moved": true, "copy": true}));
    assert_eq!(text(&s, sid).matches(TABLE_ANCHOR).count(), 2);
    assert_eq!(links(&s, sid), [pair("more", URL)], "{:?}", text(&s, sid));
}

/// Text has one link: a file can't hold one inside another.
#[test]
fn text_pasted_into_a_link_belongs_to_it_and_text_pasted_over_one_brings_its_own() {
    let mut s = session();
    let (_, from) = frame(&mut s, 72.0, "Read more here");
    let (_, to) = frame(&mut s, 200.0, "See this page");
    link(&mut s, from, "more", URL);
    link(&mut s, to, "this page", "https://example.com/page");
    select(&mut s, from, "more");
    run(&mut s, "edit.copy", json!({}));
    caret(&mut s, to, "See this ".len());
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(links(&s, to), [pair("this morepage", "https://example.com/page")]);
    select(&mut s, to, "this morepage");
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(links(&s, to), [pair("more", URL)]);
    // Text without a link takes the one it replaces, as before.
    select(&mut s, from, "Read");
    run(&mut s, "edit.copy", json!({}));
    select(&mut s, to, "more");
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(links(&s, to), [pair("Read", URL)]);
}

/// Linked text pasted over a part of a link: each keeps its own.
#[test]
fn linked_text_pasted_over_the_end_or_the_start_of_a_link_leaves_it_the_rest() {
    let page = "https://example.com/page";
    let mut s = session();
    let (_, from) = frame(&mut s, 72.0, "Read more here");
    link(&mut s, from, "more", URL);
    let (_, to) = frame(&mut s, 200.0, "See this page now");
    link(&mut s, to, "this page", page);
    let paste_over = |s: &mut Session, copied: &str, over: &str| {
        select(s, from, copied);
        run(s, "edit.copy", json!({}));
        select(s, to, over);
        run(s, "edit.paste", json!({}));
        let found = links(s, to);
        run(s, "edit.undo", json!({}));
        found
    };
    assert_eq!(paste_over(&mut s, "more", "page now"), [pair("this ", page), pair("more", URL)]);
    assert_eq!(paste_over(&mut s, "more", "See this"), [pair("more", URL), pair(" page", page)]);
    assert_eq!(paste_over(&mut s, "more", "See this page now"), [pair("more", URL)]);
    // Only text of the link replaced, also up to its end: the new text belongs to it.
    assert_eq!(paste_over(&mut s, "more", "page"), [pair("this more", page)]);
    assert_eq!(paste_over(&mut s, "more", "this"), [pair("more page", page)]);
    // Text without a link of its own stays in the link whose end it replaces.
    assert_eq!(paste_over(&mut s, "Read", "page now"), [pair("this Read", page)]);
    // At a link's first letter nothing of the link is replaced.
    select(&mut s, from, "more");
    run(&mut s, "edit.copy", json!({}));
    caret(&mut s, to, "See ".len());
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(links(&s, to), [pair("more", URL), pair("this page", page)]);
}

/// Text and a table put before the table of the same paragraph: the return that parts the two
/// tables goes in after the text that was there, which keeps its link.
#[test]
fn a_return_put_in_after_the_text_that_was_there_does_not_move_its_link() {
    let after = "https://example.com/after";
    let mut s = session();
    let (_, from) = frame(&mut s, 200.0, "here");
    select_all(&mut s, from);
    run(&mut s, "edit.copy", json!({}));
    let (_, sid) = frame(&mut s, 72.0, "\nRead more");
    caret(&mut s, sid, 0);
    run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    caret(&mut s, sid, 0);
    run(&mut s, "edit.paste", json!({}));
    assert!(text(&s, sid).starts_with(&format!("here{TABLE_ANCHOR}\n")), "{:?}", text(&s, sid));
    link(&mut s, sid, "here", URL);
    link(&mut s, sid, "more", after);
    run(&mut s, "text.select", json!({"story": sid.0, "anchor": 0, "focus": 4 + TABLE_ANCHOR.len_utf8()}));
    run(&mut s, "edit.copy", json!({}));
    caret(&mut s, sid, 0);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(text(&s, sid).matches(TABLE_ANCHOR).count(), 2);
    assert_eq!(links(&s, sid), [pair("here", URL), pair("here", URL), pair("more", after)], "{:?}", text(&s, sid));
}

/// On a path a table becomes text, and an empty one leaves none for its link.
#[test]
fn a_replaced_link_stays_when_no_link_comes_with_the_text() {
    let mut s = session();
    let (_, from) = frame(&mut s, 72.0, "Read\n\nmore");
    caret(&mut s, from, 5);
    run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    let table = text(&s, from).find(TABLE_ANCHOR).unwrap();
    let source = HyperlinkSource::Text { story: from, start: table, end: table + TABLE_ANCHOR.len_utf8() };
    add(&mut s, source, HyperlinkDest::Url(URL.into()));
    run(&mut s, "text.select", json!({"story": from.0, "anchor": 0, "focus": table + TABLE_ANCHOR.len_utf8()}));
    run(&mut s, "edit.copy", json!({}));
    let line = run(&mut s, "line.create", json!({"a": [100, 600], "b": [400, 600]}))["id"].clone();
    let path = StoryId(run(&mut s, "type.onPath", json!({"id": line, "text": "On the line"}))["story"].as_u64().unwrap());
    let old = "https://example.com/old";
    link(&mut s, path, "the", old);
    select(&mut s, path, "the");
    run(&mut s, "edit.paste", json!({}));
    let now = text(&s, path);
    let pasted = now.strip_prefix("On ").and_then(|t| t.strip_suffix(" line")).unwrap();
    assert!(pasted.starts_with("Read"), "{now:?}");
    assert_eq!(links(&s, path), [pair(pasted, old)]);
}

/// A page or an anchor of one document means nothing in another one.
#[test]
fn links_to_pages_and_anchors_stay_in_their_document() {
    let mut s = session();
    let (_, sid) = frame(&mut s, 72.0, "web page near far");
    caret(&mut s, sid, "web page near".len());
    run(&mut s, "anchor.create", json!({"name": "near"}));
    caret(&mut s, sid, 0);
    run(&mut s, "anchor.create", json!({"name": "far"}));
    let id = |s: &Session, k: usize| s.doc().unwrap().doc.story(sid).unwrap().anchors[k].id;
    let (far, near) = (id(&s, 0), id(&s, 1));
    let dests = [
        ("web", HyperlinkDest::Url(URL.into())),
        ("page", HyperlinkDest::Page(1)),
        ("nea", HyperlinkDest::Anchor(near)),
        ("far", HyperlinkDest::Anchor(far)),
    ];
    for (what, dest) in dests {
        let at = text(&s, sid).find(what).unwrap();
        add(&mut s, HyperlinkSource::Text { story: sid, start: at, end: at + what.len() }, dest);
    }
    // All of it but the first anchor.
    let whole = text(&s, sid);
    select(&mut s, sid, &whole[designcraft_doc::ANCHOR_MARK.len_utf8()..]);
    run(&mut s, "edit.copy", json!({}));
    let (_, to) = frame(&mut s, 200.0, "To ");
    caret(&mut s, to, 0);
    run(&mut s, "anchor.create", json!({"name": "before"}));
    let end = text(&s, to).len();
    caret(&mut s, to, end);
    run(&mut s, "edit.paste", json!({}));
    let pasted = |s: &Session, to: StoryId| {
        let d = &s.doc().unwrap().doc;
        let on = |h: &&Hyperlink| matches!(h.source, HyperlinkSource::Text { story, .. } if story == to);
        (d.hyperlinks.iter().filter(on).map(|h| h.dest.clone()).collect::<Vec<_>>(), d.story(to).unwrap().anchors.last().unwrap().id)
    };
    let (found, copy) = pasted(&s, to);
    assert_ne!(copy, near);
    let web = HyperlinkDest::Url(URL.into());
    assert_eq!(found, [web.clone(), HyperlinkDest::Page(1), HyperlinkDest::Anchor(copy), HyperlinkDest::Anchor(far)]);
    run(&mut s, "file.new", json!({"pages": 2}));
    let (_, to) = frame(&mut s, 72.0, "");
    caret(&mut s, to, 0);
    run(&mut s, "edit.paste", json!({}));
    let (found, copy) = pasted(&s, to);
    assert_eq!(found, [web, HyperlinkDest::Anchor(copy)]);
}

/// A linked frame anchored in the text at `at` of the story or cell the caret is in, with a link on
/// its own text.
fn anchored(s: &mut Session, at: Value) {
    let (note, note_sid) = frame(s, 400.0, "Note");
    link(s, note_sid, "ote", "https://example.com/note");
    add(s, HyperlinkSource::Item { id: ItemId(note) }, HyperlinkDest::Page(1));
    run(s, "hyperlink.create", json!({"ids": [note], "url": "https://example.com/frame"}));
    let mut p = json!({"ids": [note], "position": "inline"});
    p.as_object_mut().unwrap().extend(at.as_object().unwrap().clone());
    run(s, "anchored.insert", p);
}

/// The copy of a frame anchored in the text has an anchor of its own, which the copied link goes to.
#[test]
fn a_link_to_an_anchor_in_an_anchored_frame_goes_to_the_copied_frame() {
    let mut s = session();
    let (note, note_sid) = frame(&mut s, 400.0, "Note\nSee ");
    let end = text(&s, note_sid).len();
    caret(&mut s, note_sid, end);
    // Its cross-reference makes the anchor.
    run(&mut s, "xref.insert", json!({"paragraph": "Note"}));
    let (_, sid) = frame(&mut s, 72.0, "See the note ");
    run(&mut s, "anchored.insert", json!({"ids": [note], "position": "inline", "story": sid.0, "pos": 13}));
    let anchor = s.doc().unwrap().doc.story(note_sid).unwrap().anchors[0].id;
    add(&mut s, HyperlinkSource::Text { story: sid, start: 4, end: 12 }, HyperlinkDest::Anchor(anchor));
    select_all(&mut s, sid);
    run(&mut s, "edit.copy", json!({}));
    for other in [false, true] {
        if other {
            run(&mut s, "file.new", json!({"pages": 1}));
            // Each story has an anchor, so whatever number the copied one had is one here.
            for k in 0..4 {
                let (_, sid) = frame(&mut s, 100.0 * f64::from(k), "Text");
                caret(&mut s, sid, 0);
                run(&mut s, "anchor.create", json!({"name": format!("anchor {k}")}));
            }
        }
        let (_, to) = frame(&mut s, 600.0, "");
        caret(&mut s, to, 0);
        run(&mut s, "edit.paste", json!({}));
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        let shown = d.anchored_items().iter().find(|(st, _)| *st == to).unwrap().1.text_frame().unwrap().story;
        let copied = d.story(shown).unwrap();
        let copy = copied.anchors[0].id;
        assert_ne!(copy, anchor);
        assert_eq!(copied.xrefs[0].target, copy);
        let on = |h: &&Hyperlink| matches!(h.source, HyperlinkSource::Text { story, .. } if story == to);
        assert_eq!(d.hyperlinks.iter().filter(on).map(|h| h.dest.clone()).collect::<Vec<_>>(), [HyperlinkDest::Anchor(copy)]);
        assert_eq!(d.stories.values().flat_map(|st| &st.anchors).filter(|a| a.id == copy).count(), 1, "no other anchor has its number");
    }
}

/// How many anchored objects the document has, and how many of them have the links of [`anchored`]: to
/// an address, on their text, and to a page.
fn anchored_links(s: &Session) -> (usize, usize, usize, usize) {
    let d = &s.doc().unwrap().doc;
    d.check().unwrap();
    let items = d.anchored_items();
    let count = |source: &dyn Fn(&designcraft_doc::Item) -> HyperlinkSource, dest: HyperlinkDest| {
        items.iter().filter(|(_, i)| d.hyperlinks.iter().any(|h| h.source == source(i) && h.dest == dest)).count()
    };
    let item = |i: &designcraft_doc::Item| HyperlinkSource::Item { id: i.id };
    let note = |i: &designcraft_doc::Item| HyperlinkSource::Text { story: i.text_frame().unwrap().story, start: 1, end: 4 };
    let url = |u: &str| HyperlinkDest::Url(format!("https://example.com/{u}"));
    (items.len(), count(&item, url("frame")), count(&note, url("note")), count(&item, HyperlinkDest::Page(1)))
}

#[test]
fn objects_anchored_in_copied_text_and_cells_keep_their_links() {
    let mut s = session();
    let (_, sid) = frame(&mut s, 72.0, "Before after");
    anchored(&mut s, json!({"story": sid.0, "pos": 7}));
    assert_eq!(anchored_links(&s), (1, 1, 1, 1));
    select_all(&mut s, sid);
    run(&mut s, "edit.copy", json!({}));
    caret(&mut s, sid, 0);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(anchored_links(&s), (2, 2, 2, 2));

    // Dragged to a copy.
    let mut s = session();
    let (fid, sid) = frame(&mut s, 72.0, "Before after");
    anchored(&mut s, json!({"story": sid.0, "pos": 7}));
    let tail = text(&s, sid)[2..].to_string();
    select(&mut s, sid, &tail);
    let points = [3, 0].map(|b| {
        let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
        let (l, g) = cs.frames[0].lines.iter().find_map(|l| Some((l, l.glyphs.iter().find(|g| g.byte == b)?))).unwrap();
        json!([g.x + g.adv * 0.25, l.baseline - 1.0])
    });
    run(&mut s, "text.placeCaret", json!({"frame": fid, "point": points[0]}));
    run(&mut s, "text.release", json!({"frame": fid, "point": points[1], "moved": true, "copy": true}));
    assert_eq!(anchored_links(&s), (2, 2, 2, 2), "{:?}", text(&s, sid));

    // In a table: its cells over others, and a row as a new one.
    let mut s = session();
    let (_, sid) = frame(&mut s, 72.0, "");
    caret(&mut s, sid, 0);
    let table = run(&mut s, "table.insert", json!({"rows": 2, "cols": 2}))["table"].clone();
    s.edit(|d, _| {
        let id = d.story(sid).unwrap().paras.iter().find_map(|p| p.table).unwrap();
        d.story_mut(sid).unwrap().find_table_mut(id).unwrap().cell_mut(0, 0).unwrap().text.insert(0, "x");
        Ok(Value::Null)
    })
    .unwrap();
    anchored(&mut s, json!({"story": sid.0, "table": table, "row": 0, "col": 0, "pos": 1}));
    assert_eq!(anchored_links(&s), (1, 1, 1, 1));
    run(&mut s, "table.select", json!({"story": sid.0, "table": table, "row": 0, "col": 0, "what": "cell"}));
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "table.select", json!({"story": sid.0, "table": table, "row": 1, "col": 1, "what": "cell"}));
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(anchored_links(&s), (2, 2, 2, 2));
    run(&mut s, "table.selectRow", json!({"story": sid.0, "table": table, "row": 0}));
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "table.pasteAfter", json!({}));
    assert_eq!(anchored_links(&s), (3, 3, 3, 3));
    // The page is one of this document.
    run(&mut s, "file.new", json!({"pages": 2}));
    let (_, sid) = frame(&mut s, 72.0, "");
    caret(&mut s, sid, 0);
    run(&mut s, "table.insert", json!({"rows": 2, "cols": 2}));
    run(&mut s, "table.pasteAfter", json!({}));
    assert_eq!(anchored_links(&s), (1, 1, 1, 0));
}

/// A copied cell that lands where a merge covers the table is left out, and so are its objects,
/// their stories and their links.
#[test]
fn a_cell_left_out_by_a_merge_leaves_no_links_behind() {
    let mut s = session();
    let (_, sid) = frame(&mut s, 72.0, "");
    caret(&mut s, sid, 0);
    let table = run(&mut s, "table.insert", json!({"rows": 2, "cols": 2}))["table"].clone();
    anchored(&mut s, json!({"story": sid.0, "table": table, "row": 0, "col": 1, "pos": 0}));
    let cells = |row: usize| json!({"story": sid.0, "table": table, "rows": [row, row], "cols": [0, 1]});
    let counts = |s: &Session| (anchored_links(s), s.doc().unwrap().doc.hyperlinks.len(), s.doc().unwrap().doc.stories.len());
    let before = counts(&s);
    run(&mut s, "table.select", cells(0));
    run(&mut s, "edit.copy", json!({}));
    // Two cells take the object with its links, a merged one has no place for it.
    run(&mut s, "table.select", cells(1));
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(anchored_links(&s), (2, 2, 2, 2));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "table.select", cells(1));
    run(&mut s, "table.merge", json!({}));
    run(&mut s, "table.select", json!({"story": sid.0, "table": table, "row": 1, "col": 0, "what": "cell"}));
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(counts(&s), before);
}

/// Paragraphs that the paste puts around a table, and tables that become text on a path, move the
/// text after them.
#[test]
fn links_stay_on_their_words_next_to_a_table() {
    let mut s = session();
    let (_, sid) = frame(&mut s, 72.0, "\nRead more here");
    caret(&mut s, sid, 0);
    run(&mut s, "table.insert", json!({"rows": 2, "cols": 2}));
    s.edit(|d, _| {
        let id = d.story(sid).unwrap().paras.iter().find_map(|p| p.table).unwrap();
        d.story_mut(sid).unwrap().find_table_mut(id).unwrap().cell_mut(0, 0).unwrap().text.insert(0, "In a cell");
        Ok(Value::Null)
    })
    .unwrap();
    link(&mut s, sid, "more", URL);
    assert!(text(&s, sid).starts_with(TABLE_ANCHOR), "{:?}", text(&s, sid));
    select_all(&mut s, sid);
    run(&mut s, "edit.copy", json!({}));
    let (_, to) = frame(&mut s, 200.0, "Start end");
    caret(&mut s, to, 6);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(links(&s, to), [pair("more", URL)], "{:?}", text(&s, to));
    let line = run(&mut s, "line.create", json!({"a": [100, 600], "b": [400, 600]}))["id"].clone();
    let path = StoryId(run(&mut s, "type.onPath", json!({"id": line, "text": "On the line "}))["story"].as_u64().unwrap());
    caret(&mut s, path, 3);
    run(&mut s, "edit.paste", json!({}));
    assert!(!text(&s, path).contains(TABLE_ANCHOR));
    assert_eq!(links(&s, path), [pair("more", URL)], "{:?}", text(&s, path));
    // Right after a table's anchor, where the paste starts a paragraph.
    select(&mut s, sid, "more here");
    run(&mut s, "edit.copy", json!({}));
    for at in [0, TABLE_ANCHOR.len_utf8()] {
        caret(&mut s, sid, at);
        run(&mut s, "edit.paste", json!({}));
        assert_eq!(links(&s, sid), [pair("more", URL), pair("more", URL)], "{at}: {:?}", text(&s, sid));
        run(&mut s, "edit.undo", json!({}));
    }
    // A table pasted right after another one: a return parts them.
    select_all(&mut s, sid);
    run(&mut s, "edit.copy", json!({}));
    caret(&mut s, sid, TABLE_ANCHOR.len_utf8());
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(links(&s, sid), [pair("more", URL), pair("more", URL)], "{:?}", text(&s, sid));
    // Text before the table in its paragraph: the return goes between that text and the table.
    let (_, tables) = frame(&mut s, 250.0, "\nRead more here");
    caret(&mut s, tables, 0);
    run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    link(&mut s, tables, "more", URL);
    select(&mut s, sid, "here");
    run(&mut s, "edit.copy", json!({}));
    caret(&mut s, tables, 0);
    run(&mut s, "edit.paste", json!({}));
    let table = text(&s, tables).find(TABLE_ANCHOR).unwrap();
    assert_eq!(table, 4);
    let other = "https://example.com/other";
    link(&mut s, tables, "here", other);
    s.edit(|d, _| {
        let more = d.hyperlinks.iter_mut().find(|h| matches!(h.source, HyperlinkSource::Text { story, .. } if story == tables)).unwrap();
        more.source = HyperlinkSource::Text { story: tables, start: table, end: d.stories[&tables].text.find(" here").unwrap() };
        Ok(Value::Null)
    })
    .unwrap();
    select_all(&mut s, tables);
    run(&mut s, "edit.copy", json!({}));
    let (_, to) = frame(&mut s, 300.0, "\nend");
    caret(&mut s, to, 0);
    run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    caret(&mut s, to, TABLE_ANCHOR.len_utf8());
    run(&mut s, "edit.paste", json!({}));
    let linked = format!("{TABLE_ANCHOR}\nRead more");
    assert_eq!(links(&s, to), [pair("here", other), pair(&linked, URL)], "{:?}", text(&s, to));
    // The text between two tables replaced.
    let (_, tables) = frame(&mut s, 350.0, "\nand\n\nRead more here");
    for at in [5, 0] {
        caret(&mut s, tables, at);
        run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    }
    link(&mut s, tables, "more", URL);
    select(&mut s, tables, "\nand\n");
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(links(&s, tables).last(), Some(&pair("more", URL)), "{:?}", text(&s, tables));
    // A copy that ends with the table.
    let (_, last) = frame(&mut s, 300.0, "Read more\n");
    let end = text(&s, last).len();
    caret(&mut s, last, end);
    run(&mut s, "table.insert", json!({"rows": 2, "cols": 2}));
    link(&mut s, last, "more", URL);
    let end = text(&s, last).find(TABLE_ANCHOR).unwrap() + TABLE_ANCHOR.len_utf8();
    run(&mut s, "text.select", json!({"story": last.0, "anchor": 0, "focus": end}));
    run(&mut s, "edit.copy", json!({}));
    let (_, to) = frame(&mut s, 400.0, "Start end");
    caret(&mut s, to, 6);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(links(&s, to), [pair("more", URL)], "{:?}", text(&s, to));
}

/// The text of a cell has no links, whatever the story has at the same place.
#[test]
fn text_copied_or_pasted_in_a_cell_has_no_link() {
    let mut s = session();
    let (fid, sid) = frame(&mut s, 72.0, "Read more here\n");
    link(&mut s, sid, "Read more", URL);
    let end = text(&s, sid).len();
    caret(&mut s, sid, end);
    run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    run(&mut s, "text.insert", json!({"text": "In a cell"}));
    let in_cell = |s: &mut Session, anchor: usize, focus: usize, cell| {
        s.edit(|_, sel| {
            sel.text = Some(designcraft_doc::TextSel { story: sid, anchor, focus, frame: None, cell });
            Ok(Value::Null)
        })
        .unwrap();
    };
    let cell = s.doc().unwrap().selection.text.unwrap().cell;
    assert!(cell.is_some());
    let cell_text = |s: &Session| s.doc().unwrap().doc.text_story(sid, cell).unwrap().text.clone();
    in_cell(&mut s, 0, 4, cell);
    assert_eq!(run(&mut s, "edit.copy", json!({}))["text"], "In a");
    let (_, to) = frame(&mut s, 300.0, "");
    caret(&mut s, to, 0);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!((text(&s, to), links(&s, to)), ("In a".to_string(), vec![]));

    let before = [pair("Read more", URL)];
    select(&mut s, sid, "more here");
    run(&mut s, "edit.copy", json!({}));
    in_cell(&mut s, 9, 9, cell);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!((cell_text(&s), links(&s, sid)), ("In a cellmore here".to_string(), before.to_vec()));

    let press = point(&mut s, fid, 72.0, |t| t.cell == cell && t.focus == 1);
    let drop = point(&mut s, fid, 72.0, |t| t.cell == cell && t.focus == 16);
    in_cell(&mut s, 0, 4, cell);
    run(&mut s, "text.placeCaret", json!({"frame": fid, "point": press}));
    run(&mut s, "text.release", json!({"frame": fid, "point": drop, "moved": true, "copy": true}));
    assert_eq!((cell_text(&s), links(&s, sid)), ("In a cellmore heIn are".to_string(), before.to_vec()));
}
