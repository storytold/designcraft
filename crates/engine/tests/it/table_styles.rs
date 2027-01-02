//! Table and cell styles: defaults, sorting, shortcuts, row heights, params, redefine and delete.

use designcraft_compose::{ComposeOptions, compose_story};
use designcraft_doc::{Cell, StoryId, Table, TableStyle};
use designcraft_engine::Session;
use serde_json::{Value, json};
use std::sync::Arc;

/// The table `table.insert` with `params` makes at the start of a new text frame.
fn inserted(s: &mut Session, params: Value) -> Table {
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": ""})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &params).unwrap();
    (**s.doc().unwrap().doc.story(sid).unwrap().tables.values().next().unwrap()).clone()
}

#[test]
fn the_default_table_style_applies_unless_the_insert_names_one() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid"})).unwrap();
    s.execute("style.table.setDefault", &json!({"name": "Grid"})).unwrap();
    assert_eq!(inserted(&mut s, json!({"rows": 2, "cols": 2})).style, "Grid");
    s.execute("style.table.edit", &json!({"name": "[Basic Table]", "spaceBefore": 7})).unwrap();
    let basic = inserted(&mut s, json!({"rows": 2, "cols": 2, "tableStyle": null}));
    assert_eq!(basic.style, "", "null is [Basic Table]");
    let edited = s.doc().unwrap().doc.styles.resolve_table_style(designcraft_doc::BASIC_TABLE).space_before;
    assert_eq!(Some(basic.options.space_before), edited, "a new [Basic Table] table takes the edited [Basic Table]");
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
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]", "insets": 4})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "table": table})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "fill": "[Paper]"})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 1, "col": 1, "insets": 9})).unwrap();
    let cell = |s: &Session, r, c| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(r, c).unwrap().clone();
    let own_insets = cell(&s, 1, 1).insets;

    let done = s.execute("style.cell.redefine", &json!({"table": table, "row": 0, "col": 0})).unwrap();
    assert_eq!(done["attrs"], json!(["fill"]));
    let (source, other) = (cell(&s, 0, 0), cell(&s, 1, 1));
    assert_eq!(other.style, "Shaded");
    assert_eq!(other.fill, source.fill);
    assert_eq!(other.insets, own_insets, "a cell's own insets survive a redefine of the fill");
}

#[test]
fn redefine_from_a_table_whose_fills_start_at_zero_keeps_the_fills() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = made["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 4, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let striped = json!({"first": 1, "firstColor": "[Black]", "next": 1, "nextColor": "[Paper]"});
    s.execute("style.table.create", &json!({"name": "Striped", "altRows": striped})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Striped", "table": table})).unwrap();
    // A first count of 0 with a second run paints every body row in the second run's colour.
    let every_row =
        json!({"first": 0, "firstColor": "[Paper]", "firstTint": 1, "next": 2, "nextColor": "[Black]", "nextTint": 1, "skipFirst": 0, "skipLast": 0});
    s.execute("table.options", &json!({"table": table, "altRows": every_row})).unwrap();
    s.execute("style.table.redefine", &json!({"table": table})).unwrap();
    let t = s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].clone();
    assert!(t.options.alt_rows.is_some(), "the fills the redefine captured stay on the table");
    let found = s.execute("table.styleOverrides", &json!({"table": table})).unwrap();
    let overrides = found["table"]["overrides"].as_array().unwrap();
    assert!(!overrides.iter().any(|a| a == "rowFills"), "the style holds the fills the table paints: {overrides:?}");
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

#[test]
fn group_refuses_a_move_to_a_bracketed_name() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for name in ["Group/[No table style]", "Group/Grid"] {
        s.execute("style.table.create", &json!({"name": name})).unwrap();
    }
    let before = s.execute("style.list", &json!({})).unwrap()["table"].clone();

    let names = json!(["Group/Grid", "Group/[No table style]"]);
    assert!(s.execute("style.group", &json!({"kind": "table", "names": names, "group": ""})).is_err());
    assert_eq!(s.execute("style.list", &json!({})).unwrap()["table"], before, "nothing moves, not even the valid one");

    s.execute("style.group", &json!({"kind": "table", "names": ["Group/Grid"], "group": ""})).unwrap();
    assert_ne!(s.execute("style.list", &json!({})).unwrap()["table"], before, "a move to an ordinary name goes through");
}

