//! Document structure: Add Untagged Items, structure elements and their XML export.

use designcraft_doc::ItemId;
use designcraft_engine::{Session, cmd::base64_encode};
use serde_json::{Value, json};

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"facingPages": false})).unwrap();
    s
}

fn frame(s: &mut Session, rect: [f64; 4], content: &str, text: &str) -> u64 {
    s.execute("frame.create", &json!({"rect": rect, "content": content, "text": text, "caret": false})).unwrap()["id"].as_u64().unwrap()
}

/// A text frame at `y` tagged `tag`.
fn tagged(s: &mut Session, y: f64, tag: &str, text: &str) -> u64 {
    let id = frame(s, [72.0, y, 400.0, y + 40.0], "text", text);
    s.execute("xml.tag", &json!({"tag": tag, "ids": [id]})).unwrap();
    id
}

fn tag_of(s: &Session, id: u64) -> String {
    s.doc().unwrap().doc.item(ItemId(id)).unwrap().xml_tag.clone()
}

fn export(s: &mut Session) -> String {
    s.execute("file.exportXml", &json!({})).unwrap()["text"].as_str().unwrap().to_string()
}

fn at(x: &str, what: &str) -> usize {
    x.find(what).unwrap_or_else(|| panic!("no {what} in {x}"))
}

#[test]
fn add_untagged_items_tags_stories_once_and_figures_and_undoes_in_one_step() {
    let mut s = session();
    let head = frame(&mut s, [72.0, 72.0, 300.0, 120.0], "text", "A story that runs on");
    let tail = frame(&mut s, [72.0, 400.0, 300.0, 450.0], "text", "");
    s.execute("text.thread", &json!({"from": head, "to": tail})).unwrap();
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![200; 4 * 4 * 4] }.to_png();
    let image = s.execute("file.place", &json!({"base64": base64_encode(&png), "name": "photo.png", "x": 320, "y": 72, "width": 72})).unwrap()["id"]
        .as_u64()
        .unwrap();
    let parts = [frame(&mut s, [72.0, 200.0, 120.0, 240.0], "shape", ""), frame(&mut s, [130.0, 200.0, 180.0, 240.0], "shape", "")];
    let group = s.execute("object.group", &json!({"ids": parts})).unwrap()["id"].as_u64().unwrap();
    let plain = frame(&mut s, [72.0, 300.0, 200.0, 340.0], "shape", "");

    let r = s.execute("xml.addUntagged", &json!({})).unwrap();
    assert_eq!((r["stories"].as_u64(), r["figures"].as_u64()), (Some(1), Some(2)), "{r}");
    assert_eq!((tag_of(&s, head), tag_of(&s, tail)), ("Story".to_string(), "Story".to_string()));
    assert_eq!((tag_of(&s, image), tag_of(&s, group)), ("Figure".to_string(), "Figure".to_string()));
    assert!(tag_of(&s, plain).is_empty(), "a plain shape stays untagged");
    assert!(parts.iter().all(|p| tag_of(&s, *p).is_empty()), "a group is tagged as one figure");
    let tree = s.execute("xml.structure", &json!({})).unwrap()["tree"].clone();
    assert_eq!(tree.as_array().unwrap().iter().filter(|n| n["kind"] == "story").count(), 1, "{tree}");

    s.execute("edit.undo", &json!({})).unwrap();
    assert!([head, tail, image, group].iter().all(|i| tag_of(&s, *i).is_empty()));
    assert!(s.doc().unwrap().doc.xml.elements.is_empty());
}

#[test]
fn wrapped_elements_export_inside_their_article_and_outside_once_moved_out() {
    let mut s = session();
    tagged(&mut s, 72.0, "first", "One");
    let second = tagged(&mut s, 200.0, "second", "Two");
    let third = tagged(&mut s, 400.0, "third", "Three");
    s.execute("xml.newElement", &json!({"wrap": [{"item": second}, {"item": third}]})).unwrap();
    let x = export(&mut s);
    assert!(at(&x, "<first>") < at(&x, "<Article>"), "{x}");
    assert!(at(&x, "<Article>") < at(&x, "<second>") && at(&x, "<second>") < at(&x, "<third>") && at(&x, "<third>") < at(&x, "</Article>"), "{x}");

    s.execute("xml.moveElement", &json!({"node": {"item": third}, "parent": null, "index": 0})).unwrap();
    let x = export(&mut s);
    assert!(at(&x, "<third>") < at(&x, "<first>") && at(&x, "<first>") < at(&x, "<Article>"), "{x}");
    assert!(at(&x, "<Article>") < at(&x, "<second>") && at(&x, "<second>") < at(&x, "</Article>"), "{x}");
}

#[test]
fn moves_into_a_descendant_or_a_frame_are_refused_and_change_nothing() {
    let mut s = session();
    let story = tagged(&mut s, 72.0, "story", "Text");
    let deco = frame(&mut s, [72.0, 300.0, 200.0, 340.0], "shape", "");
    s.execute("xml.tag", &json!({"tag": "deco", "ids": [deco]})).unwrap();
    let outer = s.execute("xml.newElement", &json!({"wrap": [{"item": story}]})).unwrap()["element"].clone();
    let inner = s.execute("xml.newElement", &json!({"tag": "Section", "parent": outer})).unwrap()["element"].clone();
    let structure = |s: &mut Session| s.execute("xml.structure", &json!({})).unwrap()["tree"].clone();
    let before = structure(&mut s);
    let deco_element: Value = before.as_array().unwrap().iter().find(|n| n["frame"] == json!(deco)).unwrap()["element"].clone();

    assert!(s.execute("xml.moveElement", &json!({"node": {"element": outer}, "parent": inner, "index": 0})).is_err());
    assert!(s.execute("xml.moveElement", &json!({"node": {"item": story}, "parent": deco_element, "index": 0})).is_err());
    assert_eq!(structure(&mut s), before);
}

