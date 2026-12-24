//! Objects that come into a document land on the layer that is active there.

use designcraft_doc::{Document, ItemId, LayerId};
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn id(v: &Value) -> u64 {
    v["id"].as_u64().unwrap()
}

fn doc(s: &Session) -> &Document {
    &s.doc().unwrap().doc
}

/// Three layers with the bottom one locked and the middle one active; returns the middle one.
fn locked_below(s: &mut Session) -> LayerId {
    let bottom = doc(s).default_layer().0;
    let middle = id(&run(s, "layer.new", json!({"name": "Middle"})));
    run(s, "layer.new", json!({"name": "Top"}));
    run(s, "layer.set", json!({"id": bottom, "locked": true}));
    run(s, "layer.activate", json!({"id": middle}));
    LayerId(middle)
}

/// The layers of the objects `r` names, with their group members and the objects anchored in their text.
fn layers(s: &Session, r: &Value) -> Vec<LayerId> {
    let d = doc(s);
    let mut out = Vec::new();
    let mut open: Vec<&designcraft_doc::Item> = r["ids"].as_array().unwrap().iter().map(|v| d.item(ItemId(v.as_u64().unwrap())).unwrap()).collect();
    while let Some(it) = open.pop() {
        out.push(it.layer);
        open.extend(it.children().iter().map(|c| &**c));
        if let Some(tf) = it.text_frame() {
            let story = d.story(tf.story).unwrap();
            let cells = story.tables.values().flat_map(|t| &t.cells).flat_map(|c| &c.text.objects);
            open.extend(story.objects.iter().chain(cells).map(|o| &o.item));
        }
    }
    out
}

/// Anchor a text frame at `at`, with another frame anchored in its own text.
fn anchor_box_in_box(s: &mut Session, mut at: Value) {
    let inner = id(&run(s, "frame.create", json!({"rect": [0, 0, 10, 10]})));
    let outer = run(s, "frame.create", json!({"rect": [0, 0, 60, 30], "content": "text", "text": "In"}));
    run(s, "anchored.insert", json!({"ids": [inner], "story": outer["story"], "pos": 1}));
    at["ids"] = json!([id(&outer)]);
    run(s, "anchored.insert", at);
}

/// Two frames of different widths on two layers, the front one clicked first, on the clipboard.
fn copy_front_then_back(s: &mut Session) {
    let back = id(&run(s, "frame.create", json!({"rect": [40, 40, 80, 80]})));
    run(s, "layer.new", json!({"name": "Front"}));
    let front = id(&run(s, "frame.create", json!({"rect": [60, 60, 160, 160]})));
    run(s, "selection.set", json!({"ids": [front, back]}));
    run(s, "edit.copy", json!({}));
}

/// A group of two frames and a text frame with a text frame anchored in it that holds one more, on the clipboard.
fn copy_group_and_anchored(s: &mut Session) {
    let a = id(&run(s, "frame.create", json!({"rect": [40, 40, 80, 80]})));
    let b = id(&run(s, "frame.create", json!({"rect": [90, 40, 130, 80]})));
    run(s, "selection.set", json!({"ids": [a, b]}));
    let group = id(&run(s, "object.group", json!({})));
    let text = run(s, "frame.create", json!({"rect": [40, 100, 240, 200], "content": "text", "text": "Words"}));
    anchor_box_in_box(s, json!({"story": text["story"], "pos": 2}));
    run(s, "selection.set", json!({"ids": [group, id(&text)]}));
    run(s, "edit.copy", json!({}));
}

#[test]
fn pasted_objects_go_to_the_active_layer_not_the_one_with_their_old_id() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    copy_group_and_anchored(&mut s);
    run(&mut s, "file.new", json!({}));
    let active = locked_below(&mut s);
    for cmd in ["edit.paste", "edit.pasteInPlace"] {
        let r = run(&mut s, cmd, json!({}));
        let on = layers(&s, &r);
        assert_eq!(on.len(), 6, "group, two members, text frame, anchored frame and the one in it");
        assert!(on.iter().all(|l| *l == active), "{cmd}: {on:?}");
    }
}

#[test]
fn a_paste_in_the_same_document_follows_the_active_layer() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    copy_group_and_anchored(&mut s);
    let active = locked_below(&mut s);
    let r = run(&mut s, "edit.paste", json!({}));
    assert!(layers(&s, &r).iter().all(|l| *l == active));
}