#[test]
fn group_refuses_a_move_that_closes_a_based_on_loop() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    // B names A's grouped name as its base before A moves there.
    s.execute("style.cell.create", &json!({"name": "A", "basedOn": "B"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "B", "basedOn": "Group/A"})).unwrap();
    let before = s.execute("style.list", &json!({})).unwrap()["cell"].clone();

    assert!(s.execute("style.group", &json!({"kind": "cell", "names": ["A"], "group": "Group"})).is_err());
    assert_eq!(s.execute("style.list", &json!({})).unwrap()["cell"], before);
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

#[test]
fn delete_without_preserve_formatting_strips_every_region_style_a_cell_got() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    // A header cell gets the body style first, then the header style over it.
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "insets": 9})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Head", "vj": "center", "fill": "[Paper]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid", "body": "Body", "header": "Head"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Grid"})).unwrap();
    // The other header cell's fill, set by hand, overrides the header style with the body style's value.
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 1, "fill": "[Black]"})).unwrap();
    let at = |s: &Session, c| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(0, c).unwrap().clone();
    let header = |s: &Session| at(s, 0);
    let blank = Cell::default();
    let styled = header(&s);
    assert_eq!(styled.style, "Head");
    assert!(styled.insets != blank.insets && styled.vj != blank.vj, "the header cell has both styles' attributes");

    s.execute("style.table.delete", &json!({"name": "Grid", "preserveFormatting": false})).unwrap();
    let stripped = header(&s);
    assert_eq!(stripped.vj, blank.vj, "the header style's attribute goes");
    assert_eq!(stripped.insets, blank.insets, "and so does the body style's");
    assert_eq!(stripped.fill, blank.fill, "and the fill both set");
    assert!(stripped.style.is_empty());
    assert_eq!(at(&s, 1).fill, "[Black]", "a fill set over the header style stays, though it equals the body style's");
}

#[test]
fn delete_without_preserve_formatting_strips_region_formatting_from_cells_without_a_style_name() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "tint": 0.25, "insets": 9})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body", "header": "Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data"})).unwrap();
    // IDML import applies the region styles, then clears the name of every cell the file gives no
    // AppliedCellStyle: the cells hold the region formatting under an empty style name.
    s.edit(|d, _| {
        let story = d.story_mut(StoryId(sid)).unwrap();
        for cell in &mut Arc::make_mut(story.tables.get_mut(&table).unwrap()).cells {
            cell.style.clear();
        }
        Ok(())
    })
    .unwrap();
    let cell = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(1, 0).unwrap().clone();
    let blank = Cell::default();
    assert_ne!(cell(&s).fill, blank.fill);

    s.execute("style.table.delete", &json!({"name": "Data", "preserveFormatting": false})).unwrap();
    let stripped = cell(&s);
    assert_eq!((stripped.fill, stripped.insets), (blank.fill, blank.insets), "the region style's formatting goes");
}

#[test]
fn delete_without_preserve_formatting_keeps_the_look_of_cells_whose_link_was_broken() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "tint": 0.25, "insets": 9})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data"})).unwrap();
    s.execute("style.cell.breakLink", &json!({"table": table, "row": 1, "col": 0})).unwrap();
    let cell = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(1, 0).unwrap().clone();
    let before = cell(&s);
    assert!(before.unlinked && before.style.is_empty());

    s.execute("style.table.delete", &json!({"name": "Data", "preserveFormatting": false})).unwrap();
    let after = cell(&s);
    assert_eq!((after.fill, after.insets), (before.fill, before.insets), "a cell detached from its style keeps its look");
}

#[test]
fn deleting_a_cell_style_keeps_the_look_of_cells_on_its_children() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Parent", "fill": "[Black]", "tint": 0.25, "insets": 9, "paragraphStyle": "Heading"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Child", "basedOn": "Parent", "vj": "center"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Child", "table": table, "row": 1, "col": 0})).unwrap();
    let cell = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(1, 0).unwrap().clone();
    let paragraphs = |c: &Cell| c.text.paras.iter().map(|p| p.style.clone()).collect::<Vec<_>>();
    let before = cell(&s);
    assert!(paragraphs(&before).iter().all(|p| p == "Heading"));

    s.execute("style.cell.delete", &json!({"name": "Parent"})).unwrap();
    let after = cell(&s);
    assert_eq!((&after.fill, after.insets, after.vj), (&before.fill, before.insets, before.vj), "the cell keeps its look");
    assert_eq!(paragraphs(&after), paragraphs(&before), "the cell keeps its paragraph style");
    assert_eq!(after.style, "Child");
}

