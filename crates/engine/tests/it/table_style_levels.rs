//! Table style levels: style edits keep cell overrides and directly applied cell styles.

use designcraft_doc::{AltFillsAttrs, Cell, StoryId, TableStyle};
use designcraft_engine::Session;
use serde_json::json;

const CYAN: &str = "C=100 M=0 Y=0 K=0";

/// A new document with a `rows` × 2 table at the start of a text frame; the session, the story
/// and the table.
fn with_table(rows: u64) -> (Session, u64, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = made["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": rows, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    (s, sid, table)
}

fn cell(s: &Session, sid: u64, table: u64, r: usize, c: usize) -> Cell {
    s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].cell(r, c).unwrap().clone()
}

/// The core precedence rule through the command users meet: a value set on the cell beats its
/// style, and what the cell does not override follows an edit of the style.
#[test]
fn a_style_edit_keeps_cell_overrides_and_passes_on_the_rest() {
    let (mut s, sid, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]", "insets": 6})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "table": table})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "fill": "[Paper]"})).unwrap();
    let before = cell(&s, sid, table, 0, 0);

    s.execute("style.cell.edit", &json!({"name": "Shaded", "fill": CYAN, "insets": 9})).unwrap();
    let (own, other) = (cell(&s, sid, table, 0, 0), cell(&s, sid, table, 1, 1));
    assert_eq!(own.fill, "[Paper]", "the cell keeps its own fill");
    assert_eq!(other.fill, CYAN, "a cell without an override takes the new fill");
    assert_ne!(own.insets, before.insets, "the insets were not overridden and follow the edit");
    assert_eq!(own.insets, other.insets);
}

/// A value the cell sets on one part of an edge keeps only that part: an edit of the style's
/// edge colour still reaches a cell whose edge weight is its own.
#[test]
fn a_style_edit_moves_the_parts_of_an_edge_the_cell_leaves_to_it() {
    let (mut s, sid, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Ruled", "stroke": {"weight": 1, "color": "[Black]"}})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Ruled", "table": table})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "stroke": {"weight": 3, "edges": "top"}})).unwrap();
    let before = cell(&s, sid, table, 0, 0).strokes[0].clone();

    s.execute("style.cell.edit", &json!({"name": "Ruled", "stroke": {"weight": 1, "color": CYAN}})).unwrap();
    let top = cell(&s, sid, table, 0, 0).strokes[0].clone();
    assert_eq!(top.color, CYAN, "the colour the cell leaves to the style follows the edit");
    assert_eq!(top.weight, before.weight, "the weight the cell set stays");
}

/// A cell style applied to a cell directly sits above the region styles of the table style, so
/// an edit of the table's body region leaves it, while the body cells follow the new region.
#[test]
fn a_table_style_edit_keeps_a_directly_applied_cell_style() {
    let (mut s, sid, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Paper]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Wide Body", "fill": CYAN})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Note", "fill": "[Black]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Note", "table": table, "row": 0, "col": 0})).unwrap();

    s.execute("style.table.edit", &json!({"name": "Data", "body": "Wide Body"})).unwrap();
    let (direct, body) = (cell(&s, sid, table, 0, 0), cell(&s, sid, table, 1, 1));
    assert_eq!((direct.style.as_str(), direct.fill.as_str()), ("Note", "[Black]"), "the direct style stays");
    assert_eq!((body.style.as_str(), body.fill.as_str()), ("Wide Body", CYAN), "region cells follow the region");
}

/// Merging keeps a covered cell's formatting for an unmerge to show, so a style edit reaches the
/// covered cell too and the unmerged cell shows the edited value.
#[test]
fn a_style_edit_reaches_cells_a_merge_covers() {
    let (mut s, sid, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Paper]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    s.execute("table.merge", &json!({"table": table, "rows": [1, 1], "cols": [0, 1]})).unwrap();
    let before = cell(&s, sid, table, 1, 1);

    s.execute("style.cell.edit", &json!({"name": "Body", "fill": CYAN})).unwrap();
    s.execute("table.unmerge", &json!({"table": table, "row": 1, "col": 0})).unwrap();
    let (owner, uncovered) = (cell(&s, sid, table, 1, 0), cell(&s, sid, table, 1, 1));
    assert_ne!(uncovered.fill, before.fill, "the uncovered cell follows the edit");
    assert_eq!(uncovered.fill, owner.fill, "and matches the cell that covered it");
}

/// A table style that sets only part of the row fill pattern leaves the rest to the table: a
/// count the table set itself survives an edit of a region cell style and of another table option.
#[test]
fn fill_settings_a_table_style_leaves_open_survive_style_edits() {
    let (mut s, sid, table) = with_table(4);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Paper]"})).unwrap();
    s.edit(|d, _| {
        let row_fills = AltFillsAttrs { first_color: Some(CYAN.into()), next_color: Some("[Paper]".into()), ..Default::default() };
        d.styles_mut().table.push(TableStyle { name: "Banded".into(), body: Some("Body".into()), row_fills, ..Default::default() });
        Ok(())
    })
    .unwrap();
    s.execute("style.table.apply", &json!({"name": "Banded", "table": table})).unwrap();
    let count = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].options.alt_rows.as_ref().map(|f| f.first);
    let applied = count(&s).expect("the style's colours turn row fills on");
    s.execute("table.options", &json!({"table": table, "altRows": {"first": applied + 2, "firstColor": CYAN, "nextColor": "[Paper]"}})).unwrap();
    let own = count(&s);
    assert_ne!(own, Some(applied));

    s.execute("style.cell.edit", &json!({"name": "Body", "fill": CYAN})).unwrap();
    assert_eq!(count(&s), own, "a region cell style edit leaves the table's own count");
    s.execute("style.table.edit", &json!({"name": "Banded", "spaceBefore": 6})).unwrap();
    assert_eq!(count(&s), own, "so does an edit of another option of the table style");
}

