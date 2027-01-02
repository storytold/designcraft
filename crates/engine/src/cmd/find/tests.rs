use serde_json::json;

use crate::Session;

#[test]
fn find_and_change_text_and_grep() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Call 555-1234 or 555-9876.\nColour and colour."}))
        .unwrap();
    let m = s.execute("find.find", &json!({"find": "colour"})).unwrap();
    assert_eq!(m.as_array().unwrap().len(), 2);
    let m = s.execute("find.find", &json!({"find": "colour", "caseSensitive": true})).unwrap();
    assert_eq!(m.as_array().unwrap().len(), 1);
    let r = s.execute("find.change", &json!({"find": r"(\d{3})-(\d{4})", "change": "($1) $2", "grep": true})).unwrap();
    assert_eq!(r["count"], 2);
    let r = s.execute("find.change", &json!({"find": "colour", "change": "color", "attrs": {"fontStyle": "Italic"}})).unwrap();
    assert_eq!(r["count"], 2);
    let d = s.execute("document.inspect", &json!({})).unwrap();
    let sid = d["stories"][0]["id"].as_u64().unwrap();
    let text = s.execute("story.get", &json!({"story": sid})).unwrap()["text"].as_str().unwrap().to_string();
    assert_eq!(text, "Call (555) 1234 or (555) 9876.\ncolor and color.");
    // Paragraph metacharacter in text mode.
    assert_eq!(s.execute("find.find", &json!({"find": ".^pc"})).unwrap().as_array().unwrap().len(), 1);
    s.execute("find.next", &json!({"find": "or"})).unwrap();
    assert!(s.doc().unwrap().selection.text.is_some());
}

#[test]
fn change_first_changes_one_match_in_the_whole_document() {
    for grep in [false, true] {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        for y in [36, 336] {
            s.execute("frame.create", &json!({"rect": [36, y, 300, y + 200], "content": "text", "text": "red and red"})).unwrap();
        }
        let r = s.execute("find.change", &json!({"find": "red", "change": "blue", "first": true, "grep": grep})).unwrap();
        assert_eq!(r["count"], 1);
        assert_eq!(s.execute("find.find", &json!({"find": "blue"})).unwrap().as_array().unwrap().len(), 1);
        assert_eq!(s.execute("find.find", &json!({"find": "red"})).unwrap().as_array().unwrap().len(), 3);
    }
}

fn scope_session(text: &str) -> (Session, designcraft_doc::StoryId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [36, 36, 100, 100], "content": "text", "text": text})).unwrap();
    (s, designcraft_doc::StoryId(frame["story"].as_u64().unwrap()))
}

fn scope_select(s: &mut Session, sid: designcraft_doc::StoryId, a: usize, b: usize) {
    s.execute("text.select", &json!({"story": sid.0, "anchor": a, "focus": b})).unwrap();
}

fn scope_hit(s: &mut Session, p: &serde_json::Value, sid: designcraft_doc::StoryId, a: usize, b: usize) {
    assert_eq!(s.execute("find.next", p).unwrap(), json!({"story": sid.0, "start": a, "end": b}));
    let selected = s.doc().unwrap().selection.text.unwrap();
    assert_eq!((selected.story, selected.range(), selected.cell), (sid, a..b, None));
}

fn assert_document_change_scenarios() {
    for (texts, first, explicit, grep, expected, count) in [
        (vec!["red red", "red"], Some(true), false, false, vec!["blue red", "red"], 1),
        (vec!["keep", "red red", "red"], Some(true), false, false, vec!["keep", "blue red", "red"], 1),
        (vec!["keep", "other"], Some(true), false, false, vec!["keep", "other"], 0),
        (vec!["red red", "red"], Some(false), false, false, vec!["blue blue", "blue"], 3),
        (vec!["red red", "red"], None, false, false, vec!["blue blue", "blue"], 3),
        (vec!["red red", "red"], Some(true), true, false, vec!["blue red", "red"], 1),
        (vec!["red red", "red"], Some(false), true, false, vec!["blue blue", "red"], 2),
        (vec!["", "é🙂"], Some(true), false, true, vec!["X", "é🙂"], 1),
        (vec!["é", "🙂"], Some(false), false, true, vec!["XéX", "X🙂X"], 4),
    ] {
        let (mut s, sid) = scope_session(texts[0]);
        let mut sids = vec![sid];
        for text in texts.iter().skip(1) {
            let frame = s.execute("frame.create", &json!({"rect": [120, 36, 200, 100], "content": "text", "text": text})).unwrap();
            sids.push(designcraft_doc::StoryId(frame["story"].as_u64().unwrap()));
        }
        assert_eq!(s.doc().unwrap().doc.stories.keys().copied().collect::<Vec<_>>(), sids);
        // Document Change keeps canonical target order even with a later story current.
        scope_select(&mut s, *sids.last().unwrap(), 0, 0);
        let before = s.doc().unwrap().doc.clone();
        let mut p = json!({
            "find": if grep { "(?:)" } else { "red" },
            "change": if grep { "X" } else { "blue" },
            "scope": "document", "grep": grep
        });
        if let Some(first) = first {
            p["first"] = json!(first);
        }
        if explicit {
            p["story"] = json!(sid.0);
            p["scope"] = json!("selection");
        }
        if first == Some(true) && !explicit && !grep && texts.last() == Some(&"red") {
            let last = *sids.last().unwrap();
            scope_hit(&mut s, &p, last, 0, 3);
            let first_hit = sids[if texts.len() == 2 { 0 } else { 1 }];
            assert_eq!(
                s.execute("find.find", &p).unwrap(),
                json!([
                    {"story": first_hit.0, "start": 0, "end": 3, "text": "red"},
                    {"story": first_hit.0, "start": 4, "end": 7, "text": "red"},
                    {"story": last.0, "start": 0, "end": 3, "text": "red"}
                ]),
                "Count remains canonical after Next paints the later story"
            );
        }
        let selection = s.doc().unwrap().selection.clone();
        assert_eq!(s.execute("find.change", &p).unwrap(), json!({"count": count}));
        let st = s.doc().unwrap();
        assert_eq!(st.selection, selection);
        for (i, sid) in sids.iter().enumerate() {
            assert_eq!(st.doc.story(*sid).unwrap().text, expected[i]);
            if texts[i] == expected[i] {
                assert_eq!(st.doc.story(*sid), before.story(*sid), "untouched story {i} stays entirely unchanged");
            }
        }
        st.doc.check().unwrap();
    }
}

#[test]
fn find_scope_first_change_stops_after_first_matching_story_and_repairs_selection() {
    assert_document_change_scenarios();

    // Identical replacement is still one counted match, not a reason to visit another story.
    let (mut s, sid) = scope_session("red red");
    let other = s.execute("frame.create", &json!({"rect": [120, 36, 200, 100], "content": "text", "text": "red"})).unwrap();
    let other_sid = designcraft_doc::StoryId(other["story"].as_u64().unwrap());
    scope_select(&mut s, other_sid, 0, 3);
    let before = s.doc().unwrap().doc.clone();
    let selection = s.doc().unwrap().selection.clone();
    assert_eq!(s.execute("find.change", &json!({"find": "red", "change": "red", "scope": "document", "first": true})).unwrap(), json!({"count": 1}));
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "red red");
    assert_eq!(s.doc().unwrap().doc.story(other_sid), before.story(other_sid));
    assert_eq!(s.doc().unwrap().selection, selection);
    s.doc().unwrap().doc.check().unwrap();

    for reverse in [false, true] {
        let (mut s, sid) = scope_session("éX X");
        let other = s.execute("frame.create", &json!({"rect": [120, 36, 200, 100], "content": "text", "text": "X"})).unwrap();
        let other_sid = designcraft_doc::StoryId(other["story"].as_u64().unwrap());
        scope_select(&mut s, sid, if reverse { 3 } else { 2 }, if reverse { 2 } else { 3 });
        let before = s.doc().unwrap().doc.clone();
        let mut selection = s.doc().unwrap().selection.clone();
        let t = selection.text.as_mut().unwrap();
        (t.anchor, t.focus) = if reverse { (6, 2) } else { (2, 6) };
        let p = json!({"find": "X", "change": "🙂", "scope": "document", "first": true});
        assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 3);
        assert_eq!(s.execute("find.change", &p).unwrap(), json!({"count": 1}));
        let st = s.doc().unwrap();
        assert_eq!(st.doc.story(sid).unwrap().text, "é🙂 X");
        assert_eq!(st.doc.story(other_sid), before.story(other_sid));
        assert_eq!(st.selection, selection, "first-match exit must follow final UTF-8 repair");
        st.doc.check().unwrap();
        assert_eq!(
            s.execute("find.find", &json!({"find": "🙂", "scope": "selection"})).unwrap(),
            json!([{"story": sid.0, "start": 2, "end": 6, "text": "🙂"}])
        );
    }
}

