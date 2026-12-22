//! Table style levels: style edits keep cell overrides and directly applied cell styles.

use std::sync::Arc;

use designcraft_doc::{AltFillsAttrs, Cell, CellAttr, CellChain, Document, Story, StoryId, Table, TableOptions, TableStyle};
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

/// How a table comes to where the test reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Landing {
    /// The whole table, pasted at a caret in another document.
    Caret,
    /// The same with no caret: the paste makes a frame.
    NoCaret,
    /// Its text frame, pasted as an object.
    Object,
    /// The same into a document without the styles, which come along.
    ObjectWithStyles,
    /// Its text frame, kept in a library and placed.
    Library,
    /// File › Place of the document.
    PlacedDocument,
    /// Its page, copied from the other document.
    Page,
    /// Nested in a cell that is pasted over a cell.
    InPastedCell,
    /// Nested in a cell of a row that Paste After inserts.
    InPastedRow,
    /// In the story of a text frame anchored in pasted text.
    InAnchoredFrame,
    /// In a footnote and in an endnote of pasted text.
    InFootnote,
    InEndnote,
    /// The middle column cut out and pasted as a table in the same document, whose table style has
    /// a left or a right column style.
    CutOutUnderLeft,
    CutOutUnderRight,
    CutOutUnderRightInRightToLeft,
    /// The same, pasted with no caret.
    CutOutNoCaret,
    /// The whole table and its frame, pasted after an edit of the table style and of a cell style.
    AfterStyleEdit,
    ObjectAfterStyleEdit,
    /// Its text frame, by Paste in Place, pasted at a caret, and placed from a snippet.
    InPlace,
    ObjectAtCaret,
    Snippet,
    /// Nested in a cell of a row that Paste Before inserts.
    InRowPastedBefore,
}

const MAGENTA: &str = "C=0 M=100 Y=0 K=0";
const YELLOW: &str = "C=0 M=0 Y=100 K=0";
const RED: &str = "C=15 M=100 Y=100 K=0";

const HIDDEN: &str = "Unnamed";

/// Gives the document an unnamed swatch, as a pasted colour makes, of colour `rgb`.
fn hidden_swatch(s: &mut Session, rgb: [u8; 3]) {
    use designcraft_doc::color::{Color, ColorType, Swatch, SwatchValue};
    let [r, g, b] = rgb.map(|v| f32::from(v) / 255.0);
    s.edit(|d, _| {
        let value = SwatchValue::Color { color: Color::rgb(r, g, b), color_type: ColorType::Process };
        d.swatches.push(Swatch { name: HIDDEN.into(), value, locked: false, named: false, hidden: true });
        Ok(())
    })
    .unwrap();
}

impl Landing {
    const ALL: [Landing; 18] = [
        Landing::Caret,
        Landing::NoCaret,
        Landing::Object,
        Landing::ObjectWithStyles,
        Landing::Library,
        Landing::PlacedDocument,
        Landing::Page,
        Landing::InPastedCell,
        Landing::InPastedRow,
        Landing::InAnchoredFrame,
        Landing::InFootnote,
        Landing::InEndnote,
        Landing::CutOutUnderLeft,
        Landing::CutOutUnderRight,
        Landing::CutOutUnderRightInRightToLeft,
        Landing::CutOutNoCaret,
        Landing::AfterStyleEdit,
        Landing::ObjectAfterStyleEdit,
    ];

    /// The ways a table can bring its styles into another document.
    const BRINGING_STYLES: [Landing; 14] = [
        Landing::Caret,
        Landing::NoCaret,
        Landing::Object,
        Landing::InPlace,
        Landing::ObjectAtCaret,
        Landing::Snippet,
        Landing::Library,
        Landing::PlacedDocument,
        Landing::Page,
        Landing::InPastedCell,
        Landing::InPastedRow,
        Landing::InRowPastedBefore,
        Landing::InAnchoredFrame,
        Landing::InFootnote,
    ];

    fn is_cut_out(self) -> bool {
        use Landing::{CutOutNoCaret, CutOutUnderLeft, CutOutUnderRight, CutOutUnderRightInRightToLeft};
        matches!(self, CutOutUnderLeft | CutOutUnderRight | CutOutUnderRightInRightToLeft | CutOutNoCaret)
    }

    /// The session with the table where it landed, by one undo step, and the document before that
    /// step.
    fn run(self) -> (Session, Arc<Document>) {
        self.run_into(None)
    }

