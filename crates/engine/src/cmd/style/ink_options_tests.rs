use serde_json::{Value, json};

use crate::Session;

fn with_spots(names: &[&str]) -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for n in names {
        s.execute("swatch.create", &json!({"name": n, "spot": true, "color": {"c": 0, "m": 20, "y": 80, "k": 10}})).unwrap();
    }
    s
}

fn ink(s: &mut Session, name: &str) -> Option<Value> {
    let list = s.execute("ink.list", &json!({})).unwrap();
    list["inks"].as_array().unwrap().iter().find(|i| i["name"] == name).cloned()
}

fn inks(s: &Session) -> designcraft_doc::InkManager {
    s.doc().unwrap().doc.inks.clone()
}

#[test]
fn a_batch_applies_whole_or_not_at_all_and_undoes_in_one_step() {
    let mut s = with_spots(&["Gold", "Navy"]);
    let before = inks(&s);
    let navy_default = ink(&mut s, "Navy").unwrap()["neutralDensity"].clone();
    let mixed = json!({"inks": [{"ink": "Gold", "print": false}, {"ink": "All", "neutralDensity": 5}]});
    assert!(s.execute("ink.options", &mixed).is_err());
    assert_eq!(inks(&s), before, "the valid entry is not applied either");
    let batch = json!({"inks": [{"ink": "Gold", "print": false}, {"ink": "Navy", "neutralDensity": 0.9}]});
    s.execute("ink.options", &batch).unwrap();
    assert_eq!(ink(&mut s, "Gold").unwrap()["print"], false);
    assert_ne!(ink(&mut s, "Navy").unwrap()["neutralDensity"], navy_default, "the typed density replaces the default");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(inks(&s), before, "one undo step reverts the whole batch");
}

#[test]
fn hostile_ink_options_are_refused_without_change() {
    let mut s = with_spots(&["Gold"]);
    let before = inks(&s);
    let long = "x".repeat(200);
    for params in [
        json!({"ink": "", "print": false}),
        json!({"ink": "All", "print": false}),
        json!({"ink": "None", "neutralDensity": 1}),
        json!({"ink": long, "print": false}),
        json!({"ink": "Gold", "neutralDensity": "NaN"}),
        json!({"ink": "Gold", "neutralDensity": -1}),
        json!({"ink": "Gold", "neutralDensity": 1e9}),
        json!({"ink": "Gold", "inks": [{"ink": "Gold", "print": false}]}),
        json!({"print": false}),
        json!({"neutralDensity": 2}),
        json!({"toProcess": true}),
        json!({"alias": "Gold"}),
        json!({"print": false, "inks": [{"ink": "Gold", "neutralDensity": 2}]}),
    ] {
        assert!(s.execute("ink.options", &params).is_err(), "{params}");
        assert_eq!(inks(&s), before, "{params}");
    }
}

#[test]
fn ink_settings_follow_swatch_rename_and_delete() {
    let mut s = with_spots(&["Gold"]);
    s.execute("ink.options", &json!({"ink": "Gold", "print": false})).unwrap();
    s.execute("swatch.options", &json!({"name": "Gold", "to": "Brass"})).unwrap();
    assert_eq!(ink(&mut s, "Brass").unwrap()["print"], false, "the setting follows the rename");
    assert!(ink(&mut s, "Gold").is_none());
    s.execute("swatch.delete", &json!({"name": "Brass"})).unwrap();
    assert!(inks(&s).settings("Brass").is_none(), "deleting the swatch drops its settings");
    assert!(ink(&mut s, "Brass").is_none(), "no settings-only row is left behind");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(ink(&mut s, "Brass").unwrap()["print"], false, "undo restores swatch and setting together");
    s.execute("ink.options", &json!({"ink": "Cyan", "neutralDensity": 0.9})).unwrap();
    let cyan = inks(&s).settings("Cyan").cloned();
    s.execute("swatch.options", &json!({"name": "Brass", "to": "Cyan"})).unwrap();
    assert_eq!(inks(&s).settings("Cyan").cloned(), cyan, "a spot renamed to a process name leaves the process ink's settings alone");
    assert!(inks(&s).settings("Brass").is_none(), "the renamed spot's own settings go");
}
