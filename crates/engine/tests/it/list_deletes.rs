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