#[test]
fn grep_keeps_a_hyperlink_inside_a_captured_phrase() {
    for (find, change, expected) in [("^(.*)$", "• $1", "• See here link now"), ("(here link)", "$1!", "See here link! now")] {
        let (mut s, sid) = scope_session("See here link now");
        scope_select(&mut s, sid, 9, 13);
        s.execute("hyperlink.create", &json!({"url": "https://example.invalid/guide"})).unwrap();
        let before = s.doc().unwrap().doc.clone();
        s.execute("find.change", &json!({"find": find, "grep": true, "change": change})).unwrap();
        let doc = &s.doc().unwrap().doc;
        assert_eq!(doc.story(sid).unwrap().text, expected);
        let start = expected.find("link").unwrap();
        let mut link = before.hyperlinks[0].clone();
        link.source = designcraft_doc::HyperlinkSource::Text { story: sid, start, end: start + 4 };
        assert_eq!(doc.hyperlinks, [link.clone()]);
        doc.check().unwrap();
        assert_eq!(s.execute("hyperlink.list", &json!({})).unwrap().as_array().unwrap().len(), 1);
        // Undo restores original text and offsets; redo and save/reopen preserve the moved link.
        s.execute("edit.undo", &json!({})).unwrap();
        let restored = &s.doc().unwrap().doc;
        assert_eq!(restored.story(sid), before.story(sid));
        assert_eq!(restored.hyperlinks, before.hyperlinks);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.hyperlinks, [link.clone()]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kept-link.designcraft");
        s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        let mut reopened = Session::new();
        reopened.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(reopened.doc().unwrap().doc.hyperlinks, [link]);
    }

    // Single-step Change (`found: true`) after `find.next`, plus multi-match Change All in a
    // non-zero-start selection (`r.start > 0`) with multibyte UTF-8 text.
    let (mut s, sid) = scope_session("é a link b; c link d; tail");
    scope_select(&mut s, sid, 5, 9);
    s.execute("hyperlink.create", &json!({"url": "https://example.invalid/first"})).unwrap();
    scope_select(&mut s, sid, 15, 19);
    s.execute("hyperlink.create", &json!({"url": "https://example.invalid/second"})).unwrap();
    // Single-step Change (`found: true`) inside selection starting at byte 3 (`r.start > 0`).
    scope_select(&mut s, sid, 3, 21);
    s.execute("find.next", &json!({"find": "(a link b)", "grep": true, "scope": "selection"})).unwrap();
    s.execute("find.change", &json!({"find": "(a link b)", "grep": true, "change": "» $1", "found": true, "scope": "selection"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "é » a link b; c link d; tail");
    // Multi-match Change All across both linked phrases in a non-zero-start selection.
    let sel_end = s.doc().unwrap().doc.story(sid).unwrap().text.len() - "; tail".len();
    scope_select(&mut s, sid, 3, sel_end);
    let r = s.execute("find.change", &json!({"find": "([ac] link [bd])", "grep": true, "change": "[$1]", "scope": "selection"})).unwrap();
    assert_eq!(r["count"], 2);
    let text = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
    assert_eq!(text, "é » [a link b]; [c link d]; tail");
    let first_start = text.find("link").unwrap();
    let second_start = text.rfind("link").unwrap();
    let sources: Vec<_> = s.doc().unwrap().doc.hyperlinks.iter().map(|h| h.source.clone()).collect();
    assert_eq!(
        sources,
        [
            designcraft_doc::HyperlinkSource::Text { story: sid, start: first_start, end: first_start + 4 },
            designcraft_doc::HyperlinkSource::Text { story: sid, start: second_start, end: second_start + 4 },
        ]
    );
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn grep_keeps_hyperlinks_for_each_unchanged_group_and_drops_unused_ones() {
    for change in ["• $1", "• $2"] {
        let (mut s, sid) = scope_session("x link link");
        scope_select(&mut s, sid, 7, 11);
        s.execute("hyperlink.create", &json!({"url": "https://example.invalid/second"})).unwrap();
        s.execute("find.change", &json!({"find": "^x (link) (link)$", "grep": true, "change": change})).unwrap();
        let doc = &s.doc().unwrap().doc;
        assert_eq!(doc.story(sid).unwrap().text, "• link");
        if change == "• $1" {
            assert!(doc.hyperlinks.is_empty());
        } else {
            assert_eq!(doc.hyperlinks.len(), 1);
            assert_eq!(doc.hyperlinks[0].source, designcraft_doc::HyperlinkSource::Text { story: sid, start: 4, end: 8 });
            assert_eq!(doc.hyperlinks[0].dest, designcraft_doc::HyperlinkDest::Url("https://example.invalid/second".into()));
        }
    }

    // A hyperlink at the very start of the match (`s == del_range.start`) on an unused group must be pruned, not stretched.
    let (mut s, sid) = scope_session("link link");
    scope_select(&mut s, sid, 0, 4);
    s.execute("hyperlink.create", &json!({"url": "https://example.invalid/dropped"})).unwrap();
    s.execute("find.change", &json!({"find": "^(link) (link)$", "grep": true, "change": "• $2"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "• link");
    assert!(s.doc().unwrap().doc.hyperlinks.is_empty());

    // Multiple non-overlapping groups (including reordered groups) keep each group's hyperlinks.
    let (mut s, sid) = scope_session("alpha beta");
    scope_select(&mut s, sid, 0, 5);
    s.execute("hyperlink.create", &json!({"url": "https://example.invalid/alpha"})).unwrap();
    scope_select(&mut s, sid, 6, 10);
    s.execute("hyperlink.create", &json!({"url": "https://example.invalid/beta"})).unwrap();
    s.execute("find.change", &json!({"find": "^(alpha) (beta)$", "grep": true, "change": "$2 — $1"})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let text = &doc.story(sid).unwrap().text;
    assert_eq!(text, "beta — alpha");
    let alpha_at = text.find("alpha").unwrap();
    let beta_at = text.find("beta").unwrap();
    assert_eq!(doc.hyperlinks.len(), 2);
    assert_eq!(doc.hyperlinks[0].source, designcraft_doc::HyperlinkSource::Text { story: sid, start: alpha_at, end: alpha_at + 5 });
    assert_eq!(doc.hyperlinks[0].dest, designcraft_doc::HyperlinkDest::Url("https://example.invalid/alpha".into()));
    assert_eq!(doc.hyperlinks[1].source, designcraft_doc::HyperlinkSource::Text { story: sid, start: beta_at, end: beta_at + 4 });
    assert_eq!(doc.hyperlinks[1].dest, designcraft_doc::HyperlinkDest::Url("https://example.invalid/beta".into()));
    doc.check().unwrap();
}

#[test]
fn grep_keeps_a_data_merge_placeholder_inside_a_captured_phrase() {
    let (mut s, sid) = scope_session("See  now");
    let csv = "Name\nAda\nGrace\n";
    s.execute("data.source.select", &json!({"bytes": crate::cmd::base64_encode(csv.as_bytes()), "name": "people.csv"})).unwrap();
    s.execute("data.placeholder.add", &json!({"field": "Name", "role": "text", "story": sid.0, "at": 4})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "See <<Name>> now");
    let before_ph = s.doc().unwrap().doc.data_merge.placeholders.clone();
    assert_eq!(before_ph.len(), 1);
    s.execute("find.change", &json!({"find": "^(.*)$", "grep": true, "change": "• $1"})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let text = &doc.story(sid).unwrap().text;
    assert_eq!(text, "• See <<Name>> now");
    let start = text.find("<<Name>>").unwrap();
    assert_eq!(doc.data_merge.placeholders.len(), 1);
    let moved_anchor = designcraft_doc::PlaceholderAnchor::Text { story: sid, start, end: start + "<<Name>>".len() };
    assert_eq!(doc.data_merge.placeholders[0].anchor, moved_anchor);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.data_merge.placeholders, before_ph);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.data_merge.placeholders[0].anchor, moved_anchor);
    let merged = s.execute("data.merge", &json!({})).unwrap();
    assert_eq!(merged["records"], 2);
    let mut merged_texts: Vec<String> = s.doc().unwrap().doc.stories.values().map(|st| st.text.clone()).collect();
    merged_texts.sort();
    assert_eq!(merged_texts, ["• See Ada now", "• See Grace now"]);

    // Caret (zero-length) hyperlink placeholders at match boundaries stay at the boundary,
    // and touching Change All matches do not steal a caret placed by a later match.
    let (mut s, sid) = scope_session("alpha beta tail");
    s.execute("data.source.select", &json!({"bytes": crate::cmd::base64_encode(csv.as_bytes()), "name": "people.csv"})).unwrap();
    s.execute("data.placeholder.add", &json!({"field": "Name", "role": "hyperlink", "story": sid.0, "at": 10})).unwrap();
    s.execute("find.change", &json!({"find": "(alpha) (beta)", "grep": true, "change": "$2 $1"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "beta alpha tail");
    assert_eq!(s.doc().unwrap().doc.data_merge.placeholders[0].anchor, designcraft_doc::PlaceholderAnchor::Text { story: sid, start: 10, end: 10 });

    let (mut s, sid) = scope_session("xlinkxlink");
    s.execute("data.source.select", &json!({"bytes": crate::cmd::base64_encode(csv.as_bytes()), "name": "people.csv"})).unwrap();
    s.execute("data.placeholder.add", &json!({"field": "Name", "role": "hyperlink", "story": sid.0, "at": 6})).unwrap();
    s.execute("find.change", &json!({"find": "x(link)", "grep": true, "change": "$1!!"})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "link!!link!!");
    assert_eq!(s.doc().unwrap().doc.data_merge.placeholders[0].anchor, designcraft_doc::PlaceholderAnchor::Text { story: sid, start: 6, end: 6 });
}

#[test]
fn grep_in_the_documents_dialect() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Москва and Paris, 1\u{2013}2 days.\nok"})).unwrap();
    // `\u` uppercase, `\l` lowercase letter.
    let m = s.execute("find.find", &json!({"find": r"\u\l+", "grep": true, "caseSensitive": true})).unwrap();
    let words: Vec<&str> = m.as_array().unwrap().iter().map(|x| x["text"].as_str().unwrap()).collect();
    assert_eq!(words, ["Москва", "Paris"]);
    // `~=` en dash, `\h` space, `\r` paragraph end; the change uses groups, `~s` and `\r`.
    let r = s.execute("find.change", &json!({"find": r"(\d)~=(\d)\h(\l+)\.\r", "change": r"$1~=$2~s$3!\r", "grep": true})).unwrap();
    assert_eq!(r["count"], 1);
    let sid = s.execute("document.inspect", &json!({})).unwrap()["stories"][0]["id"].as_u64().unwrap();
    let text = s.execute("story.get", &json!({"story": sid})).unwrap()["text"].as_str().unwrap().to_string();
    assert!(text.starts_with("Москва and Paris, 1\u{2013}2\u{A0}days!\nok"), "{text:?}");
    // A pattern that doesn't compile is an error, not a silent no-op.
    assert!(s.execute("find.find", &json!({"find": "[[:nope:]]", "grep": true})).is_err());
    assert!(s.execute("find.change", &json!({"find": "(", "change": "", "grep": true})).is_err());
}

#[test]
fn find_scope_exact_baseline_count_next_change() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let frame = s
        .execute(
            "frame.create",
            &json!({
                "rect": [36, 36, 300, 200], "content": "text", "text": "red red"
            }),
        )
        .unwrap();
    let sid = frame["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 3})).unwrap();
    assert_eq!(
        s.execute("find.find", &json!({"find": "red", "scope": "selection"})).unwrap(),
        json!([{"story": sid, "start": 0, "end": 3, "text": "red"}])
    );
    assert_eq!(s.execute("find.next", &json!({"find": "red", "scope": "selection"})).unwrap(), json!({"story": sid, "start": 0, "end": 3}));
    assert_eq!(s.execute("find.change", &json!({"find": "red", "change": "blue", "scope": "selection"})).unwrap(), json!({"count": 1}));
    assert_eq!(s.execute("story.get", &json!({"story": sid})).unwrap()["text"], "blue red");
}

#[test]
fn find_scope_change_growth_preserves_direction_and_full_scalar_hits() {
    for (text, find, change, changed, start, old_end, new_end) in [("a", "a", "é", "é", 0, 1, 2), ("éX", "X", "🙂", "é🙂", 2, 3, 6)] {
        for reverse in [false, true] {
            let (mut s, sid) = scope_session(text);
            // Real caret movement keeps the frame identity, unlike text.select.
            s.execute("text.move", &json!({"dir": "left", "extend": reverse})).unwrap();
            if !reverse {
                s.execute("text.move", &json!({"dir": "right", "extend": true})).unwrap();
            }
            let selected = s.doc().unwrap().selection.text.unwrap();
            assert_eq!((selected.anchor, selected.focus), if reverse { (old_end, start) } else { (start, old_end) });
            assert!(selected.frame.is_some());
            let mut expected = s.doc().unwrap().selection.clone();
            let t = expected.text.as_mut().unwrap();
            (t.anchor, t.focus) = if reverse { (new_end, start) } else { (start, new_end) };
            let p = json!({"find": find, "change": change, "scope": "selection"});
            assert_eq!(s.execute("find.find", &p).unwrap(), json!([{"story": sid.0, "start": start, "end": old_end, "text": find}]));
            assert_eq!(s.execute("find.change", &p).unwrap(), json!({"count": 1}));
            let st = s.doc().unwrap();
            assert_eq!(st.doc.story(sid).unwrap().text, changed);
            assert_eq!(st.selection, expected);
            let t = st.selection.text.unwrap();
            assert!(changed.is_char_boundary(t.anchor) && changed.is_char_boundary(t.focus));
            assert!(s.find_context.is_none());
            let p = json!({"find": change, "scope": "selection"});
            assert_eq!(s.execute("find.find", &p).unwrap(), json!([{"story": sid.0, "start": start, "end": new_end, "text": change}]));
            scope_hit(&mut s, &p, sid, start, new_end);
            assert_eq!(s.execute("find.next", &p).unwrap(), serde_json::Value::Null);
        }
    }
}

#[test]
fn find_scope_change_repairs_final_boundaries_without_remapping_valid_offsets() {
    for (text, (a, b), find, change, changed, (after_a, after_b), count) in [
        ("aX", (1, 1), "a", "é", "éX", (0, 0), 1),     // A caret stays collapsed and floors.
        ("aX", (2, 2), "a", "é", "éX", (2, 2), 1),     // A valid caret stays at its byte offset.
        ("abc", (1, 2), "abc", "🙂", "🙂", (0, 4), 1), // Both endpoints need repair.
        ("abc", (2, 1), "abc", "🙂", "🙂", (4, 0), 1),
        ("é🙂", (2, 6), "🙂", "X", "éX", (2, 3), 1), // Existing shortening behavior.
        ("é🙂", (6, 2), "🙂", "X", "éX", (3, 2), 1),
        ("red", (0, 3), "red", "blue", "blue", (0, 3), 1), // Do not extend a valid upper bound.
        ("aX", (1, 2), "a", "zz", "zzX", (1, 2), 1),       // Do not track the original X.
        ("aaX", (1, 2), "a", "é", "ééX", (0, 2), 2),       // Per-edit repair would wrongly yield 0..4.
        ("aaX", (2, 3), "a", "é", "ééX", (2, 4), 2),
        ("abc", (1, 3), "abc", "", "", (0, 0), 1),
        ("abc", (2, 3), "abc", "é", "é", (2, 2), 1), // EOF clamp may collapse a nonempty range.
    ] {
        let (mut s, sid) = scope_session(text);
        scope_select(&mut s, sid, a, b);
        let mut expected = s.doc().unwrap().selection.clone();
        let t = expected.text.as_mut().unwrap();
        (t.anchor, t.focus) = (after_a, after_b);
        assert_eq!(s.execute("find.change", &json!({"find": find, "change": change, "scope": "document"})).unwrap(), json!({"count": count}));
        let st = s.doc().unwrap();
        assert_eq!(st.doc.story(sid).unwrap().text, changed, "{text} {a}->{b}");
        assert_eq!(st.selection, expected, "{text} {a}->{b}");
        assert!(changed.is_char_boundary(after_a) && changed.is_char_boundary(after_b));
        if after_a == after_b {
            assert_eq!(
                s.execute("find.find", &json!({"find": "(?:)", "grep": true, "scope": "selection"})).unwrap(),
                json!([{"story": sid.0, "start": after_a, "end": after_a, "text": ""}])
            );
        }
    }
}

#[test]
fn find_scope_change_other_story_and_no_hits_preserve_selection() {
    for explicit in [false, true] {
        let (mut s, sid) = scope_session("éX");
        let frame = s.doc().unwrap().selection.text.unwrap().frame.unwrap();
        let other = s.execute("frame.create", &json!({"rect": [120, 36, 200, 100], "content": "text", "text": "a"})).unwrap();
        let other_sid = designcraft_doc::StoryId(other["story"].as_u64().unwrap());
        scope_select(&mut s, sid, 3, 2);
        let before = s.doc().unwrap().selection.clone();
        let mut p = json!({"find": "a", "change": "🙂", "scope": "document"});
        if explicit {
            p["story"] = json!(other_sid.0);
        }
        assert_eq!(s.execute("find.change", &p).unwrap(), json!({"count": 1}));
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "éX");
        assert_eq!(s.doc().unwrap().doc.story(other_sid).unwrap().text, "🙂");
        assert_eq!(s.doc().unwrap().selection, before);
        assert_eq!(s.execute("find.change", &p).unwrap(), json!({"count": 0}));
        assert_eq!(s.doc().unwrap().selection, before);
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "éX");
        assert_eq!(s.doc().unwrap().doc.story(other_sid).unwrap().text, "🙂");

        s.execute("selection.set", &json!({"ids": [frame.0]})).unwrap();
        let before = s.doc().unwrap().selection.clone();
        assert!(before.text.is_none());
        p["find"] = json!("🙂");
        p["change"] = json!("é");
        assert_eq!(s.execute("find.change", &p).unwrap(), json!({"count": 1}));
        assert_eq!(s.doc().unwrap().selection, before);
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "éX");
        assert_eq!(s.doc().unwrap().doc.story(other_sid).unwrap().text, "é");
    }
}

#[test]
fn find_scope_mixed_grep_matches_count_next_and_change() {
    for (text, pattern, expected, changed) in [
        ("a", "a*", vec![(0, 1)], "X"),
        ("aa", "a|(?:)", vec![(0, 1), (1, 2)], "XX"),
        ("ab", "a*", vec![(0, 1), (2, 2)], "XbX"),
        ("éa", "é|(?:)", vec![(0, 2), (3, 3)], "XaX"),
    ] {
        let (mut s, sid) = scope_session(text);
        scope_select(&mut s, sid, 0, text.len());
        let p = json!({"find": pattern, "grep": true, "scope": "selection", "change": "X"});
        let counted = s.execute("find.find", &p).unwrap();
        let ranges: Vec<_> =
            counted.as_array().unwrap().iter().map(|m| (m["start"].as_u64().unwrap() as usize, m["end"].as_u64().unwrap() as usize)).collect();
        assert_eq!(ranges, expected, "{pattern} on {text}");
        for (a, b) in &expected {
            scope_hit(&mut s, &p, sid, *a, *b);
        }
        for _ in 0..2 {
            assert_eq!(s.execute("find.next", &p).unwrap(), serde_json::Value::Null, "{pattern} on {text}");
        }
        assert_eq!(s.execute("find.find", &p).unwrap(), counted);
        assert_eq!(s.execute("find.change", &p).unwrap()["count"], expected.len());
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, changed);
    }
}

#[test]
fn find_scope_capture_replacement_and_first_keep_original_domain() {
    let (mut s, sid) = scope_session("a1 a2 | a3");
    scope_select(&mut s, sid, 0, 5);
    let p = json!({"find": r"a(\d)", "grep": true, "scope": "selection", "change": "b$1", "first": true});
    scope_hit(&mut s, &p, sid, 0, 2);
    scope_hit(&mut s, &p, sid, 3, 5);
    assert_eq!(s.execute("find.change", &p).unwrap()["count"], 1);
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "b1 a2 | a3");
}

#[test]
fn find_scope_selection_retains_nonempty_hits_count_change_and_native_text() {
    for (a, b) in [(0, 7), (7, 0)] {
        let (mut s, sid) = scope_session("red red | red");
        scope_select(&mut s, sid, a, b);
        let p = json!({"find": "red", "change": "blue", "scope": "selection", "attrs": {"fontStyle": "Italic"}});
        let before = s.doc().unwrap().doc.clone();
        let selection = s.doc().unwrap().selection.clone();
        let revision = s.doc().unwrap().revision;
        let history = s.doc().unwrap().history.undo.len();
        let strong = std::sync::Arc::strong_count(&before);
        assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 2);
        assert_eq!(s.doc().unwrap().selection, selection);
        assert_eq!(s.doc().unwrap().revision, revision);
        assert_eq!(std::sync::Arc::strong_count(&before), strong, "search stores weak document identity");
        scope_hit(&mut s, &p, sid, 0, 3);
        scope_hit(&mut s, &p, sid, 4, 7);
        assert_eq!(s.execute("find.next", &p).unwrap(), serde_json::Value::Null);
        assert_eq!(s.execute("find.next", &p).unwrap(), serde_json::Value::Null);
        assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 2);
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc));
        assert_eq!(s.doc().unwrap().history.undo.len(), history);
        assert_eq!(s.execute("find.change", &p).unwrap()["count"], 2);
        let changed = s.doc().unwrap().doc.story(sid).unwrap().clone();
        assert_eq!(changed.text, "blue blue | red");
        assert_eq!(changed.char_format_at(0).over.font_style.as_deref(), Some("Italic"));
        assert_eq!(s.doc().unwrap().history.undo.len(), history + 1);
        assert!(s.find_context.is_none());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "red red | red");
        assert!(s.find_context.is_none());
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap(), &changed);
        let native = s.execute("file.serialize", &json!({})).unwrap();
        s.execute("file.openBytes", &json!({"name": "scope.designcraft", "base64": native["base64"]})).unwrap();
        assert_eq!(serde_json::to_value(s.doc().unwrap().doc.story(sid).unwrap()).unwrap(), serde_json::to_value(&changed).unwrap());
        assert!(s.find_context.is_none());
    }
}