    /// [`Self::run`] into the document `there` when given. The table then also has a cell on the
    /// direct style "Root".
    fn run_into(self, there: Option<Document>) -> (Session, Arc<Document>) {
        let mut s = Session::new();
        let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{self:?}: {id} {p}: {e}"));
        let new_frame = |s: &mut Session, rect: [u32; 4]| {
            let made = run(s, "frame.create", json!({"rect": rect, "content": "text", "text": "AB"}));
            (made["id"].as_u64().unwrap(), made["story"].as_u64().unwrap())
        };
        let caret = |s: &mut Session, sid: u64, at: usize| run(s, "text.select", json!({"story": sid, "anchor": at, "focus": at}));
        let cells = |s: &mut Session, sid: u64, table: u64, rows: [usize; 2], cols: [usize; 2]| {
            run(s, "table.select", json!({"story": sid, "table": table, "rows": rows, "cols": cols}))
        };
        let style = |s: &mut Session, name: &str, fill: &str, insets: u32| {
            run(s, "style.cell.create", json!({"name": name, "fill": fill, "insets": insets}));
        };

        // The table: a header row and four body rows, a direct style, a fill of a cell's own, and
        // a merge in the middle column. The body fill is an unnamed swatch, whose name the other
        // document gives another colour.
        run(&mut s, "file.new", json!({}));
        hidden_swatch(&mut s, [255, 0, 0]);
        let (frame, sid) = new_frame(&mut s, [72, 72, 500, 400]);
        caret(&mut s, sid, 1);
        let table = run(&mut s, "table.insert", json!({"rows": 5, "cols": 3}))["table"].as_u64().unwrap();
        style(&mut s, "Body", HIDDEN, 6);
        style(&mut s, "Head", "[Paper]", 9);
        style(&mut s, "Side", CYAN, 3);
        style(&mut s, "Note", YELLOW, 12);
        style(&mut s, "Top", MAGENTA, 2);
        let mut data = json!({"name": "Data", "body": "Body", "header": "Head", "spaceBefore": 5, "spaceAfter": 5});
        match self {
            Landing::CutOutUnderLeft => data["leftColumn"] = json!("Side"),
            Landing::CutOutUnderRight | Landing::CutOutUnderRightInRightToLeft | Landing::CutOutNoCaret => data["rightColumn"] = json!("Side"),
            _ => {}
        }
        run(&mut s, "style.table.create", data);
        run(&mut s, "table.options", json!({"table": table, "headerRows": 1}));
        if self == Landing::CutOutUnderRightInRightToLeft {
            run(&mut s, "table.options", json!({"table": table, "direction": "rightToLeft"}));
        }
        run(&mut s, "style.table.apply", json!({"name": "Data", "table": table}));
        run(&mut s, "table.options", json!({"table": table, "spaceAfter": 8}));
        run(&mut s, "style.cell.apply", json!({"name": "Note", "table": table, "row": 1, "col": 1}));
        run(&mut s, "table.setCell", json!({"table": table, "row": 2, "col": 1, "fill": RED}));
        run(&mut s, "table.merge", json!({"table": table, "rows": [3, 4], "cols": [1, 1]}));
        if there.is_some() {
            style(&mut s, "Root", MAGENTA, 15);
            run(&mut s, "style.cell.apply", json!({"name": "Root", "table": table, "row": 2, "col": 2}));
        }

        // What goes round the table, and the copy.
        let whole = |s: &mut Session| cells(s, sid, table, [0, 4], [0, 2]);
        let mut nested_in = (0, 0);
        match self {
            Landing::InPastedCell | Landing::InPastedRow | Landing::InRowPastedBefore => {
                whole(&mut s);
                run(&mut s, "edit.copy", json!({}));
                let (_, outer) = new_frame(&mut s, [72, 420, 500, 700]);
                caret(&mut s, outer, 1);
                let host = run(&mut s, "table.insert", json!({"rows": 2, "cols": 2}))["table"].as_u64().unwrap();
                // The caret is in the new table's first cell.
                run(&mut s, "edit.paste", json!({}));
                nested_in = (outer, host);
            }
            Landing::InAnchoredFrame => {
                let (_, host) = new_frame(&mut s, [72, 420, 500, 700]);
                run(&mut s, "anchored.insert", json!({"ids": [frame], "story": host, "pos": 1}));
                nested_in.0 = host;
            }
            Landing::InFootnote | Landing::InEndnote => {
                let (_, host) = new_frame(&mut s, [72, 420, 500, 700]);
                caret(&mut s, host, 1);
                let note = if self == Landing::InFootnote { "footnote.insert" } else { "endnote.insert" };
                run(&mut s, note, json!({}));
                s.edit(|d, _| {
                    let st = d.story(StoryId(sid)).unwrap();
                    let slice = st.extract(0..st.len());
                    let st = d.story_mut(StoryId(host)).unwrap();
                    let note = st.notes.iter_mut().chain(&mut st.endnotes).next().unwrap();
                    Arc::make_mut(note).text.insert_story(0, &slice);
                    Ok(())
                })
                .unwrap();
                nested_in.0 = host;
            }
            _ => {}
        }
        let text_of = |s: &mut Session, sid: u64| {
            let len = s.doc().unwrap().doc.story(StoryId(sid)).unwrap().len();
            run(s, "text.select", json!({"story": sid, "anchor": 0, "focus": len}))
        };
        let mut file = String::new();
        match self {
            Landing::InPastedCell => cells(&mut s, nested_in.0, nested_in.1, [0, 0], [0, 0]),
            Landing::InPastedRow | Landing::InRowPastedBefore => cells(&mut s, nested_in.0, nested_in.1, [0, 0], [0, 1]),
            Landing::InAnchoredFrame | Landing::InFootnote | Landing::InEndnote => text_of(&mut s, nested_in.0),
            Landing::Object
            | Landing::ObjectWithStyles
            | Landing::ObjectAfterStyleEdit
            | Landing::Library
            | Landing::InPlace
            | Landing::ObjectAtCaret
            | Landing::Snippet => run(&mut s, "selection.set", json!({"ids": [frame]})),
            Landing::PlacedDocument => {
                let bytes = designcraft_format::save(&s.doc().unwrap().doc).unwrap();
                file = designcraft_engine::cmd::base64_encode(&bytes);
                json!({})
            }
            _ if self.is_cut_out() => cells(&mut s, sid, table, [1, 4], [1, 1]),
            _ => whole(&mut s),
        };
        let mut copied = String::new();
        match self {
            Landing::PlacedDocument | Landing::Page => {}
            Landing::Snippet => file = run(&mut s, "snippet.export", json!({}))["base64"].as_str().unwrap().to_string(),
            Landing::Library => {
                run(&mut s, "library.new", json!({}));
                run(&mut s, "library.add", json!({}));
            }
            _ => copied = run(&mut s, "edit.copy", json!({}))["text"].as_str().unwrap_or_default().to_string(),
        }

        // Where it goes: other definitions of the styles, or another document that has them.
        let same_document = self.is_cut_out() || matches!(self, Landing::AfterStyleEdit | Landing::ObjectAfterStyleEdit);
        if matches!(self, Landing::AfterStyleEdit | Landing::ObjectAfterStyleEdit) {
            run(&mut s, "style.table.edit", json!({"name": "Data", "header": "Top", "spaceBefore": 11}));
            run(&mut s, "style.cell.edit", json!({"name": "Body", "fill": "[Paper]", "insets": 7}));
        }
        let own_styles = there.is_none();
        if let Some(there) = there {
            s.add_document(designcraft_engine::DocState::new(there, None));
        } else if !same_document {
            run(&mut s, "file.new", json!({}));
            hidden_swatch(&mut s, [0, 0, 255]);
        }
        if own_styles && !same_document && self != Landing::ObjectWithStyles {
            style(&mut s, "Body", MAGENTA, 7);
            style(&mut s, "Top", YELLOW, 4);
            style(&mut s, "Edge", CYAN, 1);
            style(&mut s, "Note", "[Black]", 13);
            run(
                &mut s,
                "style.table.create",
                json!({"name": "Data", "body": "Body", "header": "Top", "rightColumn": "Edge", "spaceBefore": 11, "spaceAfter": 11}),
            );
        }
        let (_, to) = new_frame(&mut s, [72, 420, 500, 700]);
        let target = matches!(self, Landing::InPastedCell | Landing::InPastedRow | Landing::InRowPastedBefore).then(|| {
            caret(&mut s, to, 1);
            run(&mut s, "table.insert", json!({"rows": 2, "cols": 2}))["table"].as_u64().unwrap()
        });
        match (self, target) {
            (Landing::InPastedCell, Some(target)) => cells(&mut s, to, target, [1, 1], [1, 1]),
            (Landing::InPastedRow | Landing::InRowPastedBefore, Some(target)) => cells(&mut s, to, target, [1, 1], [0, 1]),
            (Landing::NoCaret | Landing::CutOutNoCaret | Landing::Object | Landing::ObjectWithStyles | Landing::ObjectAfterStyleEdit, _) => {
                run(&mut s, "selection.set", json!({"ids": []}))
            }
            _ => caret(&mut s, to, 1),
        };

        let before = s.doc().unwrap().doc.clone();
        match self {
            Landing::Library => run(&mut s, "library.place", json!({"index": 0})),
            Landing::PlacedDocument => run(&mut s, "file.place", json!({"base64": file, "name": "Source.designcraft"})),
            Landing::Page => run(&mut s, "layout.pages.copyFromDocument", json!({"document": 0, "pages": [0]})),
            Landing::InPastedRow => run(&mut s, "table.pasteAfter", json!({})),
            Landing::InRowPastedBefore => run(&mut s, "table.pasteBefore", json!({})),
            Landing::InPlace => run(&mut s, "edit.pasteInPlace", json!({})),
            Landing::Snippet => run(&mut s, "snippet.place", json!({"base64": file})),
            Landing::NoCaret | Landing::CutOutNoCaret => run(&mut s, "edit.paste", json!({"text": copied})),
            _ => run(&mut s, "edit.paste", json!({})),
        };
        (s, before)
    }
}

