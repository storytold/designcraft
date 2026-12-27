//! Deleting, duplicating and copying styles of every kind, and the junk the style commands refuse.

use designcraft_doc::{BASIC_PARAGRAPH, NO_PARA_STYLE, StoryId, StyleKind, Styles, TocScope, group_of};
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
/// chain "Grp/P" → "C" → "G" with a different setting at each level, for each kind whose Based On gives a style its
/// look (an object style's, which IDML import, Load Styles and duplicate carry, doesn't: an object style applies only
/// its own settings) and both delete commands. The cells and tables on such styles: `table_styles.rs`.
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

/// One stored reference to style "S": how a row sets it, reads it back, what a delete for the kind's plain style leaves
/// there, and which `lostLook` value that delete sets with Preserve Formatting ("": it loses no look).
struct Reference {
    what: &'static str,
    kind: &'static str,
    set: fn(&mut Session),
    get: fn(&designcraft_doc::Document) -> Option<String>,
    deleted: Option<&'static str>,
    lost: &'static str,
}

fn edit(s: &mut Session, change: fn(&mut designcraft_doc::Document)) {
    s.edit(|d, _| {
        change(d);
        Ok(())
    })
    .unwrap();
}

fn para_style(name: &str, para: Value) -> designcraft_doc::ParagraphStyle {
    designcraft_doc::ParagraphStyle {
        name: name.into(),
        based_on: None,
        next_style: None,
        para: serde_json::from_value(para).unwrap(),
        chars: Default::default(),
        shortcut: String::new(),
    }
}

fn add_para(d: &mut designcraft_doc::Document, para: Value) {
    d.styles_mut().paragraph.push(para_style("P", para));
}

fn para_of(d: &designcraft_doc::Document) -> &designcraft_doc::ParaAttrs {
    &d.styles.para("P").unwrap().para
}

fn first_story(d: &designcraft_doc::Document) -> &designcraft_doc::Story {
    d.stories.values().next().unwrap()
}

fn toc(d: &mut designcraft_doc::Document, entry: Value) {
    let style = json!({"name": "T", "title": "Contents", "entries": [entry]});
    d.toc_styles.push(serde_json::from_value(style).unwrap());
}

fn toc_entry(d: &designcraft_doc::Document) -> &designcraft_doc::TocEntry {
    &d.toc_styles[0].entries[0]
}

/// A table of contents in the document, listing the first paragraph.
fn place_toc(s: &mut Session, entry: Value, title_style: Option<&str>) {
    let sid = s.doc().unwrap().doc.stories.values().next().unwrap().id;
    apply(s, "paragraph", sid, 0..5, "Body");
    let mut settings = json!({"title": "Contents", "entries": [entry]});
    if let Some(name) = title_style {
        settings["titleStyle"] = json!(name);
    }
    s.execute("toc.generate", &settings).unwrap();
}

fn place_endnote(s: &mut Session) {
    let sid = s.doc().unwrap().doc.stories.values().next().unwrap().id;
    s.execute("text.select", &json!({"story": sid.0, "anchor": 3, "focus": 3})).unwrap();
    s.execute("endnote.insert", &json!({"text": "note"})).unwrap();
}

