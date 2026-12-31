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
    // A criterion or change of the wrong type is refused, not dropped (which would match every object).
    for (p, named) in [
        (json!({"kind": 1, "change": {"opacity": 0.5}}), "kind"),
        (json!({"fill": 3, "change": {"opacity": 0.5}}), "fill"),
        (json!({"strokeWeight": "thin", "change": {"opacity": 0.5}}), "strokeWeight"),
        (json!({"change": {"opacity": "half"}}), "opacity"),
        // The wrap has four offsets, so a fifth is no field.
        (json!({"attrs": {"wrap.offsets.4": 12}, "change": {"opacity": 0.5}}), "wrap.offsets.4"),
        (json!({"attrs": {"effects.directionalFeather.widths.4": 2}, "change": {"opacity": 0.5}}), "widths.4"),
        (json!({"selected": "true", "change": {"opacity": 0.5}}), "selected"),
    ] {
        let e = s.execute("find.changeObjects", &p).unwrap_err().to_string();
        assert!(e.contains(named), "{p}: {e}");
    }
    let select = s.execute("find.objects", &json!({"select": "false"})).unwrap_err().to_string();
    assert!(select.contains("select"), "{select}");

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

/// Gradient Feather's angle is found on objects at the default angle, and a change to it adds no vector, which would
/// take the angle's place when the feather is drawn.
#[test]
fn gradient_feather_angle_is_found_and_changed_without_a_vector() {
    let (mut s, _, _) = shadowed();
    let all = found(&mut s, json!({}));
    assert!(!all.is_empty());
    assert_eq!(found(&mut s, json!({"attrs": {"effects.gradientFeather.angle": 0}})), all, "every object has the default angle");
    s.execute("find.changeObjects", &json!({"change": {"attrs": {"effects.gradientFeather.angle": 30}}})).unwrap();
    let d = &s.doc().unwrap().doc;
    for id in &all {
        let feather = &d.item(ItemId(id.as_u64().unwrap())).unwrap().effects.gradient_feather;
        assert!(feather.angle != 0.0 && feather.vector.is_none(), "{id}: {feather:?}");
    }
}

#[test]
fn a_stroke_swatch_is_independent_of_weight_and_opacity_matches_precisely() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = s.execute("frame.create", &json!({"rect": [10, 10, 50, 50], "content": "unassigned"})).unwrap()["id"].clone();
    s.execute("find.changeObjects", &json!({"change": {"stroke": "[Black]", "strokeWeight": 0, "opacity": 0.5}})).unwrap();

    assert_eq!(found(&mut s, json!({"stroke": "[Black]"})), vec![id.clone()]);
    assert_eq!(found(&mut s, json!({"stroke": "[Black]", "strokeWeight": 0})), vec![id.clone()]);
    assert!(found(&mut s, json!({"stroke": "[Black]", "strokeWeight": 1})).is_empty());
    assert!(found(&mut s, json!({"stroke": "[Paper]"})).is_empty());
    assert_eq!(found(&mut s, json!({"opacity": 0.5000005})), vec![id]);
    assert!(found(&mut s, json!({"opacity": 0.500002})).is_empty());
}
