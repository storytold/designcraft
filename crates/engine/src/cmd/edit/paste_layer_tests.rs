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

/// The frame the text is pasted into can be anchored itself, and the pasted text can hold a group with a text frame that
/// has objects of its own.
#[test]
fn a_group_pasted_into_the_text_of_an_anchored_frame_takes_its_layer() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let text = run(&mut s, "frame.create", json!({"rect": [300, 40, 400, 80], "content": "text", "text": "In a group"}));
    anchor_box_in_box(&mut s, json!({"story": text["story"], "pos": 2}));
    let beside = id(&run(&mut s, "frame.create", json!({"rect": [410, 40, 430, 80]})));
    let group = id(&run(&mut s, "object.group", json!({"ids": [id(&text), beside]})));
    let source = run(&mut s, "frame.create", json!({"rect": [40, 40, 240, 240], "content": "text", "text": "Words"}));
    run(&mut s, "anchored.insert", json!({"ids": [group], "story": source["story"], "pos": 2}));
    run(&mut s, "text.select", json!({"story": source["story"], "anchor": 0, "focus": 6}));
    run(&mut s, "edit.copy", json!({}));

    let middle = locked_below(&mut s);
    let host = run(&mut s, "frame.create", json!({"rect": [0, 0, 150, 100], "content": "text", "text": "Host"}));
    let around = run(&mut s, "frame.create", json!({"rect": [40, 300, 300, 500], "content": "text", "text": "Around"}));
    run(&mut s, "anchored.insert", json!({"ids": [id(&host)], "story": around["story"], "pos": 3}));
    let top = doc(&s).layers[0].id;
    run(&mut s, "layer.activate", json!({"id": top.0}));
    run(&mut s, "text.select", json!({"story": host["story"], "anchor": 2, "focus": 2}));
    run(&mut s, "edit.paste", json!({}));
    let on = layers(&s, &json!({"ids": [id(&around)]}));
    assert_eq!(on.len(), 7, "both frames, the group, its two members, the frame anchored in one and the one in it");
    assert!(on.iter().all(|l| *l == middle), "{on:?}");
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

/// A 2 × 2 table in a story of two frames with these heights, on two layers; the caret is in the table. Returns the frames, story and table, and the two layers.
fn table_over_two_frames(s: &mut Session, heights: [f64; 2]) -> ([u64; 2], Value, Value, [LayerId; 2]) {
    let first = run(s, "frame.create", json!({"rect": [40, 40, 300, 40.0 + heights[0]], "content": "text"}));
    let table = run(s, "table.insert", json!({"rows": 2, "cols": 2}))["table"].clone();
    let below = doc(s).item(ItemId(id(&first))).unwrap().layer;
    let above = id(&run(s, "layer.new", json!({"name": "Second frame"})));
    let second = id(&run(s, "frame.create", json!({"rect": [40, 320, 300, 320.0 + heights[1]], "content": "text"})));
    run(s, "text.thread", json!({"from": id(&first), "to": second}));
    run(s, "table.select", json!({"story": first["story"], "table": table, "rows": [0, 0], "cols": [0, 0]}));
    ([id(&first), second], first["story"].clone(), table, [below, LayerId(above)])
}

/// Row, column and layers of the objects in each cell of the table that holds some, with the objects anchored in these.
fn cell_layers(s: &Session, story: &Value, table: &Value) -> Vec<(usize, usize, Vec<LayerId>)> {
    let d = doc(s);
    let t = d.story(designcraft_doc::StoryId(story.as_u64().unwrap())).unwrap().find_table(table.as_u64().unwrap()).unwrap();
    let mut out = Vec::new();
    for (r, c) in (0..t.nrows()).flat_map(|r| (0..t.ncols()).map(move |c| (r, c))) {
        let mut on = Vec::new();
        for o in &t.cell(r, c).unwrap().text.objects {
            on.push(o.item.layer);
            let inner = o.item.text_frame().and_then(|tf| d.story(tf.story));
            on.extend(inner.into_iter().flat_map(|st| &st.objects).map(|o| o.item.layer));
        }
        if !on.is_empty() {
            out.push((r, c, on));
        }
    }
    out
}