#[test]
fn find_scope_matcher_restart_replacement_continuation_and_external_reselection() {
    let (mut s, sid) = scope_session("red blue red | blue red");
    scope_select(&mut s, sid, 0, 12);
    let mut p = json!({"find": "red", "scope": "selection", "change": "one"});
    scope_hit(&mut s, &p, sid, 0, 3);
    p["change"] = json!("two");
    p["attrs"] = json!({"fontStyle": "Italic"});
    scope_hit(&mut s, &p, sid, 9, 12);
    p["find"] = json!("blue");
    scope_hit(&mut s, &p, sid, 4, 8);
    p["find"] = json!("red");
    scope_hit(&mut s, &p, sid, 0, 3);
    p["caseSensitive"] = json!(true);
    scope_hit(&mut s, &p, sid, 0, 3);
    p["grep"] = json!(true);
    scope_hit(&mut s, &p, sid, 0, 3); // GREP alone changes matcher identity.
    p["find"] = json!("r.d");
    scope_hit(&mut s, &p, sid, 0, 3);
    p["wholeWord"] = json!(true);
    scope_hit(&mut s, &p, sid, 0, 3);
    let hit = s.doc().unwrap().selection.text.unwrap();
    scope_select(&mut s, sid, hit.anchor, hit.focus);
    assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 1, "same-range external reselection starts a new domain");
    scope_hit(&mut s, &p, sid, 0, 3);
    assert_eq!(s.execute("find.next", &p).unwrap(), serde_json::Value::Null);
    scope_select(&mut s, sid, 20, 23);
    p["find"] = json!("red");
    scope_hit(&mut s, &p, sid, 20, 23);
}