#[test]
fn deleting_a_table_style_keeps_the_look_of_tables_on_its_children() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "tint": 0.25})).unwrap();
    s.execute("style.table.create", &json!({"name": "Parent", "body": "Body", "spaceBefore": 6})).unwrap();
    s.execute("style.table.create", &json!({"name": "Child", "basedOn": "Parent", "spaceAfter": 4})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Child", "table": table})).unwrap();
    let t = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].as_ref().clone();
    let before = t(&s);
    assert_ne!(before.cell(1, 0).unwrap().fill, Cell::default().fill);

    s.execute("style.table.delete", &json!({"name": "Parent"})).unwrap();
    let after = t(&s);
    assert_eq!((after.options.space_before, after.options.space_after), (before.options.space_before, before.options.space_after));
    assert_eq!(after.cell(1, 0).unwrap().fill, before.cell(1, 0).unwrap().fill, "the body cells keep their look");
    assert_eq!(after.style, "Child");
}

/// A text frame holding a 2 x 2 table with no header; returns the story and table ids.
fn table_session() -> (Session, u64, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    (s, sid, table)
}

#[test]
fn deleting_a_cell_style_keeps_children_free_of_what_only_the_replacement_sets() {
    let (mut s, sid, table) = table_session();
    s.execute("style.cell.create", &json!({"name": "Parent", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Child", "basedOn": "Parent", "tint": 0.5})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Low", "vj": "bottom", "insets": 12})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Child", "table": table, "row": 1, "col": 0})).unwrap();
    let cell = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(1, 0).unwrap().clone();
    let before = cell(&s);

    s.execute("style.cell.delete", &json!({"name": "Parent", "replaceWith": "Low"})).unwrap();
    let after = cell(&s);
    assert_eq!(
        (&after.fill, after.fill_tint, after.vj, after.insets),
        (&before.fill, before.fill_tint, before.vj, before.insets),
        "the replacement's own attributes don't reach a cell on the child"
    );
    let child = s.doc().unwrap().doc.styles.cell.iter().find(|c| c.name == "Child").cloned().unwrap();
    assert_eq!(child.based_on.as_deref(), Some("Low"));
}

#[test]
fn deleting_a_table_style_keeps_children_free_of_an_edited_basic_table() {
    let (mut s, sid, table) = table_session();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
    s.execute("style.table.edit", &json!({"name": "[Basic Table]", "spaceBefore": 12, "body": "Shaded"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Parent", "border": {"weight": 2, "color": "[Black]"}})).unwrap();
    s.execute("style.table.create", &json!({"name": "Child", "basedOn": "Parent", "spaceAfter": 4})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Child", "table": table})).unwrap();
    let t = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].as_ref().clone();
    let before = t(&s);

    s.execute("style.table.delete", &json!({"name": "Parent"})).unwrap();
    let after = t(&s);
    assert_eq!(
        (after.options.space_before, after.options.space_after, after.options.border.weight),
        (before.options.space_before, before.options.space_after, before.options.border.weight),
        "an edited [Basic Table] doesn't reach a table on the child"
    );
    assert_eq!(after.cell(1, 0).unwrap().fill, before.cell(1, 0).unwrap().fill, "nor its body region style");
}

#[test]
fn deleting_a_cell_style_keeps_the_look_of_a_replacement_based_on_it_through_another() {
    let (mut s, sid, table) = table_session();
    s.execute("style.cell.create", &json!({"name": "A", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "M", "basedOn": "A", "insets": 9})).unwrap();
    s.execute("style.cell.create", &json!({"name": "R", "basedOn": "M", "tint": 0.5})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "R", "table": table, "row": 1, "col": 0})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "M", "table": table, "row": 1, "col": 1})).unwrap();
    let cell = |s: &Session, c| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(1, c).unwrap().clone();
    let look = |c: &Cell| (c.fill.clone(), c.fill_tint, c.insets);
    let (on_r, on_m) = (look(&cell(&s, 0)), look(&cell(&s, 1)));

    s.execute("style.cell.delete", &json!({"name": "A", "replaceWith": "R"})).unwrap();
    assert_eq!(look(&cell(&s, 0)), on_r, "the cell on the replacement keeps its look");
    assert_eq!(look(&cell(&s, 1)), on_m, "the cell on the middle style, now based on the replacement, keeps its look");
}

