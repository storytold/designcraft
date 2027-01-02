//! `layer.delete` takes the objects anchored in text on the deleted layers too (#4738).

use std::sync::Arc;

use designcraft_doc::{AnchoredObject, Document, ENDNOTE_REF, HyperlinkSource, ItemId, LayerId, OBJECT_MARK, StoryId, Table};
use designcraft_engine::Session;
use serde_json::{Value, json};

fn exec(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn layer(s: &mut Session, name: &str) -> LayerId {
    LayerId(exec(s, "layer.new", json!({"name": name}))["id"].as_u64().unwrap())
}

fn rectangle(s: &mut Session, on: LayerId) -> ItemId {
    exec(s, "layer.activate", json!({"id": on.0}));
    // Each one lies right of and below the last.
    let at = 10 * s.doc().unwrap().doc.spreads[0].items.len();
    ItemId(exec(s, "frame.create", json!({"rect": [at, at, at + 10, at + 10], "content": "unassigned"}))["id"].as_u64().unwrap())
}

fn group(s: &mut Session, ids: [ItemId; 2]) -> ItemId {
    exec(s, "selection.set", json!({"ids": ids.map(|i| i.0)}));
    ItemId(exec(s, "object.group", json!({}))["id"].as_u64().unwrap())
}

fn anchor(s: &mut Session, item: ItemId, sid: StoryId, pos: usize) {
    exec(s, "anchored.insert", json!({"ids": [item.0], "story": sid.0, "pos": pos}));
}

/// A document with a text frame that reads "Host text" on its first layer: (session, layer, story).
fn session() -> (Session, LayerId, StoryId) {
    let mut s = Session::new();
    exec(&mut s, "file.new", json!({"pages": 1, "facingPages": false}));
    let first = s.doc().unwrap().active_layer;
    let host = exec(&mut s, "frame.create", json!({"rect": [40, 40, 300, 300], "content": "text", "text": "Host text"}));
    (s, first, StoryId(host["story"].as_u64().unwrap()))
}

fn doc(s: &Session) -> &Document {
    &s.doc().unwrap().doc
}

/// Deletes `ids`, checks that no object is left on them and that one undo and redo go both ways.
fn delete_layers(s: &mut Session, ids: Vec<LayerId>) {
    let before = doc(s).clone();
    exec(s, "layer.delete", json!({"ids": ids.iter().map(|l| l.0).collect::<Vec<_>>()}));
    let after = doc(s).clone();
    after.check().unwrap();
    assert!(after.anchored_items().iter().all(|(_, it)| after.layer(it.layer).is_some()), "an anchored object kept a deleted layer");
    exec(s, "edit.undo", json!({}));
    assert_eq!(*doc(s), before);
    exec(s, "edit.redo", json!({}));
    assert_eq!(*doc(s), after);
}

#[test]
fn anchored_objects_go_with_their_layers_and_the_text_stays() {
    for both in [false, true] {
        let (mut s, _, sid) = session();
        let (kept, art) = (layer(&mut s, "Kept"), layer(&mut s, "Art"));
        // "H▯o▯st▯ text": on Art, on Kept, on Art.
        for (pos, on) in [(4, art), (2, kept), (1, art)] {
            let item = rectangle(&mut s, on);
            anchor(&mut s, item, sid, pos);
        }
        let len = doc(&s).story(sid).unwrap().text.len();
        exec(&mut s, "text.select", json!({"story": sid.0, "anchor": len - 4, "focus": len}));
        exec(&mut s, "hyperlink.create", json!({"url": "https://example.com"}));

        delete_layers(&mut s, if both { vec![art, kept] } else { vec![art] });
        let story = doc(&s).story(sid).unwrap();
        assert_eq!(story.text, if both { "Host text".to_string() } else { format!("Ho{OBJECT_MARK}st text") });
        assert_eq!(story.objects.len(), usize::from(!both));
        let HyperlinkSource::Text { start, end, .. } = doc(&s).hyperlinks[0].source else { panic!("a text hyperlink") };
        assert_eq!(&story.text[start..end], "text", "the link stays on its word");
    }
}

#[test]
fn a_group_on_a_kept_layer_loses_only_what_is_on_the_deleted_one() {
    let (mut s, _, sid) = session();
    let (kept, art) = (layer(&mut s, "Kept"), layer(&mut s, "Art"));
    let (goes, stays, other) = (rectangle(&mut s, art), rectangle(&mut s, kept), rectangle(&mut s, kept));
    let inner = group(&mut s, [goes, stays]);
    let outer = group(&mut s, [inner, other]);
    exec(&mut s, "layer.activate", json!({"id": kept.0}));
    s.edit(|d, _| {
        for id in [inner, outer] {
            d.item_mut(id).unwrap().layer = kept;
        }
        Ok(())
    })
    .unwrap();
    anchor(&mut s, outer, sid, 0);

    delete_layers(&mut s, vec![art]);
    let left = |id| doc(&s).anchored_item(id).is_some();
    assert_eq!([outer, inner, stays, goes, other].map(left), [true, true, true, false, true]);
    let bounds = doc(&s).story(sid).unwrap().objects[0].item.bounds();
    assert_eq!((bounds.x0, bounds.y0), (0.0, 0.0), "what is left starts at its place in the text");
}

#[test]
fn objects_in_cells_and_notes_and_anchored_text_frames_go_too() {
    let (mut s, _, sid) = session();
    let art = layer(&mut s, "Art");
    let in_places = [rectangle(&mut s, art), rectangle(&mut s, art), rectangle(&mut s, art)];
    s.edit(|d, _| {
        let [in_cell, in_footnote, in_endnote] = in_places.map(|id| AnchoredObject::new((*d.take_item(id).unwrap()).clone(), Default::default()));
        let mut table = Table::new(d.alloc(), 1, 1, 0, 0, 40.0);
        let cell = &mut table.cells[0].text;
        cell.insert_object(0, in_cell);
        cell.insert_note(cell.len(), "Footnote", Default::default()).unwrap();
        let note = &mut Arc::make_mut(&mut cell.notes[0]).text;
        note.insert_object(0, in_footnote);
        note.insert_endnote(note.len(), "Endnote", Default::default()).unwrap();
        Arc::make_mut(&mut note.endnotes[0]).text.insert_object(0, in_endnote);
        d.story_mut(sid).unwrap().insert_table(0, table);
        Ok(())
    })
    .unwrap();
    exec(&mut s, "layer.activate", json!({"id": art.0}));
    let label = exec(&mut s, "frame.create", json!({"rect": [10, 10, 60, 30], "content": "text", "text": "Label"}));
    let end = doc(&s).story(sid).unwrap().len();
    anchor(&mut s, ItemId(label["id"].as_u64().unwrap()), sid, end);
    assert_eq!(doc(&s).anchored_items().len(), 4);

    delete_layers(&mut s, vec![art]);
    assert!(doc(&s).anchored_items().is_empty());
    assert!(doc(&s).story(StoryId(label["story"].as_u64().unwrap())).is_none(), "the anchored frame's text goes with it");
    let story = doc(&s).story(sid).unwrap();
    assert!(story.text.ends_with("Host text"), "{:?}", story.text);
    let note = &story.tables.values().next().unwrap().cells[0].text.notes[0].text;
    assert_eq!((note.text.trim_end_matches(ENDNOTE_REF), note.endnotes[0].text.text.as_str()), ("Footnote", "Endnote"));
}

#[test]
fn stories_without_objects_on_the_layer_are_not_copied() {
    let (mut s, first, sid) = session();
    let art = layer(&mut s, "Art");
    let item = rectangle(&mut s, first);
    anchor(&mut s, item, sid, 0);
    let before = doc(&s).stories[&sid].clone();
    exec(&mut s, "layer.delete", json!({"id": art.0}));
    assert!(Arc::ptr_eq(&before, &doc(&s).stories[&sid]));
}
