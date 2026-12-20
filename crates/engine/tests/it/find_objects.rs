//! Find/Change › Object: attribute and effect criteria, Change All (Object) and Find Next (Object).
use designcraft_doc::ItemId;
use designcraft_engine::Session;
use serde_json::{Value, json};

/// Three frames with drop shadows 2, 4 and 6 pt away, and one without a shadow.
fn shadowed() -> (Session, Vec<Value>, Value) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let mut frame = |x: f64| s.execute("frame.create", &json!({"rect": [x, 36.0, x + 60.0, 96.0], "content": "unassigned"})).unwrap()["id"].clone();
    let shadows = vec![frame(36.0), frame(120.0), frame(204.0)];
    let plain = frame(288.0);
    for (id, d) in shadows.iter().zip([2, 4, 6]) {
        s.execute("object.dropShadow", &json!({"ids": [id], "on": true, "distance": d})).unwrap();
    }
    (s, shadows, plain)
}

fn found(s: &mut Session, p: Value) -> Vec<Value> {
    let mut p = p;
    p["select"] = json!(false);
    s.execute("find.objects", &p).unwrap()["ids"].as_array().unwrap().clone()
}

fn distances(s: &Session, ids: &[Value]) -> Vec<f64> {
    let d = &s.doc().unwrap().doc;
    ids.iter().map(|id| d.item(ItemId(id.as_u64().unwrap())).unwrap().effects.drop_shadow.distance).collect()
}

#[test]
fn objects_are_found_changed_and_walked_by_effect_and_attribute_criteria() {
    let (mut s, shadows, plain) = shadowed();

    assert_eq!(found(&mut s, json!({"effectsOn": {"dropShadow": false}})), vec![plain.clone()], "only the frame without a shadow has it off");
    let four = json!({"effectsOn": {"dropShadow": true}, "attrs": {"effects.dropShadow.distance": 4}});
    assert_eq!(found(&mut s, four.clone()), vec![shadows[1].clone()]);

    let before = distances(&s, &shadows);
    let r = s
        .execute("find.changeObjects", &json!({"effectsOn": {"dropShadow": true}, "change": {"attrs": {"effects.dropShadow.distance": 4}}}))
        .unwrap();
    assert_eq!(r["changed"], 3);
    assert_eq!(found(&mut s, four.clone()), shadows, "every shadow is now 4 pt away");
    assert!(!found(&mut s, json!({"attrs": {"effects.dropShadow.distance": 4}})).contains(&plain), "the frame without a shadow was left alone");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(distances(&s, &shadows), before, "one undo step restores every changed frame");

    // Find Next goes through the matches in document order from the start and stops after the last.
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    let on = json!({"effectsOn": {"dropShadow": true}});
    let mut walked = Vec::new();
    while let Some(id) = s.execute("find.nextObject", &on).unwrap().get("id").cloned() {
        assert_eq!(s.doc().unwrap().selection.items, vec![ItemId(id.as_u64().unwrap())], "the found object is selected");
        walked.push(id);
        assert!(walked.len() <= shadows.len(), "Find Next (Object) doesn't wrap: {walked:?}");
    }
    assert_eq!(walked, shadows);
}

#[test]
fn bad_object_criteria_and_changes_are_refused_without_a_change() {
    let (mut s, _, _) = shadowed();
    let before = (*s.doc().unwrap().doc).clone();
    let undo = s.doc().unwrap().history.undo.len();

    let unknown_root = s.execute("find.changeObjects", &json!({"attrs": {"text.size": 12}, "change": {"opacity": 0.5}})).unwrap_err().to_string();
    assert!(unknown_root.contains("text.size"), "{unknown_root}");
    let unknown_change = s.execute("find.changeObjects", &json!({"change": {"attrs": {"text.size": 12}}})).unwrap_err().to_string();
    assert!(unknown_change.contains("text.size"), "{unknown_change}");
    let feather = s.execute("find.changeObjects", &json!({"change": {"effectsOn": {"basicFeather": true}}})).unwrap_err().to_string();
    assert!(feather.contains("feather width"), "{feather}");
    let kind = s.execute("find.changeObjects", &json!({"kind": "bogus", "change": {"opacity": 0.5}})).unwrap_err().to_string();
    assert!(kind.contains("bogus") && kind.contains("graphic"), "{kind}");
    for key in ["fill", "stroke"] {
        let typo = s.execute("find.changeObjects", &json!({"change": {key: "Typo"}})).unwrap_err().to_string();
        assert!(typo.contains("Typo"), "{typo}");
    }

    assert_eq!(*s.doc().unwrap().doc, before, "nothing changed");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo, "no undo step");
}

/// A path into a stroke type's own fields (a dashed stroke's pattern) finds and changes the strokes of that type.
#[test]
fn stroke_type_fields_are_found_and_changed() {
    let (mut s, frames, _) = shadowed();
    s.execute("selection.set", &json!({"ids": [frames[0]]})).unwrap();
    s.execute("object.stroke", &json!({"weight": 1, "type": {"kind": "dashed", "pattern": [3, 2]}})).unwrap();
    assert_eq!(found(&mut s, json!({"attrs": {"stroke.type.pattern": [3, 2]}})), vec![frames[0].clone()]);
    let r =
        s.execute("find.changeObjects", &json!({"attrs": {"stroke.kind": "dashed"}, "change": {"attrs": {"stroke.type.pattern": [4, 1]}}})).unwrap();
    assert_eq!(r["changed"], 1);
    assert_eq!(found(&mut s, json!({"attrs": {"stroke.type.pattern": [4, 1]}})), vec![frames[0].clone()]);
    // A path to one length goes past the sample pattern's end, and matches only strokes that have that length.
    s.execute("selection.set", &json!({"ids": [frames[0]]})).unwrap();
    s.execute("object.stroke", &json!({"type": {"kind": "dashed", "pattern": [4, 1, 5, 2]}})).unwrap();
    assert_eq!(found(&mut s, json!({"attrs": {"stroke.type.pattern.2": 5}})), vec![frames[0].clone()]);
    assert_eq!(found(&mut s, json!({"attrs": {"stroke.type.pattern.0": 4}})), vec![frames[0].clone()], "solid strokes have no pattern");
}
