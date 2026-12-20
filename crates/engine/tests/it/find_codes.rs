//! Find/Change codes: marker codes, the clipboard in Change to, and codes Change to refuses.
use designcraft_doc::{Story, StoryId};
use designcraft_engine::Session;
use serde_json::json;

fn session(text: &str) -> (Session, StoryId) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let sid = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": text})).unwrap()["story"].as_u64().unwrap();
    (s, StoryId(sid))
}

fn story(s: &Session, sid: StoryId) -> Story {
    s.doc().unwrap().doc.story(sid).unwrap().clone()
}

fn count(s: &mut Session, find: &str) -> usize {
    s.execute("find.find", &json!({"find": find})).unwrap().as_array().unwrap().len()
}

#[test]
fn marker_codes_find_their_markers_and_changing_one_removes_its_object() {
    let (mut s, sid) = session("Body text here.");
    // Later positions first, so each insert leaves the earlier positions where they were.
    s.execute("text.select", &json!({"story": sid.0, "anchor": 14, "focus": 14})).unwrap();
    s.execute("index.addReference", &json!({"topic": "Text"})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 4, "focus": 4})).unwrap();
    s.execute("footnote.insert", &json!({"text": "A note."})).unwrap();
    let rect = s.execute("frame.create", &json!({"rect": [10, 10, 20, 20], "content": "unassigned"})).unwrap()["id"].clone();
    s.execute("anchored.insert", &json!({"ids": [rect], "story": sid.0, "pos": 0})).unwrap();
    for code in ["^F", "^I", "^a"] {
        assert_eq!(count(&mut s, code), 1, "{code}");
    }

    let before = story(&s, sid);
    let r = s.execute("find.change", &json!({"find": "^a", "change": ""})).unwrap();
    assert_eq!(r["count"], 1);
    let after = story(&s, sid);
    assert!(after.objects.len() < before.objects.len(), "the anchored object went with its marker");
    assert_eq!(count(&mut s, "^a"), 0);
    assert_eq!((count(&mut s, "^F"), count(&mut s, "^I")), (1, 1), "the other markers stay");
    s.execute("edit.undo", &json!({})).unwrap();
    let undone = story(&s, sid);
    assert_eq!((undone.text, undone.objects.len()), (before.text, before.objects.len()), "undo brings the object back");
}

#[test]
fn clipboard_code_puts_the_copy_into_each_match() {
    let (mut s, sid) = session("Bold x and x.");
    s.execute("find.change", &json!({"find": "Bold", "change": "", "attrs": {"fontStyle": "Italic", "underline": true}})).unwrap();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 4})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let copied = story(&s, sid).format_after(0).clone();
    assert_ne!(copied, story(&s, sid).format_after(5).clone(), "the copy is formatted unlike the text it replaces");

    let r = s.execute("find.change", &json!({"find": "x", "change": "^c"})).unwrap();
    assert_eq!(r["count"], 2);
    let st = story(&s, sid);
    let copies: Vec<usize> = st.text.match_indices("Bold").map(|(i, _)| i).skip(1).collect();
    assert_eq!(copies.len(), 2, "{:?}", st.text);
    for at in copies {
        assert_eq!(st.format_after(at), &copied, "a copy at {at} keeps the copied formatting");
    }

    // Text on the system clipboard that isn't the copy made here goes in as that plain text.
    s.execute("edit.undo", &json!({})).unwrap();
    let r = s.execute("find.change", &json!({"find": "x", "change": "^c", "clipboard": "plain"})).unwrap();
    assert_eq!(r["count"], 2);
    let st = story(&s, sid);
    assert_eq!((st.text.matches("plain").count(), st.text.matches("Bold").count()), (2, 1), "{:?}", st.text);
    let at = st.text.find("plain").unwrap();
    assert_ne!(st.format_after(at), &copied);
}

#[test]
fn change_to_refuses_find_only_codes_and_changes_nothing() {
    let (mut s, sid) = session("a b");
    for (grep, change) in [(false, "^v"), (true, "~F")] {
        let e = s.execute("find.change", &json!({"find": "a", "change": change, "grep": grep})).unwrap_err().to_string();
        assert!(e.contains("can only be used in Find what"), "{change}: {e}");
    }
    assert_eq!(story(&s, sid).text, "a b");
}
