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

/// The region style a cell takes from its table style follows the cell's position: a command that
/// moves a cell into another region (row conversion, header count, a column inserted in front of a
/// column region) gives it the new region's style, and later edits of that style reach it. A cell
/// style applied to a cell directly stays through the move.
/// How the subject cell, (2, 0) in a body row of a `Full` table, got its style.
#[derive(Clone, Copy, Debug)]
enum Source {
    /// `style.cell.apply` of the style its region gives it (Side).
    ApplyEqual,
    /// `style.cell.apply` of another style (Head).
    ApplyOther,
    /// Nothing: its region gives it its style.
    RegionOnly,
    /// `edit.paste` of the header cell (0, 0) over it.
    PastedHeaderCell,
    /// `table.pasteAfter` of the header row after row 1.
    PasteAfterHeaderRow,
    /// `table.dropCells {copy}` of the header row onto row 1.
    TrackCopy,
}

/// What moves the subject to other region styles: commands, as (id, params) with `T` for the
/// table id, and where the subject is afterwards.
#[derive(Clone, Copy, Debug)]
enum Change {
    ToHeader,
    ToHeaderAndBack,
    HeaderCountDown,
    InsertColumnLeft,
    RightToLeft,
}

impl Change {
    fn commands(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Change::ToHeader => &[("table.convertRowsToHeader", r#"{"rows": [1, 2]}"#)],
            Change::ToHeaderAndBack => &[("table.convertRowsToHeader", r#"{"rows": [1, 2]}"#), ("table.convertRowsToBody", r#"{"rows": [1, 2]}"#)],
            // A header count that grows adds new rows; one that drops turns header rows into body rows.
            Change::HeaderCountDown => &[("table.convertRowsToHeader", r#"{"rows": [1, 2]}"#), ("table.options", r#"{"headerRows": 1}"#)],
            Change::InsertColumnLeft => &[("table.insertColumn", r#"{"where": "left", "row": 0, "col": 0}"#)],
            Change::RightToLeft => &[("table.options", r#"{"direction": "rightToLeft"}"#)],
        }
    }

    fn subject_after(self) -> (usize, usize) {
        if matches!(self, Change::InsertColumnLeft) { (2, 1) } else { (2, 0) }
    }
}

/// The rule: whether a cell's style is direct is stored, and only a cell style apply makes it
/// direct. A direct style stays through every region change; any other cell takes the winning
/// region style of where it ends, with that style's values, and an edit of that region style
/// reaches it. Undo and Redo of the change give back the cell as it was before and after.
#[test]
fn a_cell_style_is_direct_only_when_applied_through_every_region_change() {
    let sources =
        [Source::ApplyEqual, Source::ApplyOther, Source::RegionOnly, Source::PastedHeaderCell, Source::PasteAfterHeaderRow, Source::TrackCopy];
    let changes = [Change::ToHeader, Change::ToHeaderAndBack, Change::HeaderCountDown, Change::InsertColumnLeft, Change::RightToLeft];
    let look = |name: &str| match name {
        "Body" => ("[Black]", 6.0),
        "Head" => ("[Paper]", 9.0),
        "Side" => (CYAN, 3.0),
        other => panic!("no style {other}"),
    };
    for source in sources {
        for change in changes {
            let name = format!("{source:?} × {change:?}");
            let (mut s, sid, table) = with_table(5);
            s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "insets": 6})).unwrap();
            s.execute("style.cell.create", &json!({"name": "Head", "fill": "[Paper]", "insets": 9})).unwrap();
            s.execute("style.cell.create", &json!({"name": "Side", "fill": CYAN, "insets": 3})).unwrap();
            s.execute("style.table.create", &json!({"name": "Full", "body": "Body", "header": "Head", "leftColumn": "Side"})).unwrap();
            s.execute("table.options", &json!({"table": table, "headerRows": 1})).unwrap();
            s.execute("style.table.apply", &json!({"name": "Full", "table": table})).unwrap();
            let select = |s: &mut Session, rows: [usize; 2], cols: [usize; 2]| {
                s.execute("table.select", &json!({"story": sid, "table": table, "rows": rows, "cols": cols})).unwrap();
            };
            let direct = match source {
                Source::ApplyEqual => Some("Side"),
                Source::ApplyOther => Some("Head"),
                _ => None,
            };
            match source {
                Source::ApplyEqual | Source::ApplyOther => {
                    s.execute("style.cell.apply", &json!({"name": direct, "table": table, "row": 2, "col": 0})).unwrap();
                }
                Source::RegionOnly => {}
                Source::PastedHeaderCell => {
                    select(&mut s, [0, 0], [0, 0]);
                    s.execute("edit.copy", &json!({})).unwrap();
                    select(&mut s, [2, 2], [0, 0]);
                    s.execute("edit.paste", &json!({})).unwrap();
                }
                Source::PasteAfterHeaderRow => {
                    select(&mut s, [0, 0], [0, 1]);
                    s.execute("edit.copy", &json!({})).unwrap();
                    select(&mut s, [1, 1], [0, 1]);
                    s.execute("table.pasteAfter", &json!({})).unwrap();
                }
                Source::TrackCopy => {
                    let layout = s.execute("table.layout", &json!({"story": sid, "table": table})).unwrap();
                    let frame = layout["cells"][0]["frame"].clone();
                    let centre = |r: u64| {
                        let cell = layout["cells"].as_array().unwrap().iter().find(|c| c["row"] == r && c["col"] == 0).unwrap();
                        let at = |i: usize| cell["rect"][i].as_f64().unwrap();
                        [at(0) + at(2) / 2.0, at(1) + at(3) / 2.0]
                    };
                    select(&mut s, [0, 0], [0, 1]);
                    let copied = s.execute("table.dropCells", &json!({"frame": frame, "from": centre(0), "to": centre(1), "copy": true})).unwrap();
                    assert_eq!((copied["copied"].as_u64(), copied["to"].as_u64()), (Some(1), Some(2)), "{name}: the header row's copy is row 2");
                }
            }
            let state = |s: &mut Session, (r, c): (usize, usize)| {
                let found = s.execute("table.styleOverrides", &json!({"table": table, "row": r, "col": c})).unwrap();
                let region = found["cells"]["region"].as_str().unwrap().to_string();
                (region, cell(s, sid, table, r, c))
            };
            let (region_before, before) = state(&mut s, (2, 0));
            assert_eq!(before.style_direct, direct.is_some(), "{name}: only an apply makes the style direct");

            let commands = change.commands();
            for (id, p) in commands {
                let mut p: serde_json::Value = serde_json::from_str(p).unwrap();
                p["table"] = json!(table);
                s.execute(id, &p).unwrap();
            }
            let at = change.subject_after();
            let (region, after) = state(&mut s, at);
            if !matches!(change, Change::ToHeaderAndBack | Change::HeaderCountDown) {
                assert_ne!(region, region_before, "{name}: the change moves the cell to other region styles");
            }
            let style = direct.unwrap_or(&region);
            assert_eq!((after.style.as_str(), after.style_direct), (style, direct.is_some()), "{name}: style and whether it is direct");
            let (fill, insets) = look(style);
            assert_eq!((after.fill.as_str(), after.insets), (fill, [insets; 4]), "{name}: the cell has its style's values");

            for _ in commands {
                s.execute("edit.undo", &json!({})).unwrap();
            }
            assert_eq!(cell(&s, sid, table, 2, 0), before, "{name}: undo gives the cell back");
            for _ in commands {
                s.execute("edit.redo", &json!({})).unwrap();
            }
            assert_eq!(cell(&s, sid, table, at.0, at.1), after, "{name}: redo makes the change again");

            s.execute("style.cell.edit", &json!({"name": region, "insets": 15})).unwrap();
            let reached = cell(&s, sid, table, at.0, at.1).insets == [15.0; 4];
            assert_eq!(reached, style == region, "{name}: an edit of the region style reaches the cell only when the region gives its style");
        }
    }
}

/// A file written before cells said whether their style is direct reads with it inferred from the
/// names: a style other than the winning region style is direct; the region's own name, or none,
/// is not. A flag the file carries stays, and saving writes it.
#[test]
fn a_file_without_direct_flags_reads_with_them_inferred() {
    let (mut s, sid, table) = with_table(3);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Head", "fill": "[Paper]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body", "header": "Head"})).unwrap();
    s.execute("table.options", &json!({"table": table, "headerRows": 1})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    // (cell, style, flag as written): a direct style the old file tells only by its name, the
    // region's name, no name (as IDML import leaves region cells), and a flag the file carries.
    let written = [((1, 0), "Head", false), ((2, 0), "Body", false), ((2, 1), "", false), ((1, 1), "Body", true), ((0, 0), "Head", false)];
    s.edit(|d, _| {
        let story = d.story_mut(StoryId(sid)).unwrap();
        let t = std::sync::Arc::make_mut(story.tables.get_mut(&table).unwrap());
        for ((r, c), style, direct) in written {
            let cell = t.cell_mut(r, c).unwrap();
            (cell.style, cell.style_direct) = (style.to_string(), direct);
        }
        Ok(())
    })
    .unwrap();
    let back = designcraft_format::load(&designcraft_format::save(&s.doc().unwrap().doc).unwrap()).unwrap();
    let t = &back.story(StoryId(sid)).unwrap().tables[&table];
    let read: Vec<bool> = written.iter().map(|&((r, c), _, _)| t.cell(r, c).unwrap().style_direct).collect();
    assert_eq!(read, [true, false, false, true, false]);
    let again = designcraft_format::load(&designcraft_format::save(&back).unwrap()).unwrap();
    assert_eq!(again.story(StoryId(sid)).unwrap().tables[&table], *t, "a second save and read changes nothing");
}

/// Applying the style a cell or table already has changes nothing, so it makes no undo step: one
/// Undo after a repeated apply takes back the first apply.
#[test]
fn reapplying_the_same_style_makes_no_undo_step() {
    let (mut s, sid, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(StoryId(sid)).unwrap().tables[&table].style, "", "one undo takes back the table style");

    s.execute("style.cell.create", &json!({"name": "Note", "fill": "[Paper]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Note", "table": table, "row": 0, "col": 0})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Note", "table": table, "row": 0, "col": 0})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_ne!(cell(&s, sid, table, 0, 0).style, "Note", "one undo takes back the cell style");
}

/// Apply and Break Link on a merged cell reach the cells it covers, as style edits do, so an
/// unmerge shows the covered cells like the owner.
#[test]
fn cell_style_commands_reach_the_cells_a_merge_covers() {
    let (mut s, sid, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Note", "fill": "[Paper]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Body", "table": table})).unwrap();
    s.execute("table.merge", &json!({"table": table, "rows": [1, 1], "cols": [0, 1]})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Note", "table": table, "row": 1, "col": 0})).unwrap();
    s.execute("style.cell.breakLink", &json!({"table": table, "row": 1, "col": 0})).unwrap();
    s.execute("table.unmerge", &json!({"table": table, "row": 1, "col": 0})).unwrap();
    let (owner, uncovered) = (cell(&s, sid, table, 1, 0), cell(&s, sid, table, 1, 1));
    assert_eq!(uncovered.fill, owner.fill, "the covered cell took the applied style's look");
    assert_eq!(owner.fill, "[Paper]");
    assert!(uncovered.unlinked && owner.unlinked, "and its link was broken with the owner's");
}

/// `table.get` tells a cell whose link to its styles is broken from a cell without a style.
#[test]
fn table_get_reports_unlinked_cells() {
    let (mut s, _, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Body", "table": table, "row": 0, "col": 0})).unwrap();
    s.execute("style.cell.breakLink", &json!({"table": table, "row": 0, "col": 0})).unwrap();
    let cells = s.execute("table.get", &json!({"table": table})).unwrap()["cells"].clone();
    let at = |r: u64, c: u64| cells.as_array().unwrap().iter().find(|x| x["row"] == r && x["col"] == c).unwrap().clone();
    assert_eq!(at(0, 0)["unlinked"], json!(true));
    assert_eq!(at(1, 1)["unlinked"], serde_json::Value::Null, "a cell without a style is not unlinked");
}
