//! `layer.delete {ids}` and `swatch.delete {names}`: several targets in one all-or-nothing step.

use designcraft_engine::Session;
use serde_json::{Value, json};

fn new_session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1, "facingPages": false, "width": 240, "height": 240})).unwrap();
    s
}

fn layer_ids(s: &Session) -> Vec<u64> {
    s.doc().unwrap().doc.layers.iter().map(|l| l.id.0).collect()
}

fn swatch_names(s: &Session) -> Vec<String> {
    s.doc().unwrap().doc.swatches.iter().map(|w| w.name.clone()).collect()
}

/// Bad lists leave every layer in place; two good ids go together and come back with one undo.
#[test]
fn layer_delete_takes_several_layers_in_one_step() {
    let mut s = new_session();
    for name in ["Two", "Three"] {
        s.execute("layer.new", &json!({"name": name})).unwrap();
    }
    let ids = layer_ids(&s);
    assert!(ids.len() >= 3);

    for hostile in [json!({"ids": ids}), json!({"ids": [ids[0], ids[0], "x"]}), json!({"ids": []}), json!({"id": ids[0], "ids": [ids[1]]})] {
        assert!(s.execute("layer.delete", &hostile).is_err(), "{hostile} should fail");
        assert_eq!(layer_ids(&s), ids, "{hostile} changed the layers");
    }

    let gone = [ids[0], ids[1]];
    let r = s.execute("layer.delete", &json!({"ids": [gone[0], gone[1], gone[0]]})).unwrap();
    assert_eq!(r["deleted"].as_u64(), Some(gone.len() as u64), "a repeated id counts once");
    let left = layer_ids(&s);
    assert!(gone.iter().all(|id| !left.contains(id)));
    assert!(!left.is_empty());

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(layer_ids(&s), ids, "one undo brings both layers back");
}

/// A state on a deleted layer leaves its multi-state object with one state name per child, still
/// showing the state that was shown.
#[test]
fn layer_delete_of_a_state_keeps_the_states_matching_their_objects() {
    let mut s = new_session();
    let frame = |s: &mut Session, x: f64| s.execute("frame.create", &json!({"rect": [x, 10, x + 20.0, 30]})).unwrap()["id"].as_u64().unwrap();
    let kept = layer_ids(&s)[0];
    let a = frame(&mut s, 10.0);
    let gone = s.execute("layer.new", &json!({"name": "Gone"})).unwrap()["id"].as_u64().unwrap();
    let b = frame(&mut s, 40.0);
    s.execute("layer.activate", &json!({"id": kept})).unwrap();
    let c = frame(&mut s, 70.0);
    let group = s.execute("states.create", &json!({"ids": [a, b, c]})).unwrap()["id"].as_u64().unwrap();
    let doc = &s.doc().unwrap().doc;
    let index =
        |doc: &designcraft_doc::Document, id: u64| doc.item(designcraft_doc::ItemId(group)).unwrap().children().iter().position(|k| k.id.0 == id);
    let shown = index(doc, c).unwrap();
    s.execute("states.show", &json!({"id": group, "index": shown})).unwrap();

    s.execute("layer.delete", &json!({"ids": [gone]})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let it = doc.item(designcraft_doc::ItemId(group)).unwrap();
    assert!(index(doc, b).is_none(), "the state on the deleted layer went");
    assert_eq!(it.states.len(), it.children().len(), "one state name per remaining object");
    assert_eq!(Some(it.active_state), index(doc, c), "the shown state is still the one that was shown");
}

/// A list with a special swatch or a non-string entry deletes nothing.
#[test]
fn swatch_delete_names_is_all_or_nothing() {
    let mut s = new_session();
    let doc = &s.doc().unwrap().doc;
    let locked = doc.swatches.iter().find(|w| w.locked).map(|w| w.name.clone()).unwrap();
    let plain: Vec<String> = doc.swatches.iter().filter(|w| !w.locked && !w.hidden).map(|w| w.name.clone()).take(2).collect();
    assert_eq!(plain.len(), 2);
    let names = swatch_names(&s);

    for hostile in [json!({"names": [plain[0], locked]}), json!({"names": [plain[0], 7]}), json!({"names": []})] {
        assert!(s.execute("swatch.delete", &hostile).is_err(), "{hostile} should fail");
        assert_eq!(swatch_names(&s), names, "{hostile} changed the swatches");
    }

    let r: Value = s.execute("swatch.delete", &json!({"names": plain})).unwrap();
    assert!(r["deleted"].as_u64().is_some_and(|n| n == 2));
    let left = swatch_names(&s);
    assert!(plain.iter().all(|name| !left.contains(name)));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(swatch_names(&s), names, "one undo brings both swatches back");
}
