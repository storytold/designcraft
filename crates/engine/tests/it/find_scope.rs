//! Find/Change across all open documents, and Find/Change › Glyph.
use std::collections::BTreeSet;

use designcraft_engine::Session;
use serde_json::{Value, json};

/// A new document, made active, whose one story holds `text`; returns the story id.
fn open_with(s: &mut Session, text: &str) -> u64 {
    s.execute("file.new", &json!({})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": text})).unwrap()["story"].as_u64().unwrap()
}

fn story_text(s: &Session, doc: usize, sid: u64) -> String {
    s.documents()[doc].doc.story(designcraft_doc::StoryId(sid)).unwrap().text.clone()
}

fn undo_steps(s: &Session) -> Vec<usize> {
    s.documents().iter().map(|d| d.history.undo.len()).collect()
}

#[test]
fn all_documents_finds_changes_and_steps_through_every_open_document() {
    let mut s = Session::new();
    let a = open_with(&mut s, "cat and cat");
    let b = open_with(&mut s, "one cat");
    let c = open_with(&mut s, "no match");
    s.execute("file.activate", &json!({"index": 0})).unwrap();
    let all = |extra: Value| {
        let mut p = json!({"find": "cat", "scope": "allDocuments"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };

    let found = s.execute("find.find", &all(json!({}))).unwrap();
    let docs: BTreeSet<u64> = found.as_array().unwrap().iter().map(|m| m["document"].as_u64().unwrap()).collect();
    assert_eq!(docs, BTreeSet::from([0, 1]), "matches come from both documents with a match: {found}");

    // Find Next goes through the first document from its caret, then the second, then stops.
    s.execute("text.select", &json!({"story": a, "anchor": 0, "focus": 0})).unwrap();
    let mut visited = Vec::new();
    loop {
        let hit = s.execute("find.next", &all(json!({}))).unwrap();
        if hit.is_null() {
            break;
        }
        visited.push(hit["document"].as_u64().unwrap());
        assert_eq!(s.active_index(), Some(visited[visited.len() - 1] as usize), "the found text's document is active");
        assert!(visited.len() <= 3, "Find Next visits each document once: {visited:?}");
    }
    assert_eq!(visited, [0, 0, 1]);

    s.execute("file.activate", &json!({"index": 0})).unwrap();
    let before = undo_steps(&s);
    let r = s.execute("find.change", &all(json!({"change": "dog"}))).unwrap();
    assert_eq!(r["count"], 3);
    assert_eq!(s.active_index(), Some(0), "the active document is active again");
    assert!(!story_text(&s, 0, a).contains("cat") && !story_text(&s, 1, b).contains("cat"));
    let after = undo_steps(&s);
    assert!(after[0] > before[0] && after[1] > before[1], "each changed document gets an undo step: {before:?} → {after:?}");
    assert_eq!(after[2], before[2], "a document without a match gets none");
    assert_eq!(story_text(&s, 2, c), "no match");

    // Undo in one document restores only that one.
    s.execute("file.activate", &json!({"index": 1})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(story_text(&s, 1, b), "one cat");
    assert!(!story_text(&s, 0, a).contains("cat"));
    s.execute("file.activate", &json!({"index": 0})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(story_text(&s, 0, a), "cat and cat");
}

#[test]
fn glyph_search_finds_and_changes_the_character_in_one_font_only() {
    let mut s = Session::new();
    let sid = open_with(&mut s, "Q Q Q");
    let set = |s: &mut Session, at: usize, family: &str, style: &str| {
        s.execute("text.select", &json!({"story": sid, "anchor": at, "focus": at + 1})).unwrap();
        s.execute("type.char", &json!({"attrs": {"fontFamily": family, "fontStyle": style}})).unwrap();
    };
    set(&mut s, 0, "Source Serif 4", "Regular");
    set(&mut s, 2, "Source Sans 3", "Regular");
    set(&mut s, 4, "Source Serif 4", "Bold");
    let family_at = |s: &mut Session, at: usize| {
        s.execute("text.select", &json!({"story": sid, "anchor": at, "focus": at + 1})).unwrap();
        s.execute("type.selectionAttrs", &json!({})).unwrap()["chars"]["fontFamily"].clone()
    };
    let serif_q = json!({"family": "Source Serif 4", "style": "Regular", "char": "Q"});

    let found = s.execute("find.find", &json!({"glyph": serif_q})).unwrap();
    let starts: Vec<u64> = found.as_array().unwrap().iter().map(|m| m["start"].as_u64().unwrap()).collect();
    assert_eq!(starts, [0], "only the Q in that family and style: {found}");

    let r =
        s.execute("find.change", &json!({"glyph": serif_q, "changeGlyph": {"family": "Source Sans 3", "style": "Regular", "char": "R"}})).unwrap();
    assert_eq!(r["count"], 1);
    assert_eq!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text, "R Q Q");
    assert_eq!(family_at(&mut s, 0), "Source Sans 3", "the change glyph's font");
    assert_eq!(family_at(&mut s, 4), "Source Serif 4", "the other occurrences keep theirs");
}

#[test]
fn all_documents_change_all_refuses_before_changing_any_document() {
    let mut s = Session::new();
    let a = open_with(&mut s, "one cat");
    s.execute("style.character.create", &json!({"name": "Loud", "chars": {"underline": true}})).unwrap();
    let b = open_with(&mut s, "two cat");
    s.execute("file.activate", &json!({"index": 0})).unwrap();
    let before = undo_steps(&s);

    let r = s.execute("find.change", &json!({"find": "cat", "change": "dog", "charStyle": "Loud", "scope": "allDocuments"}));
    assert!(r.is_err(), "the second document has no `Loud`: {r:?}");
    assert_eq!(story_text(&s, 0, a), "one cat", "the document that has the style is left as it was");
    assert_eq!(story_text(&s, 1, b), "two cat");
    assert_eq!(undo_steps(&s), before, "no document gets an undo step");

    // With `first`, only the first document with a match changes, so only it must have the style.
    s.execute("find.change", &json!({"find": "cat", "change": "dog", "charStyle": "Loud", "scope": "allDocuments", "first": true})).unwrap();
    assert_ne!(story_text(&s, 0, a), "one cat", "the document that has the style is changed");
    assert_eq!(story_text(&s, 1, b), "two cat");
}

/// All Documents Change All whose replacements pass the limit in one document changes none: the
/// limit is checked in every document before the first changes.
#[test]
fn all_documents_change_all_over_the_limit_in_one_document_changes_none() {
    let mut s = Session::new();
    let a = open_with(&mut s, "x");
    // Three stories each under the limit, over it together.
    let many = vec!["x"; 30].join(" ");
    open_with(&mut s, &many);
    for x in [320.0, 420.0] {
        s.execute("frame.create", &json!({"rect": [x, 36.0, x + 90.0, 300.0], "content": "text", "text": many})).unwrap();
    }
    s.execute("file.activate", &json!({"index": 0})).unwrap();
    let before = undo_steps(&s);
    let big = "y".repeat(1 << 20);
    let e = s.execute("find.change", &json!({"find": "x", "change": big, "scope": "allDocuments"})).unwrap_err().to_string();
    assert!(e.contains("bytes"), "{e}");
    assert_eq!(story_text(&s, 0, a), "x", "the first document is unchanged");
    assert_eq!(undo_steps(&s), before, "no document gets an undo step");
}

/// All Documents Change with `first` changes the first match and is not refused for the later
/// matches it doesn't change.
#[test]
fn all_documents_first_change_counts_only_the_first_match() {
    let mut s = Session::new();
    let a = open_with(&mut s, "x");
    let b = s.execute("frame.create", &json!({"rect": [320, 36, 500, 300], "content": "text", "text": "x"})).unwrap()["story"].as_u64().unwrap();
    // Each match alone fits the limit; both together would not.
    let big = "y".repeat(40 << 20);
    let r = s.execute("find.change", &json!({"find": "x", "change": big, "first": true, "scope": "allDocuments"})).unwrap();
    assert_eq!(r["count"], 1);
    assert!(story_text(&s, 0, a) == "x" || story_text(&s, 0, b) == "x", "one match is left");
}

/// A `found` or `first` flag of the wrong type is refused: dropped, it would make Change a Change All.
#[test]
fn change_flags_of_the_wrong_type_are_refused() {
    let mut s = Session::new();
    let a = open_with(&mut s, "cat and cat");
    s.execute("text.select", &json!({"story": a, "anchor": 0, "focus": 3})).unwrap();
    for (flag, scope) in [("found", "document"), ("found", "allDocuments"), ("first", "document"), ("first", "allDocuments")] {
        let e = s.execute("find.change", &json!({"find": "cat", "change": "dog", flag: "true", "scope": scope})).unwrap_err().to_string();
        assert!(e.contains(flag), "{flag} {scope}: {e}");
    }
    assert_eq!(story_text(&s, 0, a), "cat and cat");
}