/// A table with a 3 pt border and a cell in its top row on "Child" (based on "Parent"), whose
/// paragraphs are on "Body"; "R" sets a top stroke and the paragraph style "Head".
fn child_cell_and_replacement() -> (Session, u64, u64) {
    let (mut s, sid, table) = table_session();
    s.execute("table.options", &json!({"table": table, "border": {"weight": 3}})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Parent", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Child", "basedOn": "Parent", "tint": 0.5})).unwrap();
    s.execute("style.cell.create", &json!({"name": "R", "strokes": {"top": {"weight": 0.5}}, "paragraphStyle": "Head"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Child", "table": table, "row": 0, "col": 0})).unwrap();
    s.execute("table.select", &json!({"story": sid, "table": table, "row": 0, "col": 0})).unwrap();
    s.execute("style.paragraph.apply", &json!({"name": "Body"})).unwrap();
    (s, sid, table)
}

#[test]
fn deleting_a_cell_style_leaves_a_child_cell_edge_to_the_table_border() {
    let (mut s, sid, table) = child_cell_and_replacement();
    let cell = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(0, 0).unwrap().clone();
    let before = cell(&s);
    s.execute("style.cell.delete", &json!({"name": "Parent", "replaceWith": "R"})).unwrap();
    let after = cell(&s);
    assert_eq!(
        (after.border_overrides[0], after.stroke_defined[0], after.strokes[0].weight),
        (before.border_overrides[0], before.stroke_defined[0], before.strokes[0].weight),
        "the replacement's top stroke doesn't take the child cell's edge from the table border"
    );
}

/// A cell's own stroke colour that a delete without Preserve Formatting keeps still holds the edge
/// against the table border, even when the edge ends up equal to a new cell's.
#[test]
fn a_kept_stroke_override_keeps_its_edge_after_a_delete_without_preserve_formatting() {
    let (mut s, sid, table) = table_session();
    s.execute("table.options", &json!({"table": table, "border": {"weight": 3, "color": "[Paper]"}})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Edge", "strokes": {"top": {"weight": 2, "color": "[Paper]"}}})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Edge", "table": table, "row": 0, "col": 0})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "stroke": {"color": "[Black]", "edges": "top"}})).unwrap();
    s.execute("style.cell.delete", &json!({"name": "Edge", "preserveFormatting": false})).unwrap();
    let cell = s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(0, 0).unwrap().clone();
    assert_eq!(cell.strokes[0].color, "[Black]", "the cell's own colour stays");
    assert!(cell.border_overrides[0] && cell.stroke_defined[0], "and still holds the edge against the table border");
}

#[test]
fn deleting_a_cell_style_keeps_a_child_cell_paragraph_style() {
    let (mut s, sid, table) = child_cell_and_replacement();
    let paragraphs = |s: &Session| {
        let t = &s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table];
        t.cell(0, 0).unwrap().text.paras.iter().map(|p| p.style.clone()).collect::<Vec<_>>()
    };
    let before = paragraphs(&s);
    assert!(before.iter().all(|p| p == "Body"), "{before:?}");
    s.execute("style.cell.delete", &json!({"name": "Parent", "replaceWith": "R"})).unwrap();
    assert_eq!(paragraphs(&s), before, "the replacement's paragraph style doesn't reach the child cell");
}