#[test]
fn objects_of_one_table_paste_follow_the_frame_each_cell_lands_in() {
    for (what, rows, copy, cmd, col) in [
        ("cells", 2, json!({"rows": [0, 1], "cols": [0, 0]}), "edit.paste", 0),
        ("columns", 2, json!({"what": "column", "rows": [0, 1], "cols": [0, 0]}), "table.pasteAfter", 1),
        ("rows", 3, json!({"what": "row", "rows": [0, 1], "cols": [0, 1]}), "table.pasteBefore", 0),
    ] {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({}));
        let source = run(&mut s, "frame.create", json!({"rect": [40, 40, 300, 300], "content": "text"}));
        let table = run(&mut s, "table.insert", json!({"rows": rows, "cols": 2}))["table"].clone();
        for row in [0, 1] {
            anchor_box_in_box(&mut s, json!({"story": source["story"], "table": table, "row": row, "col": 0, "pos": 0}));
        }
        let mut select = json!({"story": source["story"], "table": table});
        select.as_object_mut().unwrap().extend(copy.as_object().unwrap().clone());
        run(&mut s, "table.select", select);
        run(&mut s, "edit.copy", json!({}));

        // The empty table fits the first frame; with the pasted boxes only one row does.
        run(&mut s, "file.new", json!({}));
        let (_, story, table, [below, above]) = table_over_two_frames(&mut s, [60.0, 380.0]);
        run(&mut s, cmd, json!({}));
        let want = vec![(0, col, vec![below; 2]), (1, col, vec![above; 2])];
        assert_eq!(cell_layers(&s, &story, &table), want, "{what}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(cell_layers(&s, &story, &table), [], "{what}: one undo step");
    }
}

/// A row that has no room when it is pasted belongs to the last frame, which grows to show it, not to the frame the
/// table starts in.
#[test]
fn objects_in_a_pasted_cell_without_room_follow_the_last_frame() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let ([_, second], story, table, [below, above]) = table_over_two_frames(&mut s, [25.0, 25.0]);
    run(&mut s, "object.textFrameOptions", json!({"ids": [second], "autoSize": "heightOnly", "autoSizeReference": "topLeft"}));
    run(&mut s, "layer.activate", json!({"id": below.0}));
    anchor_box_in_box(&mut s, json!({"story": story, "table": table, "row": 0, "col": 0, "pos": 0}));
    run(&mut s, "table.select", json!({"story": story, "table": table, "rows": [0, 0], "cols": [0, 0]}));
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "table.select", json!({"story": story, "table": table, "rows": [1, 1], "cols": [0, 0]}));
    run(&mut s, "edit.paste", json!({}));
    let on = cell_layers(&s, &story, &table);
    assert_eq!(on.last(), Some(&(1, 0, vec![above; 2])), "{on:?}");
    let grown = doc(&s).item(ItemId(second)).unwrap().bounds().height();
    assert!(grown > 25.0, "the frame grew for the row: {grown}");
}

/// A 2 × 1 table with a text frame anchored in each cell, which has another anchored in it, on the clipboard.
fn copy_table_of_boxes(s: &mut Session) {
    let source = run(s, "frame.create", json!({"rect": [40, 40, 300, 300], "content": "text"}));
    let table = run(s, "table.insert", json!({"rows": 2, "cols": 1}))["table"].clone();
    for row in [0, 1] {
        anchor_box_in_box(s, json!({"story": source["story"], "table": table, "row": row, "col": 0, "pos": 0}));
    }
    run(s, "table.select", json!({"story": source["story"], "table": table, "what": "table"}));
    run(s, "edit.copy", json!({}));
}