/// The tables of `d` with a cell in `Note`, nested and noted ones included, by id.
fn noted_tables(d: &Document) -> Vec<Table> {
    fn walk(st: &Story, out: &mut Vec<Table>) {
        for t in st.tables.values() {
            if t.cells.iter().any(|c| c.style == "Note") {
                out.push((**t).clone());
            }
            t.cells.iter().for_each(|c| walk(&c.text, out));
        }
        st.notes.iter().chain(&st.endnotes).for_each(|n| walk(&n.text, out));
    }
    let mut out = Vec::new();
    d.stories.values().for_each(|st| walk(st, &mut out));
    out.sort_by_key(|t| t.id);
    out
}

/// The rule for copied tables: wherever a table lands, its cells and options are on the styles of
/// that place. A cell without a direct style has its winning region style there and that style's
/// values; a direct style stays direct, with the definition it has there; what a cell or the table
/// set itself stays. The file says the same, an edit of a region style reaches the cells it styles,
/// and one Undo takes the whole copy back.
#[test]
fn a_copied_table_takes_the_styles_of_where_it_lands() {
    let mut failed = Vec::new();
    for landing in Landing::ALL {
        if let Err(e) = std::panic::catch_unwind(|| check_landing(landing)) {
            let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
            failed.push(format!("{landing:?}: {}", why.unwrap_or_default()));
        }
    }
    assert!(failed.is_empty(), "{} of {} ways failed:\n{}", failed.len(), Landing::ALL.len(), failed.join("\n"));
}

