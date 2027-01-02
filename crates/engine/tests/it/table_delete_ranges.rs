//! Deleting the text between two anchored tables puts a paragraph return back between them, so
//! each keeps its own paragraph. The hyperlinks and data merge placeholders after the deleted text
//! stay on their words, whichever command did the deleting.

use designcraft_doc::{HyperlinkSource, PlaceholderAnchor, StoryId, TABLE_ANCHOR};
use designcraft_engine::Session;
use serde_json::{Value, json};

const TABLE: usize = TABLE_ANCHOR.len_utf8();
/// A data source with one record and the fields `Name` and `Two\nlines`, whose name holds a line break.
const CSV: &str = "TmFtZSwiVHdvCmxpbmVzIgpBZGEseAo=";
/// The text between the two tables, and the words after them that carry a hyperlink.
const BETWEEN: &str = "\nBetween words\n";
const LINKED: &str = "linked words";

fn exec(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn text(s: &Session, sid: StoryId) -> String {
    s.doc().unwrap().doc.story(sid).unwrap().text.clone()
}

fn select(s: &mut Session, sid: StoryId, r: std::ops::Range<usize>) {
    exec(s, "text.select", json!({"story": sid.0, "anchor": r.start, "focus": r.end}));
}

/// The story of a new text frame holding `text`.
fn story(s: &mut Session, text: &str) -> StoryId {
    exec(s, "file.new", json!({}));
    StoryId(exec(s, "frame.create", json!({"rect": [36, 36, 500, 700], "content": "text", "text": text}))["story"].as_u64().unwrap())
}

/// A story of a table, [`BETWEEN`], a second table and `"\nSee linked words, <<Name>> and <<Name>>."`,
/// where the words are a hyperlink and both markers are placeholders. Also returns where
/// [`BETWEEN`] is.
fn two_tables() -> (Session, StoryId, std::ops::Range<usize>) {
    let mut s = Session::new();
    let sid = story(&mut s, &format!("{BETWEEN}\nSee {LINKED},  and ."));
    // Back to front, so the offsets before each edit still hold. An empty paragraph takes the anchor.
    let tail = BETWEEN.len() + "\nSee ".len();
    exec(&mut s, "data.source.select", json!({"bytes": CSV, "name": "people.csv"}));
    let fields = tail + LINKED.len() + ", ".len();
    for at in [fields + " and ".len(), fields] {
        exec(&mut s, "data.placeholder.add", json!({"field": "Name", "story": sid.0, "at": at}));
    }
    select(&mut s, sid, tail..tail + LINKED.len());
    exec(&mut s, "hyperlink.create", json!({"url": "https://example.com"}));
    for at in [BETWEEN.len(), 0] {
        select(&mut s, sid, at..at);
        exec(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    }
    let t = TABLE_ANCHOR;
    assert_eq!(text(&s, sid), format!("{t}{BETWEEN}{t}\nSee {LINKED}, <<Name>> and <<Name>>."));
    assert_eq!(covered(&s, sid), [LINKED, "<<Name>>", "<<Name>>"]);
    (s, sid, TABLE..TABLE + BETWEEN.len())
}

/// The text each hyperlink, then each placeholder, of the story covers.
fn covered(s: &Session, sid: StoryId) -> Vec<String> {
    let d = &s.doc().unwrap().doc;
    let links = d.hyperlinks.iter().filter_map(|h| match h.source {
        HyperlinkSource::Text { story, start, end } if story == sid => Some(start..end),
        _ => None,
    });
    let fields = d.data_merge.placeholders.iter().filter_map(|p| match p.anchor {
        PlaceholderAnchor::Text { story, start, end } if story == sid => Some(start..end),
        _ => None,
    });
    let text = &d.story(sid).unwrap().text;
    let mut out: Vec<String> = links.map(|r| text.get(r).unwrap_or("<not on a character>").to_string()).collect();
    let mut fields: Vec<_> = fields.collect();
    fields.sort_by_key(|r| r.start);
    out.extend(fields.into_iter().map(|r| text.get(r).unwrap_or("<not on a character>").to_string()));
    out
}

/// The tables stand in paragraphs of their own and the text after them kept its ranges.
fn assert_kept(s: &Session, sid: StoryId, what: &str) {
    let text = text(s, sid);
    assert_eq!(text.matches(TABLE_ANCHOR).count(), 2, "{what}: {text:?}");
    assert!(text.split('\n').all(|line| line.matches(TABLE_ANCHOR).count() < 2), "{what}: {text:?}");
    assert_eq!(covered(s, sid), [LINKED, "<<Name>>", "<<Name>>"], "{what}: {text:?}");
}

#[test]
fn deleting_the_text_between_two_tables_keeps_later_ranges_through_undo_and_redo() {
    let (mut s, sid, r) = two_tables();
    let before = text(&s, sid);
    select(&mut s, sid, r);
    exec(&mut s, "text.delete", json!({}));
    let after = text(&s, sid);
    assert_eq!(after.len(), before.len() - BETWEEN.len() + 1, "one return came back: {after:?}");
    assert_kept(&s, sid, "deleted");

    exec(&mut s, "edit.undo", json!({}));
    assert_eq!(text(&s, sid), before);
    assert_kept(&s, sid, "undone");
    exec(&mut s, "edit.redo", json!({}));
    assert_eq!(text(&s, sid), after);
    assert_kept(&s, sid, "redone");
}

/// Backspace on the one return between two tables changes no text: the return comes straight back.
#[test]
fn backspace_between_two_touching_tables_moves_no_range() {
    let (mut s, sid, r) = two_tables();
    select(&mut s, sid, r);
    exec(&mut s, "text.delete", json!({}));
    let at = TABLE + 1;
    select(&mut s, sid, at..at);
    let before = text(&s, sid);
    exec(&mut s, "text.delete", json!({}));
    assert_eq!(text(&s, sid), before);
    assert_kept(&s, sid, "backspace");
}

/// Where no return comes back, the ranges move by the deleted length alone, as they always did.
#[test]
fn a_deletion_that_keeps_the_tables_apart_moves_ranges_by_its_length() {
    let (mut s, sid, r) = two_tables();
    let before = text(&s, sid);
    let words = r.start + 1..r.end - 1;
    select(&mut s, sid, words.clone());
    exec(&mut s, "text.delete", json!({}));
    assert_eq!(text(&s, sid).len(), before.len() - words.len(), "nothing was put in");
    assert_kept(&s, sid, "deleted within a paragraph");
}

#[test]
fn accepting_a_tracked_deletion_between_two_tables_keeps_later_ranges() {
    for all in [true, false] {
        let (mut s, sid, r) = two_tables();
        let before = text(&s, sid);
        exec(&mut s, "changes.track", json!({"on": true}));
        select(&mut s, sid, r.clone());
        exec(&mut s, "text.delete", json!({}));
        assert_eq!(text(&s, sid), before, "only marked");
        if all {
            exec(&mut s, "changes.acceptAll", json!({}));
        } else {
            exec(&mut s, "changes.accept", json!({"story": sid.0, "start": r.start}));
        }
        assert!(text(&s, sid).len() < before.len());
        assert_kept(&s, sid, if all { "accept all" } else { "accept one" });
    }
}

/// The commands that put something in place of the selected text delete it first.
#[test]
fn replacing_the_text_between_two_tables_keeps_later_ranges() {
    let mut wrong = Vec::new();
    for (id, p) in [
        ("text.insert", json!({"text": "typed"})),
        ("text.deleteSurrounding", json!({"before": BETWEEN.len(), "bytes": true})),
        ("text.deleteSurrounding", json!({"after": BETWEEN.len(), "bytes": true})),
        ("story.replaceRange", json!({"text": "put"})),
        ("spelling.change", json!({"to": "spelt"})),
        ("type.changeCase", json!({"case": "upper"})),
        ("edit.paste", json!({"text": "pasted"})),
        // What was copied, with its formatting.
        ("edit.paste", json!({})),
        ("footnote.insert", json!({"text": "A note."})),
        ("note.convertFromText", json!({})),
        ("xref.insert", json!({"paragraph": "See"})),
        ("math.insert", json!({"latex": "x"})),
        ("table.insert", json!({"rows": 1, "cols": 1})),
        ("file.place", json!({"base64": "cGxhY2Vk", "name": "placed.txt"})),
        ("find.change", json!({"find": "^pBetween words^p", "change": "found"})),
    ] {
        let (mut s, sid, r) = two_tables();
        let before = text(&s, sid);
        let mut p = p;
        if id == "edit.paste" {
            select(&mut s, sid, r.start + 1..r.start + 8);
            exec(&mut s, "edit.copy", json!({}));
        }
        match id {
            "text.deleteSurrounding" => {
                let at = if p["before"].is_null() { r.start } else { r.end };
                select(&mut s, sid, at..at);
            }
            "story.replaceRange" | "spelling.change" => {
                (p["story"], p["start"], p["end"]) = (json!(sid.0), json!(r.start), json!(r.end));
            }
            _ => select(&mut s, sid, r),
        }
        exec(&mut s, id, p);
        let after = text(&s, sid);
        assert_ne!(after, before, "{id}");
        if covered(&s, sid) != [LINKED, "<<Name>>", "<<Name>>"] {
            wrong.push(format!("{id}: {:?} in {after:?}", covered(&s, sid)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A data merge field whose name holds a line break, between two tables: removing its placeholder
/// joins their paragraphs.
#[test]
fn removing_a_placeholder_between_two_tables_keeps_later_ranges() {
    let (mut s, sid, r) = two_tables();
    select(&mut s, sid, r);
    exec(&mut s, "text.delete", json!({}));
    let marker = "<<Two\nlines>>";
    exec(&mut s, "data.placeholder.add", json!({"field": "Two\nlines", "story": sid.0, "at": TABLE}));
    let end = TABLE + marker.len();
    exec(&mut s, "story.replaceRange", json!({"story": sid.0, "start": end, "end": end + 1, "text": ""}));
    assert!(text(&s, sid).starts_with(&format!("{TABLE_ANCHOR}{marker}{TABLE_ANCHOR}")), "{:?}", text(&s, sid));
    let id = s.doc().unwrap().doc.data_merge.placeholders.iter().find(|p| p.field == "Two\nlines").unwrap().id;
    exec(&mut s, "data.placeholder.remove", json!({"id": id}));
    assert!(!text(&s, sid).contains(marker));
    assert_kept(&s, sid, "placeholder removed");
}

/// Words that end up between the cut and the returned return stay linked too: a return after them
/// does not move them.
#[test]
fn a_table_put_over_text_between_two_tables_keeps_the_link_beside_it() {
    let (mut s, sid, r) = two_tables();
    // The second table shares its paragraph with the words before it.
    exec(&mut s, "story.replaceRange", json!({"story": sid.0, "start": r.end - 1, "end": r.end, "text": ""}));
    let words = r.end - 1 - "words".len()..r.end - 1;
    select(&mut s, sid, words.clone());
    exec(&mut s, "hyperlink.create", json!({"url": "https://example.com/words"}));
    assert_eq!(covered(&s, sid)[..2], [LINKED, "words"]);
    select(&mut s, sid, r.start..words.start);
    exec(&mut s, "table.insert", json!({"rows": 1, "cols": 1}));
    assert_eq!(text(&s, sid).matches(TABLE_ANCHOR).count(), 3);
    assert_eq!(covered(&s, sid), [LINKED, "words", "<<Name>>", "<<Name>>"], "{:?}", text(&s, sid));
}

/// Delete on a selected anchored object takes its marker out of the text.
#[test]
fn deleting_an_anchored_object_keeps_later_ranges() {
    let (mut s, sid, r) = two_tables();
    let object = exec(&mut s, "frame.create", json!({"rect": [510, 36, 530, 56]}))["id"].clone();
    exec(&mut s, "anchored.insert", json!({"ids": [object], "story": sid.0, "pos": r.start + 1}));
    assert_kept(&s, sid, "anchored");
    let before = text(&s, sid);
    exec(&mut s, "anchored.select", json!({"story": sid.0, "index": 0}));
    exec(&mut s, "edit.clear", json!({}));
    assert!(text(&s, sid).len() < before.len());
    assert_kept(&s, sid, "anchored object deleted");
}