/// Two threaded frames on two layers, the first with room for one line of pasted boxes, and the caret in it. Returns the
/// story and the two layers.
fn text_over_two_frames(s: &mut Session, text: &str, second: f64) -> (Value, [LayerId; 2]) {
    let first = run(s, "frame.create", json!({"rect": [40, 40, 300, 100], "content": "text", "text": text}));
    let below = doc(s).item(ItemId(id(&first))).unwrap().layer;
    let above = id(&run(s, "layer.new", json!({"name": "Second frame"})));
    let second = id(&run(s, "frame.create", json!({"rect": [40, 320, 300, 320.0 + second], "content": "text"})));
    run(s, "text.thread", json!({"from": id(&first), "to": second}));
    let story = doc(s).item(ItemId(id(&first))).unwrap().text_frame().unwrap().story.0;
    run(s, "text.select", json!({"story": story, "anchor": 0, "focus": 0}));
    (json!(story), [below, LayerId(above)])
}

/// Put the caret in a cell, with no cell selected.
fn caret_in_cell(s: &mut Session, story: &Value, table: &Value, row: usize) {
    run(s, "table.select", json!({"story": story, "table": table, "rows": [row, row], "cols": [0, 0]}));
    s.doc_mut().unwrap().selection.cells = None;
}

fn story<'a>(s: &'a Session, id: &Value) -> &'a designcraft_doc::Story {
    doc(s).story(designcraft_doc::StoryId(id.as_u64().unwrap())).unwrap()
}

/// A table goes where the text does: its rows can start in the frame of the caret and go on in the next one.
#[test]
fn objects_in_a_table_put_into_text_follow_the_frame_each_row_lands_in() {
    for (cmd, p) in [("edit.paste", json!({})), ("find.change", json!({"find": "Here", "change": "^c", "scope": "document"}))] {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({}));
        copy_table_of_boxes(&mut s);
        run(&mut s, "file.new", json!({}));
        let (sid, [below, above]) = text_over_two_frames(&mut s, "Here", 380.0);
        run(&mut s, cmd, p);
        let table = json!(story(&s, &sid).tables.keys().next().unwrap());
        assert_eq!(cell_layers(&s, &sid, &table), [(0, 0, vec![below; 2]), (1, 0, vec![above; 2])], "{cmd}");
        doc(&s).check().unwrap();
        run(&mut s, "edit.undo", json!({}));
        assert!(story(&s, &sid).tables.is_empty(), "{cmd}: one undo step");
    }
}

/// Two copies in one story show the same inner stories until each gets its own: then each follows its own frame.
#[test]
fn objects_in_two_copies_changed_into_one_story_follow_the_frame_of_each() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let source = run(&mut s, "frame.create", json!({"rect": [40, 40, 300, 300], "content": "text"}));
    let table = run(&mut s, "table.insert", json!({"rows": 1, "cols": 1}))["table"].clone();
    anchor_box_in_box(&mut s, json!({"story": source["story"], "table": table, "row": 0, "col": 0, "pos": 0}));
    run(&mut s, "table.select", json!({"story": source["story"], "table": table, "what": "table"}));
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "file.new", json!({}));
    let (sid, [below, above]) = text_over_two_frames(&mut s, "Here\nHere", 380.0);
    let r = run(&mut s, "find.change", json!({"find": "Here", "change": "^c", "scope": "document"}));
    assert_eq!(r["count"], 2);
    let mut tables: Vec<(usize, u64)> = story(&s, &sid).tables.keys().map(|t| (story(&s, &sid).table_anchor(*t).unwrap(), *t)).collect();
    tables.sort_unstable();
    let on: Vec<_> = tables.iter().flat_map(|(_, t)| cell_layers(&s, &sid, &json!(t))).collect();
    assert_eq!(on, [(0, 0, vec![below; 2]), (0, 0, vec![above; 2])]);
    doc(&s).check().unwrap();
}