fn check_landing(landing: Landing) {
    let (mut s, before) = landing.run();
    let after = s.doc().unwrap().doc.clone();
    let there: Vec<u64> = noted_tables(&before).iter().map(|t| t.id).collect();
    let landed = |d: &Document| noted_tables(d).into_iter().find(|t| !there.contains(&t.id)).expect("the landed table");
    let t = landed(&after);
    // The cell with the direct style, and the one with a fill of its own.
    let (direct, own) = if landing.is_cut_out() { ((0, 0), (1, 0)) } else { ((1, 1), (2, 1)) };
    let ts = after.styles.table_style_of(&t);
    let mut regions = std::collections::BTreeSet::new();
    for (r, c) in t.positions() {
        let cell = t.cell(r, c).unwrap();
        let region = ts.region_styles(&t, r, c).pop().unwrap_or_default();
        let (style, is_direct) = if (r, c) == direct { ("Note", true) } else { (region.as_str(), false) };
        assert_eq!((cell.style.as_str(), cell.style_direct), (style, is_direct), "({r}, {c}): style and whether it is direct");
        let own_values = CellChain::of_cell(&after.styles, &t, r, c).overrides(cell);
        assert_eq!(own_values, if (r, c) == own { vec![CellAttr::Fill] } else { vec![] }, "({r}, {c}): values of its own");
        regions.insert(region);
    }
    assert_eq!(t.cell(own.0, own.1).unwrap().fill, RED, "the cell's own fill");
    let expected: &[&str] = match landing {
        Landing::ObjectWithStyles => &["Body", "Head"],
        Landing::AfterStyleEdit | Landing::ObjectAfterStyleEdit => &["Body", "Top"],
        _ if landing.is_cut_out() => &["Side"],
        _ => &["Body", "Edge", "Top"],
    };
    assert_eq!(regions.iter().map(String::as_str).collect::<Vec<_>>(), expected, "the regions the table landed on");
    assert_eq!(Some(t.options.space_before), ts.space_before, "the table option follows the table style here");
    assert_eq!(t.options.space_after, 8.0, "the table's own option stays");

    let reopened = designcraft_format::load(&designcraft_format::save(&after).unwrap()).unwrap();
    assert_eq!(landed(&reopened), t, "the same table after save and open");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc, before, "one Undo takes the copy back");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(landed(&s.doc().unwrap().doc), t, "Redo makes it again");

    for region in &regions {
        s.execute("style.cell.edit", &json!({"name": region, "insets": 15})).unwrap();
    }
    let edited = landed(&s.doc().unwrap().doc);
    for (r, c) in t.positions() {
        let reached = edited.cell(r, c).unwrap().insets == [15.0; 4];
        assert_eq!(reached, (r, c) != direct, "({r}, {c}): an edit of its region style reaches the cell");
    }
}