#[test]
fn find_scope_word_reselection_at_same_hit_recaptures_bounds() {
    let (mut s, sid) = scope_session("red red | red");
    scope_select(&mut s, sid, 0, 7);
    let p = json!({"find": "red", "change": "blue", "scope": "selection"});
    assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 2);
    scope_hit(&mut s, &p, sid, 0, 3);
    let selected = s.doc().unwrap().selection.clone();
    let frame = selected.text.unwrap().frame.unwrap();
    let point = {
        let st = s.doc().unwrap();
        let cs = s.cache.get(&st.doc, sid, None);
        let (fi, x, baseline, ascent, _) = designcraft_compose::caret(&cs, 1).unwrap();
        let inner = designcraft_geom::Point::new(x, baseline - ascent * 0.5);
        assert_eq!(cs.frames[fi].frame, frame);
        assert_eq!(designcraft_compose::hit(&cs, fi, inner), Some(1), "real point lies inside the current hit");
        let loc = st.doc.find(frame).unwrap();
        st.doc.parent_xf(&loc) * st.doc.text_xf(st.doc.item(frame).unwrap()) * inner
    };
    let before = s.doc().unwrap().doc.clone();
    let revision = s.doc().unwrap().revision;
    let history = s.doc().unwrap().history.undo.len();
    s.execute("text.selectWord", &json!({"frame": frame.0, "point": [point.x, point.y]})).unwrap();
    assert!(!s.text_drag, "explicit word reselection does not start a text drag");
    assert_eq!(s.doc().unwrap().selection, selected, "same full selection, including frame");
    assert!(s.doc().unwrap().revision > revision, "a new revision");
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    assert_eq!(s.doc().unwrap().history.undo.len(), history);
    assert!(s.find_context.is_none());
    assert_eq!(s.execute("find.find", &p).unwrap(), json!([{"story": sid.0, "start": 0, "end": 3, "text": "red"}]));
    assert_eq!(s.execute("find.change", &p).unwrap(), json!({"count": 1}));
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "blue red | red");
    assert_eq!(s.doc().unwrap().history.undo.len(), history + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "red red | red");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "blue red | red");
}

#[test]
fn find_scope_story_explicit_story_document_order_and_scope_changes() {
    let (mut s, a) = scope_session("black red");
    let other = s.execute("frame.create", &json!({"rect": [150, 36, 100, 100], "content": "text", "text": "red"})).unwrap();
    let b = designcraft_doc::StoryId(other["story"].as_u64().unwrap());
    scope_select(&mut s, a, 0, 9);
    let story = json!({"find": "red", "scope": "story"});
    assert_eq!(s.execute("find.next", &story).unwrap(), serde_json::Value::Null, "Story does not enter B or wrap to its prefix");
    scope_select(&mut s, b, 0, 0);
    let explicit = json!({"find": "black", "story": a.0, "scope": "selection"});
    scope_hit(&mut s, &explicit, a, 0, 5);
    let selection = s.doc().unwrap().selection.clone();
    assert!(s.execute("find.next", &json!({"find": "red", "story": u64::MAX})).is_err());
    assert_eq!(s.doc().unwrap().selection, selection);
    scope_select(&mut s, a, 0, 9);
    scope_hit(&mut s, &json!({"find": "red"}), b, 0, 3);
    let counted = s.execute("find.find", &json!({"find": "red"})).unwrap();
    assert_eq!(counted[0]["story"], a.0, "Count retains canonical story order");
    assert_eq!(counted[1]["story"], b.0);
    scope_select(&mut s, a, 0, 9);
    scope_hit(&mut s, &json!({"find": "red", "scope": "selection"}), a, 6, 9);
    assert_eq!(s.execute("find.next", &story).unwrap(), serde_json::Value::Null, "scope change uses the current caret");
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    for command in ["find.find", "find.next", "find.change"] {
        assert!(s.execute(command, &json!({"find": "red", "change": "blue", "scope": "selection"})).is_err());
    }
}

#[test]
fn find_scope_substring_context_utf8_zero_width_and_invalid_ranges() {
    let (mut s, sid) = scope_session("scat é🙂 red");
    scope_select(&mut s, sid, 1, 4);
    let p = json!({"find": "cat", "wholeWord": true, "scope": "selection"});
    scope_hit(&mut s, &p, sid, 1, 4);
    assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 1);
    scope_select(&mut s, sid, 1, 4);
    let p = json!({"find": "^c|^a", "grep": true, "scope": "selection"});
    scope_hit(&mut s, &p, sid, 1, 2);
    assert_eq!(s.execute("find.next", &p).unwrap(), serde_json::Value::Null, "cursor does not redefine ^");
    scope_select(&mut s, sid, 5, 11);
    let empty = json!({"find": "(?:)", "grep": true, "scope": "selection"});
    for pos in [5, 7, 11] {
        scope_hit(&mut s, &empty, sid, pos, pos);
    }
    for _ in 0..2 {
        assert_eq!(s.execute("find.next", &empty).unwrap(), serde_json::Value::Null);
    }
    assert_eq!(s.execute("find.find", &empty).unwrap().as_array().unwrap().len(), 3);
    scope_select(&mut s, sid, 7, 7);
    scope_hit(&mut s, &empty, sid, 7, 7);
    assert_eq!(s.execute("find.next", &empty).unwrap(), serde_json::Value::Null);
    scope_select(&mut s, sid, 12, 15);
    let nonempty = json!({"find": "red", "change": "blue", "scope": "selection"});
    scope_hit(&mut s, &nonempty, sid, 12, 15);
    assert_eq!(s.execute("find.change", &nonempty).unwrap()["count"], 1);
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "scat é🙂 blue");
    for range in [6..7, 0..usize::MAX] {
        let st = s.doc_mut().unwrap();
        st.selection =
            designcraft_doc::Selection::text(designcraft_doc::TextSel { story: sid, anchor: range.start, focus: range.end, frame: None, cell: None });
        st.bump_revision();
        for command in ["find.find", "find.next", "find.change"] {
            let before = s.doc().unwrap().doc.clone();
            let err = s.execute(command, &json!({"find": "x", "change": "y", "scope": "selection"})).unwrap_err();
            assert!(matches!(err, crate::EngineError::BadParams { .. }), "{err}");
            assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc));
        }
    }
}

#[test]
fn find_scope_invalid_query_keeps_continuation_and_cross_boundary_nonmatches() {
    let (mut s, sid) = scope_session("red red | red");
    scope_select(&mut s, sid, 0, 7);
    let p = json!({"find": "red", "scope": "selection"});
    scope_hit(&mut s, &p, sid, 0, 3);
    let selected = s.doc().unwrap().selection.clone();
    assert!(s.execute("find.next", &json!({"find": "[", "grep": true, "scope": "selection"})).is_err());
    assert_eq!(s.doc().unwrap().selection, selected);
    scope_hit(&mut s, &p, sid, 4, 7);
    assert_eq!(s.execute("find.find", &json!({"find": "red |", "scope": "selection"})).unwrap(), json!([]));
}

#[test]
fn find_scope_document_switch_edit_and_reset() {
    let (mut s, sid) = scope_session("red red | red");
    scope_select(&mut s, sid, 0, 7);
    let p = json!({"find": "red", "scope": "selection"});
    scope_hit(&mut s, &p, sid, 0, 3);
    s.execute("file.new", &json!({})).unwrap();
    s.set_active(0);
    assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 1);
    scope_select(&mut s, sid, 0, 7);
    scope_hit(&mut s, &p, sid, 0, 3);
    s.execute("story.setText", &json!({"story": sid.0, "text": "red"})).unwrap();
    assert!(s.find_context.is_none());
    assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 1);
    s.reset_find_scope();
    assert!(s.find_context.is_none());
}

#[test]
fn find_scope_real_preview_restores_before_resolving_bounds() {
    let (mut s, sid) = scope_session("");
    s.execute(
        "data.source.select",
        &json!({
            "bytes": crate::cmd::base64_encode(b"x\nred red | red\n"), "name": "scope.csv"
        }),
    )
    .unwrap();
    s.execute("data.placeholder.add", &json!({"field": "x", "story": sid.0, "at": 0})).unwrap();
    let template = s.doc().unwrap().doc.clone();
    assert_eq!(template.story(sid).unwrap().text, "<<x>>");
    s.execute("data.preview", &json!({"record": 1})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "red red | red");
    // Install a viewport selection in the real preview. text.select is journaled
    // and would itself restore the template before selecting.
    let st = s.doc_mut().unwrap();
    st.selection = designcraft_doc::Selection::text(designcraft_doc::TextSel { story: sid, anchor: 0, focus: 7, frame: None, cell: None });
    st.bump_revision();
    let p = json!({"find": "red", "change": "blue", "scope": "selection"});
    assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 2);
    let history = s.doc().unwrap().history.undo.len();
    let err = s.execute("find.change", &p).unwrap_err();
    assert!(matches!(err, crate::EngineError::BadParams { .. }), "{err}");
    assert!(std::sync::Arc::ptr_eq(&template, &s.doc().unwrap().doc));
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "<<x>>");
    assert_eq!(s.doc().unwrap().history.undo.len(), history);
    assert!(s.doc().unwrap().preview_stash.is_none());
    assert!(s.find_context.is_none());
    // Valid fresh bounds are allowed after restoration; no cached preview range
    // survives. A document query can see the preview, but Next sees the template.
    s.execute("data.preview", &json!({"record": 1})).unwrap();
    let document = json!({"find": "red"});
    assert_eq!(s.execute("find.find", &document).unwrap().as_array().unwrap().len(), 3);
    assert_eq!(s.execute("find.next", &document).unwrap(), serde_json::Value::Null);
    assert!(std::sync::Arc::ptr_eq(&template, &s.doc().unwrap().doc));
    assert_eq!(s.execute("find.find", &document).unwrap(), json!([]));
    assert_eq!(s.doc().unwrap().history.undo.len(), history);
}