#[test]
fn objects_of_several_layers_keep_their_stacking_on_the_one_they_land_on() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    copy_front_then_back(&mut s);
    let snippet = run(&mut s, "snippet.export", json!({}));
    let frame = id(&run(&mut s, "frame.create", json!({"rect": [300, 40, 500, 240]})));
    for (cmd, p) in [
        ("edit.paste", json!({})),
        ("snippet.place", json!({"base64": snippet["base64"]})),
        ("file.place", json!({"base64": snippet["base64"], "name": "page.designcraft", "layoutPage": 1})),
        ("edit.pasteInto", json!({"id": frame})),
    ] {
        run(&mut s, cmd, p);
        let d = doc(&s);
        let mut landed: Vec<&designcraft_doc::Item> = s.doc().unwrap().selection.items.iter().map(|i| d.item(*i).unwrap()).collect();
        if let [one] = landed[..]
            && !one.children().is_empty()
        {
            landed = one.children().iter().map(|c| &**c).collect();
        }
        assert_eq!(landed.len(), 2, "{cmd}");
        assert_eq!(landed[0].layer, landed[1].layer, "{cmd}");
        assert!(landed[0].bounds().width() < landed[1].bounds().width(), "{cmd}: the back object stays behind");
    }
}

#[test]
fn objects_pasted_into_a_frame_or_text_take_its_layer() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    copy_group_and_anchored(&mut s);
    let middle = locked_below(&mut s);
    let frame = id(&run(&mut s, "frame.create", json!({"rect": [300, 40, 500, 240]})));
    let text = run(&mut s, "frame.create", json!({"rect": [300, 300, 500, 400], "content": "text", "text": "Host"}));
    let top = doc(&s).layers[0].id;
    run(&mut s, "layer.activate", json!({"id": top.0}));

    run(&mut s, "edit.pasteInto", json!({"id": frame}));
    let on = layers(&s, &json!({"ids": [frame]}));
    assert!(on.len() > 1 && on.iter().all(|l| *l == middle), "{on:?}");

    run(&mut s, "text.select", json!({"story": text["story"], "anchor": 4, "focus": 4}));
    run(&mut s, "edit.paste", json!({}));
    let on = layers(&s, &json!({"ids": [id(&text)]}));
    assert!(on.len() > 1 && on.iter().all(|l| *l == middle), "{on:?}");
}

#[test]
fn a_placed_snippet_and_a_placed_page_go_to_the_active_layer() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    copy_group_and_anchored(&mut s);
    let snippet = run(&mut s, "snippet.export", json!({}));
    for (cmd, p) in [
        ("snippet.place", json!({"base64": snippet["base64"]})),
        ("file.place", json!({"base64": snippet["base64"], "name": "page.designcraft", "layoutPage": 1})),
    ] {
        run(&mut s, "file.new", json!({}));
        let active = locked_below(&mut s);
        run(&mut s, cmd, p);
        let placed: Vec<u64> = s.doc().unwrap().selection.items.iter().map(|i| i.0).collect();
        let on = layers(&s, &json!({"ids": placed}));
        assert!(on.len() >= 5 && on.iter().all(|l| *l == active), "{cmd}: {on:?}");
    }
}

#[test]
fn objects_in_pasted_text_and_cells_take_the_layer_of_the_frame_showing_the_caret() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let text = run(&mut s, "frame.create", json!({"rect": [40, 100, 240, 300], "content": "text", "text": "Words"}));
    anchor_box_in_box(&mut s, json!({"story": text["story"], "pos": 2}));
    run(&mut s, "text.select", json!({"story": text["story"], "anchor": 1, "focus": 6}));
    run(&mut s, "edit.copy", json!({}));

    run(&mut s, "file.new", json!({}));
    let middle = locked_below(&mut s);
    let host = run(&mut s, "frame.create", json!({"rect": [40, 40, 300, 300], "content": "text", "text": "Host"}));
    let top = doc(&s).layers[0].id;
    run(&mut s, "layer.activate", json!({"id": top.0}));
    run(&mut s, "text.select", json!({"story": host["story"], "anchor": 2, "focus": 2}));
    run(&mut s, "edit.paste", json!({}));
    let on = layers(&s, &json!({"ids": [id(&host)]}));
    assert!(on.len() == 3 && on.iter().all(|l| *l == middle), "{on:?}");

    // The story goes on in a frame of the top layer: a paste there belongs on that layer.
    let next = id(&run(&mut s, "frame.create", json!({"rect": [40, 320, 300, 500], "content": "text"})));
    run(&mut s, "text.thread", json!({"from": id(&host), "to": next}));
    run(&mut s, "text.select", json!({"story": host["story"], "anchor": 0, "focus": 0}));
    run(&mut s, "text.insert", json!({"text": "Many words fill the first frame. ".repeat(60)}));
    let end = doc(&s).story(designcraft_doc::StoryId(host["story"].as_u64().unwrap())).unwrap().len();
    run(&mut s, "text.select", json!({"story": host["story"], "anchor": end, "focus": end}));
    run(&mut s, "edit.paste", json!({}));
    let story = doc(&s).story(designcraft_doc::StoryId(host["story"].as_u64().unwrap())).unwrap();
    let on: Vec<LayerId> = story.objects.iter().map(|o| o.item.layer).collect();
    assert_eq!(on, [middle, top]);
}

