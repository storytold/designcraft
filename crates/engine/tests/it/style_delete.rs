//! Deleting, duplicating and copying styles of every kind, and the junk the style commands refuse.

use designcraft_doc::{BASIC_PARAGRAPH, NO_PARA_STYLE, StoryId, StyleKind, Styles, group_of};
use designcraft_engine::Session;
use designcraft_engine::cmd::{base64_encode, to_bytes};
use serde_json::{Value, json};

fn new_doc() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

fn styles(s: &Session) -> Styles {
    (*s.doc().unwrap().doc.styles).clone()
}

/// The styles and the undo history's length, to show a refused call changed nothing.
fn state(s: &Session) -> (Value, usize) {
    let st = s.doc().unwrap();
    (serde_json::to_value(&*st.doc.styles).unwrap(), st.history.undo.len())
}

/// A text frame holding `text`.
fn text(s: &mut Session, text: &str) -> StoryId {
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": text})).unwrap();
    StoryId(made["story"].as_u64().unwrap())
}

fn apply(s: &mut Session, kind: &str, sid: StoryId, range: std::ops::Range<usize>, name: &str) {
    s.execute("text.select", &json!({"story": sid.0, "anchor": range.start, "focus": range.end})).unwrap();
    s.execute(&format!("style.{kind}.apply"), &json!({"name": name})).unwrap();
}

/// The resolved point size of the character at `pos`.
fn size_at(s: &Session, sid: StoryId, pos: usize) -> f64 {
    let d = &s.doc().unwrap().doc;
    let story = d.story(sid).unwrap();
    let (_, pc) = d.styles.resolve_para(&story.paras[story.para_at(pos)]);
    d.styles.resolve_char(&pc, story.format_after(pos)).size
}

#[test]
fn deleting_a_group_replaces_each_style_and_empties_the_group() {
    let mut s = new_doc();
    for name in ["G/One", "G/Sub/Two", "Plain", "Other"] {
        s.execute("style.paragraph.create", &json!({"name": name})).unwrap();
    }
    let sid = text(&mut s, "first\nsecond");
    apply(&mut s, "paragraph", sid, 0..5, "G/One");
    apply(&mut s, "paragraph", sid, 6..12, "G/Sub/Two");

    let before = state(&s);
    let inside = json!({"kind": "paragraph", "group": "G", "replace": {"G/One": "G/Sub/Two"}});
    assert!(s.execute("style.group.delete", &inside).is_err(), "a replacement deleted with the group");
    assert_eq!(state(&s), before, "the refused delete changed nothing");

    let r =
        s.execute("style.group.delete", &json!({"kind": "paragraph", "group": "G", "replace": {"G/One": "Plain", "G/Sub/Two": "Other"}})).unwrap();
    assert_eq!(r["deleted"].as_array().map(Vec::len), Some(2), "{r}");
    let paras: Vec<String> = s.doc().unwrap().doc.story(sid).unwrap().paras.iter().map(|p| p.style.clone()).collect();
    assert_eq!(paras, ["Plain", "Other"], "each paragraph takes its style's replacement");
    let listed = s.execute("style.list", &json!({})).unwrap();
    let groups = listed["groups"]["paragraph"].as_array().unwrap();
    assert!(groups.iter().all(|g| g != "G" && !g.as_str().unwrap().starts_with("G/")), "the group and its subgroup are gone: {listed}");
    assert!(styles(&s).names(StyleKind::Paragraph).iter().all(|n| !n.starts_with("G/")));
}

/// A group that only its subgroup's styles made stays when that subgroup is deleted.
#[test]
fn deleting_a_subgroup_keeps_the_group_it_was_in() {
    let mut s = new_doc();
    s.execute("style.paragraph.create", &json!({"name": "A/B/Body"})).unwrap();
    s.execute("style.group.delete", &json!({"kind": "paragraph", "group": "A/B"})).unwrap();
    let groups = styles(&s).groups_of(StyleKind::Paragraph);
    assert!(groups.iter().any(|g| g == "A"), "the parent stays: {groups:?}");
    assert!(!groups.iter().any(|g| g == "A/B"), "the deleted group goes: {groups:?}");
}