/// What a document has lost of the styles its table names.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lost {
    /// All but the cell style "Kid", which is based on a lost one.
    AllButKid,
    /// Only the cell style "Root".
    Root,
}

/// A document as opened from a file, with the table styles and cell styles `lost` missing from it,
/// the story and the id of its table. Every style has other values than its namesake in
/// [`Landing::run_into`]. The table has cells of each kind: styled by its regions, one of them on
/// a new cell's values, with a fill of its own, on a direct style, on one whose look equals the
/// region's, on one based on that, unlinked, and merged. A table option of its own has the value
/// a new table has.
fn lost_styles(lost: Lost) -> (Document, u64, u64) {
    let (mut s, sid, table) = with_table(5);
    let mut run = |id: &str, p: serde_json::Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    };
    for (name, fill, insets) in [("Body", CYAN, 7), ("Head", YELLOW, 14), ("Note", RED, 13), ("Root", CYAN, 7)] {
        run("style.cell.create", json!({"name": name, "fill": fill, "insets": insets}));
    }
    run("style.cell.create", json!({"name": "Kid", "basedOn": "Root", "fill": "[Black]"}));
    run("style.table.create", json!({"name": "Data", "body": "Body", "header": "Head", "spaceBefore": 11, "spaceAfter": 11}));
    run("table.options", json!({"table": table, "headerRows": 1}));
    run("style.table.apply", json!({"name": "Data", "table": table}));
    run("table.options", json!({"table": table, "spaceAfter": TableOptions::default().space_after}));
    let new = Cell::default();
    run("table.setCell", json!({"table": table, "row": 1, "col": 1, "fill": new.fill, "insets": new.insets[0]}));
    run("table.setCell", json!({"table": table, "row": 2, "col": 0, "fill": MAGENTA}));
    for (row, col, name) in [(2, 1, "Note"), (3, 0, "Root"), (3, 1, "Kid")] {
        run("style.cell.apply", json!({"name": name, "table": table, "row": row, "col": col}));
    }
    run("style.cell.breakLink", json!({"table": table, "row": 0, "col": 1}));
    run("table.merge", json!({"table": table, "rows": [4, 4], "cols": [0, 1]}));
    s.edit(|d, _| {
        let styles = d.styles_mut();
        styles.table.retain(|t| lost == Lost::Root || t.name != "Data");
        styles.cell.retain(|c| if lost == Lost::Root { c.name != "Root" } else { !["Body", "Head", "Note", "Root"].contains(&c.name.as_str()) });
        Ok(())
    })
    .unwrap();
    (designcraft_format::load(&designcraft_format::save(&s.doc().unwrap().doc).unwrap()).unwrap(), sid, table)
}