/// Change All puts the one copied table into two stories: each keeps the objects on its own layer.
#[test]
fn objects_in_a_copy_changed_into_two_stories_follow_each_story() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let source = run(&mut s, "frame.create", json!({"rect": [40, 40, 300, 140], "content": "text"}));
    let table = run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}))["table"].clone();
    anchor_box_in_box(&mut s, json!({"story": source["story"], "table": table, "row": 0, "col": 0, "pos": 0}));
    run(&mut s, "table.select", json!({"story": source["story"], "table": table, "what": "table"}));
    run(&mut s, "edit.copy", json!({}));
    let back = run(&mut s, "frame.create", json!({"rect": [40, 200, 300, 300], "content": "text", "text": "Here"}));
    run(&mut s, "layer.new", json!({"name": "Front"}));
    let front = run(&mut s, "frame.create", json!({"rect": [40, 340, 300, 440], "content": "text", "text": "Here"}));
    run(&mut s, "find.change", json!({"find": "Here", "change": "^c", "scope": "document"}));
    let layers = [&back, &front].map(|f| layers(&s, &json!({"ids": [id(f)]})));
    for on in &layers {
        assert!(on.len() == 3 && on.iter().all(|l| *l == on[0]), "{on:?}");
    }
    assert_ne!(layers[0][0], layers[1][0]);
}

#[test]
fn objects_in_pasted_cells_rows_and_tables_take_the_layer_of_the_frame() {
    /// A text frame with a 2 × 2 table and the caret in its first cell: (frame, story, table).
    fn table(s: &mut Session) -> (u64, Value, Value) {
        let frame = run(s, "frame.create", json!({"rect": [40, 40, 300, 300], "content": "text"}));
        run(s, "text.insert", json!({"text": "Intro"}));
        let table = run(s, "table.insert", json!({"rows": 2, "cols": 2}))["table"].clone();
        (id(&frame), frame["story"].clone(), table)
    }
    for (what, copy, cmd, p) in [
        ("cell", json!({"rows": [0, 0], "cols": [0, 0]}), "edit.paste", json!({})),
        ("row", json!({"rows": [0, 0], "cols": [0, 1]}), "table.pasteAfter", json!({})),
        ("table", json!({"what": "table"}), "find.change", json!({"find": "Intro", "change": "^c", "scope": "document"})),
    ] {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({}));
        let (_, story, t) = table(&mut s);
        anchor_box_in_box(&mut s, json!({"story": story, "table": t, "row": 0, "col": 0, "pos": 0}));
        let mut select = json!({"story": story, "table": t});
        select.as_object_mut().unwrap().extend(copy.as_object().unwrap().clone());
        run(&mut s, "table.select", select);
        run(&mut s, "edit.copy", json!({}));

        run(&mut s, "file.new", json!({}));
        let middle = locked_below(&mut s);
        let (host, ..) = table(&mut s);
        let top = doc(&s).layers[0].id;
        run(&mut s, "layer.activate", json!({"id": top.0}));
        run(&mut s, "table.select", json!({"rows": [0, 0], "cols": [0, 0]}));
        run(&mut s, cmd, p);
        let on = layers(&s, &json!({"ids": [host]}));
        assert!(on.len() == 3 && on.iter().all(|l| *l == middle), "{what}: {on:?}");
    }
}