#[test]
fn hostile_attributes_are_refused_or_escaped_and_export_stays_well_formed() {
    let mut s = session();
    let id = tagged(&mut s, 72.0, "story", "Text");
    let set = |s: &mut Session, name: &str, value: &str| s.execute("xml.setAttribute", &json!({"node": {"item": id}, "name": name, "value": value}));
    assert!(set(&mut s, "1bad", "x").is_err());
    assert!(set(&mut s, "a\"b", "x").is_err());
    assert!(set(&mut s, "a²", "x").is_err(), "U+00B2 is alphanumeric but no XML name character");
    assert!(set(&mut s, "long", &"x".repeat(65_537)).is_err());
    let hostile = "<\"&'>\n\u{1}";
    set(&mut s, "note", hostile).unwrap();
    let x = export(&mut s);
    let mut strict = craft_xml::Options::local();
    strict.strict = true;
    let root = strict.parse(x.as_bytes()).unwrap_or_else(|e| panic!("{e}: {x}"));
    let story = root.elements().next().unwrap();
    // A control character XML can't hold is dropped; the rest, the line break included, comes back.
    assert_eq!(story.attr("note"), Some(hostile.replace('\u{1}', "").as_str()), "{x}");
    assert_eq!(story.attr("long"), None);
}

#[test]
fn xml_import_fills_a_story_wrapped_in_an_element() {
    for wrapper in ["Article", "Story"] {
        let mut s = session();
        let story = tagged(&mut s, 72.0, "Story", "Old");
        s.execute("xml.newElement", &json!({"tag": wrapper, "wrap": [{"item": story}]})).unwrap();
        let out = s.execute("file.importXml", &json!({"text": "<Root><Story>Updated</Story></Root>"})).unwrap();
        assert_eq!(out["unmatched"], json!(0), "{wrapper}");
        assert!(export(&mut s).contains("Updated"), "{wrapper}");
    }
}

#[test]
fn reimporting_an_export_leaves_a_wrapped_story_to_its_own_element() {
    let mut s = session();
    let inside = tagged(&mut s, 72.0, "Story", "Inside");
    tagged(&mut s, 300.0, "Story", "Outside");
    s.execute("xml.newElement", &json!({"wrap": [{"item": inside}]})).unwrap();
    let x = export(&mut s).replace("Outside", "Changed");
    s.execute("file.importXml", &json!({"text": x})).unwrap();
    let x = export(&mut s);
    assert!(x.contains("Inside") && x.contains("Changed") && !x.contains("Outside"), "{x}");
}

#[test]
fn a_wrapped_text_frame_made_unassigned_keeps_its_place_and_attributes() {
    let mut s = session();
    let id = tagged(&mut s, 72.0, "Story", "Text");
    tagged(&mut s, 300.0, "Story", "After");
    s.execute("xml.newElement", &json!({"wrap": [{"item": id}]})).unwrap();
    s.execute("xml.setAttribute", &json!({"node": {"item": id}, "name": "kind", "value": "lead"})).unwrap();
    s.execute("object.content", &json!({"type": "unassigned", "ids": [id]})).unwrap();
    let x = export(&mut s);
    assert!(at(&x, "<Article>") < at(&x, "kind=\"lead\"") && at(&x, "kind=\"lead\"") < at(&x, "</Article>"), "{x}");
}

#[test]
fn reimporting_an_export_keeps_a_story_two_wrappers_down_in_place() {
    let mut s = session();
    let deep = tagged(&mut s, 72.0, "Body", "Deep");
    tagged(&mut s, 300.0, "Body", "Outer");
    let article = s.execute("xml.newElement", &json!({"wrap": [{"item": deep}]})).unwrap()["element"].clone();
    let section = s.execute("xml.newElement", &json!({"tag": "Section", "parent": article})).unwrap()["element"].clone();
    s.execute("xml.moveElement", &json!({"node": {"item": deep}, "parent": section, "index": 0})).unwrap();
    let x = export(&mut s).replace("Outer", "Changed");
    s.execute("file.importXml", &json!({"text": x})).unwrap();
    let x = export(&mut s);
    assert!(x.contains("Deep") && x.contains("Changed") && !x.contains("Outer"), "{x}");
}

#[test]
fn reimporting_an_export_keeps_the_story_after_a_same_named_wrapper_of_a_figure() {
    let mut s = session();
    let shape = frame(&mut s, [72.0, 72.0, 200.0, 120.0], "shape", "");
    s.execute("xml.tag", &json!({"tag": "Figure", "ids": [shape]})).unwrap();
    tagged(&mut s, 300.0, "Section", "Kept");
    s.execute("xml.newElement", &json!({"tag": "Section", "wrap": [{"item": shape}]})).unwrap();
    let x = export(&mut s);
    s.execute("file.importXml", &json!({"text": x})).unwrap();
    assert!(export(&mut s).contains("Kept"), "{x}");
}
