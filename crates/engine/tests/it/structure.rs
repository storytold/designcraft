//! Document structure: Add Untagged Items, structure elements and their XML export.

use designcraft_doc::{Document, ItemId};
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

/// The structure without what each element stands for: depth, stored element, tag, frame and
/// attributes, in pre-order.
fn outline(doc: &Document) -> Vec<(usize, Option<u64>, String, Option<ItemId>, Vec<(String, String)>)> {
    let nodes = doc.structure();
    let mut out = Vec::new();
    let mut todo: Vec<_> = nodes.iter().rev().map(|node| (0, node)).collect();
    while let Some((depth, node)) = todo.pop() {
        out.push((depth, node.element, node.tag.clone(), node.frame, node.attrs.clone()));
        todo.extend(node.children.iter().rev().map(|child| (depth + 1, child)));
    }
    out
}

/// Wrap `id` in an Article, with an attribute on its element, and tag a frame after it.
fn wrap_with_attribute(s: &mut Session, id: u64) {
    tagged(s, 300.0, "Story", "After");
    s.execute("xml.newElement", &json!({"wrap": [{"item": id}]})).unwrap();
    s.execute("xml.setAttribute", &json!({"node": {"item": id}, "name": "kind", "value": "lead"})).unwrap();
}

/// Putting something else into a tagged text frame deletes its story. The element that stood for
/// the story stands for the frame from then on, so it keeps its place and attributes.
#[test]
fn a_tagged_text_frame_given_other_contents_keeps_its_element() {
    let png = base64_encode(&designcraft_render::Rendered { width: 4, height: 3, pixels: vec![200; 4 * 3 * 4] }.to_png());
    let clip = base64_encode(b"clip");
    let cases: [(&str, &dyn Fn(u64) -> Value); 4] = [
        ("file.place", &|id| json!({"base64": png, "name": "photo.png", "frame": id})),
        ("file.place", &|id| json!({"base64": clip, "name": "clip.mp4", "frame": id})),
        ("place.drop", &|id| json!({"frame": id})),
        ("math.insert", &|id| json!({"latex": "x^2", "id": id})),
    ];
    for (command, params) in cases {
        let mut s = session();
        let id = tagged(&mut s, 72.0, "Story", "Text");
        wrap_with_attribute(&mut s, id);
        if command == "place.drop" {
            s.execute("file.place", &json!({"base64": png, "name": "photo.png", "loadCursor": true, "append": true})).unwrap();
        }
        let params = params(id);
        let case = format!("{command} {params}");
        let before = outline(&s.doc().unwrap().doc);

        s.execute(command, &params).unwrap_or_else(|error| panic!("{case}: {error}"));
        let doc = &s.doc().unwrap().doc;
        assert!(doc.item(ItemId(id)).unwrap().text_frame().is_none(), "{case}: the text is replaced");
        assert_eq!(outline(doc), before, "{case}");
        assert_eq!(doc.check(), Ok(()), "{case}");
        let reopened = designcraft_format::load(&designcraft_format::save(doc).unwrap()).unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(outline(&reopened), before, "{case}: reopened");
    }
}

#[test]
fn a_tagged_path_whose_type_is_deleted_keeps_its_element() {
    let mut s = session();
    let id = s.execute("line.create", &json!({"a": [72, 72], "b": [400, 72]})).unwrap()["id"].as_u64().unwrap();
    s.execute("type.onPath", &json!({"id": id, "text": "Along the path"})).unwrap();
    s.execute("xml.tag", &json!({"tag": "Story", "ids": [id]})).unwrap();
    wrap_with_attribute(&mut s, id);
    let before = outline(&s.doc().unwrap().doc);
    s.execute("type.pathOptions", &json!({"id": id, "delete": true})).unwrap();
    assert_eq!(outline(&s.doc().unwrap().doc), before);
}

/// The element stays with a story that another frame still shows.
#[test]
fn replacing_one_frame_of_a_threaded_story_leaves_the_element_to_the_story() {
    let mut s = session();
    let id = tagged(&mut s, 72.0, "Story", "Text");
    wrap_with_attribute(&mut s, id);
    let next = s.execute("text.thread", &json!({"from": id, "rect": [72, 400, 400, 440]})).unwrap()["to"].as_u64().unwrap();
    let element = |s: &Session| outline(&s.doc().unwrap().doc).into_iter().find(|(.., attrs)| !attrs.is_empty()).unwrap();
    let before = element(&s);
    s.execute("math.insert", &json!({"latex": "x^2", "id": id})).unwrap();
    let after = element(&s);
    assert_eq!((after.0, after.1), (before.0, before.1), "the same element in the same place");
    assert_eq!((before.3, after.3), (Some(ItemId(id)), Some(ItemId(next))), "it shows the first frame of its story");
}

/// A story left with only a frame anchored in other text is not in the structure, so its element
/// goes to the replaced frame, as it does when the story is deleted.
#[test]
fn replacing_the_last_frame_on_the_page_of_a_story_that_runs_into_an_anchored_frame_keeps_its_element() {
    let png = base64_encode(&designcraft_render::Rendered { width: 4, height: 3, pixels: vec![200; 4 * 3 * 4] }.to_png());
    let cases: [(&str, &dyn Fn(u64) -> Value); 2] =
        [("file.place", &|id| json!({"base64": png, "name": "photo.png", "frame": id})), ("math.insert", &|id| json!({"latex": "x^2", "id": id}))];
    for (command, params) in cases {
        let mut s = session();
        let id = tagged(&mut s, 72.0, "Story", "Text");
        wrap_with_attribute(&mut s, id);
        let next = s.execute("text.thread", &json!({"from": id, "rect": [72, 400, 172, 440]})).unwrap()["to"].as_u64().unwrap();
        let host = frame(&mut s, [72.0, 500.0, 400.0, 600.0], "text", "Other text");
        let story_of = |s: &Session, id: u64| s.doc().unwrap().doc.item(ItemId(id)).and_then(|item| item.text_frame()).unwrap().story;
        let (story, host) = (story_of(&s, id), story_of(&s, host));
        s.execute("anchored.insert", &json!({"ids": [next], "story": host.0, "pos": 5})).unwrap();
        let before = outline(&s.doc().unwrap().doc);

        s.execute(command, &params(id)).unwrap_or_else(|error| panic!("{command}: {error}"));
        let doc = &s.doc().unwrap().doc;
        assert!(doc.item(ItemId(id)).unwrap().text_frame().is_none(), "{command}: the text is replaced");
        assert!(doc.item(ItemId(next)).is_none(), "{command}: the other frame is not on a page");
        assert_eq!(doc.story(story).unwrap().frames, [ItemId(next)], "{command}: the story stays with the anchored frame");
        assert_eq!(outline(doc), before, "{command}");
        assert_eq!(doc.check(), Ok(()), "{command}");
        let reopened = designcraft_format::load(&designcraft_format::save(doc).unwrap()).unwrap_or_else(|error| panic!("{command}: {error}"));
        assert_eq!(outline(&reopened), before, "{command}: reopened");
    }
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
