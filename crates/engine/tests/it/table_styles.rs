//! Table and cell styles: defaults, sorting, shortcuts, row heights, params, redefine and delete.

use designcraft_compose::{ComposeOptions, compose_story};
use designcraft_doc::{Cell, StoryId, TableStyle};
use designcraft_engine::Session;
use serde_json::{Value, json};
use std::sync::Arc;

/// The style of the table `table.insert` with `params` makes at the start of a new text frame.
fn inserted_style(s: &mut Session, params: Value) -> String {
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": ""})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &params).unwrap();
    s.doc().unwrap().doc.story(sid).unwrap().tables.values().next().unwrap().style.clone()
}

#[test]
fn the_default_table_style_applies_unless_the_insert_names_one() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid"})).unwrap();
    s.execute("style.table.setDefault", &json!({"name": "Grid"})).unwrap();
    assert_eq!(inserted_style(&mut s, json!({"rows": 2, "cols": 2})), "Grid");
    assert_eq!(inserted_style(&mut s, json!({"rows": 2, "cols": 2, "tableStyle": null})), "", "null is [Basic Table]");
}

#[test]
fn style_commands_refuse_junk_params() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Roomy", "fill": "[Black]", "insets": 4})).unwrap();
    let before = s.doc().unwrap().doc.styles.clone();
    // Each refused edit also asks for another change (removing the fill), which must not happen either.
    for (cmd, p) in [
        ("style.cell.edit", json!({"name": "Roomy", "fill": null, "insets": {"top": null, "bogus": 1}})),
        ("style.cell.edit", json!({"name": "Roomy", "fill": null, "shortcut": 12})),
        ("style.cell.edit", json!({"name": "Roomy", "fill": null, "strokes": {"top": {"weight": 2}, "middle": {"weight": 1}}})),
        ("style.table.edit", json!({"name": "[Basic Table]", "spaceBefore": 9, "borders": {"left": 3}})),
        ("style.sort", json!({"kind": 5})),
    ] {
        assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}");
        assert!(s.doc().unwrap().doc.styles == before, "{cmd} {p} changed the styles");
    }
}

#[test]
fn redefine_copies_the_changed_attribute_to_every_cell_using_the_style() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = made["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "table": table})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "fill": "[Paper]"})).unwrap();

    let done = s.execute("style.cell.redefine", &json!({"table": table, "row": 0, "col": 0})).unwrap();
    assert_eq!(done["attrs"], json!(["fill"]));
    let doc = &s.doc().unwrap().doc;
    let t = &doc.story(StoryId(sid)).unwrap().tables[&table];
    let (source, other) = (t.cell(0, 0).unwrap(), t.cell(1, 1).unwrap());
    assert_eq!(other.style, "Shaded");
    assert_eq!(other.fill, source.fill);
}

/// The composed height of the table's first row.
fn first_row_height(s: &Session, sid: u64) -> f64 {
    let cs = compose_story(&s.doc().unwrap().doc, StoryId(sid), &ComposeOptions::default());
    let frag = cs.frames.iter().flat_map(|f| &f.tables).next().expect("the table is placed");
    let &(_, top, bottom) = frag.rows.first().expect("the table has a row");
    bottom - top
}

#[test]
fn a_cell_style_s_paragraph_style_sets_the_row_height() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 600], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    let plain = first_row_height(&s, sid);

    // An empty cell's line takes its height from its paragraph mark, so a larger type size in
    // the paragraph style is what reaches the row.
    s.execute("style.paragraph.create", &json!({"name": "Tall", "chars": {"size": 30}})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Tall Body", "paragraphStyle": "Tall"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Tall Rows", "body": "Tall Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Tall Rows"})).unwrap();
    let styled = first_row_height(&s, sid);

    assert!(styled > plain, "a body row under the table style is {styled} pt, not taller than the {plain} pt row without it");
}

#[test]
fn a_chord_belongs_to_one_style_across_all_kinds() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Body Text", "shortcut": "Cmd+Alt+1"})).unwrap();

    // Off macOS Ctrl is Cmd: the paragraph style's chord, so the cell style is refused and not created.
    let err = s.execute("style.cell.create", &json!({"name": "Grid Cell", "shortcut": "Ctrl+Alt+1"})).unwrap_err().to_string();
    assert!(err.contains("Body Text"), "{err}");
    assert!(s.execute("style.list", &json!({})).unwrap()["cell"].as_array().unwrap().iter().all(|n| n != "Grid Cell"));

    let doc = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
    Arc::make_mut(&mut doc.styles).table.push(TableStyle { name: "Grid".into(), shortcut: "Cmd+Alt+2".into(), ..Default::default() });
    let before = s.execute("style.list", &json!({})).unwrap()["shortcuts"].clone();
    assert!(before["table"].get("Grid").is_some(), "style.list reports table style shortcuts: {before}");

    // The paragraph style asking for the table style's chord is refused and keeps its own.
    let err = s.execute("style.paragraph.edit", &json!({"name": "Body Text", "shortcut": "Cmd+Alt+2"})).unwrap_err().to_string();
    assert!(err.contains("Grid"), "{err}");
    assert_eq!(s.execute("style.list", &json!({})).unwrap()["shortcuts"], before);

    // A copy of the table style doesn't take its chord.
    s.execute("style.table.duplicate", &json!({"name": "Grid"})).unwrap();
    assert_eq!(s.execute("style.list", &json!({})).unwrap()["shortcuts"], before);
}

#[test]
fn sort_keeps_built_ins_first_and_orders_the_rest_by_name() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for name in ["beta", "Alpha", "gamma", "zed", "ace"] {
        s.execute("style.cell.create", &json!({"name": name})).unwrap();
    }
    s.execute("style.group", &json!({"kind": "cell", "names": ["zed", "ace"], "group": "Heads"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Delta"})).unwrap();

    let sorted = s.execute("style.sort", &json!({"kind": "cell"})).unwrap();

    let listed = s.execute("style.list", &json!({})).unwrap();
    assert_eq!(sorted["order"], listed["cell"]);
    assert_eq!(listed["cell"], json!(["[None]", "Alpha", "beta", "Delta", "gamma", "Heads/ace", "Heads/zed"]));
}

/// A table whose first cell uses a cell style setting fill and insets, with the insets
/// overridden on the cell; the cell before and after deleting that style, with `preserveFormatting`
/// when given.
fn cell_after_delete(preserve: Option<bool>) -> (Cell, Cell) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]", "insets": 9})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded"})).unwrap();
    s.execute("table.setCell", &json!({"insets": 2})).unwrap();
    let cell = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables.values().next().unwrap().cell(0, 0).unwrap().clone();
    let before = cell(&s);
    let mut p = json!({"name": "Shaded"});
    if let Some(keep) = preserve {
        p["preserveFormatting"] = json!(keep);
    }
    s.execute("style.cell.delete", &p).unwrap();
    (before, cell(&s))
}

#[test]
fn delete_without_preserve_formatting_strips_only_unoverridden_attributes() {
    let (before, kept) = cell_after_delete(None);
    assert_eq!(before.style, "Shaded");
    assert_eq!(kept.fill, before.fill, "by default the cell keeps the style's fill");
    assert_eq!(kept.insets, before.insets, "and its own insets");
    assert!(kept.style.is_empty());

    let (before, stripped) = cell_after_delete(Some(false));
    assert_ne!(stripped.fill, before.fill, "the fill came from the style and goes");
    assert_eq!(stripped.insets, before.insets, "the overridden insets stay");
    assert!(stripped.style.is_empty());
}