#[test]
fn document_scope_searches_and_changes_table_cells() {
    let (mut s, sid) = scope_session("Ore 12.15 here");
    scope_select(&mut s, sid, 0, 0);
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 1, "text": "Ore 12.15"})).unwrap();
    // The caret sits in the first cell, so Find Next goes to the second cell, then the story.
    let p = json!({"find": "Ore 12.15", "scope": "document"});
    let cell = designcraft_doc::CellAddr { table, row: 0, col: 1 };
    assert_eq!(s.execute("find.next", &p).unwrap(), json!({"story": sid.0, "start": 0, "end": 9, "cell": {"table": table, "row": 0, "col": 1}}));
    assert_eq!(s.doc().unwrap().selection.text.map(|t| (t.story, t.range(), t.cell)), Some((sid, 0..9, Some(cell))));
    let next = s.execute("find.next", &p).unwrap();
    assert!(next.get("start").is_some() && next.get("cell").is_none(), "{next}");
    let hits = s.execute("find.find", &p).unwrap();
    let hits = hits.as_array().unwrap();
    assert_eq!(hits.len(), 2);
    let in_cell: Vec<_> = hits.iter().filter(|h| h.get("cell").is_some()).collect();
    assert_eq!(in_cell.len(), 1);
    assert_eq!((in_cell[0]["cell"]["row"].as_u64(), in_cell[0]["cell"]["col"].as_u64()), (Some(0), Some(1)));
    let n = s.execute("find.change", &json!({"find": "Ore 12.15", "change": "Ore 13.00", "scope": "document"})).unwrap();
    assert_eq!(n["count"], 2);
    assert!(s.execute("find.find", &json!({"find": "12.15", "scope": "document"})).unwrap().as_array().unwrap().is_empty());
    assert_eq!(s.execute("find.find", &json!({"find": "13.00", "scope": "document"})).unwrap().as_array().unwrap().len(), 2);
}

/// Change (`found`) on text Find Next found in a table cell changes it there, leaves the
/// same text in the story alone, and Find Next goes on after it.
#[test]
fn change_changes_the_text_find_next_found_in_a_cell() {
    let (mut s, sid) = scope_session("red here");
    scope_select(&mut s, sid, 0, 0);
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 1, "text": "red"})).unwrap();
    let p = json!({"find": "red", "change": "blue", "scope": "document"});
    let hit = s.execute("find.next", &p).unwrap();
    assert_eq!(hit["cell"], json!({"table": table, "row": 0, "col": 1}), "{hit}");
    let mut change = p.clone();
    change["found"] = json!(true);
    assert_eq!(s.execute("find.change", &change).unwrap()["count"], 1);
    let t = s.execute("table.get", &json!({"table": table})).unwrap();
    assert_eq!(t["cells"][1]["text"], "blue");
    assert!(s.doc().unwrap().doc.story(sid).unwrap().text.contains("red here"), "the story's red stays");
    let next = s.execute("find.next", &p).unwrap();
    assert!(next.get("cell").is_none() && next.get("start").is_some(), "on to the story: {next}");
}

fn child_scope_session(note: bool, child: &str) -> (Session, designcraft_doc::StoryId, designcraft_doc::TextSel) {
    let (mut s, sid) = scope_session("red");
    scope_select(&mut s, sid, 3, 3);
    if note {
        s.execute("footnote.insert", &json!({"text": child})).unwrap();
    } else {
        s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
        s.execute("text.insert", &json!({"text": child, "raw": true})).unwrap();
    }
    let selected = s.doc().unwrap().selection.text.unwrap();
    (s, sid, selected)
}

/// Child-story scopes are rejected by every find command, leaving the document untouched.
fn assert_child_scope_requests_rejected(s: &mut Session) {
    let before = s.doc().unwrap().doc.clone();
    let selection = s.doc().unwrap().selection.clone();
    let history = s.doc().unwrap().history.undo.len();
    let revision = s.doc().unwrap().revision;
    let journal = s.journal.clone();
    for scope in ["story", "selection"] {
        for command in ["find.find", "find.next", "find.change"] {
            let err = s.execute(command, &json!({"find": "red", "change": "blue", "scope": scope})).unwrap_err();
            assert!(matches!(err, crate::EngineError::BadParams { .. }), "{err}");
            assert!(err.to_string().contains("not supported"));
            assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc));
            assert_eq!(s.doc().unwrap().selection, selection);
            assert_eq!(s.doc().unwrap().history.undo.len(), history);
            assert_eq!(s.doc().unwrap().revision, revision);
            assert_eq!(s.journal, journal);
        }
    }
}

#[test]
fn find_scope_children_error_atomically_and_parent_requests_stay_top_level() {
    for note in [false, true] {
        for child in ["red", "red x", "é red red red red red"] {
            let (mut s, sid, mut selected) = child_scope_session(note, child);
            selected.anchor = 0;
            selected.focus = child.len();
            s.doc_mut().unwrap().selection = designcraft_doc::Selection::text(selected);
            assert_child_scope_requests_rejected(&mut s);
            let selection = s.doc().unwrap().selection.clone();
            for explicit in [false, true] {
                let mut p = json!({"find": "red", "change": "blue"});
                if explicit {
                    p["story"] = json!(sid.0);
                    p["scope"] = json!("selection");
                }
                // Document scope also covers table cells (#1624) and footnotes; an explicit story stays top-level.
                let in_cell = if explicit { 0 } else { child.matches("red").count() };
                let changed = if in_cell > 0 { child.replace("red", "blue") } else { child.to_string() };
                s.doc_mut().unwrap().selection = selection.clone();
                assert_eq!(s.execute("find.find", &p).unwrap().as_array().unwrap().len(), 1 + in_cell);
                scope_hit(&mut s, &p, sid, 0, 3);
                s.doc_mut().unwrap().selection = selection.clone();
                assert_eq!(s.execute("find.change", &p).unwrap()["count"], 1 + in_cell);
                assert_eq!(s.doc().unwrap().doc.text_story(sid, selected.cell).unwrap().text, changed);
                assert_eq!(s.doc().unwrap().selection, selection, "parent replacement does not clamp child offsets");
                p["find"] = json!("blue");
                p["change"] = json!("red");
                s.execute("find.change", &p).unwrap();
            }
        }
    }
    let (mut s, _, _) = child_scope_session(false, "red");
    s.execute("table.selectTable", &json!({})).unwrap();
    for scope in ["story", "selection"] {
        for command in ["find.find", "find.next", "find.change"] {
            assert!(s.execute(command, &json!({"find": "red", "change": "blue", "scope": scope})).unwrap_err().to_string().contains("not supported"));
        }
    }
}

#[test]
fn find_scope_threaded_overset_story_uses_logical_offsets() {
    let text = format!("{}red", "word ".repeat(100));
    let (mut s, sid) = scope_session(&text);
    let a = s.doc().unwrap().doc.story(sid).unwrap().frames[0];
    let next = s.execute("frame.create", &json!({"rect": [150, 36, 20, 1], "content": "text"})).unwrap();
    let b = designcraft_doc::ItemId(next["id"].as_u64().unwrap());
    s.edit(|d, _| Ok(d.thread(a, b)?)).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().frames.len(), 2);
    scope_select(&mut s, sid, 0, 0);
    scope_hit(&mut s, &json!({"find": "red", "scope": "story"}), sid, 500, 503);
    assert_eq!(s.execute("find.next", &json!({"find": "red", "scope": "story"})).unwrap(), serde_json::Value::Null);
}

#[test]
fn find_scope_zero_width_story_explicit_and_document_endpoints_terminate() {
    for scope in ["story", "explicit", "document"] {
        let (mut s, sid) = scope_session("é🙂");
        scope_select(&mut s, sid, 0, 0);
        let mut p = json!({"find": "(?:)", "grep": true});
        if scope == "explicit" {
            p["story"] = json!(sid.0);
        } else {
            p["scope"] = json!(scope);
        }
        for pos in [0, 2, 6] {
            scope_hit(&mut s, &p, sid, pos, pos);
        }
        assert_eq!(s.execute("find.next", &p).unwrap(), serde_json::Value::Null);
        assert_eq!(s.execute("find.next", &p).unwrap(), serde_json::Value::Null);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn find_scope_revert_releases_context_with_same_document_uid() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scope.designcraft");
    let (mut s, sid) = scope_session("red red | red");
    s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
    scope_select(&mut s, sid, 0, 7);
    let p = json!({"find": "red", "scope": "selection"});
    scope_hit(&mut s, &p, sid, 0, 3);
    let uid = s.doc().unwrap().uid;
    s.execute("story.setText", &json!({"story": sid.0, "text": "red red"})).unwrap();
    scope_select(&mut s, sid, 0, 7);
    scope_hit(&mut s, &p, sid, 0, 3);
    s.execute("file.revert", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().uid, uid);
    assert!(s.find_context.is_none());
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "red red | red");
    assert!(s.execute("find.find", &p).is_err(), "revert's empty selection cannot inherit a previous range");
}