/// Row fills the table turned off itself stay off when its style is applied again or edited:
/// the parts of the style's pattern the table never overrode do not bring a pattern back.
#[test]
fn fills_a_table_turned_off_stay_off_through_style_applies_and_edits() {
    let (mut s, sid, table) = with_table(4);
    s.edit(|d, _| {
        let row_fills = AltFillsAttrs::from_fills(&designcraft_doc::AltFills { first: 2, first_color: CYAN.into(), ..Default::default() });
        d.styles_mut().table.push(TableStyle { name: "Banded".into(), row_fills, ..Default::default() });
        Ok(())
    })
    .unwrap();
    s.execute("style.table.apply", &json!({"name": "Banded", "table": table})).unwrap();
    let fills = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].options.alt_rows.clone();
    assert!(fills(&s).is_some(), "the style turns row fills on");
    s.execute("table.options", &json!({"table": table, "altRows": null})).unwrap();

    s.execute("style.table.apply", &json!({"name": "Banded", "table": table})).unwrap();
    assert_eq!(fills(&s), None, "applying the style again keeps the table's own fills off");
    s.execute("style.table.edit", &json!({"name": "Banded", "spaceBefore": 6})).unwrap();
    assert_eq!(fills(&s), None, "so does an edit of another option of the style");
}

/// A table's own pattern whose first run is empty paints every row in its second run, also under
/// a style whose pattern is off: applying that style again keeps the painted rows.
#[test]
fn a_tables_own_second_run_survives_a_style_whose_fills_are_off() {
    let (mut s, sid, table) = with_table(4);
    s.edit(|d, _| {
        let row_fills = AltFillsAttrs::from_fills(&designcraft_doc::AltFills { first: 0, next: 0, ..Default::default() });
        d.styles_mut().table.push(TableStyle { name: "Plain".into(), row_fills, ..Default::default() });
        Ok(())
    })
    .unwrap();
    s.execute("style.table.apply", &json!({"name": "Plain", "table": table})).unwrap();
    s.execute("table.options", &json!({"table": table, "altRows": {"first": 0, "next": 1, "nextColor": "[Black]"}})).unwrap();
    let fills = |s: &Session| s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].options.alt_rows.clone();
    let own = fills(&s);
    assert!(own.as_ref().is_some_and(|f| f.fill_for(0, 4).is_some()), "the table's own pattern paints its rows");

    s.execute("style.table.apply", &json!({"name": "Plain", "table": table})).unwrap();
    assert_eq!(fills(&s), own, "applying the style again keeps the table's own pattern");
}

/// A cell's own colour on an edge keeps drawing over the table border when a style apply resets
/// the edge's other fields, also when the colour is the one a new cell has.
#[test]
fn an_edge_colour_of_the_cells_own_keeps_its_precedence_through_a_style_apply() {
    let (mut s, sid, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Ruled", "stroke": {"weight": 2, "color": "[Paper]"}})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Ruled", "table": table})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "stroke": {"color": "[Black]", "edges": "top"}})).unwrap();
    assert!(cell(&s, sid, table, 0, 0).border_overrides[0]);

    s.execute("style.cell.apply", &json!({"name": "[None]", "table": table})).unwrap();
    let own = cell(&s, sid, table, 0, 0);
    assert_eq!(own.strokes[0].color, "[Black]", "the colour the cell set stays");
    assert!(own.border_overrides[0], "and still draws over the table border");
    assert!(!cell(&s, sid, table, 1, 1).border_overrides[0], "an edge without own values goes back to the table border");
}

/// Counts a table set itself stay through a style edit also when its pattern paints like the
/// style's (every row one colour, reached with other counts): the new colour reaches the table,
/// its own counts stay.
#[test]
fn a_tables_own_counts_survive_a_style_edit_when_the_patterns_look_the_same() {
    let (mut s, sid, table) = with_table(6);
    let pattern = |first: u32, next_color: &str| json!({"first": first, "next": first, "firstColor": "[Black]", "nextColor": next_color, "firstTint": 1, "nextTint": 1});
    s.execute("style.table.create", &json!({"name": "Banded", "altRows": pattern(1, "[Black]")})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Banded", "table": table})).unwrap();
    s.execute("table.options", &json!({"table": table, "altRows": pattern(2, "[Black]")})).unwrap();

    s.execute("style.table.edit", &json!({"name": "Banded", "altRows": pattern(1, "[Paper]")})).unwrap();
    let fills = s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].options.alt_rows.clone().expect("the table keeps row fills");
    assert_eq!((fills.first, fills.next), (2, 2), "the table's own counts stay");
    assert_eq!(fills.next_color, "[Paper]", "the style's new colour reaches the table");
}