#[test]
fn deleting_a_cell_style_gives_its_cells_the_replacement_over_a_child_below_it() {
    let (mut s, sid, table) = table_session();
    s.execute("style.paragraph.create", &json!({"name": "Body"})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Head"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Parent", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Child", "basedOn": "Parent", "tint": 0.5})).unwrap();
    s.execute("style.cell.create", &json!({"name": "R", "paragraphStyle": "Head"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid", "body": "Child", "leftColumn": "Parent"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Grid", "table": table})).unwrap();
    // (1, 0): Parent as the left-column region over Child as the body region. (1, 1): Parent
    // applied directly over the body region.
    s.execute("style.cell.apply", &json!({"name": "Parent", "table": table, "row": 1, "col": 1})).unwrap();
    for col in [0, 1] {
        s.execute("table.select", &json!({"story": sid, "table": table, "row": 1, "col": col})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Body"})).unwrap();
    }
    let paragraphs = |s: &Session, col| {
        let t = &s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table];
        t.cell(1, col).unwrap().text.paras.iter().map(|p| p.style.clone()).collect::<Vec<_>>()
    };
    assert!([0, 1].iter().all(|&c| paragraphs(&s, c).iter().all(|p| p == "Body")));

    s.execute("style.cell.delete", &json!({"name": "Parent", "replaceWith": "R"})).unwrap();
    for col in [0, 1] {
        let after = paragraphs(&s, col);
        assert!(after.iter().all(|p| p == "Head"), "cell (1, {col}) takes the replacement's paragraph style: {after:?}");
    }
}

#[test]
fn deleting_a_table_style_leaves_the_options_of_a_table_on_its_child() {
    let (mut s, sid, table) = table_session();
    s.execute("style.table.create", &json!({"name": "Parent", "spaceBefore": 6})).unwrap();
    s.execute("style.table.create", &json!({"name": "Child", "basedOn": "Parent", "spaceAfter": 4})).unwrap();
    let r = json!({"name": "R", "border": {"weight": 0.5}, "rowStrokes": {"first": 1, "next": 1, "firstStroke": {"weight": 2}, "nextStroke": {"weight": 0.25}}});
    s.execute("style.table.create", &r).unwrap();
    s.execute("style.table.apply", &json!({"name": "Child", "table": table})).unwrap();
    let own =
        json!({"table": table, "border": {"weight": 3, "color": "[Paper]"}, "rowStrokes": {"first": 2, "next": 2, "firstStroke": {"weight": 1.5}}});
    s.execute("table.options", &own).unwrap();
    let options = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].options.clone();
    let before = options(&s);
    s.execute("style.table.delete", &json!({"name": "Parent", "replaceWith": "R"})).unwrap();
    assert_eq!(options(&s), before, "the replacement's border and row strokes don't reach a table on the child");
}

#[test]
fn delete_without_preserve_formatting_gives_a_stripped_edge_a_new_cells_priority() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Head", "stroke": {"weight": 2, "color": "[Black]"}})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid", "header": "Head"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Grid"})).unwrap();
    // Hand edits that change the edges and set them back to the style's stroke leave them a drawing priority.
    for color in ["[Paper]", "[Black]"] {
        s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "stroke": {"weight": 2, "color": color, "edges": ["all"]}})).unwrap();
    }
    let header = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(0, 0).unwrap().clone();
    let blank = Cell::default();
    assert_ne!(header(&s).stroke_priorities, blank.stroke_priorities);

    s.execute("style.table.delete", &json!({"name": "Grid", "preserveFormatting": false})).unwrap();
    let stripped = header(&s);
    assert_eq!(stripped.strokes, blank.strokes);
    assert_eq!(stripped.stroke_priorities, blank.stroke_priorities, "a stripped edge must not outrank the table's stroke pattern");
}

#[test]
fn delete_without_preserve_formatting_keeps_a_hand_set_fill_whose_colour_matches_the_style() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "tint": 0.25})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Head", "fill": "[Black]", "tint": 0.75})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body", "header": "Head"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data"})).unwrap();
    // One header cell takes the body's fill by hand: the same colour as the header style, another tint.
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "fill": "[Black]", "tint": 0.25})).unwrap();
    let cell = |s: &Session, c: usize| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(0, c).unwrap().clone();
    let (hand, untouched) = (cell(&s, 0), cell(&s, 1));
    assert_ne!(hand.fill_tint, untouched.fill_tint);

    s.execute("style.table.delete", &json!({"name": "Data", "preserveFormatting": false})).unwrap();
    let blank = Cell::default();
    let kept = cell(&s, 0);
    assert_eq!((kept.fill, kept.fill_tint), (hand.fill, hand.fill_tint), "the hand-set fill stays whole");
    assert_eq!(cell(&s, 1).fill, blank.fill, "an untouched header cell loses the style's fill");
}

#[test]
fn delete_without_preserve_formatting_keeps_only_the_stroke_fields_a_cell_overrides() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Body", "stroke": {"weight": 2, "color": "[Paper]"}})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Head", "stroke": {"weight": 2, "color": "[Black]"}})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid", "body": "Body", "header": "Head"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Grid"})).unwrap();
    // The header cell's stroke colour, set by hand, overrides the header style with the body style's value.
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "stroke": {"color": "[Paper]", "edges": ["all"]}})).unwrap();
    let header = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(0, 0).unwrap().clone();
    let blank = Cell::default();
    let styled = header(&s);
    assert!(styled.strokes.iter().zip(&blank.strokes).all(|(e, b)| e.weight != b.weight && e.color != b.color));

    s.execute("style.table.delete", &json!({"name": "Grid", "preserveFormatting": false})).unwrap();
    let stripped = header(&s);
    for (i, edge) in stripped.strokes.iter().enumerate() {
        assert_eq!(edge.color, styled.strokes[i].color, "edge {i}: the colour set by hand stays");
        assert_eq!(edge.weight, blank.strokes[i].weight, "edge {i}: the weight the styles set goes back to a new cell's");
    }
}