/// A style that arrives with a copy changes no table that was in the document: where one names the
/// style, every value stays, and what differs from the style is an override. Its region cells take
/// the names of their styles.
#[test]
fn a_style_that_comes_with_a_copy_changes_no_value_of_a_table_already_there() {
    let mut failed = Vec::new();
    for lost in [Lost::AllButKid, Lost::Root] {
        for landing in Landing::BRINGING_STYLES {
            if let Err(e) = std::panic::catch_unwind(|| check_arrival(lost, landing)) {
                let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
                failed.push(format!("{lost:?}, {landing:?}: {}", why.unwrap_or_default()));
            }
        }
    }
    assert!(failed.is_empty(), "{} of {} ways failed:\n{}", failed.len(), 2 * Landing::BRINGING_STYLES.len(), failed.join("\n"));
}

fn check_arrival(lost: Lost, landing: Landing) {
    let (there, sid, table) = lost_styles(lost);
    let was = Arc::clone(&there.stories[&StoryId(sid)]);
    let (mut s, before) = landing.run_into(Some(there));
    let after = s.doc().unwrap().doc.clone();
    let arrived = |name: &str| after.styles.cell.iter().any(|c| c.name == name) && !before.styles.cell.iter().any(|c| c.name == name);
    assert!(arrived("Root") && (lost == Lost::Root || arrived("Body") && arrived("Note")), "the styles arrived");

    let story = &after.stories[&StoryId(sid)];
    let t = &story.tables[&table];
    let ts = after.styles.table_style_of(t);
    // The values: all but the style names of region cells.
    let values = |t: &Table| {
        let mut t = t.clone();
        t.cells.iter_mut().filter(|c| !c.style_direct && !c.unlinked).for_each(|c| c.style.clear());
        t
    };
    let old = values(&was.tables[&table]);
    let new = values(t);
    for (r, c) in t.positions() {
        assert_eq!(new.cell(r, c), old.cell(r, c), "({r}, {c}): the cell stays as it was");
        let cell = t.cell(r, c).unwrap();
        if !cell.style_direct && !cell.unlinked {
            assert_eq!(Some(&cell.style), ts.region_styles(t, r, c).last(), "({r}, {c}): the name of its region's style");
        }
    }
    assert_eq!(new, old, "the table stays as it was");
    assert_eq!(story.rev, was.rev, "nothing linked to the story reads as out of date");

    // What differs from the styles that came is an override.
    let mut overrides = |r: usize, c: usize| {
        let found = s.execute("table.styleOverrides", &json!({"story": sid, "table": table, "row": r, "col": c})).unwrap();
        let names = |of: &str| -> Vec<String> { serde_json::from_value(found[of]["overrides"].clone()).unwrap() };
        (names("table"), names("cells"))
    };
    let differing = match lost {
        Lost::AllButKid => vec![(0, 0), (1, 0), (1, 1), (2, 1), (3, 0), (3, 1)],
        Lost::Root => vec![(3, 0), (3, 1)],
    };
    for (r, c) in differing {
        assert!(overrides(r, c).1.contains(&"insetTop".to_string()), "({r}, {c}): its insets are overrides");
    }
    if lost == Lost::AllButKid {
        let of_table = overrides(1, 0).0;
        assert!(["spaceBefore", "spaceAfter"].iter().all(|o| of_table.contains(&o.to_string())), "the table's options are overrides: {of_table:?}");
    }

    // The copy is on the styles here, with the one fill of its own. It is found by its story, since
    // table ids are unique only within one.
    let mut elsewhere = (*after).clone();
    elsewhere.stories.remove(&StoryId(sid));
    let copy = noted_tables(&elsewhere).pop().expect("the landed table");
    for (r, c) in copy.positions() {
        let own = CellChain::of_cell(&after.styles, &copy, r, c).overrides(copy.cell(r, c).unwrap());
        assert_eq!(own, if (r, c) == (2, 1) { vec![CellAttr::Fill] } else { vec![] }, "({r}, {c}) of the copy: values of its own");
    }

    let reopened = designcraft_format::load(&designcraft_format::save(&after).unwrap()).unwrap();
    assert_eq!(&reopened.stories[&StoryId(sid)].tables[&table], t, "the same table after save and open");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc, before, "one Undo takes the copy back");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(&s.doc().unwrap().doc.stories[&StoryId(sid)].tables[&table], t, "Redo leaves the table the same");
}