/// The last row has no room yet, and its place in its own cell says nothing about where the story is.
#[test]
fn objects_in_a_row_without_room_after_text_follow_the_last_frame() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    copy_table_of_boxes(&mut s);
    run(&mut s, "file.new", json!({}));
    let (sid, [below, above]) = text_over_two_frames(&mut s, "Intro", 25.0);
    run(&mut s, "text.select", json!({"story": sid, "anchor": 5, "focus": 5}));
    run(&mut s, "edit.paste", json!({}));
    let table = json!(story(&s, &sid).tables.keys().next().unwrap());
    let cs = s.cache.get(doc(&s), designcraft_doc::StoryId(sid.as_u64().unwrap()), None);
    assert!(designcraft_compose::find_cell(&cs, table.as_u64().unwrap(), 1, 0).is_none(), "the row has no room");
    assert_eq!(cell_layers(&s, &sid, &table), [(0, 0, vec![below; 2]), (1, 0, vec![above; 2])]);
}

/// A thread can go from a frame in the pasted text to one anchored deeper: its text waits until both have their layers.
#[test]
fn objects_in_a_thread_into_a_deeper_frame_follow_the_frame_that_shows_them() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    run(&mut s, "layer.new", json!({"name": "Of the source"}));
    let source = run(&mut s, "frame.create", json!({"rect": [40, 40, 300, 300], "content": "text"}));
    let mut text_frame = |w: f64, h: f64| run(&mut s, "frame.create", json!({"rect": [400, 40, 400.0 + w, 40.0 + h], "content": "text"}));
    let (outer, a, b) = (text_frame(200.0, 45.0), id(&text_frame(200.0, 40.0)), id(&text_frame(130.0, 40.0)));
    run(&mut s, "text.thread", json!({"from": a, "to": b}));
    let thread = doc(&s).item(ItemId(a)).unwrap().text_frame().unwrap().story.0;
    // Each frame of the thread has room for one of these.
    for pos in [0, 3] {
        let dot = id(&run(&mut s, "frame.create", json!({"rect": [0, 0, 120, 30]})));
        run(&mut s, "anchored.insert", json!({"ids": [dot], "story": thread, "pos": pos}));
    }
    run(&mut s, "anchored.insert", json!({"ids": [b], "story": outer["story"], "pos": 0}));
    run(&mut s, "anchored.insert", json!({"ids": [id(&outer)], "story": source["story"], "pos": 0}));
    run(&mut s, "anchored.insert", json!({"ids": [a], "story": source["story"], "pos": 3}));
    run(&mut s, "text.select", json!({"story": source["story"], "anchor": 0, "focus": 6}));
    run(&mut s, "edit.copy", json!({}));

    run(&mut s, "file.new", json!({}));
    let (sid, [below, above]) = text_over_two_frames(&mut s, "", 380.0);
    run(&mut s, "edit.paste", json!({}));
    let on = |st: &designcraft_doc::Story| st.objects.iter().map(|o| o.item.layer).collect::<Vec<_>>();
    let shown = |st: &designcraft_doc::Story, i: usize| doc(&s).story(st.objects[i].item.text_frame().unwrap().story).unwrap().clone();
    let host = story(&s, &sid);
    assert_eq!(on(host), [below, above], "the outer frame, then the first of the thread");
    assert_eq!(on(&shown(host, 0)), [below], "the second of the thread");
    assert_eq!(on(&shown(host, 1)), [above, below], "the first shows in the frame in the text, the second in the deeper one");
}

/// The second object can have no room in its frame yet: it still belongs there, where the story goes on.
#[test]
fn objects_pasted_into_text_follow_the_frame_each_lands_in() {
    for second in [380.0, 30.0] {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({}));
        let boxes: Vec<u64> = [40, 100].iter().map(|y| id(&run(&mut s, "frame.create", json!({"rect": [40, y, 240, y + 40]})))).collect();
        run(&mut s, "selection.set", json!({"ids": boxes}));
        run(&mut s, "edit.copy", json!({}));
        run(&mut s, "file.new", json!({}));
        let (sid, [below, above]) = text_over_two_frames(&mut s, "", second);
        run(&mut s, "edit.paste", json!({}));
        let on: Vec<LayerId> = story(&s, &sid).objects.iter().map(|o| o.item.layer).collect();
        assert_eq!(on, [below, above], "second frame {second}");
        let cs = s.cache.get(doc(&s), designcraft_doc::StoryId(sid.as_u64().unwrap()), None);
        assert_eq!(cs.is_overset(), second < 40.0);
    }
}

