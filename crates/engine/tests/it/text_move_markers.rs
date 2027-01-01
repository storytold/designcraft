//! Drag-moving text keeps the identity of the markers in it.

use designcraft_doc::{ANCHOR_MARK, StoryId, XREF_MARK};
use designcraft_engine::Session;
use serde_json::{Value, json};

/// A point inside the glyph of byte `b` on line `line` of the frame's story.
fn glyph_point(s: &Session, sid: StoryId, line: usize, b: usize) -> Value {
    let d = &s.doc().unwrap().doc;
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    let l = &cs.frames[0].lines[line];
    let g = l.glyphs.iter().find(|g| g.byte == b).unwrap();
    json!([g.x + g.adv * 0.25, l.baseline - 3.0])
}

/// A point past the end of line `line`.
fn line_end_point(s: &Session, sid: StoryId, line: usize) -> Value {
    let d = &s.doc().unwrap().doc;
    let cs = designcraft_compose::compose_story(d, sid, &Default::default());
    let l = &cs.frames[0].lines[line];
    json!([l.end_x + 2.0, l.baseline - 3.0])
}

/// Dragging text that holds a cross-reference's destination anchor keeps the cross-reference
/// resolved, and undo puts the text back.
#[test]
fn drag_move_keeps_cross_references_to_moved_anchors() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 500, 700], "content": "text", "text": "Target words here.\nSee "})).unwrap();
    let (sid, fid) = (StoryId(r["story"].as_u64().unwrap()), r["id"].as_u64().unwrap());
    let len = s.doc().unwrap().doc.story(sid).unwrap().len();
    s.execute("text.select", &json!({"story": sid.0, "anchor": len, "focus": len})).unwrap();
    // The destination is an anchor at the start of the first paragraph.
    s.execute("xref.insert", &json!({"paragraph": "Target"})).unwrap();
    let resolved = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        let x = &d.story(sid).unwrap().xrefs[0];
        d.generated_xref_text(x.target, &x.format).is_some()
    };
    assert!(resolved(&s));
    let before = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
    assert!(before.starts_with(ANCHOR_MARK));

    // Drag the anchor with "Target " to the end of the second line.
    let n = ANCHOR_MARK.len_utf8();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": n + "Target ".len()})).unwrap();
    s.execute("text.placeCaret", &json!({"frame": fid, "point": glyph_point(&s, sid, 0, n + 2)})).unwrap();
    s.execute("text.release", &json!({"frame": fid, "point": line_end_point(&s, sid, 1), "moved": true})).unwrap();

    let text = s.doc().unwrap().doc.story(sid).unwrap().text.clone();
    assert!(text.find(ANCHOR_MARK) > text.find(XREF_MARK), "the anchor moved past the cross-reference: {text:?}");
    assert!(resolved(&s), "the cross-reference still finds its anchor");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, before);
    assert!(resolved(&s));
}