/// The first story as a linked file's, its first characters and paragraph in style "S".
fn link(s: &mut Session, kind: &str, link: Value) {
    let sid = s.doc().unwrap().doc.stories.values().next().unwrap().id;
    if kind == "table" {
        s.execute("text.select", &json!({"story": sid.0, "anchor": 5, "focus": 5})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    } else {
        apply(s, kind, sid, 0..5, "S");
    }
    s.edit(|d, _| {
        let st = d.story_mut(sid).unwrap();
        for t in st.tables.values_mut() {
            std::sync::Arc::make_mut(t).style = "S".into();
        }
        st.file_link = Some(serde_json::from_value(link).unwrap());
        Ok(())
    })
    .unwrap();
}

/// What the first linked story maps the file's `kind` style `from` to.
fn mapped(d: &designcraft_doc::Document, kind: &str, from: &str) -> Option<String> {
    let link = json!(d.stories.values().find_map(|st| st.file_link.as_ref())?);
    let map = if kind == "character" { link.get("charStyleMap").unwrap_or(&link["styleMap"]) } else { &link["styleMap"] };
    map.get(from)?.as_str().map(str::to_string)
}

fn first_table(d: &designcraft_doc::Document) -> &designcraft_doc::Table {
    first_story(d).tables.values().next().unwrap()
}

/// The document's only text variables: a Running Header of each kind, both picking up a style "S".
fn running_headers(d: &mut designcraft_doc::Document) {
    d.text_variables.clear();
    for character in [false, true] {
        let kind = designcraft_doc::vars::VarKind::RunningHeader { style: "S".into(), use_: Default::default(), character };
        d.text_variables.push(designcraft_doc::vars::TextVariable::new(&format!("Header {character}"), kind));
    }
}

/// The style of the Running Header of the kind; `None` when a change of it touched the other kind's.
fn running_header(d: &designcraft_doc::Document, chars: bool) -> Option<String> {
    let style = |chars: bool| {
        d.text_variables.iter().find_map(|v| match &v.kind {
            designcraft_doc::vars::VarKind::RunningHeader { style, character, .. } if *character == chars => Some(style.clone()),
            _ => None,
        })
    };
    style(chars).filter(|_| style(!chars).as_deref() == Some("S"))
}

/// Every place the document stores a style name follows a rename, and takes the replacement when the style is deleted
/// with Preserve Formatting, which reports the places that hold only the name and so can't keep its look.
#[test]
fn every_style_reference_follows_rename_and_delete() {
    use designcraft_doc::{BASIC_TABLE, NO_CELL_STYLE, NO_CHAR_STYLE};
    let rows: Vec<Reference> = vec![
        Reference {
            what: "drop cap style",
            kind: "character",
            set: |s| edit(s, |d| add_para(d, json!({"dropCapLines": 2, "dropCapChars": 1, "dropCapStyle": "S"}))),
            get: |d| para_of(d).drop_cap_style.clone(),
            deleted: Some(NO_CHAR_STYLE),
            lost: "paragraphStyles",
        },
        Reference {
            what: "nested style",
            kind: "character",
            set: |s| edit(s, |d| add_para(d, json!({"nestedStyles": [{"style": "S"}]}))),
            get: |d| para_of(d).nested_styles.as_ref().map(|n| n[0].style.clone()),
            deleted: Some(NO_CHAR_STYLE),
            lost: "paragraphStyles",
        },
        Reference {
            what: "nested line style",
            kind: "character",
            set: |s| edit(s, |d| add_para(d, json!({"nestedLineStyles": [{"style": "S", "lines": 1}]}))),
            get: |d| para_of(d).nested_line_styles.as_ref().map(|n| n[0].style.clone()),
            deleted: Some(NO_CHAR_STYLE),
            lost: "paragraphStyles",
        },
        Reference {
            what: "GREP style",
            kind: "character",
            set: |s| edit(s, |d| add_para(d, json!({"grepStyles": [{"style": "S", "pattern": "\\d"}]}))),
            get: |d| para_of(d).grep_styles.as_ref().map(|g| g[0].style.clone()),
            deleted: Some(NO_CHAR_STYLE),
            lost: "paragraphStyles",
        },
        Reference {
            what: "bullet character style",
            kind: "character",
            set: |s| edit(s, |d| add_para(d, json!({"bulletCharStyle": "S"}))),
            get: |d| para_of(d).bullet_char_style.clone(),
            deleted: Some(NO_CHAR_STYLE),
            lost: "paragraphStyles",
        },
        Reference {
            what: "number character style",
            kind: "character",
            set: |s| edit(s, |d| add_para(d, json!({"numberCharStyle": "S"}))),
            get: |d| para_of(d).number_char_style.clone(),
            deleted: Some(NO_CHAR_STYLE),
            lost: "paragraphStyles",
        },
        Reference {
            what: "a paragraph's own drop cap style",
            kind: "character",
            set: |s| {
                edit(s, |d| {
                    let sid = *d.stories.keys().next().unwrap();
                    d.story_mut(sid).unwrap().paras[0].para.drop_cap_style = Some("S".into());
                })
            },
            get: |d| first_story(d).paras[0].para.drop_cap_style.clone(),
            deleted: Some(NO_CHAR_STYLE),
            lost: "paragraphSettings",
        },
        Reference {
            what: "footnote reference style",
            kind: "character",
            set: |s| edit(s, |d| d.footnote_options.ref_char_style = "S".into()),
            get: |d| Some(d.footnote_options.ref_char_style.clone()),
            deleted: Some(NO_CHAR_STYLE),
            lost: "footnoteReference",
        },
        Reference {
            what: "footnote custom mark",
            kind: "character",
            set: |s| {
                edit(s, |d| {
                    let mark = designcraft_doc::NoteMark { text: "*".into(), char_style: "S".into() };
                    d.footnote_options.custom_marks = Some(designcraft_doc::CustomMarks { marks: vec![mark], ..Default::default() });
                })
            },
            get: |d| d.footnote_options.custom_marks.as_ref().map(|c| c.marks[0].char_style.clone()),
            deleted: Some(NO_CHAR_STYLE),
            lost: "footnoteMarks",
        },
        Reference {
            what: "TOC style's page number style",
            kind: "character",
            set: |s| edit(s, |d| toc(d, json!({"style": "Body", "pageNumberStyle": "S"}))),
            get: |d| toc_entry(d).page_number_style.clone(),
            deleted: None,
            lost: "",
        },
        Reference {
            what: "character Based On",
            kind: "character",
            set: |s| {
                edit(s, |d| {
                    let chars = Default::default();
                    d.styles_mut().character.push(designcraft_doc::CharacterStyle {
                        name: "C".into(),
                        based_on: Some("S".into()),
                        chars,
                        shortcut: String::new(),
                    });
                })
            },
            get: |d| d.styles.char_style("C").unwrap().based_on.clone(),
            deleted: None,
            lost: "",
        },
        Reference {
            what: "a run's character style",
            kind: "character",
            set: |s| {
                edit(s, |d| {
                    let sid = *d.stories.keys().next().unwrap();
                    d.story_mut(sid).unwrap().format_chars(0..2, |f| f.style = "S".into());
                })
            },
            get: |d| Some(first_story(d).format_after(0).style.clone()),
            deleted: Some(NO_CHAR_STYLE),
            lost: "",
        },
        Reference {
            what: "Next Style",
            kind: "paragraph",
            set: |s| {
                edit(s, |d| {
                    let mut p = para_style("P", json!({}));
                    p.next_style = Some("S".into());
                    d.styles_mut().paragraph.push(p);
                })
            },
            get: |d| d.styles.para("P").unwrap().next_style.clone(),
            deleted: Some(NO_PARA_STYLE),
            lost: "",
        },
        Reference {
            what: "paragraph Based On",
            kind: "paragraph",
            set: |s| {
                edit(s, |d| {
                    let mut p = para_style("P", json!({}));
                    p.based_on = Some("S".into());
                    d.styles_mut().paragraph.push(p);
                })
            },
            get: |d| d.styles.para("P").unwrap().based_on.clone(),
            deleted: None,
            lost: "",
        },
        Reference {
            what: "object style's paragraph style",
            kind: "paragraph",
            set: |s| {
                edit(s, |d| {
                    let o = designcraft_doc::ObjectStyle { name: "O".into(), paragraph_style: Some("S".into()), ..Default::default() };
                    d.styles_mut().object.push(o);
                })
            },
            get: |d| d.styles.object_style("O").unwrap().paragraph_style.clone(),
            deleted: Some(NO_PARA_STYLE),
            lost: "",
        },
        Reference {
            what: "cell style's paragraph style",
            kind: "paragraph",
            set: |s| {
                edit(s, |d| {
                    d.styles_mut().cell.push(designcraft_doc::CellStyle {
                        name: "CS".into(),
                        paragraph_style: Some("S".into()),
                        ..Default::default()
                    })
                })
            },
            get: |d| d.styles.cell.iter().find(|c| c.name == "CS").unwrap().paragraph_style.clone(),
            deleted: Some(NO_PARA_STYLE),
            lost: "",
        },
        Reference {
            what: "TOC entry style",
            kind: "paragraph",
            set: |s| edit(s, |d| toc(d, json!({"style": "S"}))),
            get: |d| d.toc_styles[0].entries.first().map(|e| e.style.clone()),
            deleted: None,
            lost: "",
        },
        Reference {
            what: "TOC style's entry format",
            kind: "paragraph",
            set: |s| edit(s, |d| toc(d, json!({"style": "Body", "entryStyle": "S"}))),
            get: |d| toc_entry(d).entry_style.clone(),
            deleted: Some(NO_PARA_STYLE),
            lost: "",
        },
        Reference {
            what: "endnote heading style, no endnotes",
            kind: "paragraph",
            set: |s| edit(s, |d| d.endnote_options.heading_style = "S".into()),
            get: |d| Some(d.endnote_options.heading_style.clone()),
            deleted: Some(NO_PARA_STYLE),
            lost: "",
        },
        Reference {
            what: "XML tag mapping",
            kind: "paragraph",
            set: |s| edit(s, |d| d.xml.style_map.push(("S".into(), "para".into()))),
            get: |d| d.xml.style_map.first().map(|(s, _)| s.clone()),
            deleted: Some(NO_PARA_STYLE),
            lost: "",
        },
        Reference {
            what: "a paragraph's style",
            kind: "paragraph",
            set: |s| {
                edit(s, |d| {
                    let sid = *d.stories.keys().next().unwrap();
                    d.story_mut(sid).unwrap().paras[0].style = "S".into();
                })
            },
            get: |d| Some(first_story(d).paras[0].style.clone()),
            deleted: Some(NO_PARA_STYLE),
            lost: "",
        },
        Reference {
            what: "table style region",
            kind: "cell",
            set: |s| {
                edit(s, |d| d.styles_mut().table.push(designcraft_doc::TableStyle { name: "T".into(), body: Some("S".into()), ..Default::default() }))
            },
            get: |d| d.styles.table.iter().find(|t| t.name == "T").unwrap().body.clone(),
            deleted: Some(NO_CELL_STYLE),
            lost: "",
        },
        Reference {
            what: "table Based On",
            kind: "table",
            set: |s| {
                edit(s, |d| {
                    d.styles_mut().table.push(designcraft_doc::TableStyle { name: "T".into(), based_on: Some("S".into()), ..Default::default() })
                })
            },
            get: |d| d.styles.table.iter().find(|t| t.name == "T").unwrap().based_on.clone(),
            deleted: Some(BASIC_TABLE),
            lost: "",
        },
        Reference {
            what: "default object style",
            kind: "object",
            set: |s| edit(s, |d| d.styles_mut().default_text_frame = "S".into()),
            get: |d| Some(d.styles.default_text_frame.clone()),
            deleted: Some(designcraft_doc::BASIC_TEXT_FRAME),
            lost: "",
        },
        Reference {
            what: "endnote heading style",
            kind: "paragraph",
            set: |s| {
                place_endnote(s);
                edit(s, |d| d.endnote_options.heading_style = "S".into());
            },
            get: |d| Some(d.endnote_options.heading_style.clone()),
            deleted: Some(NO_PARA_STYLE),
            lost: "endnotes",
        },
        Reference {
            what: "endnote paragraph style",
            kind: "paragraph",
            set: |s| {
                place_endnote(s);
                edit(s, |d| d.endnote_options.para_style = "S".into());
            },
            get: |d| Some(d.endnote_options.para_style.clone()),
            deleted: Some(NO_PARA_STYLE),
            lost: "endnotes",
        },
        Reference {
            what: "footnote paragraph style",
            kind: "paragraph",
            set: |s| edit(s, |d| d.footnote_options.para_style = "S".into()),
            get: |d| Some(d.footnote_options.para_style.clone()),
            deleted: Some(NO_PARA_STYLE),
            lost: "",
        },
        Reference {
            what: "table of contents' entry format",
            kind: "paragraph",
            set: |s| place_toc(s, json!({"style": "Body", "entryStyle": "S"}), None),
            get: |d| d.tocs[0].entries[0].entry_style.clone(),
            deleted: Some(NO_PARA_STYLE),
            lost: "toc",
        },
        Reference {
            what: "table of contents' title style",
            kind: "paragraph",
            set: |s| place_toc(s, json!({"style": "Body"}), Some("S")),
            get: |d| d.tocs[0].title_style.clone(),
            deleted: Some(NO_PARA_STYLE),
            lost: "toc",
        },
        Reference {
            what: "table of contents' page number style",
            kind: "character",
            set: |s| place_toc(s, json!({"style": "Body", "pageNumberStyle": "S"}), None),
            get: |d| d.tocs[0].entries[0].page_number_style.clone(),
            deleted: None,
            lost: "toc",
        },
        Reference {
            what: "table of contents' separator style",
            kind: "character",
            set: |s| place_toc(s, json!({"style": "Body", "separatorStyle": "S"}), None),
            get: |d| d.tocs[0].entries[0].separator_style.clone(),
            deleted: None,
            lost: "toc",
        },
        Reference {
            what: "linked text file's paragraph style",
            kind: "paragraph",
            set: |s| link(s, "paragraph", json!({"path": "a.txt", "size": 1, "hash": "", "styleMap": {"X": "S"}})),
            get: |d| mapped(d, "paragraph", "X"),
            deleted: Some(NO_PARA_STYLE),
            lost: "linkedFiles",
        },
        Reference {
            what: "linked text file's character style",
            kind: "character",
            set: |s| link(s, "character", json!({"path": "a.txt", "size": 1, "hash": "", "styleMap": {"X": "S"}})),
            get: |d| mapped(d, "character", "X"),
            deleted: Some(NO_CHAR_STYLE),
            lost: "linkedFiles",
        },
        Reference {
            what: "linked spreadsheet's table style",
            kind: "table",
            set: |s| {
                let mut sheet = json!(designcraft_doc::SheetImport::default());
                sheet["tableStyle"] = json!("S");
                link(s, "table", json!({"path": "a.xlsx", "size": 1, "hash": "", "sheet": sheet}));
            },
            get: |d| first_story(d).file_link.as_ref()?.sheet.as_ref()?.table_style.clone(),
            deleted: None,
            lost: "linkedFiles",
        },
        Reference {
            what: "EPUB split style",
            kind: "paragraph",
            set: |s| edit(s, |d| d.settings.epub_split = designcraft_doc::EpubSplit::Style("S".into())),
            get: |d| match &d.settings.epub_split {
                designcraft_doc::EpubSplit::Style(n) => Some(n.clone()),
                _ => None,
            },
            deleted: None,
            lost: "",
        },
        Reference {
            what: "Running Header's paragraph style",
            kind: "paragraph",
            set: |s| edit(s, running_headers),
            get: |d| running_header(d, false),
            deleted: Some(designcraft_doc::vars::NO_HEADER_STYLE),
            lost: "",
        },
        Reference {
            what: "Running Header's character style",
            kind: "character",
            set: |s| edit(s, running_headers),
            get: |d| running_header(d, true),
            deleted: Some(NO_CHAR_STYLE),
            lost: "",
        },
        Reference {
            what: "an item's object style",
            kind: "object",
            set: |s| {
                edit(s, |d| {
                    d.update_placed_items(|_| true, |it| it.object_style = "S".into());
                })
            },
            get: |d| {
                let frame = first_story(d).frames[0];
                Some(d.item(frame).unwrap().object_style.clone())
            },
            deleted: Some(designcraft_doc::NO_OBJECT_STYLE),
            lost: "",
        },
        Reference {
            what: "a cell's cell style",
            kind: "cell",
            set: |s| {
                link(s, "table", json!({"path": "a.xlsx", "size": 1, "hash": ""}));
                edit(s, |d| {
                    let sid = first_story(d).id;
                    let table = d.story_mut(sid).unwrap().tables.values_mut().next().unwrap();
                    let table = std::sync::Arc::make_mut(table);
                    table.style.clear();
                    table.cells[0].set_style("S", true);
                });
            },
            get: |d| Some(first_table(d).cells[0].style.clone()),
            deleted: Some(""),
            lost: "",
        },
        Reference {
            what: "a table's table style",
            kind: "table",
            set: |s| link(s, "table", json!({"path": "a.xlsx", "size": 1, "hash": ""})),
            get: |d| Some(first_table(d).style.clone()),
            deleted: Some(""),
            lost: "",
        },
        Reference {
            what: "default paragraph style",
            kind: "paragraph",
            set: |s| edit(s, |d| d.styles_mut().default_paragraph = "S".into()),
            get: |d| Some(d.styles.default_paragraph.clone()),
            deleted: Some(BASIC_PARAGRAPH),
            lost: "",
        },
        Reference {
            what: "default character style",
            kind: "character",
            set: |s| edit(s, |d| d.styles_mut().default_character = "S".into()),
            get: |d| Some(d.styles.default_character.clone()),
            deleted: Some(NO_CHAR_STYLE),
            lost: "",
        },
        Reference {
            what: "default graphic frame style",
            kind: "object",
            set: |s| edit(s, |d| d.styles_mut().default_graphic_frame = "S".into()),
            get: |d| Some(d.styles.default_graphic_frame.clone()),
            deleted: Some(designcraft_doc::BASIC_GRAPHICS_FRAME),
            lost: "",
        },
        Reference {
            what: "default table style",
            kind: "table",
            set: |s| edit(s, |d| d.styles_mut().default_table = "S".into()),
            get: |d| Some(d.styles.default_table.clone()),
            deleted: Some(""),
            lost: "",
        },
    ];
    let mut failed = Vec::new();
    for row in &rows {
        let mut s = new_doc();
        text(&mut s, "Alpha\nBeta");
        for (name, size) in [("S", 30), ("R", 14)] {
            let attrs = match row.kind {
                "paragraph" | "character" => json!({"name": name, "chars": {"size": size}}),
                "cell" => json!({"name": name, "fill": "[Black]"}),
                "table" => json!({"name": name, "spaceBefore": size}),
                _ => json!({"name": name}),
            };
            s.execute(&format!("style.{}.create", row.kind), &attrs).unwrap();
        }
        s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
        (row.set)(&mut s);
        let left = |s: &Session| (row.get)(&s.doc().unwrap().doc);
        assert_eq!(left(&s).as_deref(), Some("S"), "{}: set up", row.what);

        s.execute(&format!("style.{}.edit", row.kind), &json!({"name": "S", "rename": "S2"})).unwrap();
        if left(&s).as_deref() != Some("S2") {
            failed.push(format!("{}: rename left {:?}", row.what, left(&s)));
        }
        s.execute("edit.undo", &json!({})).unwrap();

        let plain = StyleKind::parse(row.kind).unwrap().plain();
        for (repl, preserve, expected) in [(plain, true, row.deleted), (plain, false, row.deleted), ("R", true, Some("R"))] {
            if row.kind == "object" && !preserve {
                continue;
            }
            let how = format!("{}: delete for {repl}, preserve {preserve}", row.what);
            let r = s.execute("style.delete", &json!({"kind": row.kind, "name": "S", "replaceWith": repl, "preserveFormatting": preserve})).unwrap();
            if left(&s).as_deref() != expected {
                failed.push(format!("{how} left {:?}, not {expected:?}", left(&s)));
            }
            let lost: Vec<&str> = r["lostLook"][0]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, v)| !["style", "replacedWith"].contains(&k.as_str()) && ![json!(false), json!(0), json!([])].contains(v))
                .map(|(k, _)| k.as_str())
                .collect();
            let expected = if repl == plain && preserve { row.lost } else { "" };
            if lost.join(" ") != expected || r.get("warnings").is_some() == expected.is_empty() {
                failed.push(format!("{how} reports `{expected}` as lost, not: {r}"));
            }
            s.execute("edit.undo", &json!({})).unwrap();
            if left(&s).as_deref() != Some("S") {
                failed.push(format!("{how}, undone, left {:?}", left(&s)));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A paragraph style deleted for [No Paragraph Style] leaves nothing to pick up: the tables of contents, running headers
/// and EPUB split that named it don't take the document's unstyled paragraphs instead.
#[test]
fn a_paragraph_style_deleted_for_none_picks_up_no_unstyled_paragraphs() {
    let mut s = new_doc();
    for name in ["Head", "Sub"] {
        s.execute("style.paragraph.create", &json!({"name": name})).unwrap();
    }
    let sid = text(&mut s, "One\nTwo\nPlain\nMore");
    apply(&mut s, "paragraph", sid, 0..3, "Head");
    apply(&mut s, "paragraph", sid, 4..7, "Sub");
    apply(&mut s, "paragraph", sid, 8..18, NO_PARA_STYLE);
    s.execute("toc.generate", &json!({"title": "", "entries": [{"style": "Head", "level": 1}, {"style": "Sub", "level": 2}]})).unwrap();
    s.execute("variables.define", &json!({"name": "Header", "type": "runningHeader", "style": "Head"})).unwrap();
    edit(&mut s, |d| d.settings.epub_split = designcraft_doc::EpubSplit::Style("Head".into()));
    let shown = |s: &mut Session| {
        s.execute("toc.update", &json!({})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let contents = d.story(d.tocs[0].story).unwrap().text.clone();
        let headers = designcraft_compose::vars::values(&d, Some(0), Some(&s.cache.running_index(&d)));
        (["One", "Two", "Plain", "More"].map(|t| contents.contains(t)), headers[d.variable("Header").unwrap()].clone())
    };
    assert_eq!(shown(&mut s), ([true, true, false, false], "One".into()), "set up");

    s.execute("style.delete", &json!({"kind": "paragraph", "name": "Head", "replaceWith": NO_PARA_STYLE})).unwrap();
    assert_eq!(shown(&mut s), ([false, true, false, false], String::new()));
    assert_eq!(s.doc().unwrap().doc.settings.epub_split, designcraft_doc::EpubSplit::Off);

    s.execute("style.delete", &json!({"kind": "paragraph", "name": "Sub", "replaceWith": NO_PARA_STYLE})).unwrap();
    assert_eq!(shown(&mut s), ([false; 4], String::new()), "no entry left");
    let file = s.execute("file.exportIdml", &json!({})).unwrap();
    s.execute("file.openBytes", &json!({"name": "a.idml", "base64": file["base64"]})).unwrap();
    assert_eq!(shown(&mut s), ([false; 4], String::new()), "still a table of contents after IDML");
}

/// A style can have an empty name: a Running Header left without a style doesn't pick it up or follow its rename, and
/// settings that name it stay when another style is renamed or deleted.
#[test]
fn a_style_with_an_empty_name_is_not_taken_for_a_deleted_one() {
    let mut s = new_doc();
    for name in ["", "Head"] {
        s.execute("style.paragraph.create", &json!({"name": name})).unwrap();
    }
    let sid = text(&mut s, "One\nTwo");
    apply(&mut s, "paragraph", sid, 0..3, "Head");
    edit(&mut s, |d| {
        let sid = first_story(d).id;
        d.story_mut(sid).unwrap().paras[1].style = String::new();
        toc(d, json!({"style": ""}));
        d.settings.epub_split = designcraft_doc::EpubSplit::Style(String::new());
    });
    for (name, style) in [("Cleared", "Head"), ("Unnamed", "")] {
        s.execute("variables.define", &json!({"name": name, "type": "runningHeader", "style": style})).unwrap();
    }
    s.execute("style.paragraph.edit", &json!({"name": "Head", "rename": "Title"})).unwrap();
    s.execute("style.delete", &json!({"kind": "paragraph", "name": "Title", "replaceWith": NO_PARA_STYLE})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    assert_eq!(toc_entry(&d).style, "");
    assert_eq!(d.settings.epub_split, designcraft_doc::EpubSplit::Style(String::new()));
    let headers = |s: &Session| {
        let d = s.doc().unwrap().doc.clone();
        let values = designcraft_compose::vars::values(&d, Some(0), Some(&s.cache.running_index(&d)));
        ["Cleared", "Unnamed"].map(|n| values[d.variable(n).unwrap()].clone())
    };
    assert_eq!(headers(&s), ["", "Two"]);
    s.execute("style.paragraph.edit", &json!({"name": "", "rename": "Named"})).unwrap();
    assert_eq!(headers(&s), ["", "Two"]);
}

/// Lists with one entry per style keep one when styles move into another: the replacement's own, else the one that came
/// first. Readers take the first, so a second one would give the replacement's paragraphs a deleted style's settings.
#[test]
fn a_style_keeps_one_entry_when_others_move_into_it() {
    // Each entry as `style=setting`, in the document's order.
    type Get = fn(&designcraft_doc::Document) -> Vec<String>;
    type Set = fn(&mut designcraft_doc::Document, &[(&str, u8)]);
    fn entries(list: &[(&str, u8)]) -> Vec<designcraft_doc::TocEntry> {
        list.iter().map(|(style, level)| serde_json::from_value(json!({"style": style, "level": level})).unwrap()).collect()
    }
    fn shown(list: &[designcraft_doc::TocEntry]) -> Vec<String> {
        list.iter().map(|e| format!("{}={}", e.style, e.level)).collect()
    }
    let placed: (Set, Get) = (|d, list| d.tocs[0].entries = entries(list), |d| shown(&d.tocs[0].entries));
    let saved: (Set, Get) = (|d, list| d.toc_styles[0].entries = entries(list), |d| shown(&d.toc_styles[0].entries));
    let xml: (Set, Get) = (
        |d, list| d.xml.style_map = list.iter().map(|(s, n)| (s.to_string(), n.to_string())).collect(),
        |d| d.xml.style_map.iter().map(|(s, n)| format!("{s}={n}")).collect(),
    );
    // The third value: what the list covers, the index of its expectation below. A book's list can have styles only
    // other documents have. One imported with IDML's Include Book Documents on covers this document until it is switched.
    const DOCUMENT: usize = 0;
    const BOOK: usize = 1;
    const IMPORTED: usize = 2;
    let lists = [
        ("XML map", xml, DOCUMENT),
        ("table of contents", placed, DOCUMENT),
        ("TOC style", saved, DOCUMENT),
        ("Entire Book table of contents", placed, BOOK),
        ("Entire Book TOC style", saved, BOOK),
        ("imported table of contents", placed, IMPORTED),
        ("imported TOC style", saved, IMPORTED),
    ];
    let one = json!({"kind": "paragraph", "name": "G/A", "replaceWith": "R"});
    let group = json!({"kind": "paragraph", "group": "G", "replaceWith": "R"});
    let rename = json!({"name": "G/A", "rename": "Old"});
    let regroup = json!({"kind": "paragraph", "group": "G", "to": "H"});
    // G/B is based on G/A, so it is deleted first.
    type List<'a> = &'a [(&'a str, u8)];
    let cases: [(&str, &str, &Value, List, &[&str]); 7] = [
        ("own entry last", "style.delete", &one, &[("G/A", 1), ("R", 2)], &["R=2"]),
        ("own entry first", "style.delete", &one, &[("R", 2), ("G/A", 1)], &["R=2"]),
        ("no own entry", "style.delete", &one, &[("G/A", 1), ("Body", 3)], &["R=1", "Body=3"]),
        ("group, own entry", "style.group.delete", &group, &[("G/A", 1), ("G/B", 3), ("R", 2)], &["R=2"]),
        ("group, parent first", "style.group.delete", &group, &[("G/A", 1), ("G/B", 3)], &["R=1"]),
        ("group, child first", "style.group.delete", &group, &[("G/B", 3), ("G/A", 1)], &["R=3"]),
        ("rename", "style.paragraph.edit", &rename, &[("G/A", 1), ("R", 2)], &["Old=1", "R=2"]),
    ];
    // An entry for a style this document doesn't have, and what is left in a list for this document, for the book, and
    // in an imported one.
    let edit = "style.paragraph.edit";
    let absent: [(&str, &str, &Value, List, [&[&str]; 3]); 7] = [
        ("rename to an absent style's name", edit, &rename, &[("Old", 4), ("G/A", 1)], [&["Old=1"], &["Old=4"], &["Old=4", "Old=1"]]),
        ("the same, its entry last", edit, &rename, &[("G/A", 1), ("Old", 4)], [&["Old=1"], &["Old=4"], &["Old=1", "Old=4"]]),
        (
            "group rename",
            "style.group.rename",
            &regroup,
            &[("H/A", 4), ("G/A", 1), ("G/B", 3)],
            [&["H/A=1", "H/B=3"], &["H/A=4", "H/B=3"], &["H/A=4", "H/A=1", "H/B=3"]],
        ),
        ("only the absent style's entry", edit, &rename, &[("Old", 4)], [&["Old=4"]; 3]),
        ("the absent style's entry and another", edit, &rename, &[("Old", 4), ("Body", 3)], [&["Old=4", "Body=3"]; 3]),
        ("group rename, one style listed", "style.group.rename", &regroup, &[("H/A", 4), ("G/B", 3)], [&["H/A=4", "H/B=3"]; 3]),
        ("rename of a style not listed", edit, &rename, &[("R", 2), ("Body", 3)], [&["R=2", "Body=3"]; 3]),
    ];
    let mut failed = Vec::new();
    for (list, (set, get), covers) in lists {
        let absent = absent.iter().map(|(case, cmd, params, before, after)| (*case, *cmd, *params, *before, after[covers]));
        for (case, cmd, params, before, after) in cases.into_iter().chain(absent) {
            let mut s = new_doc();
            text(&mut s, "Alpha\nBeta");
            for name in ["G/A", "G/B", "R", "Body"] {
                s.execute("style.paragraph.create", &json!({"name": name})).unwrap();
            }
            s.execute("style.paragraph.edit", &json!({"name": "G/B", "basedOn": "G/A"})).unwrap();
            place_toc(&mut s, json!({"style": "Body"}), None);
            s.edit(|d, _| {
                toc(d, json!({"style": "Body"}));
                let scope = if covers == BOOK { TocScope::EntireBook } else { TocScope::CurrentDocument };
                let imported = (covers == IMPORTED).then_some(true);
                (d.tocs[0].scope, d.tocs[0].idml_include_book_documents) = (scope, imported);
                (d.toc_styles[0].scope, d.toc_styles[0].idml_include_book_documents) = (scope, imported);
                set(d, before);
                Ok(())
            })
            .unwrap();
            s.execute(cmd, params).unwrap();
            let left = get(&s.doc().unwrap().doc);
            if left != after {
                failed.push(format!("{list}, {case}: {left:?}, not {after:?}"));
            }
            s.execute("edit.undo", &json!({})).unwrap();
            let undone = get(&s.doc().unwrap().doc);
            let original: Vec<String> = before.iter().map(|(s, n)| format!("{s}={n}")).collect();
            if undone != original {
                failed.push(format!("{list}, {case}: undone to {undone:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A table of contents that names no format uses the generated "TOC Level n" and "TOC Title" styles, and follows them.
#[test]
fn generated_toc_styles_are_followed_when_renamed_or_deleted() {
    for (style, renamed) in [("TOC Level 1", "Lines"), ("TOC Title", "Heading")] {
        let mut s = new_doc();
        text(&mut s, "Alpha\nBeta");
        for name in ["Body", "R"] {
            s.execute("style.paragraph.create", &json!({"name": name})).unwrap();
        }
        place_toc(&mut s, json!({"style": "Body"}), None);
        let used = |s: &Session| -> Vec<String> {
            let d = &s.doc().unwrap().doc;
            d.story(d.tocs[0].story).unwrap().paras.iter().map(|p| p.style.clone()).collect()
        };
        assert!(used(&s).iter().any(|n| n == style), "{style}: set up");
        let rename = ("style.paragraph.edit", json!({"name": style, "rename": renamed}), renamed);
        let delete = ("style.delete", json!({"kind": "paragraph", "name": style, "replaceWith": "R"}), "R");
        for (cmd, params, now) in [rename, delete] {
            s.execute(cmd, &params).unwrap();
            s.execute("toc.update", &json!({})).unwrap();
            assert!(used(&s).iter().any(|n| n == now) && !used(&s).iter().any(|n| n == style), "{style}, {cmd}: {:?}", used(&s));
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("edit.undo", &json!({})).unwrap();
        }
    }
}

/// With a named replacement, a child style follows it: it keeps its own attributes and takes the rest from the replacement.
#[test]
fn children_of_a_deleted_text_style_follow_a_named_replacement() {
    for kind in ["paragraph", "character"] {
        let mut s = new_doc();
        s.execute(&format!("style.{kind}.create"), &json!({"name": "Old", "chars": {"size": 30, "tracking": 50}})).unwrap();
        s.execute(&format!("style.{kind}.create"), &json!({"name": "New", "chars": {"size": 14, "tracking": 20}})).unwrap();
        s.execute(&format!("style.{kind}.create"), &json!({"name": "Child", "basedOn": "Old", "chars": {"tracking": 80}})).unwrap();
        s.execute("style.delete", &json!({"kind": kind, "name": "Old", "replaceWith": "New"})).unwrap();
        let st = styles(&s);
        let chars = if kind == "paragraph" {
            let c = st.resolve_para_style("Child").1;
            (Some(c.size), Some(c.tracking))
        } else {
            let c = st.char_style_attrs("Child");
            (c.size, c.tracking)
        };
        assert_eq!(chars, (Some(14.0), Some(80.0)), "{kind}: the replacement's size, its own tracking");
    }
}

/// A linked text file with one paragraph in its paragraph style "Title" and one word in its character style "Title".
#[cfg(not(target_arch = "wasm32"))]
fn titled(text: &str) -> String {
    format!(
        "<ASCII-WIN>\r\n<DefineParaStyle:Title=<cSize:30>><DefineCharStyle:Title=<cSize:12>><ParaStyle:Title>{text} <CharStyle:Title>word<CharStyle:>"
    )
}

/// The first paragraph's style and its last run's character style.
#[cfg(not(target_arch = "wasm32"))]
fn title_uses(s: &Session, sid: StoryId) -> (String, String) {
    let d = &s.doc().unwrap().doc;
    let st = d.story(sid).unwrap();
    (st.paras[0].style.clone(), st.format_after(st.len() - 1).style.clone())
}

/// Update Link maps a file's paragraph and character styles each to the style the document has in that kind, through
/// renames and deletes of either, saved and opened again. A link stored with one map for both reads the same way.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_linked_text_files_style_map_follows_each_kind_alone() {
    const PLAIN: &str = NO_PARA_STYLE;
    const NONE: &str = designcraft_doc::NO_CHAR_STYLE;
    let edit = |kind: &str| (format!("style.{kind}.edit"), json!({"name": "Shared", "rename": "New"}));
    let delete = |kind: &str, repl: &str| ("style.delete".to_string(), json!({"kind": kind, "name": "Shared", "replaceWith": repl}));
    let same = || ("doc.info".to_string(), json!({}));
    let both = ["paragraph", "character"].as_slice();
    // The kinds with a style "Shared", the change, and the paragraph and the run's style after Update Link.
    let cases: [(&[&str], (String, Value), (&str, &str)); 11] = [
        (both, same(), ("Shared", "Shared")),
        (both, edit("paragraph"), ("New", "Shared")),
        (both, edit("character"), ("Shared", "New")),
        (both, delete("paragraph", "Other"), ("Other", "Shared")),
        (both, delete("character", "Other"), ("Shared", "Other")),
        (both, delete("paragraph", PLAIN), (PLAIN, "Shared")),
        (both, delete("character", NONE), ("Shared", NONE)),
        // A target of the other kind only isn't one: the file's style is imported.
        (&["paragraph"], same(), ("Shared", "Title")),
        (&["character"], same(), ("Title", "Shared")),
        (&["paragraph"], edit("paragraph"), ("New", "Title")),
        (&["character"], delete("character", NONE), ("Title", NONE)),
    ];
    let dir = tempfile::tempdir().unwrap();
    let mut failed = Vec::new();
    for (at, (kinds, (cmd, params), expected)) in cases.iter().enumerate() {
        // As placed now, and as a link stored one map for both kinds before it could hold two.
        for old in [false, true] {
            let path = dir.path().join(format!("{at}-{old}.txt"));
            std::fs::write(&path, titled("Hello")).unwrap();
            let mut s = new_doc();
            for kind in ["paragraph", "character"] {
                s.execute(&format!("style.{kind}.create"), &json!({"name": "Other"})).unwrap();
                if kinds.contains(&kind) {
                    s.execute(&format!("style.{kind}.create"), &json!({"name": "Shared", "chars": {"size": 40}})).unwrap();
                }
            }
            let place = json!({"path": path.to_string_lossy(), "rect": [72, 72, 400, 300], "link": true, "styleMap": {"Title": "Shared"}});
            let sid = StoryId(s.execute("file.place", &place).unwrap()["story"].as_u64().unwrap());
            if old {
                s.edit(|d, _| {
                    let st = d.story_mut(sid).unwrap();
                    let mut link = json!(st.file_link);
                    link.as_object_mut().unwrap().remove("charStyleMap");
                    link["styleMap"] = json!({"Title": "Shared"});
                    st.file_link = Some(serde_json::from_value(link).unwrap());
                    Ok(())
                })
                .unwrap();
            }
            let how = format!("{kinds:?} {cmd} {params}, old {old}");
            if cmd != "doc.info" {
                s.execute(cmd, params).unwrap();
            }
            let saved = dir.path().join(format!("{at}-{old}.designcraft"));
            std::fs::write(&saved, designcraft_format::save(&s.doc().unwrap().doc).unwrap()).unwrap();
            let mut s = Session::new();
            s.execute("file.open", &json!({"path": saved.to_string_lossy()})).unwrap();
            // Twice: the first update stores the map again.
            for text in ["Hello again", "Hello once more"] {
                std::fs::write(&path, titled(text)).unwrap();
                assert_eq!(s.execute("links.update", &json!({})).unwrap()["updated"], 1, "{how}");
                let used = title_uses(&s, sid);
                if (used.0.as_str(), used.1.as_str()) != *expected {
                    failed.push(format!("{how}, {text}: {used:?}, not {expected:?}"));
                }
                let st = styles(&s);
                for (kind, name) in [(StyleKind::Paragraph, expected.0), (StyleKind::Character, expected.1)] {
                    if st.has(kind, "Title") != (name == "Title") {
                        failed.push(format!(
                            "{how}, {text}: the file's {} style is {}imported",
                            kind.id(),
                            if name == "Title" { "not " } else { "" }
                        ));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