/// With Preserve Formatting the text keeps the deleted style's look as local formatting; without
/// it the text takes the plain style's. Paragraph and character styles.
#[test]
fn preserve_formatting_keeps_the_texts_look_when_a_style_is_deleted() {
    for kind in ["paragraph", "character"] {
        let mut s = new_doc();
        let sid = text(&mut s, "Hello");
        let plain = size_at(&s, sid, 1);
        s.execute(&format!("style.{kind}.create"), &json!({"name": "Big", "chars": {"size": plain * 2.0 + 10.0}})).unwrap();
        apply(&mut s, kind, sid, 0..5, "Big");
        let big = size_at(&s, sid, 1);
        assert!(big > plain, "{kind}: the style makes the text larger");

        let replacement = if kind == "paragraph" { NO_PARA_STYLE } else { "[None]" };
        let delete = |preserve: bool| json!({"kind": kind, "name": "Big", "replaceWith": replacement, "preserveFormatting": preserve});
        s.execute("style.delete", &delete(true)).unwrap();
        assert_eq!(size_at(&s, sid, 1), big, "{kind}: Preserve Formatting keeps the size");
        assert!(!styles(&s).has(StyleKind::parse(kind).unwrap(), "Big"));

        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("style.delete", &delete(false)).unwrap();
        assert!(size_at(&s, sid, 1) < big, "{kind}: without it the text takes the plain style's size");
    }

    // A parent deleted with its child in one call: the child's text keeps what it inherited.
    let mut s = new_doc();
    let sid = text(&mut s, "Hello");
    let plain = size_at(&s, sid, 1);
    s.execute("style.paragraph.create", &json!({"name": "Base", "chars": {"size": plain * 2.0 + 10.0}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Head", "basedOn": "Base"})).unwrap();
    apply(&mut s, "paragraph", sid, 0..5, "Head");
    let big = size_at(&s, sid, 1);
    assert!(big > plain, "the child inherits the larger size");
    s.execute("style.delete", &json!({"kind": "paragraph", "names": ["Base", "Head"], "replaceWith": NO_PARA_STYLE})).unwrap();
    assert_eq!(size_at(&s, sid, 1), big, "the inherited size stays when the parent goes first in the list");
}

#[test]
fn copies_are_not_linked_to_their_originals() {
    let mut s = new_doc();
    s.execute("style.paragraph.create", &json!({"name": "G/Base", "chars": {"size": 10}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "G/Head", "basedOn": "G/Base", "nextStyle": "G/Base"})).unwrap();
    s.execute("style.group.create", &json!({"kind": "paragraph", "name": "Copies"})).unwrap();

    let r = s.execute("style.copyToGroup", &json!({"kind": "paragraph", "groups": ["G"], "group": "Copies"})).unwrap();
    let copied = |name: &str| r["copied"][name].as_str().unwrap_or_else(|| panic!("{name} copied: {r}")).to_string();
    let (base_copy, head_copy) = (copied("G/Base"), copied("G/Head"));
    assert!(base_copy.starts_with("Copies/") && head_copy.starts_with("Copies/"), "{r}");
    let dup = s.execute("style.duplicate", &json!({"kind": "paragraph", "name": "G/Base"})).unwrap()["name"].as_str().unwrap().to_string();
    assert_ne!(dup, "G/Base");

    let st = styles(&s);
    let head = st.para(&head_copy).unwrap();
    assert_eq!(head.based_on.as_deref(), Some(base_copy.as_str()), "a copied group's based-on points at the copy");
    assert_eq!(head.next_style.as_deref(), Some(base_copy.as_str()), "and so does its next style");

    let size = |s: &Session, name: &str| styles(s).resolve_para_style(name).1.size;
    let copies = [&base_copy, &head_copy, &dup];
    let before: Vec<f64> = copies.iter().map(|n| size(&s, n)).collect();
    let original = size(&s, "G/Base");
    s.execute("style.paragraph.edit", &json!({"name": "G/Base", "chars": {"size": original + 10.0}})).unwrap();
    assert_ne!(size(&s, "G/Base"), original, "the original changed");
    let after: Vec<f64> = copies.iter().map(|n| size(&s, n)).collect();
    assert_eq!(after, before, "no copy follows the original");
}

#[test]
fn style_commands_refuse_junk_groups_and_kinds() {
    let mut s = new_doc();
    s.execute("style.paragraph.create", &json!({"name": "A/B/x"})).unwrap();
    let deep = vec!["g"; 33].join("/");
    let p = |extra: Value| {
        let mut v = json!({"kind": "paragraph"});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let mut calls: Vec<(&str, Value)> = Vec::new();
    for g in ["", "[x]", "a//b", deep.as_str()] {
        calls.push(("style.group.delete", p(json!({"group": g}))));
        calls.push(("style.duplicate", p(json!({"group": g}))));
        calls.push(("style.group.rename", p(json!({"group": g, "to": "y"}))));
        calls.push(("style.group.create", p(json!({"name": g}))));
    }
    // "" is the root where a target group is asked for.
    for g in ["[x]", "a//b", deep.as_str()] {
        calls.push(("style.copyToGroup", p(json!({"names": ["A/B/x"], "group": g}))));
        calls.push(("style.group", p(json!({"names": ["A/B/x"], "group": g}))));
        calls.push(("style.group.create", p(json!({"parent": g}))));
    }
    for (cmd, extra) in [
        ("style.delete", json!({"name": "A/B/x"})),
        ("style.duplicate", json!({"name": "A/B/x"})),
        ("style.copyToGroup", json!({"names": ["A/B/x"], "group": ""})),
        ("style.group.delete", json!({"group": "A"})),
        ("style.group", json!({"names": ["A/B/x"], "group": ""})),
    ] {
        let mut v = extra;
        v["kind"] = json!(5);
        calls.push((cmd, v));
    }
    calls.push(("style.delete", p(json!({"names": "x"}))));
    calls.push(("style.duplicate", p(json!({"names": "x"}))));
    calls.push(("style.copyToGroup", p(json!({"names": "x", "group": ""}))));
    calls.push(("style.group", p(json!({"names": "x", "group": "A"}))));
    calls.push(("style.group", p(json!({"groups": ["A"], "group": "A/B"}))));

    let before = state(&s);
    for (cmd, params) in &calls {
        assert!(s.execute(cmd, params).is_err(), "{cmd} {params}");
        assert_eq!(state(&s), before, "{cmd} {params} changed nothing");
    }

    // A source whose groups nest 40 deep loads without hanging, and no group deeper than the
    // limit arrives.
    let deep = vec!["d"; 40].join("/");
    let mut src = new_doc();
    src.edit(|d, _| {
        let mut style = d.styles.para(BASIC_PARAGRAPH).unwrap().clone();
        style.name = format!("{deep}/Deep");
        let st = d.styles_mut();
        st.paragraph.push(style);
        st.groups.add(StyleKind::Paragraph, &deep);
        Ok(())
    })
    .unwrap();
    let file = base64_encode(&to_bytes(&src.doc().unwrap().doc).unwrap());
    let _ = s.execute("style.load", &json!({"base64": file, "paragraph": [format!("{deep}/Deep")], "character": []}));
    let st = styles(&s);
    let levels = |path: &str| if path.is_empty() { 0 } else { path.split('/').count() };
    assert!(
        st.groups_of(StyleKind::Paragraph).iter().all(|g| levels(g) <= designcraft_doc::MAX_GROUP_DEPTH),
        "{:?}",
        st.groups_of(StyleKind::Paragraph)
    );
    assert!(st.names(StyleKind::Paragraph).iter().all(|n| levels(group_of(n)) <= designcraft_doc::MAX_GROUP_DEPTH));
}

/// What style `name` of `kind` resolves to through its Based On chain, without its name, base and shortcut.
fn resolved(s: &Session, kind: &str, name: &str) -> Value {
    let st = &s.doc().unwrap().doc.styles;
    let mut v = match kind {
        "paragraph" => json!(st.resolve_para_style(name)),
        "character" => json!(st.char_style_attrs(name)),
        "cell" => json!(designcraft_doc::resolve_cell_style(&st.cell, name)),
        _ => json!(st.resolve_table_style(name)),
    };
    if let Some(o) = v.as_object_mut() {
        for key in ["name", "basedOn", "shortcut"] {
            o.remove(key);
        }
    }
    v
}

/// Deleting a parent with Preserve Formatting keeps the look of every style below it and of the text on them: a
/// chain "Grp/P" → "C" → "G" with a different setting at each level, for each kind with Based On (object styles have
/// none a command can set) and both delete commands. The cells and tables on such styles: `table_styles.rs`.
#[test]
fn preserve_formatting_keeps_child_styles_look_when_their_parent_is_deleted() {
    let levels: [(&str, [Value; 3]); 4] = [
        ("paragraph", [json!({"chars": {"size": 30}}), json!({"para": {"spaceAfter": 7}}), json!({"chars": {"tracking": 50}})]),
        ("character", [json!({"chars": {"size": 30}}), json!({"chars": {"tracking": 40}}), json!({"chars": {"baselineShift": 2}})]),
        ("cell", [json!({"fill": "[Black]", "tint": 0.25}), json!({"insets": 9}), json!({"vj": "center"})]),
        ("table", [json!({"spaceBefore": 6}), json!({"spaceAfter": 4}), json!({"spaceBefore": 8})]),
    ];
    for (kind, [p, c, g]) in &levels {
        for command in ["style.delete", "style.group.delete"] {
            let mut s = new_doc();
            let sid = text(&mut s, "Alpha\nBeta\nGamma");
            for (name, base, attrs) in [("Grp/P", None, p), ("C", Some("Grp/P"), c), ("G", Some("C"), g)] {
                let mut made = attrs.clone();
                made["name"] = json!(name);
                if let Some(b) = base {
                    made["basedOn"] = json!(b);
                }
                s.execute(&format!("style.{kind}.create"), &made).unwrap();
            }
            let text_kind = matches!(*kind, "paragraph" | "character");
            if text_kind {
                apply(&mut s, kind, sid, 0..5, "C");
                apply(&mut s, kind, sid, 6..10, "G");
            }
            let looks = |s: &Session| (resolved(s, kind, "C"), resolved(s, kind, "G"), size_at(s, sid, 1), size_at(s, sid, 7));
            let before = looks(&s);
            let plain = StyleKind::parse(kind).unwrap().plain();
            let params = match command {
                "style.delete" => json!({"kind": kind, "name": "Grp/P", "replaceWith": plain, "preserveFormatting": true}),
                _ => json!({"kind": kind, "group": "Grp", "replaceWith": plain, "preserveFormatting": true}),
            };
            s.execute(command, &params).unwrap();
            let st = styles(&s);
            let k = StyleKind::parse(kind).unwrap();
            assert!(!st.has(k, "Grp/P"), "{kind} {command}: the parent is gone");
            assert_eq!(looks(&s), before, "{kind} {command}: the child, the grandchild and their text look the same");
            if text_kind {
                let child_base =
                    if *kind == "paragraph" { st.para("C").unwrap().based_on.clone() } else { st.char_style("C").unwrap().based_on.clone() };
                assert_eq!(child_base, None, "{kind} {command}: the child is based on nothing");
            }
        }
    }
}

/// A drop cap or GREP style holds only a style name, so deleting the character style it names with Preserve
/// Formatting can't keep its look: the result says which paragraph style lost it.
#[test]
fn deleting_a_character_style_that_paragraph_settings_name_warns() {
    let mut s = new_doc();
    let sid = text(&mut s, "Alpha\nBeta");
    s.execute("style.character.create", &json!({"name": "Cap", "chars": {"size": 30}})).unwrap();
    s.execute("style.character.create", &json!({"name": "Bare"})).unwrap();
    let grep = json!([{"pattern": "\\d+", "style": "Cap"}]);
    s.execute("style.paragraph.create", &json!({"name": "Opener", "para": {"dropCapLines": 2, "dropCapChars": 1, "dropCapStyle": "Cap"}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Numbers", "para": {"grepStyles": grep}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Plain"})).unwrap();
    apply(&mut s, "paragraph", sid, 0..5, "Opener");

    let r = s.execute("style.delete", &json!({"kind": "character", "name": "Cap", "replaceWith": "[None]"})).unwrap();
    let warnings = r["warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    for named in ["Opener", "Numbers"] {
        assert!(warnings.contains(&format!("`{named}`")), "the warning names {named}: {r}");
    }
    assert!(!warnings.contains("`Plain`"), "only the styles that named it: {r}");

    // A style with no look of its own loses nothing.
    s.execute("style.paragraph.edit", &json!({"name": "Plain", "para": {"dropCapLines": 2, "dropCapChars": 1, "dropCapStyle": "Bare"}})).unwrap();
    let r = s.execute("style.character.delete", &json!({"name": "Bare", "replaceWith": "[None]"})).unwrap();
    assert!(r.get("warnings").is_none(), "{r}");
}

/// Renames and new styles keep group paths valid, for every kind.
#[test]
fn style_names_refuse_broken_group_paths() {
    let mut s = new_doc();
    for kind in ["paragraph", "character", "object", "cell", "table"] {
        s.execute(&format!("style.{kind}.create"), &json!({"name": "ok"})).unwrap();
        for bad in ["a//b", "A /b", "G/", "/x"] {
            let rename = s.execute(&format!("style.{kind}.edit"), &json!({"name": "ok", "rename": bad}));
            assert!(rename.is_err(), "{kind}: rename to `{bad}`");
            assert!(s.execute(&format!("style.{kind}.create"), &json!({"name": bad})).is_err(), "{kind}: create `{bad}`");
        }
        s.execute(&format!("style.{kind}.edit"), &json!({"name": "ok", "rename": "Group/fine"})).unwrap();
    }
}