/// Two pasted cells can hold text frames threaded to each other: what is anchored in their text follows these frames.
#[test]
fn objects_in_a_thread_over_two_pasted_cells_follow_the_cell_that_shows_them() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let source = run(&mut s, "frame.create", json!({"rect": [40, 40, 300, 300], "content": "text"}));
    let table = run(&mut s, "table.insert", json!({"rows": 2, "cols": 1}))["table"].clone();
    let [a, b] = [400, 460].map(|x| id(&run(&mut s, "frame.create", json!({"rect": [x, 40, x + 50, 70], "content": "text"}))));
    run(&mut s, "text.thread", json!({"from": a, "to": b}));
    let thread = doc(&s).item(ItemId(a)).unwrap().text_frame().unwrap().story.0;
    let dot = id(&run(&mut s, "frame.create", json!({"rect": [0, 0, 10, 10]})));
    run(&mut s, "anchored.insert", json!({"ids": [dot], "story": thread, "pos": 0}));
    for (row, frame) in [a, b].into_iter().enumerate() {
        run(&mut s, "anchored.insert", json!({"ids": [frame], "story": source["story"], "table": table, "row": row, "col": 0, "pos": 0}));
    }
    run(&mut s, "table.select", json!({"story": source["story"], "table": table, "what": "table"}));
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "file.new", json!({}));
    let (sid, [below, above]) = text_over_two_frames(&mut s, "", 380.0);
    run(&mut s, "edit.paste", json!({}));
    let table = json!(story(&s, &sid).tables.keys().next().unwrap());
    // Each cell's frame, then the dot in the text of both, which the first shows.
    assert_eq!(cell_layers(&s, &sid, &table), [(0, 0, vec![below, below]), (1, 0, vec![above, below])]);
}

/// The paste makes the row too tall for the frame its caret was in, so the cell moves to the next one.
#[test]
fn objects_pasted_at_a_caret_in_a_cell_follow_the_cell_to_its_new_frame() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let source = run(&mut s, "frame.create", json!({"rect": [40, 40, 300, 140], "content": "text", "text": "Words"}));
    anchor_box_in_box(&mut s, json!({"story": source["story"], "pos": 2}));
    run(&mut s, "text.select", json!({"story": source["story"], "anchor": 1, "focus": 6}));
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "file.new", json!({}));
    let (_, sid, table, [_, above]) = table_over_two_frames(&mut s, [45.0, 380.0]);
    caret_in_cell(&mut s, &sid, &table, 1);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(cell_layers(&s, &sid, &table), [(1, 0, vec![above; 2])]);
}

/// A row of a set height cuts off the table in it: no frame shows its cells, but the story doesn't go on with them in
/// the last frame either. They belong to the frame that shows the cell around them.
#[test]
fn objects_in_a_cut_off_nested_table_follow_the_cell_around_it() {
    for cmd in ["edit.paste", "table.pasteAfter"] {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({}));
        copy_table_of_boxes(&mut s);
        run(&mut s, "file.new", json!({}));
        let (_, sid, outer, [below, _]) = table_over_two_frames(&mut s, [120.0, 380.0]);
        run(&mut s, "table.setRowHeight", json!({"table": outer, "row": 0, "height": 15, "mode": "exactly"}));
        caret_in_cell(&mut s, &sid, &outer, 0);
        run(&mut s, "edit.paste", json!({}));
        let find = |s: &Session| {
            let cell = story(s, &sid).find_table(outer.as_u64().unwrap()).unwrap().cell(0, 0).unwrap();
            json!(cell.text.tables.keys().next().unwrap())
        };
        let nested = find(&s);
        if cmd == "table.pasteAfter" {
            run(&mut s, "table.select", json!({"story": sid, "table": nested, "rows": [0, 0], "cols": [0, 0], "what": "row"}));
            run(&mut s, "edit.copy", json!({}));
            run(&mut s, cmd, json!({}));
        }
        let cs = s.cache.get(doc(&s), designcraft_doc::StoryId(sid.as_u64().unwrap()), None);
        assert!(designcraft_compose::find_cell(&cs, nested.as_u64().unwrap(), 1, 0).is_none(), "the nested table is cut off");
        let on = cell_layers(&s, &sid, &nested);
        assert_eq!(on.len(), if cmd == "edit.paste" { 2 } else { 3 });
        assert!(on.iter().all(|(_, _, on)| *on == [below; 2]), "{cmd}: {on:?}");
    }
}

