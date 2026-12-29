//! Style groups: moving styles into groups, for every kind.

use designcraft_doc::{ItemId, StoryId, StyleKind};
use designcraft_engine::Session;
use serde_json::json;

/// What each kind's style is called where it is used: a paragraph, a run, a frame, a cell, a
/// table.
fn uses(s: &Session, text: StoryId, frame: ItemId, cells: StoryId) -> Vec<(StyleKind, String)> {
    let d = &s.doc().unwrap().doc;
    let story = d.story(text).unwrap();
    let table = d.story(cells).unwrap().tables.values().next().unwrap();
    vec![
        (StyleKind::Paragraph, story.paras[0].style.clone()),
        (StyleKind::Character, story.chars[0].format.style.clone()),
        (StyleKind::Object, d.item(frame).unwrap().object_style.clone()),
        (StyleKind::Cell, table.cell(0, 0).unwrap().style.clone()),
        (StyleKind::Table, table.style.clone()),
    ]
}

/// One move through the one rename dispatch, for each kind: every use names the style's new
/// path, and the group stays when its style moves out again.
#[test]
fn moving_a_style_into_a_group_renames_every_use_for_each_kind() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    let (frame, text) = (ItemId(made["id"].as_u64().unwrap()), StoryId(made["story"].as_u64().unwrap()));
    let names = [
        (StyleKind::Paragraph, "Body"),
        (StyleKind::Character, "Strong"),
        (StyleKind::Object, "Box"),
        (StyleKind::Cell, "Shaded"),
        (StyleKind::Table, "Grid"),
    ];
    for (kind, name) in names {
        s.execute(&format!("style.{}.create", kind.id()), &json!({"name": name})).unwrap();
    }
    s.execute("text.select", &json!({"story": text.0, "anchor": 0, "focus": 5})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Body"})).unwrap();
    s.execute("style.character.apply", &json!({"name": "Strong"})).unwrap();
    s.execute("style.object.apply", &json!({"name": "Box", "ids": [frame.0]})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 300, 500, 500], "content": "text", "text": ""})).unwrap();
    let cells = StoryId(made["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": cells.0, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].clone();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "table": table})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Grid", "table": table})).unwrap();
    for ((kind, used), (_, name)) in uses(&s, text, frame, cells).into_iter().zip(names) {
        assert_eq!(used, name, "{kind:?} style in use before the move");
    }

    for (kind, name) in names {
        let moved = s.execute("style.group", &json!({"kind": kind.id(), "names": [name], "group": "A/B"})).unwrap();
        let new = moved["renamed"][name].as_str().unwrap().to_string();
        assert!(new.starts_with("A/B/") && new.ends_with(name), "{kind:?}: {moved}");
        let used = uses(&s, text, frame, cells).into_iter().find(|(k, _)| *k == kind).unwrap().1;
        assert_eq!(used, new, "{kind:?}: the use follows the style into the group");
    }

    for (kind, name) in names {
        s.execute("style.group", &json!({"kind": kind.id(), "names": [format!("A/B/{name}")], "group": ""})).unwrap();
        let listed = s.execute("style.list", &json!({})).unwrap();
        assert!(listed["groups"][kind.id()].as_array().unwrap().iter().any(|g| g == "A/B"), "{kind:?}: the empty group stays: {listed}");
    }
}

/// Each kind's built-in styles keep their names, and every kind says so the same way, [None]
/// included.
#[test]
fn renaming_a_built_in_style_is_refused_alike_for_every_kind() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let built_ins = [
        (StyleKind::Paragraph, "[Basic Paragraph]"),
        (StyleKind::Character, "[None]"),
        (StyleKind::Object, "[None]"),
        (StyleKind::Cell, "[None]"),
        (StyleKind::Table, "[Basic Table]"),
    ];
    for (kind, name) in built_ins {
        let err = s.execute(&format!("style.{}.edit", kind.id()), &json!({"name": name, "rename": "Mine"})).unwrap_err().to_string();
        assert!(err.contains(&format!("`{name}` is built in and can't be renamed")), "{kind:?} {name}: {err}");
        assert!(!s.doc().unwrap().doc.styles.has(kind, "Mine"), "{kind:?} {name} kept its name");
    }
}

/// An endnote's paragraphs follow a group rename like every other text.
#[test]
fn renaming_a_group_renames_the_styles_endnotes_use() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    let text = StoryId(made["story"].as_u64().unwrap());
    s.execute("style.paragraph.create", &json!({"name": "G/Body"})).unwrap();
    s.execute("text.select", &json!({"story": text.0, "anchor": 5, "focus": 5})).unwrap();
    s.execute("endnote.insert", &json!({"text": "a note"})).unwrap();
    s.edit(|d, _| {
        let story = d.story_mut(text).unwrap();
        std::sync::Arc::make_mut(&mut story.endnotes[0]).text.paras[0].style = "G/Body".into();
        Ok(serde_json::Value::Null)
    })
    .unwrap();
    s.execute("style.group.rename", &json!({"kind": "paragraph", "group": "G", "to": "H"})).unwrap();
    let story = s.doc().unwrap().doc.story(text).unwrap();
    assert_eq!(story.endnotes[0].text.paras[0].style, "H/Body");
}