#[test]
fn change_format_styles_the_found_text_and_keeps_it() {
    // The course's chapter 22: every lowercase "eggs" gets the character style "eggs", with
    // Change to empty, so the words stay.
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text = "Poached Eggs\nBreak eggs; cook until eggs are set.";
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": text})).unwrap();
    let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
    s.execute("style.character.create", &json!({"name": "eggs", "chars": {"fontStyle": "Bold", "fill": "C=15 M=100 Y=100 K=0"}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Method"})).unwrap();
    let undo = s.doc().unwrap().history.undo.len();
    let r = s.execute("find.change", &json!({"find": "eggs", "change": "", "caseSensitive": true, "charStyle": "eggs"})).unwrap();
    assert_eq!(r["count"], 2);
    assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1, "one undo step");
    let style_at = |s: &Session, at: usize| s.doc().unwrap().doc.story(sid).unwrap().format_after(at).style.clone();
    let story = s.doc().unwrap().doc.story(sid).unwrap().clone();
    assert_eq!(story.text, text, "the words stay");
    for at in [19, 36] {
        assert_eq!(&story.text[at..at + 4], "eggs");
        assert_eq!(style_at(&s, at), "eggs");
    }
    assert_eq!(style_at(&s, 8), designcraft_doc::NO_CHAR_STYLE, "case sensitive: not \"Eggs\"");
    assert_eq!(style_at(&s, 25), designcraft_doc::NO_CHAR_STYLE, "only the found text");
    // A paragraph style goes to the found text's paragraphs, with attributes over the text.
    s.execute("find.change", &json!({"find": "cook", "change": "", "paraStyle": "Method", "attrs": {"underline": true}})).unwrap();
    let story = s.doc().unwrap().doc.story(sid).unwrap().clone();
    assert_eq!((story.paras[0].style.as_str(), story.paras[1].style.as_str()), (designcraft_doc::BASIC_PARAGRAPH, "Method"));
    assert_eq!(story.format_after(25).over.underline, Some(true));
    assert_eq!(story.format_after(19).style, "eggs", "the other text keeps its character style");
    // Change to and a Change Format: the new text is formatted.
    s.execute("find.change", &json!({"find": "set", "change": "firm", "charStyle": "eggs"})).unwrap();
    assert_eq!(style_at(&s, s.doc().unwrap().doc.story(sid).unwrap().text.find("firm").unwrap()), "eggs");
    // No such style: refused, nothing changed.
    let before = s.doc().unwrap().doc.clone();
    assert!(s.execute("find.change", &json!({"find": "eggs", "change": "", "charStyle": "Nope"})).is_err());
    assert!(s.execute("find.change", &json!({"find": "eggs", "change": "", "paraStyle": "Nope"})).is_err());
    assert_eq!(s.doc().unwrap().doc, before);
    // A null attribute is a Change Format too: the found text stays and loses that override.
    let before = s.doc().unwrap().doc.story(sid).unwrap().clone();
    s.execute("find.change", &json!({"find": "cook", "change": "", "attrs": {"underline": null}})).unwrap();
    let story = s.doc().unwrap().doc.story(sid).unwrap().clone();
    assert_eq!(story.text, before.text, "the words stay");
    assert_eq!(story.format_after(25).over.underline, None);
    // With no Change Format, an empty Change to still deletes the found text.
    s.execute("find.change", &json!({"find": "Break ", "change": ""})).unwrap();
    assert!(!s.doc().unwrap().doc.story(sid).unwrap().text.contains("Break"));
}

#[test]
fn a_find_format_finds_only_text_with_it() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r =
        s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Break eggs; cook eggs.\nEggs and eggs"})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("style.character.create", &json!({"name": "eggs", "chars": {"fontStyle": "Bold"}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Method"})).unwrap();
    for (a, b) in [(6, 10), (12, 16)] {
        s.execute("text.select", &json!({"story": sid, "anchor": a, "focus": b})).unwrap();
        s.execute("style.character.apply", &json!({"name": "eggs"})).unwrap();
    }
    s.execute("text.select", &json!({"story": sid, "anchor": 25, "focus": 25})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Method"})).unwrap();
    let found = |s: &mut Session, p: serde_json::Value| -> Vec<(u64, u64)> {
        let m = s.execute("find.find", &p).unwrap();
        m.as_array().unwrap().iter().map(|m| (m["start"].as_u64().unwrap(), m["end"].as_u64().unwrap())).collect()
    };
    // "eggs" where it has the character style: the first only.
    assert_eq!(found(&mut s, json!({"find": "eggs", "findFormat": {"charStyle": "eggs"}})), [(6, 10)]);
    // Nothing in Find what: each stretch of text in the style.
    assert_eq!(found(&mut s, json!({"find": "", "findFormat": {"charStyle": "eggs"}})), [(6, 10), (12, 16)]);
    // A paragraph style, and resolved attributes.
    assert_eq!(found(&mut s, json!({"find": "eggs", "findFormat": {"paraStyle": "Method"}})), [(23, 27), (32, 36)]);
    assert_eq!(found(&mut s, json!({"find": "", "findFormat": {"chars": {"fontStyle": "Bold"}}})), [(6, 10), (12, 16)]);
    assert_eq!(found(&mut s, json!({"find": "", "findFormat": {"chars": {"size": 12}}})), [(0, 22), (23, 36)], "each paragraph apart");
    // Find Next walks the stretches.
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let next = json!({"find": "", "findFormat": {"charStyle": "eggs"}});
    assert_eq!(s.execute("find.next", &next).unwrap()["start"], 6);
    assert_eq!(s.execute("find.next", &next).unwrap()["start"], 12);
    // Equivalent spellings the attributes accept find the same text: a snake_case key, and a
    // nested number written as an integer (14 pt leading on the second paragraph).
    s.execute("text.select", &json!({"story": sid, "anchor": 23, "focus": 36})).unwrap();
    s.execute("type.char", &json!({"leading": {"kind": "points", "value": 14.0}})).unwrap();
    for (a, b) in [
        (json!({"fontStyle": "Bold"}), json!({"font_style": "Bold"})),
        (json!({"leading": {"kind": "points", "value": 14.0}}), json!({"leading": {"kind": "points", "value": 14}})),
    ] {
        let (a, b) = (json!({"find": "", "findFormat": {"chars": a}}), json!({"find": "", "findFormat": {"chars": b}}));
        let all = found(&mut s, a.clone());
        assert!(!all.is_empty(), "{a}");
        assert_eq!(found(&mut s, b.clone()), all, "{b}");
        for p in [&a, &b] {
            s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
            assert_eq!(s.execute("find.next", p).unwrap()["start"].as_u64(), Some(all[0].0), "{p}");
        }
    }
    // A null attribute asks for nothing.
    assert_eq!(found(&mut s, json!({"find": "eggs", "findFormat": {"charStyle": "eggs", "chars": {"size": null}}})), [(6, 10)]);
    // With a Change Format: the text in the style goes back to [None], underlined.
    let r = s
        .execute(
            "find.change",
            &json!({"find": "", "change": "", "findFormat": {"charStyle": "eggs", "chars": {"font_style": "Bold"}}, "charStyle": "[None]", "attrs": {"underline": true}}),
        )
        .unwrap();
    assert_eq!(r["count"], 2, "a snake_case attribute changes the same text");
    assert!(found(&mut s, json!({"find": "", "findFormat": {"charStyle": "eggs"}})).is_empty());
    assert_eq!(found(&mut s, json!({"find": "", "findFormat": {"chars": {"underline": true}}})), [(6, 10), (12, 16)]);
    // Unknown styles and attributes are refused; an empty search needs a Find Format.
    assert!(s.execute("find.find", &json!({"find": "", "findFormat": {"charStyle": "Nope"}})).is_err());
    assert!(s.execute("find.next", &json!({"find": "eggs", "findFormat": {"paraStyle": "Nope"}})).is_err());
    assert!(s.execute("find.find", &json!({"find": "eggs", "findFormat": {"chars": {"bogus": 1}}})).is_err());
    // Malformed fields are refused, not searched without.
    for f in [json!({"chars": [1]}), json!({"chars": 12}), json!({"charStyle": 3}), json!({"paraStyle": ["Body"]})] {
        assert!(s.execute("find.find", &json!({"find": "eggs", "findFormat": f})).is_err(), "{f}");
    }
    assert!(s.execute("find.find", &json!({"find": ""})).is_err());
}

/// Change and Change/Find: only the text Find Next found changes; it stays selected and the
/// search goes on after it in its domain (here the original selection). A selection that
/// isn't a match changes nothing and makes no undo step.
#[test]
fn change_changes_the_found_text_and_the_search_goes_on() {
    let (mut s, sid) = scope_session("red red | red");
    scope_select(&mut s, sid, 0, 7);
    let p = json!({"find": "red", "change": "blue", "scope": "selection"});
    let mut change = p.clone();
    change["found"] = json!(true);
    scope_hit(&mut s, &p, sid, 0, 3);
    assert_eq!(s.execute("find.change", &change).unwrap()["count"], 1);
    let text = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().text.clone();
    assert_eq!(text(&s), "blue red | red");
    assert_eq!(s.doc().unwrap().selection.text.unwrap().range(), 0..4, "the changed text stays selected");
    scope_hit(&mut s, &p, sid, 5, 8);
    s.execute("find.change", &change).unwrap();
    assert_eq!(text(&s), "blue blue | red");
    assert_eq!(s.execute("find.next", &p).unwrap(), serde_json::Value::Null, "the last red is outside the selection searched");
    // Not a match: nothing changes, no undo step.
    scope_select(&mut s, sid, 0, 4);
    let history = s.doc().unwrap().history.undo.len();
    assert_eq!(s.execute("find.change", &json!({"find": "red", "change": "blue", "found": true})).unwrap()["count"], 0);
    assert_eq!(s.doc().unwrap().history.undo.len(), history);
    // A Change Format with nothing in Change to formats the found text only.
    scope_select(&mut s, sid, 0, 0);
    let fmt = json!({"find": "red", "change": "", "attrs": {"underline": true}});
    let hit = s.execute("find.next", &fmt).unwrap();
    assert_eq!(hit["start"], 12);
    let mut found = fmt.clone();
    found["found"] = json!(true);
    s.execute("find.change", &found).unwrap();
    assert_eq!(text(&s), "blue blue | red");
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().format_after(12).over.underline, Some(true));
    assert_eq!(s.doc().unwrap().selection.text.unwrap().range(), 12..15);
}

/// Change accepts what Find Next selected even when Change All wouldn't match there: the
/// rest of a Find Format stretch from a caret inside it, and an overlapping match.
#[test]
fn change_takes_any_selection_find_next_made() {
    // A caret inside a bold stretch: Find Next with only a Find Format selects the rest of it.
    let (mut s, sid) = scope_session("plain bold text");
    s.execute("style.character.create", &json!({"name": "Strong", "chars": {"fontStyle": "Bold"}})).unwrap();
    scope_select(&mut s, sid, 6, 10);
    s.execute("style.character.apply", &json!({"name": "Strong"})).unwrap();
    scope_select(&mut s, sid, 8, 8);
    let p = json!({"find": "", "change": "", "findFormat": {"charStyle": "Strong"}, "attrs": {"underline": true}, "scope": "story"});
    let hit = s.execute("find.next", &p).unwrap();
    assert_eq!((hit["start"].as_u64(), hit["end"].as_u64()), (Some(8), Some(10)));
    let mut change = p.clone();
    change["found"] = json!(true);
    assert_eq!(s.execute("find.change", &change).unwrap()["count"], 1);
    let st = s.doc().unwrap().doc.story(sid).unwrap().clone();
    assert_eq!((st.format_after(7).over.underline, st.format_after(8).over.underline), (None, Some(true)), "only the selected rest");
    // "aa" in "aaa" from the second a: Find Next selects 1..3, which Change All never finds.
    for grep in [false, true] {
        let (mut s, sid) = scope_session("aaa");
        scope_select(&mut s, sid, 1, 1);
        let (find, change) = if grep { ("(a)a", "<$1>") } else { ("aa", "b") };
        let p = json!({"find": find, "change": change, "grep": grep, "scope": "story"});
        let hit = s.execute("find.next", &p).unwrap();
        assert_eq!((hit["start"].as_u64(), hit["end"].as_u64()), (Some(1), Some(3)));
        let mut found = p.clone();
        found["found"] = json!(true);
        assert_eq!(s.execute("find.change", &found).unwrap()["count"], 1, "grep: {grep}");
        assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, if grep { "a<a>" } else { "ab" });
    }
}