/// A table with a text frame that holds plain text anchored in its cell, on the clipboard.
fn copy_table_with_a_label(s: &mut Session) {
    let source = run(s, "frame.create", json!({"rect": [40, 40, 300, 300], "content": "text"}));
    let table = run(s, "table.insert", json!({"rows": 1, "cols": 1}))["table"].clone();
    let label = run(s, "frame.create", json!({"rect": [0, 0, 60, 30], "content": "text", "text": "In"}));
    run(s, "anchored.insert", json!({"ids": [id(&label)], "story": source["story"], "table": table, "row": 0, "col": 0, "pos": 0}));
    run(s, "table.select", json!({"story": source["story"], "table": table, "what": "table"}));
    run(s, "edit.copy", json!({}));
}

/// The endnote frame's text is made from the endnotes after each edit, which drops the table and the frame in it.
#[test]
fn a_table_changed_into_an_endnote_leaves_no_stories_behind() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    copy_table_with_a_label(&mut s);
    run(&mut s, "file.new", json!({}));
    let host = run(&mut s, "frame.create", json!({"rect": [40, 40, 400, 700], "content": "text", "text": "Some words"}));
    run(&mut s, "text.select", json!({"story": host["story"], "anchor": 4, "focus": 4}));
    run(&mut s, "endnote.insert", json!({"text": "Here"}));
    let r = run(&mut s, "find.change", json!({"find": "Here", "change": "^c", "scope": "document"}));
    assert_eq!(r["count"], 1);
    doc(&s).check().unwrap();
}

/// Footnotes take no tables, so what the copied one holds comes into the document for none of them.
#[test]
fn a_table_changed_into_footnotes_leaves_no_stories_behind() {
    for in_text in [false, true] {
        let mut s = Session::new();
        run(&mut s, "file.new", json!({}));
        copy_table_with_a_label(&mut s);
        run(&mut s, "file.new", json!({}));
        let host = run(&mut s, "frame.create", json!({"rect": [40, 40, 400, 700], "content": "text", "text": "Some words"}));
        s.edit(|d, _| {
            let st = d.story_mut(designcraft_doc::StoryId(host["story"].as_u64().unwrap())).unwrap();
            for at in [10, 4] {
                st.insert_note(at, "Here", designcraft_doc::ParaFormat::default()).unwrap();
            }
            Ok(json!({}))
        })
        .unwrap();
        if in_text {
            run(&mut s, "frame.create", json!({"rect": [420, 40, 560, 700], "content": "text", "text": "Here"}));
        }
        let before = doc(&s).stories.len();
        let r = run(&mut s, "find.change", json!({"find": "Here", "change": "^c", "scope": "document"}));
        assert_eq!(r["count"], if in_text { 3 } else { 2 });
        doc(&s).check().unwrap();
        assert_eq!(doc(&s).stories.len(), before + usize::from(in_text), "the label in the table of the text frame");
        let frame = id(&run(&mut s, "frame.create", json!({"rect": [0, 0, 10, 10]})));
        run(&mut s, "anchored.insert", json!({"ids": [frame], "story": host["story"], "pos": 1}));
        doc(&s).check().unwrap();
    }
}