/// Cells pasted over cells, and rows inserted with Paste After, from another document: a cell on
/// the values of its region style there has no values of its own here, also when the style's fill
/// is an unnamed swatch that comes in under another name.
#[test]
fn cells_pasted_from_another_document_take_no_values_of_their_own() {
    for row in [false, true] {
        let (mut s, _, table) = with_table(3);
        hidden_swatch(&mut s, [255, 0, 0]);
        s.execute("style.cell.create", &json!({"name": "Body", "fill": HIDDEN, "insets": 6})).unwrap();
        s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
        s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
        s.execute("table.select", &json!({"table": table, "rows": [1, 1], "cols": [0, if row { 1 } else { 0 }]})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();

        let (other, sid, table) = with_table(3);
        s.add_document(designcraft_engine::DocState::new((*other.doc().unwrap().doc).clone(), None));
        hidden_swatch(&mut s, [0, 0, 255]);
        s.execute("style.cell.create", &json!({"name": "Plain", "fill": CYAN, "insets": 3})).unwrap();
        s.execute("style.table.create", &json!({"name": "Other", "body": "Plain"})).unwrap();
        s.execute("style.table.apply", &json!({"name": "Other", "table": table, "story": sid})).unwrap();
        s.execute("table.select", &json!({"story": sid, "table": table, "rows": [1, 1], "cols": [0, if row { 1 } else { 0 }]})).unwrap();
        s.execute(if row { "table.pasteAfter" } else { "edit.paste" }, &json!({})).unwrap();
        let landed = cell(&s, sid, table, if row { 2 } else { 1 }, 0);
        assert_eq!((landed.style.as_str(), landed.style_direct), ("Plain", false), "row {row}");
        assert_eq!((landed.fill.as_str(), landed.insets), (CYAN, [3.0; 4]), "row {row}: the values of the region style here");
    }
}

/// An imported IDML table answers style commands the same directly, in its Duplicate and after it
/// is saved and opened: its region cells have the names of their styles, which Break Link to Style
/// makes direct, so an edit of a style still reaches them.
#[test]
fn an_imported_tables_region_cells_follow_their_styles() {
    let (mut s, _, table) = with_table(3);
    for (name, fill, insets) in [("Body", CYAN, 6), ("Head", YELLOW, 9), ("Side", MAGENTA, 3), ("Note", RED, 12)] {
        s.execute("style.cell.create", &json!({"name": name, "fill": fill, "insets": insets})).unwrap();
    }
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body", "header": "Head", "leftColumn": "Side"})).unwrap();
    s.execute("table.options", &json!({"table": table, "headerRows": 1})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Note", "table": table, "row": 3, "col": 1})).unwrap();
    let imported = designcraft_idml::import_idml(&designcraft_idml::export_idml(&s.doc().unwrap().doc)).unwrap();
    let reopened = designcraft_format::load(&designcraft_format::save(&imported).unwrap()).unwrap();

    let break_link: &[(&str, serde_json::Value)] =
        &[("style.table.breakLink", json!({})), ("style.cell.edit", json!({"name": "Body", "insets": 15}))];
    let rename: &[(&str, serde_json::Value)] = &[("style.cell.edit", json!({"name": "Side", "rename": "Edge"}))];
    let redefine: &[(&str, serde_json::Value)] =
        &[("table.setCell", json!({"row": 1, "col": 1, "insets": 15})), ("style.cell.redefine", json!({"row": 1, "col": 1}))];
    // The cells row by row, with this name of the left column's style and these insets of Body.
    let cells = |side: &str, body: f64, broken: bool| -> Vec<(String, [f64; 4], bool)> {
        let row = [(side, 3.0, broken), ("Body", body, broken)];
        let all = [[("Head", 9.0, broken); 2], row, row, [row[0], ("Note", 12.0, true)]];
        all.concat().into_iter().map(|(name, insets, direct)| (name.to_string(), [insets; 4], direct)).collect()
    };
    let mut failed = Vec::new();
    for (what, steps, expected) in [
        ("Break Link", break_link, cells("Side", 15.0, true)),
        ("rename", rename, cells("Edge", 6.0, false)),
        ("redefine", redefine, cells("Side", 15.0, false)),
    ] {
        for (place, d, duplicate) in [("directly", &imported, false), ("Duplicate", &imported, true), ("reopened", &reopened, false)] {
            let mut s = Session::new();
            s.add_document(designcraft_engine::DocState::new(d.clone(), None));
            if duplicate {
                let frame = d.spreads[0].items[0].id;
                s.execute("selection.set", &json!({"ids": [frame]})).unwrap();
                s.execute("edit.duplicate", &json!({})).unwrap();
            }
            // The Duplicate's story is the newest.
            let table_of = |s: &Session| {
                let d = &s.doc().unwrap().doc;
                let (sid, st) = d.stories.iter().filter(|(_, st)| !st.tables.is_empty()).max_by_key(|(sid, _)| sid.0).unwrap();
                (sid.0, st.tables.values().next().unwrap().clone())
            };
            let (sid, t) = table_of(&s);
            for (id, p) in steps {
                let mut p = p.clone();
                if !id.starts_with("style.cell.edit") {
                    p["story"] = json!(sid);
                    p["table"] = json!(t.id);
                }
                s.execute(id, &p).unwrap_or_else(|e| panic!("{what}, {place}: {id}: {e}"));
            }
            let found: Vec<_> = table_of(&s).1.cells.iter().map(|c| (c.style.clone(), c.insets, c.style_direct)).collect();
            if found != expected {
                failed.push(format!("{what}, {place}: {found:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{} of 9 failed:\n{}", failed.len(), failed.join("\n"));
}

/// A file written before cells said whether their style is direct reads with it inferred from the
/// names: a style other than the winning region style is direct; the region's own name, or none,
/// is not. A flag the file carries stays. A file that says its cells tell reads with the flags it
/// has, whatever the names. Either way a cell without a direct style reads with the name of its
/// region's style, its values as they were, and saving again changes nothing.
#[test]
fn a_file_without_direct_flags_reads_with_them_inferred() {
    let (mut s, sid, table) = with_table(3);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Head", "fill": "[Paper]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body", "header": "Head"})).unwrap();
    s.execute("table.options", &json!({"table": table, "headerRows": 1})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    // (cell, style, flag as written): another style than the region's, the region's name, no name
    // (as IDML import leaves region cells), and a flag the file carries.
    let written = [((1, 0), "Head", false), ((2, 0), "Body", false), ((2, 1), "", false), ((1, 1), "Body", true), ((0, 0), "Head", false)];
    let inferred = [("Head", true), ("Body", false), ("Body", false), ("Body", true), ("Head", false)];
    let told = [("Body", false), ("Body", false), ("Body", false), ("Body", true), ("Head", false)];
    for (tells, expected) in [(false, inferred), (true, told)] {
        let mut d = (*s.doc().unwrap().doc).clone();
        let t = Arc::make_mut(d.story_mut(StoryId(sid)).unwrap().tables.get_mut(&table).unwrap());
        for ((r, c), style, direct) in written {
            let cell = t.cell_mut(r, c).unwrap();
            (cell.style, cell.style_direct, cell.fill) = (style.to_string(), direct, RED.to_string());
        }
        d.cell_style_direct = tells;
        let bytes = designcraft_format::save(&d).unwrap();
        let back = designcraft_format::load(&bytes).unwrap();
        let t = &back.story(StoryId(sid)).unwrap().tables[&table];
        for (((r, c), ..), expected) in written.into_iter().zip(expected) {
            let cell = t.cell(r, c).unwrap();
            assert_eq!(
                (cell.style.as_str(), cell.style_direct),
                expected,
                "({r}, {c}) of a file that {}",
                if tells { "tells" } else { "does not tell" }
            );
            assert_eq!(cell.fill, RED, "({r}, {c}): the value stays");
        }
        let again = designcraft_format::load(&designcraft_format::save(&back).unwrap()).unwrap();
        assert_eq!(again.story(StoryId(sid)).unwrap().tables[&table], *t, "a second save and read changes nothing");
    }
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

/// `table.get` and `table.styleOverrides` tell a style applied to a cell from the same style given
/// by its region, which behave differently when the region changes.
#[test]
fn queries_tell_a_direct_style_from_the_same_region_style() {
    let (mut s, _, table) = with_table(2);
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": table})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Body", "table": table, "row": 0, "col": 0})).unwrap();
    let cells = s.execute("table.get", &json!({"table": table})).unwrap()["cells"].clone();
    let told: Vec<bool> = cells.as_array().unwrap().iter().map(|c| c["direct"] == true).collect();
    assert_eq!(told, [true, false, false, false]);
    for (rows, direct) in [([0, 0], json!(true)), ([1, 1], json!(false)), ([0, 1], json!("(Mixed)"))] {
        let found = s.execute("table.styleOverrides", &json!({"table": table, "rows": rows, "cols": [0, 0]})).unwrap();
        assert_eq!((&found["cells"]["style"], &found["cells"]["direct"]), (&json!("Body"), &direct), "rows {rows:?}");
    }
}