/// Find Next then Change, up to the last match, gives what Change All gives, for patterns that match from before the
/// text they select or look at the text around it, in a story, a selection of it, a table cell and a footnote.
#[test]
fn change_one_match_at_a_time_gives_what_change_all_gives() {
    let texts = |s: &Session| -> Vec<String> {
        let d = &s.doc().unwrap().doc;
        super::document_targets(d).into_iter().map(|(sid, cell, r)| super::target_text(d, sid, cell, &r).unwrap().to_string()).collect()
    };
    let session = |text: &str, scope: &str| {
        let (mut s, sid) = scope_session(if scope == "document" { "body" } else { text });
        match scope {
            "document" => {
                scope_select(&mut s, sid, 0, 0);
                s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
                s.execute("table.setCell", &json!({"row": 0, "col": 1, "text": text})).unwrap();
                let end = s.doc().unwrap().doc.story(sid).unwrap().len();
                scope_select(&mut s, sid, end, end);
                s.execute("footnote.insert", &json!({"text": text})).unwrap();
                scope_select(&mut s, sid, 0, 0);
            }
            "selection" => scope_select(&mut s, sid, 1, text.len()),
            _ => scope_select(&mut s, sid, 0, 0),
        }
        s
    };
    for (find, text) in [
        (r"(\d+)\K%", "50% off 60%"),
        (r"(\d+)\K%", "50% 60%%"),
        (r"(\d*)\K%", "%50%"),
        (r"(?<=(\d))%", "50% off 60%"),
        (r"^(\w)", "50% off\n60%"),
        (r"^\K(%)", "%%\n%"),
        (r"\b(\d)", "50% off 60%"),
        (r"\G(\d)", "500% 6"),
        (r"(one)\n\K\w+", "one\ntwo\none\ntwo"),
        (r"(o)(?=\w)", "oo one"),
    ] {
        for scope in ["story", "selection", "document"] {
            // Letters around the change, so it makes no word boundary that wasn't there.
            let p = json!({"find": find, "change": "x$1x", "grep": true, "scope": scope});
            let mut all = session(text, scope);
            let count = all.execute("find.change", &p).unwrap()["count"].as_u64().unwrap();
            let mut one = session(text, scope);
            let mut change = p.clone();
            change["found"] = json!(true);
            let mut changed = 0;
            while !one.execute("find.next", &p).unwrap().is_null() {
                assert_eq!(one.execute("find.change", &change).unwrap()["count"], 1, "{find} in {text:?}, {scope}, match {changed}");
                changed += 1;
                assert!(changed <= count, "{find} in {text:?}, {scope}");
            }
            assert_eq!((changed, texts(&one)), (count, texts(&all)), "{find} in {text:?}, {scope}");
        }
    }
}

/// A selection Find Next didn't just make (selected by hand, or back after Undo) is changed while it is a match of its
/// paragraph, with what the match holds before it, and not once the text before it no longer matches.
#[test]
fn change_takes_a_match_whose_text_before_it_is_not_selected() {
    let (mut s, sid) = scope_session("x% 50% y");
    let text = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().text.clone();
    let p = json!({"find": r"(\d+)\K%", "change": " of $1", "grep": true, "scope": "story"});
    let mut change = p.clone();
    change["found"] = json!(true);
    let count = |s: &mut Session| s.execute("find.change", &change).unwrap()["count"].clone();
    scope_select(&mut s, sid, 1, 2);
    assert_eq!(count(&mut s), 0, "no digits before this one");
    scope_select(&mut s, sid, 5, 6);
    assert_eq!(count(&mut s), 1);
    assert_eq!(text(&s), "x% 50 of 50 y");
    s.execute("edit.undo", &json!({})).unwrap();
    scope_select(&mut s, sid, 0, 0);
    scope_hit(&mut s, &p, sid, 5, 6);
    assert_eq!(count(&mut s), 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().selection.text.unwrap().range(), 5..6, "Undo gives the found text back, selected");
    assert_eq!(count(&mut s), 1);
    assert_eq!(text(&s), "x% 50 of 50 y");
    s.execute("edit.undo", &json!({})).unwrap();

    // The digits go: what was found is no longer a match.
    scope_select(&mut s, sid, 0, 0);
    scope_hit(&mut s, &p, sid, 5, 6);
    scope_select(&mut s, sid, 3, 5);
    s.execute("text.insert", &json!({"text": "ab"})).unwrap();
    scope_select(&mut s, sid, 5, 6);
    assert_eq!(count(&mut s), 0);
    assert_eq!(text(&s), "x% ab% y");

    // Only text with the Find Format counts, though the pattern also matches before it.
    let (mut s, sid) = scope_session("5% 6%");
    s.execute("style.character.create", &json!({"name": "Strong", "chars": {"fontStyle": "Bold"}})).unwrap();
    scope_select(&mut s, sid, 3, 5);
    s.execute("style.character.apply", &json!({"name": "Strong"})).unwrap();
    scope_select(&mut s, sid, 0, 0);
    let mut p = json!({"find": r"(\d)\K%", "change": "$1", "grep": true, "scope": "story", "findFormat": {"charStyle": "Strong"}});
    scope_hit(&mut s, &p, sid, 4, 5);
    p["found"] = json!(true);
    assert_eq!(s.execute("find.change", &p).unwrap()["count"], 1);
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "5% 66");
}

/// Change All with a long change and many matches is refused before any copy of the change is
/// made, not after the memory for all of them has gone.
#[test]
fn change_all_is_bounded_by_what_it_would_put_in() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text = "x ".repeat(2048);
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": text})).unwrap();
    let huge = "y".repeat(40_000);
    let e = s.execute("find.change", &json!({"find": "x", "change": huge})).unwrap_err().to_string();
    assert!(e.contains("would put more than"), "{e}");
    // GREP replacements are held to the same total while they are made.
    let e = s.execute("find.change", &json!({"find": "x", "change": huge, "grep": true})).unwrap_err().to_string();
    assert!(e.contains("would put more than"), "{e}");
    let r = s.execute("find.change", &json!({"find": "x", "change": "yy"})).unwrap();
    assert_eq!(r["count"], 2048);
}

/// Changing the found GREP match to a replacement past the limit is refused with the limit's
/// error, not reported as a selection that is no longer a match.
#[test]
fn change_found_grep_match_over_the_limit_is_an_error() {
    let (mut s, sid) = scope_session("x");
    scope_select(&mut s, sid, 0, 1);
    let huge = "y".repeat(super::MAX_CHANGE_BYTES + 1);
    let e = s.execute("find.change", &json!({"find": "x", "change": huge, "grep": true, "found": true})).unwrap_err().to_string();
    assert!(e.contains("would put more than"), "{e}");
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "x");
    // Within the limit, the same Change is made.
    assert_eq!(s.execute("find.change", &json!({"find": "x", "change": "yy", "grep": true, "found": true})).unwrap()["count"], 1);
}

#[test]
fn change_all_budget_counts_break_normalization_growth() {
    let initial = "x ".repeat(2048);
    for (grep, token) in [(false, "^P"), (true, "~P")] {
        let (mut s, sid) = scope_session(&initial);
        let e = s.execute("find.change", &json!({"find": "x", "change": token.repeat(10_000), "grep": grep})).unwrap_err().to_string();
        assert!(e.contains("would put more than"), "grep={grep}: {e}");
        let st = s.doc().unwrap();
        st.doc.check().unwrap();
        assert_eq!(st.doc.story(sid).unwrap().text, initial);
    }

    let brk = designcraft_doc::PAGE_BREAK.to_string();
    let two_breaks = vec![(0..1, brk.clone()), (2..3, brk.clone())];
    assert!(super::check_normalized_budget("x x", &two_breaks, 8).is_ok());
    let e = super::check_normalized_budget("x x", &two_breaks, 7).unwrap_err().to_string();
    assert!(e.contains("would put more than"), "{e}");
    assert!(super::check_normalized_budget("x\nx\n", &two_breaks, 6).is_ok());
    assert!(super::check_normalized_budget("x\nx\n", &two_breaks, 5).is_err());

    let adj_return = vec![(0..1, brk.clone()), (1..2, "\n".to_string())];
    assert!(super::check_normalized_budget("xy", &adj_return, 4).is_ok());
    assert!(super::check_normalized_budget("xy", &adj_return, 3).is_err());

    let adj_delete = vec![(0..1, brk), (1..2, String::new())];
    assert!(super::check_normalized_budget("xy\n", &adj_delete, 3).is_ok());
    assert!(super::check_normalized_budget("xy\n", &adj_delete, 2).is_err());
}

#[test]
fn text_and_grep_target_forced_line_breaks_and_paragraph_returns_independently() {
    for (grep, forced_break, para_return) in [(false, "^n", "^p"), (true, r"\n", r"\r")] {
        let (mut s, sid) = scope_session(&format!("Para 1\nLine 1{}Line 2", designcraft_doc::FORCED_LINE_BREAK));
        let hits = s.execute("find.find", &json!({"find": forced_break, "grep": grep})).unwrap();
        assert_eq!(hits.as_array().map(Vec::len), Some(1), "grep={grep}: matches only forced line break");
        let changed = s.execute("find.change", &json!({"find": forced_break, "change": para_return, "grep": grep})).unwrap();
        assert_eq!(changed["count"], 1);
        let st = s.doc().unwrap();
        st.doc.check().unwrap();
        let story = st.doc.story(sid).unwrap();
        assert_eq!(story.text, "Para 1\nLine 1\nLine 2");
        assert_eq!(story.paras.len(), 3);

        let (mut s, sid) = scope_session(&format!("Para 1\nPara 2{}Line 2", designcraft_doc::FORCED_LINE_BREAK));
        let hits = s.execute("find.find", &json!({"find": para_return, "grep": grep})).unwrap();
        assert_eq!(hits.as_array().map(Vec::len), Some(1), "grep={grep}: matches only paragraph return");
        let changed = s.execute("find.change", &json!({"find": para_return, "change": forced_break, "grep": grep})).unwrap();
        assert_eq!(changed["count"], 1);
        let st = s.doc().unwrap();
        st.doc.check().unwrap();
        let story = st.doc.story(sid).unwrap();
        assert_eq!(story.text, format!("Para 1{}Para 2{}Line 2", designcraft_doc::FORCED_LINE_BREAK, designcraft_doc::FORCED_LINE_BREAK));
        assert_eq!(story.paras.len(), 1);
    }
}