/// Pasted text leaves a graphic cell alone, so the objects anchored in its hidden text stay where they are too.
#[test]
fn objects_in_a_cell_the_paste_skips_keep_their_layer() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let (_, story, table, [_, above]) = table_over_two_frames(&mut s, [300.0, 60.0]);
    let at = |col: u64| json!({"story": story, "table": table, "rows": [0, 0], "cols": [col, col]});
    anchor_box_in_box(&mut s, json!({"story": story, "table": table, "row": 0, "col": 1, "pos": 0}));
    s.edit(|d, _| {
        let st = d.story_mut(designcraft_doc::StoryId(story.as_u64().unwrap())).unwrap();
        let cell = st.find_table_mut(table.as_u64().unwrap()).unwrap().cell_mut(0, 1).unwrap();
        cell.text.for_each_anchored_item_mut(&mut |it| it.layer = above);
        Ok(json!({}))
    })
    .unwrap();
    let before = cell_layers(&s, &story, &table);
    assert_eq!(before[0].2[0], above);
    let png = designcraft_render::Rendered { width: 4, height: 4, pixels: vec![255; 64] }.to_png();
    run(&mut s, "table.select", at(1));
    run(&mut s, "table.placeGraphic", json!({"base64": crate::cmd::file::base64_encode(&png), "name": "r.png"}));
    assert_eq!(cell_layers(&s, &story, &table), before, "the graphic cell keeps its text");
    run(&mut s, "table.select", at(0));
    let r = run(&mut s, "edit.paste", json!({"text": "a\tb"}));
    assert_eq!((&r["cells"], &r["skipped"]), (&json!(1), &json!(1)));
    assert_eq!(cell_layers(&s, &story, &table), before, "not moved to the layer of the frame");
}

#[test]
fn objects_in_a_row_copied_by_dragging_follow_the_frame_the_copy_lands_in() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let ([first, _], story, table, [below, above]) = table_over_two_frames(&mut s, [70.0, 380.0]);
    run(&mut s, "layer.activate", json!({"id": below.0}));
    anchor_box_in_box(&mut s, json!({"story": story, "table": table, "row": 0, "col": 0, "pos": 0}));
    let centre = |row: usize| {
        let d = doc(&s);
        let cs = s.cache.get(d, designcraft_doc::StoryId(story.as_u64().unwrap()), None);
        let cell = cs.frames[0].tables[0].cells.iter().find(|c| c.row == row && c.col == 0).unwrap();
        let p = d.text_xf(d.item(ItemId(first)).unwrap()) * cell.rect.center();
        [p.x, p.y]
    };
    let (from, to) = (centre(0), centre(1));
    run(&mut s, "table.select", json!({"story": story, "table": table, "rows": [0, 0], "what": "row"}));
    let r = run(&mut s, "table.dropCells", json!({"frame": first, "from": from, "to": to, "copy": true}));
    assert_eq!(r["copied"], 1);
    assert_eq!(cell_layers(&s, &story, &table), [(0, 0, vec![below; 2]), (2, 0, vec![above; 2])]);
}

#[test]
fn a_placed_page_keeps_what_its_hidden_and_nonprinting_layers_left_out() {
    let mut s = Session::new();
    run(&mut s, "file.new", json!({}));
    let layer = |s: &mut Session, name: &str, x: f64, set: Value| {
        let l = id(&run(s, "layer.new", json!({"name": name})));
        run(s, "frame.create", json!({"rect": [x, 40, x + 20.0, 80]}));
        let mut p = json!({"id": l});
        p.as_object_mut().unwrap().extend(set.as_object().unwrap().clone());
        run(s, "layer.set", p);
    };
    layer(&mut s, "Shown", 40.0, json!({}));
    layer(&mut s, "Notes", 100.0, json!({"printable": false}));
    layer(&mut s, "Hidden", 160.0, json!({"visible": false}));
    let page = crate::cmd::file::base64_encode(&crate::cmd::file::to_bytes(doc(&s)).unwrap());

    run(&mut s, "file.new", json!({}));
    let r = run(&mut s, "file.place", json!({"base64": page, "name": "page.designcraft", "layoutPage": 1}));
    assert_eq!(r["items"], 2, "the hidden layer's frame stays out");
    let group = doc(&s).item(ItemId(id(&r))).unwrap();
    let nonprinting: Vec<(f64, bool)> = group.children().iter().map(|it| (it.bounds().x0, it.nonprinting)).collect();
    assert_eq!(nonprinting, [(40.0, false), (100.0, true)]);
}
