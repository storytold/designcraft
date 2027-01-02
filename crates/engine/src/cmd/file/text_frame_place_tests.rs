//! Placing into a frame that holds text (#5243).

use designcraft_doc::{Content, ItemId, StoryId};
use serde_json::{Value, json};

use super::base64_encode;
use crate::Session;

fn png() -> String {
    base64_encode(&designcraft_render::Rendered { width: 40, height: 20, pixels: [200, 90, 30, 255].repeat(800) }.to_png())
}

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

fn id(r: &Value) -> ItemId {
    ItemId(r["id"].as_u64().unwrap())
}

fn text_frame(s: &mut Session, x: f64, text: &str) -> ItemId {
    id(&s.execute("frame.create", &json!({"rect": [x, 100, x + 80.0, 200], "content": "text", "text": text, "caret": false})).unwrap())
}

fn type_on_path(s: &mut Session, text: &str) -> ItemId {
    let line = id(&s.execute("line.create", &json!({"a": [50, 300], "b": [350, 300]})).unwrap());
    s.execute("type.onPath", &json!({"id": line.0, "text": text})).unwrap();
    line
}

fn thread(s: &mut Session, from: ItemId, to: ItemId) {
    s.execute("text.thread", &json!({"from": from.0, "to": to.0})).unwrap();
}

fn snapshot(s: &Session) -> Value {
    serde_json::to_value(&*s.doc().unwrap().doc).unwrap()
}

/// A new document for each way a frame can be a text frame, with the frame to place into.
fn text_frames() -> Vec<(&'static str, Session, ItemId)> {
    let mut out = Vec::new();
    for (at, name) in ["first in the thread", "middle of the thread", "last in the thread"].into_iter().enumerate() {
        let mut s = session();
        let frames = [text_frame(&mut s, 50.0, "Some text that is threaded"), text_frame(&mut s, 150.0, ""), text_frame(&mut s, 250.0, "")];
        thread(&mut s, frames[0], frames[1]);
        thread(&mut s, frames[1], frames[2]);
        out.push((name, s, frames[at]));
    }
    for (name, text) in [("alone with text", "Some text"), ("alone and empty", "")] {
        let mut s = session();
        let frame = text_frame(&mut s, 50.0, text);
        out.push((name, s, frame));
    }
    let mut s = session();
    let path = type_on_path(&mut s, "Along the line");
    out.push(("type on a path", s, path));
    let mut s = session();
    let path = type_on_path(&mut s, "Along the line");
    let next = text_frame(&mut s, 50.0, "");
    thread(&mut s, path, next);
    out.push(("threaded type on a path", s, path));
    out
}

/// Objects that hold a text frame: one pasted into a frame, one in a group.
fn holders_of_text_frames() -> Vec<(&'static str, Session, ItemId)> {
    let fresh = || {
        let mut s = session();
        let text = text_frame(&mut s, 50.0, "Inside");
        let frame = id(&s.execute("frame.create", &json!({"rect": [200, 100, 300, 200]})).unwrap());
        (s, text, frame)
    };
    let (mut pasted, text, frame) = fresh();
    pasted.execute("selection.set", &json!({"ids": [text.0]})).unwrap();
    pasted.execute("edit.copy", &json!({})).unwrap();
    pasted.execute("edit.pasteInto", &json!({"id": frame.0})).unwrap();
    let (mut grouped, text, other) = fresh();
    let group = id(&grouped.execute("object.group", &json!({"ids": [text.0, other.0]})).unwrap());
    vec![("a text frame pasted into a frame", pasted, frame), ("a group with a text frame", grouped, group)]
}

/// A graphic or a video placed into a frame that holds text is refused, and the document, its undo
/// steps, the selection and the place cursor stay as they were. The frame used to take the graphic
/// and stay in its story's thread, which made the document invalid.
#[test]
fn a_frame_that_holds_text_refuses_a_graphic() {
    for (name, mut s, frame) in text_frames().into_iter().chain(holders_of_text_frames()) {
        s.execute("place.load", &json!({"base64": png(), "name": "a.png"})).unwrap();
        s.doc().unwrap().doc.check().unwrap();
        let loaded = s.loaded.map(|g| g.asset);
        let (before, selection, undo) = (snapshot(&s), s.doc().unwrap().selection.clone(), s.doc().unwrap().history.undo.len());
        for (cmd, p) in [
            ("file.place", json!({"base64": png(), "name": "a.png", "frame": frame.0})),
            ("file.place", json!({"base64": base64_encode(b"video"), "name": "a.mp4", "frame": frame.0})),
            ("place.drop", json!({"frame": frame.0})),
        ] {
            let result = s.execute(cmd, &p);
            let check = s.doc().unwrap().doc.check();
            assert!(check.is_ok(), "{name}, {cmd}: {result:?} left {check:?}");
            let error = result.expect_err(name).to_string();
            assert!(error.contains("text"), "{name}, {cmd}: {error}");
            assert!(snapshot(&s) == before, "{name}, {cmd}: the document changed");
            let st = s.doc().unwrap();
            assert!(st.selection == selection && st.history.undo.len() == undo, "{name}, {cmd}: the selection or the undo steps changed");
            assert_eq!(s.loaded.map(|g| g.asset), loaded, "{name}, {cmd}: the cursor keeps its graphic");
        }
    }
}

/// What the refusal says to do works: made a graphic frame, the frame leaves its thread and takes
/// the graphic, the text stays with the frames left, and undo and redo bring each state back.
#[test]
fn a_text_frame_made_a_graphic_frame_takes_the_graphic() {
    for (name, mut s, frame) in text_frames() {
        let sid: StoryId = s.doc().unwrap().doc.item(frame).unwrap().text_frame().unwrap().story;
        let before = s.doc().unwrap().doc.story(sid).unwrap().clone();
        s.execute("object.content", &json!({"ids": [frame.0], "type": "graphic"})).unwrap();
        let emptied = snapshot(&s);
        s.execute("file.place", &json!({"base64": png(), "name": "a.png", "frame": frame.0})).unwrap();
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        assert!(matches!(d.item(frame).unwrap().content, Content::Graphic(_)), "{name}");
        let left: Vec<ItemId> = before.frames.iter().copied().filter(|f| *f != frame).collect();
        match d.story(sid) {
            Some(st) => assert_eq!((&st.frames, &st.text), (&left, &before.text), "{name}"),
            None => assert!(left.is_empty(), "{name}: a story with frames left is kept"),
        }
        let placed = snapshot(&s);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(snapshot(&s) == emptied, "{name}: undo");
        s.execute("edit.redo", &json!({})).unwrap();
        assert!(snapshot(&s) == placed, "{name}: redo");
    }
}

/// Only graphics are refused: a text file still goes into the text frame it is given.
#[test]
fn a_text_file_still_goes_into_a_text_frame() {
    let mut s = session();
    let frame = text_frame(&mut s, 50.0, "");
    s.execute("file.place", &json!({"base64": base64_encode(b"From a file"), "name": "a.txt", "frame": frame.0})).unwrap();
    let d = &s.doc().unwrap().doc;
    d.check().unwrap();
    let sid = d.item(frame).unwrap().text_frame().unwrap().story;
    assert!(d.story(sid).unwrap().text.contains("From a file"));
}
