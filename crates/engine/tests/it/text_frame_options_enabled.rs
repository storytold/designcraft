//! #3662: Text Frame Options is enabled for a text caret only when the caret's story gives a
//! frame to act on, so what the menu shows and what the command does agree.
use designcraft_doc::{ParaFormat, Story, StoryId};
use designcraft_engine::Session;
use serde_json::json;
use std::sync::Arc;

fn enabled(s: &Session) -> bool {
    s.commands().into_iter().find(|c| c.id == "object.textFrameOptions").is_some_and(|c| c.enabled)
}

#[test]
fn caret_in_a_story_without_frames_disables_text_frame_options() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    let unplaced = StoryId(doc.alloc());
    doc.stories.insert(unplaced, Arc::new(Story::with_text(unplaced, "Unplaced", ParaFormat::default())));
    s.execute("text.select", &json!({"story": unplaced.0, "anchor": 0, "focus": 0})).unwrap();
    assert!(s.doc().unwrap().selection.text.is_some(), "the caret is in the unplaced story");
    let ran = s.execute("object.textFrameOptions", &json!({"columns": 2})).is_ok();
    assert!(!ran, "no frame holds the caret");
    assert_eq!(enabled(&s), ran, "the menu shows what the command does");

    // A caret in a framed story keeps the command enabled, and it runs.
    s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "Placed"})).unwrap();
    let placed = s.doc().unwrap().doc.stories.keys().copied().find(|k| *k != unplaced).unwrap();
    s.execute("text.select", &json!({"story": placed.0, "anchor": 0, "focus": 0})).unwrap();
    assert!(enabled(&s));
    s.execute("object.textFrameOptions", &json!({"columns": 2})).unwrap();
}
