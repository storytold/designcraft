//! Transparency per level through the commands: level targets, mixed values and Clear Effects.

use designcraft_doc::{Item, ItemId, Level, StoryId, Transparency};
use serde_json::json;

use crate::Session;

fn new_doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

fn frame(s: &mut Session, x: f64) -> ItemId {
    ItemId(s.execute("frame.create", &json!({"rect": [x, 0, x + 50.0, 50]})).unwrap()["id"].as_u64().unwrap())
}

fn level(s: &Session, id: ItemId, level: Level) -> Transparency {
    s.doc().unwrap().doc.item(id).and_then(|it| it.transparency(level)).unwrap()
}

fn undo_steps(s: &Session) -> usize {
    s.doc().unwrap().history.undo.len()
}

#[test]
fn a_fill_level_opacity_leaves_the_object_and_stroke_levels_alone() {
    let mut s = new_doc();
    let id = frame(&mut s, 0.0);
    let (object, stroke, fill) = (level(&s, id, Level::Object), level(&s, id, Level::Stroke), level(&s, id, Level::Fill));
    let steps = undo_steps(&s);
    s.execute("object.opacity", &json!({"ids": [id.0], "opacity": 0.4, "level": "fill"})).unwrap();
    assert!(level(&s, id, Level::Fill).opacity < fill.opacity, "the fill level is lighter");
    assert_eq!((level(&s, id, Level::Object), level(&s, id, Level::Stroke)), (object, stroke), "the other levels stay");
    assert_eq!(undo_steps(&s), steps + 1, "one undo step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(level(&s, id, Level::Fill), fill, "undo restores the fill level");
}

#[test]
fn levels_report_a_fill_opacity_that_differs_as_mixed() {
    let mut s = new_doc();
    let (a, b) = (frame(&mut s, 0.0), frame(&mut s, 60.0));
    s.execute("object.opacity", &json!({"ids": [a.0], "opacity": 0.4, "level": "fill"})).unwrap();
    s.execute("object.opacity", &json!({"ids": [b.0], "opacity": 0.8, "level": "fill"})).unwrap();
    let r = s.execute("object.levels", &json!({"ids": [a.0, b.0]})).unwrap();
    let entry = |name: &str| r["levels"].as_array().unwrap().iter().find(|l| l["level"] == name).cloned().unwrap();
    let (fill, stroke) = (entry("fill"), entry("stroke"));
    assert_eq!((fill["mixed"]["opacity"].as_bool(), fill["opacity"].is_null()), (Some(true), true), "{fill}");
    assert_eq!((stroke["mixed"]["opacity"].as_bool(), stroke["opacity"].is_number()), (Some(false), true), "{stroke}");
}

/// The Eyedropper carries the fill level, which holds a pasted SVG path's paint opacity.
#[test]
fn match_attributes_carries_the_fill_level() {
    let mut s = new_doc();
    let (a, b) = (frame(&mut s, 0.0), frame(&mut s, 60.0));
    s.execute("object.opacity", &json!({"ids": [a.0], "opacity": 0.4, "level": "fill"})).unwrap();
    s.execute("object.matchAttributes", &json!({"from": a.0, "ids": [b.0]})).unwrap();
    assert_eq!(level(&s, b, Level::Fill), level(&s, a, Level::Fill));
}

/// One story threaded through two frames, with text in both: (first frame, second frame, story).
fn two_frame_thread(s: &mut Session) -> (ItemId, ItemId, StoryId) {
    let text = (0..40).map(|i| format!("Line {i} of the threaded story.")).collect::<Vec<_>>().join(" ");
    let a = s.execute("frame.create", &json!({"rect": [36, 36, 300, 120], "content": "text", "text": text})).unwrap();
    let b = s.execute("frame.create", &json!({"rect": [36, 200, 300, 700], "content": "text", "text": ""})).unwrap();
    let (a, b) = (ItemId(a["id"].as_u64().unwrap()), ItemId(b["id"].as_u64().unwrap()));
    s.execute("text.thread", &json!({"from": a.0, "to": b.0})).unwrap();
    let sid = s.doc().unwrap().doc.item(a).and_then(Item::text_frame).unwrap().story;
    (a, b, sid)
}

#[test]
fn a_type_tool_selection_changes_the_text_level_of_the_frame_showing_it() {
    let mut s = new_doc();
    let (a, b, sid) = two_frame_thread(&mut s);
    let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, sid, &Default::default());
    let rb = cs.frame(b).unwrap().range.clone();
    assert!(!rb.is_empty(), "the second frame holds text");
    s.execute("text.select", &json!({"story": sid.0, "anchor": rb.start + 1, "focus": rb.start + 4})).unwrap();
    let (text_a, object_b, text_b) = (level(&s, a, Level::Text), level(&s, b, Level::Object), level(&s, b, Level::Text));
    s.execute("object.opacity", &json!({"opacity": 0.5})).unwrap();
    assert!(level(&s, b, Level::Text).opacity < text_b.opacity, "the second frame's Text level changes");
    assert_eq!(level(&s, b, Level::Object), object_b, "its object level stays");
    assert_eq!(level(&s, a, Level::Text), text_a, "the first frame stays");
}

