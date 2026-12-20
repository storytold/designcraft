//! Applying a table or cell style: which local formatting and directly applied cell styles stay.

use designcraft_doc::{Cell, StoryId};
use designcraft_engine::Session;
use serde_json::json;

#[test]
fn apply_variants_keep_or_clear_overrides_and_cell_styles() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = StoryId(made["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let cell = |s: &Session, r: usize, c: usize| -> Cell { s.doc().unwrap().doc.story(sid).unwrap().tables[&table].cell(r, c).unwrap().clone() };
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Roomy", "fill": "[Black]", "insets": 9})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "table": table})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "fill": "[Paper]"})).unwrap();

    // A plain apply keeps the cell's own fill, even where the new style defines a fill, and passes
    // on what the cell does not override.
    s.execute("style.cell.apply", &json!({"name": "Roomy", "table": table})).unwrap();
    let (local, other) = (cell(&s, 0, 0), cell(&s, 1, 1));
    assert_ne!(local.fill, other.fill, "the override is kept");
    assert_eq!(local.insets, other.insets, "the new style's insets reach the overridden cell");

    s.execute("style.cell.apply", &json!({"name": "Roomy", "table": table, "clearOverrides": true})).unwrap();
    assert_eq!(cell(&s, 0, 0).fill, cell(&s, 1, 1).fill, "clearOverrides drops the cell's own fill");

    // A table style keeps directly applied cell styles unless asked to clear them.
    s.execute("style.table.create", &json!({"name": "Grid", "body": "Shaded"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Grid", "table": table})).unwrap();
    let roomy = cell(&s, 0, 0);
    assert_eq!(roomy.style, "Roomy", "a plain table style apply keeps the direct cell style");
    s.execute("style.table.apply", &json!({"name": "Grid", "table": table, "clearCellStyles": true})).unwrap();
    let body = cell(&s, 0, 0);
    assert_eq!(body.style, "Shaded", "the body region style replaces the direct style");
    assert_ne!(body.insets, roomy.insets, "the dropped direct style's insets no longer apply");
}

#[test]
fn a_table_option_is_an_override_only_where_the_table_style_sets_it() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = StoryId(made["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let options = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().tables[&table].options.clone();
    let overrides = |s: &mut Session| s.execute("table.styleOverrides", &json!({"table": table})).unwrap()["table"]["overrides"].clone();
    s.execute("style.table.create", &json!({"name": "Spaced", "spaceBefore": 6})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Spaced", "table": table})).unwrap();
    let styled = options(&s);
    s.execute("table.options", &json!({"table": table, "spaceBefore": 20, "spaceAfter": 20})).unwrap();

    // Space Before is the style's, so the table's own value is an override; Space After is left
    // open by the style, so the table's value is its own and not an override.
    assert_eq!(overrides(&mut s), json!(["spaceBefore"]));
    s.execute("style.table.apply", &json!({"name": "Spaced", "table": table})).unwrap();
    assert_eq!(options(&s).space_before, 20.0, "a plain apply keeps the override");
    s.execute("style.table.apply", &json!({"name": "Spaced", "table": table, "clearOverrides": true})).unwrap();
    let cleared = options(&s);
    assert_eq!(cleared.space_before, styled.space_before, "clearOverrides gives back the style's value");
    assert_eq!(cleared.space_after, 20.0, "an option the style leaves open stays");
    assert_eq!(overrides(&mut s), json!([]));
}

#[test]
fn own_formatting_on_an_unstyled_cell_or_table_survives_a_plain_apply() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = StoryId(made["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let cell = |s: &Session, r: usize, c: usize| -> Cell { s.doc().unwrap().doc.story(sid).unwrap().tables[&table].cell(r, c).unwrap().clone() };
    let space_after = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().tables[&table].options.space_after;

    // No style defined these values before, yet they are the cell's and the table's own.
    s.execute("style.cell.create", &json!({"name": "Roomy", "insets": 9})).unwrap();
    s.execute("table.setCell", &json!({"table": table, "row": 0, "col": 0, "insets": 3})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Roomy", "table": table})).unwrap();
    assert_ne!(cell(&s, 0, 0).insets, cell(&s, 1, 1).insets, "a plain apply keeps the cell's own insets");
    s.execute("style.cell.apply", &json!({"name": "Roomy", "table": table, "clearOverrides": true})).unwrap();
    assert_eq!(cell(&s, 0, 0).insets, cell(&s, 1, 1).insets, "clearOverrides gives the cell the style's insets");

    s.execute("table.options", &json!({"table": table, "spaceAfter": 20})).unwrap();
    let own = space_after(&s);
    s.execute("style.table.create", &json!({"name": "Airy", "spaceAfter": 6})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Airy", "table": table})).unwrap();
    assert_eq!(space_after(&s), own, "a plain apply keeps the table's own Space After");
    s.execute("style.table.apply", &json!({"name": "Airy", "table": table, "clearOverrides": true})).unwrap();
    assert_ne!(space_after(&s), own, "clearOverrides gives the table the style's Space After");
}