#[test]
fn deleting_a_region_cell_style_without_preserve_formatting_keeps_the_paragraph_style_under_a_direct_style() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Heading"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Head", "paragraphStyle": "Heading"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Grid", "header": "Head"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Grid", "table": table})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "table": table, "row": 0, "col": 0})).unwrap();
    let header = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(0, 0).unwrap().clone();
    let styles = |c: &Cell| c.text.paras.iter().map(|p| p.style.clone()).collect::<Vec<_>>();
    let before = styles(&header(&s));
    assert!(before.iter().all(|p| p == "Heading"), "the header region gives its paragraphs Heading: {before:?}");

    s.execute("style.cell.delete", &json!({"name": "Head", "preserveFormatting": false})).unwrap();
    assert_eq!(styles(&header(&s)), before, "stripping the region style keeps the cell's paragraph style");
}

#[test]
fn deleting_a_region_cell_style_without_preserve_formatting_gives_its_cells_the_body_style() {
    let (mut s, sid, table) = table_session();
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "insets": 6})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Left", "insets": 12})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body", "leftColumn": "Left"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    // One left column cell holds the style from its region, the other also applied it itself.
    s.execute("style.cell.apply", &json!({"name": "Left", "table": table, "row": 1, "col": 0})).unwrap();

    s.execute("style.cell.delete", &json!({"name": "Left", "preserveFormatting": false})).unwrap();
    let t = &s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table];
    for r in 0..2 {
        let cell = t.cell(r, 0).unwrap();
        assert_eq!((cell.style.as_str(), cell.style_direct, cell.fill.as_str(), cell.insets), ("Body", false, "[Black]", [6.0; 4]), "row {r}");
    }
}

#[test]
fn a_region_style_takes_over_a_stripped_cell_without_its_edge_priority_or_half_its_hand_set_fill() {
    let (mut s, sid, table) = table_session();
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Paper]", "tint": 0.25})).unwrap();
    let left = json!({"name": "Left", "fill": "[Black]", "tint": 0.75, "stroke": {"weight": 2, "color": "[Black]"}});
    s.execute("style.cell.create", &left).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body", "leftColumn": "Left"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    // Edges changed by hand and set back to the style's stroke keep a drawing priority.
    for color in ["[Paper]", "[Black]"] {
        s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "stroke": {"weight": 2, "color": color, "edges": ["all"]}})).unwrap();
    }
    s.execute("table.setCell", &json!({"table": table, "row": 1, "col": 0, "tint": 0.5})).unwrap();
    let cell = |s: &Session, r: usize| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(r, 0).unwrap().clone();
    let blank = Cell::default();
    assert_ne!(cell(&s, 0).stroke_priorities, blank.stroke_priorities);
    let hand = cell(&s, 1);

    s.execute("style.cell.delete", &json!({"name": "Left", "preserveFormatting": false})).unwrap();
    let stripped = cell(&s, 0);
    assert_eq!((stripped.style.as_str(), stripped.strokes), ("Body", blank.strokes));
    assert_eq!(stripped.stroke_priorities, blank.stroke_priorities, "a stripped edge must not outrank the table's stroke pattern");
    let kept = cell(&s, 1);
    assert_eq!((kept.fill, kept.fill_tint), (hand.fill, hand.fill_tint), "the hand-set fill stays whole");
}

#[test]
fn a_tint_within_the_tolerance_of_the_deleted_styles_is_not_a_hand_set_fill() {
    let (mut s, sid, table) = table_session();
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Paper]", "tint": 0.25})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Left", "fill": "[Black]", "tint": 0.75})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body", "leftColumn": "Left"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    // A tint a hair off the style's, as a number typed in can be.
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "tint": 0.7500001})).unwrap();

    s.execute("style.cell.delete", &json!({"name": "Left", "preserveFormatting": false})).unwrap();
    let cell = s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(0, 0).unwrap().clone();
    assert_eq!((cell.style.as_str(), cell.fill.as_str(), cell.fill_tint), ("Body", "[Paper]", 0.25));
}