#[test]
fn clear_all_leaves_every_level_opaque_and_clear_effects_keeps_the_levels_opacity() {
    let mut s = new_doc();
    let id = frame(&mut s, 0.0);
    s.execute(
        "object.effects",
        &json!({"ids": [id.0], "levels": {
            "object": {"opacity": 0.5, "effects": {"outerGlow": {"on": true}}},
            "fill": {"opacity": 0.4, "blend": "multiply", "effects": {"dropShadow": {"on": true}}},
            "stroke": {"opacity": 0.7, "effects": {"innerGlow": {"on": true}}},
        }}),
    )
    .unwrap();
    let fill = level(&s, id, Level::Fill);
    s.execute("object.clearEffects", &json!({"ids": [id.0], "level": "fill"})).unwrap();
    let cleared = level(&s, id, Level::Fill);
    assert!(!cleared.effects.any(), "the fill level's effects go");
    assert_eq!((cleared.opacity, cleared.blend), (fill.opacity, fill.blend), "its opacity and blend stay");
    assert!(level(&s, id, Level::Object).effects.any(), "other levels keep their effects");
    // Several levels at once, as Remove Effects with several rows selected: one undo step.
    let stroke = level(&s, id, Level::Stroke);
    let undo = undo_steps(&s);
    s.execute("object.clearEffects", &json!({"ids": [id.0], "levels": ["fill", "stroke"]})).unwrap();
    let cleared = level(&s, id, Level::Stroke);
    assert!(stroke.effects.any() && !cleared.effects.any(), "the stroke level's effects go with the fill's");
    assert_eq!(cleared.opacity, stroke.opacity, "its opacity stays");
    assert!(level(&s, id, Level::Object).effects.any(), "a level not listed keeps its effects");
    assert_eq!(undo_steps(&s), undo + 1, "one undo step");
    s.execute("object.clearEffects", &json!({"ids": [id.0], "opaque": true})).unwrap();
    let it = s.doc().unwrap().doc.item(id).cloned().unwrap();
    for l in Level::ALL {
        assert!(it.transparency(l).is_none_or(|t| !t.any()), "{l:?} keeps {:?}", it.transparency(l));
    }
}

// The two tests below come from storytold/designcraft#748 (moppeeer).

#[test]
fn clearing_effects_respects_locked_ancestors_without_an_undo_step() {
    let mut s = new_doc();
    let a = s.execute("frame.create", &json!({"rect": [0, 0, 50, 50]})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [60, 0, 110, 50]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.effects", &json!({"ids": [a], "opacity": 0.5, "effects": {"feather": 4}})).unwrap();
    s.execute("object.opacity", &json!({"ids": [a], "opacity": 0.4, "level": "fill"})).unwrap();
    let group = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].clone();
    s.execute("object.lock", &json!({"ids": [group]})).unwrap();
    let before = s.doc().unwrap().doc.clone();
    let undo = undo_steps(&s);
    let result = s.execute("object.clearEffects", &json!({"ids": [a], "opaque": true})).unwrap();
    assert_eq!(result["changed"], 0);
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc().unwrap().doc));
    assert_eq!(undo_steps(&s), undo);
}

#[test]
fn clear_effects_removes_them_and_opaque_resets_transparency() {
    // An object with nothing to clear: no change, no undo step.
    {
        let mut s = new_doc();
        let id = frame(&mut s, 0.0);
        let undo = undo_steps(&s);
        assert_eq!(s.execute("object.clearEffects", &json!({"ids": [id.0], "opaque": true})).unwrap()["changed"], 0);
        assert_eq!(undo_steps(&s), undo);
    }
    let mut s = new_doc();
    let id = frame(&mut s, 0.0);
    let item = |s: &Session| s.doc().unwrap().doc.item(id).unwrap().clone();
    s.execute("object.effects", &json!({"ids": [id.0], "opacity": 0.5, "blend": "multiply", "effects": {"innerGlow": {"on": true}, "feather": 4}}))
        .unwrap();
    s.execute("object.clearEffects", &json!({"ids": [id.0]})).unwrap();
    let it = item(&s);
    assert!(!it.effects.any());
    assert_eq!(it.opacity, 0.5, "the trash button keeps the transparency");
    s.execute("object.clearEffects", &json!({"ids": [id.0], "opaque": true})).unwrap();
    let it = item(&s);
    assert_eq!((it.opacity, it.blend), (1.0, designcraft_color::BlendMode::Normal));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(item(&s).opacity, 0.5);
    // A locked object named by `ids` keeps its effects and transparency.
    s.execute("object.effects", &json!({"ids": [id.0], "effects": {"feather": 4}})).unwrap();
    s.execute("object.lock", &json!({"ids": [id.0]})).unwrap();
    let undo = undo_steps(&s);
    let r = s.execute("object.clearEffects", &json!({"ids": [id.0], "opaque": true})).unwrap();
    assert_eq!(r["changed"], 0);
    assert_eq!(undo_steps(&s), undo, "nothing changed: no undo step");
    let it = item(&s);
    assert!(it.effects.any());
    assert_eq!((it.opacity, it.blend), (0.5, designcraft_color::BlendMode::Multiply));
}