#[test]
fn text_metachars_parse_single_pass_and_extended_codes() {
    use designcraft_doc::story;
    let metachars = |t: &str| designcraft_compose::grep::Replacement::text(t).unwrap().expand(None, Default::default(), usize::MAX).unwrap().text;
    assert_eq!(metachars("^^p"), "^p");
    assert_eq!(metachars("^^^p"), "^\n");
    assert_eq!(metachars("a^"), "a^");
    assert_eq!(metachars("^q"), "^q");

    let cases = [
        ("^p", '\n'),
        ("^n", story::FORCED_LINE_BREAK),
        ("^t", '\t'),
        ("^y", story::RIGHT_INDENT_TAB),
        ("^i", story::INDENT_HERE),
        ("^#", story::PAGE_NUMBER),
        ("^N", story::PAGE_NUMBER),
        ("^X", story::NEXT_PAGE_NUMBER),
        ("^V", story::PREV_PAGE_NUMBER),
        ("^x", story::SECTION_MARKER),
        ("^M", story::COLUMN_BREAK),
        ("^R", story::FRAME_BREAK),
        ("^P", story::PAGE_BREAK),
        ("^L", story::ODD_PAGE_BREAK),
        ("^E", story::EVEN_PAGE_BREAK),
        ("^k", '\u{200B}'),
        ("^j", '\u{200C}'),
        ("^_", '\u{2014}'),
        ("^=", '\u{2013}'),
        ("^-", '\u{AD}'),
        ("^~", '\u{2011}'),
        ("^S", '\u{202F}'),
        ("^s", '\u{A0}'),
        ("^m", '\u{2003}'),
        ("^>", '\u{2002}'),
        ("^f", '\u{2001}'),
        ("^|", '\u{200A}'),
        ("^%", '\u{2006}'),
        ("^<", '\u{2009}'),
        ("^4", '\u{2005}'),
        ("^3", '\u{2004}'),
        ("^.", '\u{2008}'),
        ("^/", '\u{2007}'),
        ("^8", '\u{2022}'),
        ("^2", '\u{A9}'),
        ("^e", '\u{2026}'),
        ("^7", '\u{B6}'),
        ("^r", '\u{AE}'),
        ("^6", '\u{A7}'),
        ("^d", '\u{2122}'),
        ("^{", '\u{201C}'),
        ("^}", '\u{201D}'),
        ("^[", '\u{2018}'),
        ("^]", '\u{2019}'),
        ("^^", '^'),
    ];
    for (token, ch) in cases {
        assert_eq!(metachars(token), ch.to_string(), "token {token}");
    }

    let (mut s, sid) = scope_session("a\u{2003}b\u{E006}c\u{2014}d");
    assert_eq!(s.execute("find.find", &json!({"find": "^m"})).unwrap().as_array().map(Vec::len), Some(1));
    assert_eq!(s.execute("find.change", &json!({"find": "^y", "change": "^>"})).unwrap()["count"], 1);
    assert_eq!(s.execute("find.change", &json!({"find": "^_", "change": "^="})).unwrap()["count"], 1);
    let st = s.doc().unwrap();
    st.doc.check().unwrap();
    assert_eq!(st.doc.story(sid).unwrap().text, "a\u{2003}b\u{2002}c\u{2013}d");
}

#[test]
fn grep_find_format_only_decodes_grep_change_escapes_without_capture_expansion() {
    let (mut s, sid) = scope_session("Keep X End");
    s.execute("style.character.create", &json!({"name": "Emph"})).unwrap();
    s.execute("find.change", &json!({"find": "X", "change": "", "charStyle": "Emph"})).unwrap();

    let r = s.execute("find.change", &json!({"find": "", "change": r"\r", "grep": true, "findFormat": {"charStyle": "Emph"}})).unwrap();
    assert_eq!(r["count"], 1);
    let st = s.doc().unwrap();
    st.doc.check().unwrap();
    let story = st.doc.story(sid).unwrap();
    assert_eq!(story.text, "Keep \n End");
    assert_eq!(story.paras.len(), 2);

    let (mut s, sid) = scope_session("Keep X End");
    s.execute("style.character.create", &json!({"name": "Emph"})).unwrap();
    s.execute("find.change", &json!({"find": "X", "change": "", "charStyle": "Emph"})).unwrap();
    let r = s.execute("find.change", &json!({"find": "", "change": r"a~m\n\$1\\b", "grep": true, "findFormat": {"charStyle": "Emph"}})).unwrap();
    assert_eq!(r["count"], 1);
    let st = s.doc().unwrap();
    st.doc.check().unwrap();
    assert_eq!(st.doc.story(sid).unwrap().text, format!("Keep a\u{2003}{}$1\\b End", designcraft_doc::FORCED_LINE_BREAK));

    let (mut s, sid) = scope_session("Keep X End");
    s.execute("style.character.create", &json!({"name": "Emph"})).unwrap();
    s.execute("find.change", &json!({"find": "X", "change": "", "charStyle": "Emph"})).unwrap();
    let r = s.execute("find.change", &json!({"find": "", "change": "^p", "grep": false, "findFormat": {"charStyle": "Emph"}})).unwrap();
    assert_eq!(r["count"], 1);
    let st = s.doc().unwrap();
    st.doc.check().unwrap();
    assert_eq!(st.doc.story(sid).unwrap().text, "Keep \n End");
}

#[test]
fn find_change_break_codes_end_paragraphs_without_duplicating_existing_returns() {
    use designcraft_doc::story::{COLUMN_BREAK, EVEN_PAGE_BREAK, FRAME_BREAK, ODD_PAGE_BREAK, PAGE_BREAK};
    let cases = [
        ("^M", "~M", COLUMN_BREAK),
        ("^R", "~R", FRAME_BREAK),
        ("^P", "~P", PAGE_BREAK),
        ("^L", "~L", ODD_PAGE_BREAK),
        ("^E", "~E", EVEN_PAGE_BREAK),
    ];
    for (text_code, grep_code, ch) in cases {
        for (grep, code, find_pat) in [(false, text_code, "|"), (true, grep_code, r"\|")] {
            for (input, expected_tail) in [("Alpha|Beta", "Beta"), ("Alpha|\nBeta", "Beta"), ("Alpha|", "")] {
                let (mut s, sid) = scope_session(input);
                assert_eq!(s.execute("find.change", &json!({"find": find_pat, "change": code, "grep": grep})).unwrap()["count"], 1);
                let st = s.doc().unwrap();
                st.doc.check().unwrap();
                let story = st.doc.story(sid).unwrap();
                assert_eq!(story.text, format!("Alpha{ch}\n{expected_tail}"), "grep={grep}, code={code}, input={input:?}");
                assert_eq!(story.paras.len(), 2);

                let hits = s.execute("find.find", &json!({"find": code, "grep": grep})).unwrap();
                let hits = hits.as_array().unwrap();
                assert_eq!(hits.len(), 1);
                assert_eq!((hits[0]["start"].as_u64(), hits[0]["end"].as_u64()), (Some(5), Some(5 + ch.len_utf8() as u64)));
            }
        }
    }

    for (grep, from_code, to_code) in [(false, "^M", "^P"), (true, "~M", "~P")] {
        let (mut s, sid) = scope_session(&format!("Alpha{COLUMN_BREAK}\nBeta"));
        assert_eq!(s.execute("find.change", &json!({"find": from_code, "change": to_code, "grep": grep})).unwrap()["count"], 1);
        let st = s.doc().unwrap();
        st.doc.check().unwrap();
        let story = st.doc.story(sid).unwrap();
        assert_eq!(story.text, format!("Alpha{PAGE_BREAK}\nBeta"));
        assert_eq!(story.paras.len(), 2);
    }

    let (mut s, sid) = scope_session("Alpha|Beta|Gamma");
    scope_select(&mut s, sid, 0, 0);
    let p = json!({"find": "|", "change": "^P", "scope": "story"});
    scope_hit(&mut s, &p, sid, 5, 6);
    let mut found = p.clone();
    found["found"] = json!(true);
    assert_eq!(s.execute("find.change", &found).unwrap()["count"], 1);
    let st = s.doc().unwrap();
    st.doc.check().unwrap();
    let end = 5 + PAGE_BREAK.len_utf8() + 1;
    assert_eq!(st.doc.story(sid).unwrap().text, format!("Alpha{PAGE_BREAK}\nBeta|Gamma"));
    assert_eq!(st.selection.text.unwrap().range(), 5..end);
    scope_hit(&mut s, &p, sid, end + 4, end + 5);
}

/// A param of the wrong type is refused, not read as its default: each of these would otherwise
/// change more than asked (the whole document, "concatenate", "Cat") or delete the matches.
#[test]
fn change_refuses_params_of_the_wrong_type() {
    let (mut s, sid) = scope_session("Cat cat concatenate");
    let wrong = [
        json!({"scope": "Selection"}),
        json!({"scope": 5}),
        json!({"story": sid.0.to_string()}),
        json!({"wholeWord": "true"}),
        json!({"caseSensitive": "true"}),
        json!({"grep": 1}),
        json!({"change": 5}),
        json!({"charStyle": true}),
        json!({"attrs": "Bold"}),
        json!({"clipboard": 1}),
    ];
    for extra in wrong {
        let mut p = json!({"find": "cat", "change": "dog"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        assert!(s.execute("find.change", &p).is_err(), "{extra}");
        if !extra.as_object().unwrap().keys().any(|k| ["change", "charStyle", "attrs", "clipboard"].contains(&k.as_str())) {
            assert!(s.execute("find.find", &p).is_err(), "find.find {extra}");
            assert!(s.execute("find.next", &p).is_err(), "find.next {extra}");
        }
    }
    let text = s.execute("story.get", &json!({"story": sid.0})).unwrap()["text"].as_str().unwrap().to_string();
    assert_eq!(text, "Cat cat concatenate", "nothing changed");
    // The right types still work.
    let r = s
        .execute("find.change", &json!({"find": "cat", "change": "dog", "wholeWord": true, "caseSensitive": true, "story": sid.0, "scope": "story"}));
    assert_eq!(r.unwrap()["count"], 1);
}

/// The Change All limit counts the returns a table anchor next to a replacement may get.
#[test]
fn the_change_budget_counts_returns_beside_table_anchors() {
    let a = designcraft_doc::TABLE_ANCHOR;
    let text = format!("A\n{a}\nB");
    let after_anchor = 2 + a.len_utf8();
    // Text put in right after the anchor gets a return before it: two bytes, not one.
    let edits = vec![(after_anchor..after_anchor, "y".to_string())];
    assert!(super::check_normalized_budget(&text, &edits, 1).is_err());
    assert!(super::check_normalized_budget(&text, &edits, 2).is_ok());
    // A kept anchor with text before it: the anchor, the text and a return.
    let kept = format!("x{a}");
    let edits = vec![(2..after_anchor, kept.clone())];
    assert!(super::check_normalized_budget(&text, &edits, kept.len()).is_err());
}
