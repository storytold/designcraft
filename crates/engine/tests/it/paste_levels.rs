//! Transparency levels through copy and paste: a graphic keeps its own level, a group member
//! leaves the group's behind.
use designcraft_doc::ItemId;
use designcraft_engine::Session;
use serde_json::json;

// An original, synthetic 1x1 RGBA PNG.
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGPYYqPxHwAE2AIYBVnQbwAAAABJRU5ErkJggg==";

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

fn frame(s: &mut Session, rect: [f64; 4]) -> u64 {
    s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].as_u64().unwrap()
}

/// COL-181: a graphic copied with Direct Selection and pasted into another frame keeps its
/// Graphic level's drop shadow; neither frame's own levels gain it.
#[test]
fn a_direct_selected_graphic_keeps_its_graphic_level_through_paste_into() {
    let mut s = session();
    let source = frame(&mut s, [100.0, 100.0, 200.0, 200.0]);
    s.execute("file.place", &json!({"frame": source, "base64": PIXEL, "name": "pixel.png"})).unwrap();
    let target = frame(&mut s, [300.0, 100.0, 400.0, 200.0]);
    s.execute("selection.set", &json!({"ids": [source], "content": true})).unwrap();
    s.execute("object.effects", &json!({"level": "graphic", "effects": {"dropShadow": {"on": true}}})).unwrap();
    let shadowed =
        |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).unwrap().graphic().is_some_and(|g| g.transparency.effects.drop_shadow.on);
    assert!(shadowed(&s, source), "the graphic level has the shadow before the copy");

    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("selection.set", &json!({"ids": [target]})).unwrap();
    s.execute("edit.pasteInto", &json!({})).unwrap();

    let d = s.doc().unwrap().doc.clone();
    let t = d.item(ItemId(target)).unwrap();
    let pasted = t.children().first().expect("the graphic is inside the target frame").clone();
    assert!(pasted.graphic().is_some_and(|g| g.transparency.effects.drop_shadow.on), "the pasted graphic keeps its shadow");
    for id in [source, target] {
        let it = d.item(ItemId(id)).unwrap();
        assert!(!it.effects.any() && !it.levels.any(), "frame {id}'s own levels stay without effects");
    }
    assert!(shadowed(&s, source), "the source graphic keeps its shadow");
}

/// COL-152: an object copied out of a 50 % group with Direct Selection pastes with its own
/// transparency only.
#[test]
fn a_group_member_pastes_without_the_groups_opacity() {
    let mut s = session();
    let a = frame(&mut s, [100.0, 100.0, 200.0, 200.0]);
    let b = frame(&mut s, [250.0, 100.0, 350.0, 200.0]);
    s.execute("object.fill", &json!({"ids": [a, b], "swatch": "[Black]"})).unwrap();
    s.execute("object.opacity", &json!({"ids": [a], "opacity": 0.8, "level": "fill"})).unwrap();
    let group = s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
    s.execute("object.opacity", &json!({"ids": [group], "opacity": 0.5})).unwrap();
    assert!(s.doc().unwrap().doc.item(ItemId(group)).unwrap().opacity < 1.0);

    s.execute("selection.set", &json!({"ids": [a]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let pasted = ItemId(r["ids"][0].as_u64().unwrap());

    let d = s.doc().unwrap().doc.clone();
    assert!(!d.item(ItemId(group)).unwrap().children().iter().any(|c| c.id == pasted), "pasted outside the group");
    let it = d.item(pasted).unwrap();
    assert!(it.opacity >= 1.0, "the group's opacity stays with the group: {}", it.opacity);
    let source_fill = d.item(ItemId(a)).unwrap().levels.fill.opacity;
    assert!(it.levels.fill.opacity < 1.0 && (it.levels.fill.opacity - source_fill).abs() < 1e-6, "its own fill level travels");
}
