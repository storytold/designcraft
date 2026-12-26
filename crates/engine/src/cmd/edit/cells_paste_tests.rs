use super::*;
use designcraft_doc::{CellRange, StoryId, Table};

/// A text frame holding a `rows` × `cols` table whose cells all read "old", with the caret in its
/// first cell.
fn table(rows: usize, cols: usize) -> (Session, StoryId, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Cell Body"})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.insert", &json!({"text": "Intro"})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": rows, "cols": cols})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setCell", &json!({"rows": [0, rows - 1], "cols": [0, cols - 1], "text": "old"})).unwrap();
    (s, sid, tid)
}

fn tbl(s: &Session, sid: StoryId, tid: u64) -> Table {
    (*s.doc().unwrap().doc.story(sid).unwrap().tables[&tid]).clone()
}

fn texts(t: &Table) -> Vec<Vec<String>> {
    (0..t.nrows()).map(|r| (0..t.ncols()).map(|c| t.cell(r, c).unwrap().text.text.clone()).collect()).collect()
}

fn select(s: &mut Session, r: usize, c: usize) {
    s.execute("table.select", &json!({"rows": [r, r], "cols": [c, c]})).unwrap();
}

/// #2118: rows copied from a spreadsheet landed in one cell.
#[test]
fn tabbed_text_over_one_cell_fills_right_and_down_and_keeps_cell_formatting() {
    let (mut s, sid, tid) = table(3, 3);
    s.execute("table.setCell", &json!({"rows": [0, 2], "cols": [0, 2], "fill": "[Black]"})).unwrap();
    s.edit(|d, _| {
        let t = d.story_mut(sid).unwrap().table_mut(tid).unwrap();
        for r in 0..3 {
            for c in 0..3 {
                t.cell_mut(r, c).unwrap().text.paras[0].style = "Cell Body".into();
            }
        }
        Ok(())
    })
    .unwrap();
    let before = tbl(&s, sid, tid);
    select(&mut s, 0, 0);
    s.execute("edit.paste", &json!({"text": "a\tb\r\nc\td\r\n"})).unwrap();
    let after = tbl(&s, sid, tid);
    let got = texts(&after);
    assert_eq!(got[0][..2], ["a", "b"], "{got:?}");
    assert_eq!(got[1][..2], ["c", "d"], "{got:?}");
    for (r, c) in [(0, 2), (1, 2), (2, 0), (2, 1), (2, 2)] {
        assert_eq!(after.cell(r, c), before.cell(r, c), "outside the grid: {r},{c}");
    }
    for (r, c) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let (cell, was) = (after.cell(r, c).unwrap(), before.cell(r, c).unwrap());
        assert_eq!(cell.fill, was.fill, "{r},{c}");
        assert_eq!(cell.text.paras[0].style, "Cell Body", "{r},{c}");
    }
    let sel = s.doc().unwrap().selection.cells.unwrap();
    assert_eq!(sel.range, designcraft_doc::CellRange::new(0, 0, 1, 1), "the pasted area is selected");
    s.doc().unwrap().doc.check().unwrap();
}

/// #4901: Paste without Formatting put all the text into the first cell, with the cells selected or
/// with the caret in that cell.
#[test]
fn paste_without_formatting_fills_each_cell() {
    for selected in [true, false] {
        let (mut s, sid, tid) = table(2, 2);
        s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 1]})).unwrap();
        if !selected {
            s.active_mut().unwrap().selection.cells = None;
        }
        s.execute("edit.pasteWithoutFormatting", &json!({"text": "a\tb\nc\td"})).unwrap();
        assert_eq!(texts(&tbl(&s, sid, tid)), [["a", "b"], ["c", "d"]], "cells selected: {selected}");
        s.doc().unwrap().doc.check().unwrap();
    }
}

/// A table copied by selecting its anchor alone still fills cells when no text is given.
#[test]
fn a_table_copied_by_its_anchor_pastes_without_formatting_into_cells() {
    let (mut s, sid, tid) = table(2, 2);
    for (r, c, text) in [(0, 0, "a"), (0, 1, "b"), (1, 0, "c"), (1, 1, "d")] {
        s.execute("table.setCell", &json!({"table": tid, "row": r, "col": c, "text": text})).unwrap();
    }
    let anchor = s.doc().unwrap().doc.story(sid).unwrap().table_anchor(tid).unwrap();
    let end = anchor + designcraft_doc::TABLE_ANCHOR.len_utf8();
    s.execute("text.select", &json!({"story": sid.0, "anchor": anchor, "focus": end})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("table.setCell", &json!({"table": tid, "rows": [0, 1], "cols": [0, 1], "text": "old"})).unwrap();
    s.execute("table.select", &json!({"table": tid, "rows": [0, 1], "cols": [0, 1]})).unwrap();
    s.execute("edit.pasteWithoutFormatting", &json!({})).unwrap();
    assert_eq!(texts(&tbl(&s, sid, tid)), [["a", "b"], ["c", "d"]]);
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn a_grid_that_does_not_fit_changes_nothing() {
    let (mut s, sid, tid) = table(3, 3);
    let before = texts(&tbl(&s, sid, tid));
    let undo = s.doc().unwrap().history.undo.len();
    // Two columns from the last column; two rows from the last row.
    for (r, c) in [(0, 2), (2, 0)] {
        select(&mut s, r, c);
        let refused = s.execute("edit.paste", &json!({"text": "a\tb\nc\td\n"})).unwrap_err();
        // Told to the user as it is: the grid's real size, not a parameter error.
        assert!(matches!(refused, crate::EngineError::Other(_)), "{r},{c}: {refused:?}");
        assert!(refused.to_string().contains("needs 2 rows and 2 columns"), "{r},{c}: {refused}");
        assert_eq!(texts(&tbl(&s, sid, tid)), before);
    }
    assert_eq!(s.doc().unwrap().history.undo.len(), undo, "a refused paste makes no undo step");
}

#[test]
fn copied_cells_paste_into_another_table_with_their_fills() {
    let (mut s, sid, tid) = table(3, 3);
    let copied = [(0, 0), (0, 1), (1, 0), (1, 1)];
    for (r, c) in copied {
        s.execute("table.setCell", &json!({"row": r, "col": c, "text": format!("cell {r}{c}"), "fill": "[Black]"})).unwrap();
    }
    let source = tbl(&s, sid, tid);
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 1]})).unwrap();
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    // A second table, in a frame of its own.
    let r = s.execute("frame.create", &json!({"rect": [36, 520, 336, 700], "content": "text"})).unwrap();
    let sid2 = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.insert", &json!({"text": "Other"})).unwrap();
    let tid2 = s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setCell", &json!({"rows": [0, 2], "cols": [0, 2], "text": "new"})).unwrap();
    let before = tbl(&s, sid2, tid2);
    select(&mut s, 0, 0);
    s.execute("edit.paste", &json!({"text": text})).unwrap();
    let after = tbl(&s, sid2, tid2);
    for (r, c) in copied {
        let (cell, from) = (after.cell(r, c).unwrap(), source.cell(r, c).unwrap());
        assert_eq!(cell.text.text, from.text.text, "{r},{c}");
        assert_eq!(cell.fill, from.fill, "{r},{c}");
        assert_ne!(cell.fill, before.cell(r, c).unwrap().fill, "{r},{c}");
    }
    assert_eq!(after.cell(2, 2), before.cell(2, 2), "outside the copied cells");
    s.doc().unwrap().doc.check().unwrap();
}

/// A one-column copy whose last cell is empty pastes back over as many rows, so that cell's
/// target is emptied too.
#[test]
fn a_one_column_copy_ending_in_an_empty_cell_keeps_its_last_row() {
    let (mut s, _, _) = table(3, 1);
    s.execute("table.clearCells", &json!({"row": 1, "col": 0})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 0]})).unwrap();
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    let grid = super::cells::grid_from_text(&text, 10, 10).unwrap();
    assert_eq!(grid.len(), 2, "every copied row reads back: {text:?}");
}

/// Copying every cell copies the table, and other apps still get its cells as tabbed text.
#[test]
fn a_whole_table_copy_gives_other_apps_its_cells() {
    let (mut s, sid, tid) = table(2, 2);
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 1]})).unwrap();
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    let grid = super::cells::grid_from_text(&text, 10, 10).unwrap();
    assert_eq!(grid, texts(&tbl(&s, sid, tid)), "one field per cell: {text:?}");
}

/// A table nested in a cell gives other apps its cells too, not the anchor stand-in.
#[test]
fn a_whole_nested_table_copy_gives_other_apps_its_cells() {
    let (mut s, _, _) = table(2, 2);
    let inner = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    for (r, c) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        s.execute("table.setCell", &json!({"table": inner, "row": r, "col": c, "text": format!("n{r}{c}")})).unwrap();
    }
    s.execute("table.select", &json!({"table": inner, "rows": [0, 1], "cols": [0, 1]})).unwrap();
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    assert!(!text.contains('\u{FFFC}'), "{text:?}");
    assert!(["n00", "n01", "n10", "n11"].iter().all(|t| text.contains(t)), "{text:?}");
}

/// Cut takes the range grown over merged cells, as Copy does, and empties all of it.
#[test]
fn cut_empties_every_cell_it_copied_and_nothing_else() {
    let (mut s, sid, tid) = table(3, 3);
    for r in 0..3 {
        for c in 0..3 {
            s.execute("table.setCell", &json!({"row": r, "col": c, "text": format!("r{r}c{c}")})).unwrap();
        }
    }
    // A merged cell over rows 0-1 of the first column reaches above the selected row.
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 0]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    s.execute("table.select", &json!({"rows": [1, 1], "cols": [0, 1]})).unwrap();
    let before = tbl(&s, sid, tid);
    let cut = s.execute("edit.cut", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    assert!(cut.contains("r0c1"), "the copy grows over the merged cell: {cut:?}");
    let after = tbl(&s, sid, tid);
    for (r, c) in before.selected_owners(CellRange::new(0, 0, 2, 2)) {
        let (was, now) = (before.cell(r, c).unwrap(), after.cell(r, c).unwrap());
        if !was.text.text.is_empty() && cut.contains(was.text.text.as_str()) {
            assert!(now.text.is_empty(), "{r},{c} was copied, so it is cut: {:?}", now.text.text);
        } else {
            assert_eq!(now, was, "{r},{c} was not copied");
        }
    }
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn a_merged_target_drops_the_covered_values_and_keeps_the_merge() {
    let (mut s, sid, tid) = table(2, 3);
    s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    select(&mut s, 0, 0);
    let r = s.execute("edit.paste", &json!({"text": "a\tb\tc\nd\te\tf\n"})).unwrap();
    assert_eq!(r["skipped"], 1, "{r}");
    assert!(r["warnings"].as_array().is_some_and(|w| !w.is_empty()), "{r}");
    let t = tbl(&s, sid, tid);
    assert_eq!(t.cell(0, 0).unwrap().col_span, 2, "the merge stays");
    let got = texts(&t);
    assert_eq!((got[0][0].as_str(), got[0][2].as_str()), ("a", "c"));
    assert_eq!(got[1], ["d", "e", "f"]);
    assert!(got.iter().flatten().all(|x| x != "b"), "the covered value is left out: {got:?}");
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn a_quoted_field_with_tab_and_line_feed_stays_in_one_cell() {
    let (mut s, sid, tid) = table(1, 2);
    select(&mut s, 0, 0);
    s.execute("edit.paste", &json!({"text": "\"one\ttwo\nthree\"\tx\n"})).unwrap();
    let t = tbl(&s, sid, tid);
    let cell = &t.cell(0, 0).unwrap().text;
    assert!(cell.text.contains('\t'), "{:?}", cell.text);
    assert_eq!(cell.paras.len(), 2, "the line feed is a paragraph break: {:?}", cell.text);
    assert_eq!(t.cell(0, 1).unwrap().text.text, "x");
    s.doc().unwrap().doc.check().unwrap();
}

/// A field is quoted only when its closing quote ends it; any other `"` is text.
#[test]
fn a_quote_that_opens_no_quoted_field_is_text() {
    let cases: [(&str, &[&[&str]]); 16] = [
        ("\"Big\" one\tA", &[&["\"Big\" one", "A"]]),
        ("\"Small\tB\nPlain\tC", &[&["\"Small", "B"], &["Plain", "C"]]),
        ("\"Big\" one\tA\r\n\"Small\tB\r\nPlain\tC\r\n", &[&["\"Big\" one", "A"], &["\"Small", "B"], &["Plain", "C"]]),
        ("\"a\rb\tc\r", &[&["\"a", ""], &["b", "c"]]),
        ("\"a\nb\"\tc", &[&["a\nb", "c"]]),
        ("\"a\r\nb\"\r\n\"c", &[&["a\nb"], &["\"c"]]),
        ("x\t\"a\tb\"", &[&["x", "a\tb"]]),
        ("x\ty\"", &[&["x", "y\""]]),
        ("x\t\"", &[&["x", "\""]]),
        ("\"\"\tx\n", &[&["", "x"]]),
        ("\"\"\"x\"\"\"\t\"\"\"\"", &[&["\"x\"", "\""]]),
        ("\"\"a\t\"\"\"", &[&["\"\"a", "\"\"\""]]),
        ("5\" pipe\tsay \"hi\"", &[&["5\" pipe", "say \"hi\""]]),
        ("\"a \"\"b\"\"\tc\n\"d\"\te", &[&["\"a \"\"b\"\"", "c"], &["d", "e"]]),
        ("\"é\" ü\t\"é\"", &[&["\"é\" ü", "é"]]),
        ("\"lone\"", &[&["\"lone\""]]),
    ];
    for (text, want) in cases {
        assert_eq!(cells::grid_from_text(text, 10, 10).unwrap(), want, "{text:?}");
    }
    // Rows and columns past the caps are not read, whatever quotes they hold.
    let grid = cells::grid_from_text("\"a\tb\t\"c\n\"d\te\n\"f\tg\n", 2, 2).unwrap();
    assert_eq!(grid, [["\"a", "b"], ["\"d", "e"]]);
    // Many unclosed quotes: each field is itself.
    let many = "\"\"\"a\t".repeat(200_000);
    assert!(cells::grid_from_text(&many, 3, 300_000).unwrap()[0][..200_000].iter().all(|f| f == "\"\"\"a"));
}

/// The cells next to and below a field with a stray quote get their own values.
#[test]
fn a_stray_quote_pasted_over_cells_or_at_a_caret_in_a_cell_stays_in_its_cell() {
    let text = "\"Big\" one\tA\r\n\"Small\tB\r\nPlain\tC\r\n";
    for caret in [false, true] {
        let (mut s, sid, tid) = table(3, 2);
        if !caret {
            select(&mut s, 0, 0);
        }
        s.execute("edit.paste", &json!({"text": text})).unwrap();
        assert_eq!(texts(&tbl(&s, sid, tid)), [["\"Big\" one", "A"], ["\"Small", "B"], ["Plain", "C"]], "caret: {caret}");
        s.doc().unwrap().doc.check().unwrap();
    }
}

#[test]
fn oversized_or_malformed_pastes_are_refused_without_building_the_grid() {
    let (mut s, sid, tid) = table(2, 2);
    let before = texts(&tbl(&s, sid, tid));
    let tabs = "\t".repeat(2 << 20);
    let lines = "\n".repeat(100_000);
    for text in [&tabs, &lines] {
        // The grid stops one past the room the table has.
        let grid = cells::grid_from_text(text, 3, 3).unwrap();
        assert!(grid.len() <= 3 && grid.iter().all(|row| row.len() <= 3), "{} × {}", grid.len(), grid[0].len());
        select(&mut s, 0, 0);
        assert!(s.execute("edit.paste", &json!({"text": text})).is_err());
        assert_eq!(texts(&tbl(&s, sid, tid)), before);
    }
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn text_only_paste_ignores_the_html_flavour() {
    let html = "<table><tr><td><b>Item</b></td><td>Price</td></tr><tr><td>Tea</td><td>4.50</td></tr></table>";
    let tables_after_paste = |paste_from: &str| {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        s.execute("prefs.set", &json!({"clipboardPaste": paste_from})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
        let sid = StoryId(r["story"].as_u64().unwrap());
        s.execute("text.insert", &json!({"text": "Intro "})).unwrap();
        s.execute("edit.paste", &json!({"text": "Item\tPrice\nTea\t4.50\n", "html": html})).unwrap();
        s.doc().unwrap().doc.check().unwrap();
        let story = s.doc().unwrap().doc.story(sid).unwrap().clone();
        (story.tables.len(), story.text.contains("Tea"))
    };
    assert_eq!(tables_after_paste("textOnly"), (0, true), "the plain text, no table");
    assert_eq!(tables_after_paste("formatted"), (1, false), "the HTML's table; its text is in the cells");
}

#[test]
fn pasted_html_says_its_link_addresses_were_left_out() {
    let paste = |html: &str| {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
        let sid = StoryId(r["story"].as_u64().unwrap());
        let r = s.execute("edit.paste", &json!({"text": "see site", "html": html})).unwrap();
        (s.doc().unwrap().doc.story(sid).unwrap().clone(), r["warnings"].to_string().contains("addresses were not imported"))
    };
    let (story, warned) = paste(r#"<p>see <a href="https://example.com/">site</a></p>"#);
    assert_eq!(story.text, "see site");
    assert!(warned, "without a table the text pastes, and the lost address is said");
    let (story, warned) = paste(r#"<table><tr><td>see <a href="https://example.com/">site</a></td></tr></table>"#);
    assert!(!story.tables.is_empty() && warned, "a link in a table's cell is said too");
    assert!(!paste("<p>see site</p>").1, "nothing was lost");
}

/// Copied cells pasted at an insertion point in the story, outside every table, make a table of
/// their own there, and the insertion point is in it, so the table commands act on the new table.
#[test]
fn copied_cells_pasted_before_their_table_make_a_new_table_holding_the_caret() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [72, 72, 432, 400], "content": "text"})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 6, "cols": 3, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setCell", &json!({"rows": [1, 2], "cols": [0, 1], "fill": "[Black]"})).unwrap();
    s.execute("table.select", &json!({"story": sid.0, "table": tid, "rows": [1, 2], "cols": [0, 1]})).unwrap();
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("edit.paste", &json!({"text": text})).unwrap();
    let got = s.execute("table.get", &json!({})).unwrap();
    assert_ne!(got["table"].as_u64(), Some(tid), "the insertion point is in the pasted table: {}", got["table"]);
    assert_eq!(got["rows"].as_array().map(Vec::len), Some(2), "{}", got["rows"]);
    assert_eq!(got["cells"][0]["fill"], "[Black]");
    s.doc().unwrap().doc.check().unwrap();
}

/// Cells copied from one document and pasted over cells of another bring the cell style they
/// name, so the pasted cell's style is defined where it lands.
#[test]
fn cells_pasted_into_another_document_bring_their_cell_style() {
    let (mut s, _, _) = table(2, 2);
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "row": 0, "col": 0})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    select(&mut s, 0, 0);
    s.execute("edit.paste", &json!({"text": text})).unwrap();
    let style = tbl(&s, sid, tid).cell(0, 0).unwrap().style.clone();
    assert_eq!(style, "Shaded", "the copied cell came over");
    assert!(s.doc().unwrap().doc.styles.cell.iter().any(|c| c.name == style), "{style:?} is defined in the second document");
}

/// Whole rows copied from one document and pasted with Table › Paste After into another bring
/// the cell style their cells name.
#[test]
fn rows_pasted_after_into_another_document_bring_their_cell_style() {
    let (mut s, _, _) = table(2, 2);
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "rows": [0, 0], "cols": [0, 1]})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.pasteAfter", &json!({})).unwrap();
    let t = tbl(&s, sid, tid);
    let styles: Vec<String> = t.cells.iter().map(|c| c.style.clone()).filter(|n| !n.is_empty()).collect();
    assert!(styles.contains(&"Shaded".to_string()), "the copied row came over: {styles:?}");
    for name in &styles {
        assert!(s.doc().unwrap().doc.styles.cell.iter().any(|c| &c.name == name), "{name:?} is defined in the second document");
    }
}

/// Text copied with an anchored text frame whose story holds a table brings the cell style that
/// table's cells name into the other document.
#[test]
fn a_table_in_an_anchored_frame_pasted_into_another_document_brings_its_cell_style() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let host = s.execute("frame.create", &json!({"rect": [36, 36, 336, 300], "content": "text", "text": "Host  end"})).unwrap();
    let host = host["story"].as_u64().unwrap();
    let note = s.execute("frame.create", &json!({"rect": [36, 320, 336, 500], "content": "text", "text": "Note"})).unwrap();
    let (note_id, note_story) = (note["id"].as_u64().unwrap(), note["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": note_story, "anchor": 4, "focus": 4})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "story": note_story, "table": tid, "row": 0, "col": 0})).unwrap();
    s.execute("anchored.insert", &json!({"ids": [note_id], "story": host, "pos": 5})).unwrap();
    let len = s.doc().unwrap().doc.story(StoryId(host)).unwrap().len();
    s.execute("text.select", &json!({"story": host, "anchor": 0, "focus": len})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    let named: Vec<String> = d.stories.values().flat_map(|st| st.tables.values().flat_map(|t| t.cells.iter().map(|c| c.style.clone()))).collect();
    assert!(named.contains(&"Shaded".to_string()), "the anchored frame's table came over: {named:?}");
    assert!(d.styles.cell.iter().any(|c| c.name == "Shaded"), "\"Shaded\" is defined in the second document");
}

/// A copied cell range pasted at an insertion point in another document makes a table that keeps
/// its table style, so that style is defined there too.
#[test]
fn a_cell_range_pasted_as_a_table_into_another_document_brings_its_table_style() {
    let (mut s, _, _) = table(2, 2);
    s.execute("style.table.create", &json!({"name": "Data"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data"})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    let d = &s.doc().unwrap().doc;
    let style = d.story(sid).unwrap().tables.values().next().expect("a pasted table").style.clone();
    assert_eq!(style, "Data", "the pasted table keeps its table style");
    assert!(d.styles.table.iter().any(|t| t.name == style), "{style:?} is defined in the second document");
}

/// A cell style that comes with pasted cells names the copied hidden swatch, under the name it
/// takes where the destination has another swatch of its name, not the destination's.
#[test]
fn an_adopted_cell_style_follows_a_renamed_hidden_swatch() {
    use designcraft_color::Color;
    use designcraft_color::swatch::{Swatch, SwatchValue};
    let hidden = |color: Color| Swatch {
        name: "Gradient".into(),
        value: SwatchValue::Color { color, color_type: designcraft_color::ColorType::Process },
        locked: false,
        named: false,
        hidden: true,
    };
    let red = Color::rgb(1.0, 0.0, 0.0);
    let (mut s, _, _) = table(2, 2);
    s.edit(|d, _| {
        d.swatches.push(hidden(red));
        Ok(())
    })
    .unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "Gradient"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "row": 0, "col": 0})).unwrap();
    select(&mut s, 0, 0);
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.edit(|d, _| {
        d.swatches.push(hidden(Color::rgb(0.0, 0.0, 1.0)));
        Ok(())
    })
    .unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    select(&mut s, 0, 0);
    s.execute("edit.paste", &json!({"text": text})).unwrap();
    let d = &s.doc().unwrap().doc;
    let style = d.styles.cell.iter().find(|c| c.name == "Shaded").expect("the cell style came over");
    let fill = style.fill.clone().unwrap_or_default();
    assert_eq!(d.resolve_color(&fill, 1.0), Some(red), "the style's fill {fill:?} is the copied swatch");
}

/// A cell style that comes with pasted cells names its own hidden swatch even when the copied
/// cell overrides that fill: the destination's swatch of that name keeps its colour, and the
/// style takes the copied one under a free name.
#[test]
fn an_adopted_cell_style_keeps_its_hidden_swatch_when_the_copied_cell_overrides_the_fill() {
    use designcraft_color::Color;
    use designcraft_color::swatch::{Swatch, SwatchValue};
    let hidden = |color: Color| Swatch {
        name: "Gradient".into(),
        value: SwatchValue::Color { color, color_type: designcraft_color::ColorType::Process },
        locked: false,
        named: false,
        hidden: true,
    };
    let (red, blue) = (Color::rgb(1.0, 0.0, 0.0), Color::rgb(0.0, 0.0, 1.0));
    let (mut s, _, _) = table(2, 2);
    s.edit(|d, _| {
        d.swatches.push(hidden(red));
        Ok(())
    })
    .unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "Gradient"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "row": 0, "col": 0})).unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 0, "fill": "[Black]"})).unwrap();
    select(&mut s, 0, 0);
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.edit(|d, _| {
        d.swatches.push(hidden(blue));
        Ok(())
    })
    .unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    select(&mut s, 0, 0);
    s.execute("edit.paste", &json!({"text": text})).unwrap();
    let d = &s.doc().unwrap().doc;
    let style = d.styles.cell.iter().find(|c| c.name == "Shaded").expect("the cell style came over");
    let fill = style.fill.clone().unwrap_or_default();
    assert_eq!(d.resolve_color(&fill, 1.0), Some(red), "the style's fill {fill:?} is the copied swatch");
    assert_eq!(d.resolve_color("Gradient", 1.0), Some(blue), "the destination's swatch keeps its colour");
}

/// Some applications put a byte-order mark before their text: it is no part of the first cell.
/// Blank spreadsheet cells (line breaks and TABs) paste and empty the cells they land on; a
/// clipboard of only a mark holds no text and empties no cell.
#[test]
fn a_byte_order_mark_is_dropped_and_blank_cells_clear_the_cells_they_land_on() {
    let (mut s, sid, tid) = table(2, 2);
    let fill = |s: &mut Session| {
        select(s, 0, 0);
        s.execute("edit.paste", &json!({"text": "\u{FEFF}a\tb\r\nc\td\r\n"})).unwrap();
        assert_eq!(texts(&tbl(s, sid, tid)), [["a", "b"], ["c", "d"]]);
    };
    fill(&mut s);
    let undo = s.doc().unwrap().history.undo.len();
    select(&mut s, 0, 0);
    let refused = s.execute("edit.paste", &json!({"text": "\u{FEFF}"})).unwrap_err();
    assert!(refused.to_string().contains("holds no text"), "a mark alone: {refused}");
    assert_eq!(texts(&tbl(&s, sid, tid)), [["a", "b"], ["c", "d"]], "a mark alone empties no cell");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo, "a refused paste makes no undo step");
    for (text, left) in [
        ("\r\n", [["", "b"], ["c", "d"]]),
        ("\n", [["", "b"], ["c", "d"]]),
        ("\u{FEFF}\r\n", [["", "b"], ["c", "d"]]),
        ("\r\n\r\n", [["", "b"], ["", "d"]]),
        ("\t", [["", ""], ["c", "d"]]),
        ("\t\r\n\t\r\n", [["", ""], ["", ""]]),
    ] {
        fill(&mut s);
        select(&mut s, 0, 0);
        s.execute("edit.paste", &json!({"text": text})).unwrap_or_else(|e| panic!("{text:?}: {e}"));
        assert_eq!(texts(&tbl(&s, sid, tid)), left, "{text:?}: blank cells clear the cells they land on");
    }
}

/// A copied merge does not come across: the copy's covered cells land as blank cells formatted
/// like their copied owner, not as the covered cells' own leftovers.
#[test]
fn covered_cells_of_a_copied_merge_paste_as_blanks_of_their_owner() {
    let (mut s, sid, tid) = table(2, 3);
    s.execute("table.setCell", &json!({"row": 0, "col": 0, "text": "owner", "fill": "[Black]"})).unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 1, "text": "leftover", "fill": "[Paper]"})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    // What merging leaves in the covered cell: its own fill, and text an older file may still hold.
    s.edit(|d, _| {
        let cell = d.story_mut(sid).unwrap().table_mut(tid).unwrap().cell_mut(0, 1).unwrap();
        cell.text = designcraft_doc::Story::with_text(StoryId(0), "leftover", Default::default());
        Ok(())
    })
    .unwrap();
    let source = tbl(&s, sid, tid);
    assert_eq!(source.owner(0, 1), (0, 0));
    assert_ne!(source.cell(0, 1).unwrap().fill, source.cell(0, 0).unwrap().fill, "the fixture tells owner and covered cell apart");
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 2]})).unwrap();
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    let r = s.execute("frame.create", &json!({"rect": [36, 520, 336, 700], "content": "text"})).unwrap();
    let sid2 = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.insert", &json!({"text": "Other"})).unwrap();
    let tid2 = s.execute("table.insert", &json!({"rows": 2, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    select(&mut s, 0, 0);
    s.execute("edit.paste", &json!({"text": text})).unwrap();
    let after = tbl(&s, sid2, tid2);
    let (owner, landed) = (after.cell(0, 0).unwrap(), after.cell(0, 1).unwrap());
    assert_eq!((landed.row_span, landed.col_span), (1, 1), "no merge comes across");
    assert_eq!(owner.text.text, source.cell(0, 0).unwrap().text.text);
    assert_eq!(landed.text.text, "", "the covered cell's leftover text stays behind");
    assert_eq!(landed.fill, owner.fill, "formatted like the copied owner");
    s.doc().unwrap().doc.check().unwrap();
}

/// `plainText` with its own text is destination formatting wherever a table is involved: the text
/// fills cells as another app's does, not as the cells copied here, and no HTML table pastes. Text
/// that isn't valid is refused before any cell is written.
#[test]
fn plain_text_pastes_no_formatting_into_or_as_a_table_and_invalid_text_pastes_nothing() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum At {
        SelectedCell,
        CellCaret,
        Outside,
    }
    let html = "<table><tr><td>h1</td><td>h2</td></tr><tr><td>h3</td><td>h4</td></tr></table>";
    let (rows, line) = ("a\tb\nc\td", "one line");
    for (at, command, params, first) in [
        (At::SelectedCell, "edit.paste", json!({"plainText": true, "text": rows}), Some("a")),
        (At::SelectedCell, "edit.paste", json!({"plainText": true, "text": line, "html": html}), Some(line)),
        (At::SelectedCell, "edit.pasteInPlace", json!({"plainText": true, "text": rows}), Some("a")),
        (At::CellCaret, "edit.paste", json!({"plainText": true, "text": rows}), Some("a")),
        (At::Outside, "edit.paste", json!({"plainText": true, "text": rows, "html": html}), Some("old")),
        // No text, here and on the clipboard: the HTML beside it doesn't stand in.
        (At::Outside, "edit.paste", json!({"plainText": true, "html": html}), None),
        (At::SelectedCell, "edit.paste", json!({"text": 42}), None),
        (At::SelectedCell, "edit.paste", json!({"plainText": true, "text": null}), None),
        (At::SelectedCell, "edit.paste", json!({"plainText": true, "text": ""}), None),
        (At::SelectedCell, "edit.paste", json!({"plainText": "yes", "text": rows}), None),
        (At::SelectedCell, "edit.pasteInPlace", json!({"text": null}), None),
    ] {
        let (mut s, sid, tid) = table(4, 2);
        // The same text copied here from two filled rows, which a formatted paste would bring.
        s.execute("edit.paste", &json!({"text": rows})).unwrap();
        s.execute("table.setCell", &json!({"rows": [0, 1], "cols": [0, 1], "fill": "[Black]"})).unwrap();
        s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 1]})).unwrap();
        assert_eq!(s.execute("edit.copy", &json!({})).unwrap()["text"], rows, "the fixture's copy has the pasted text");
        if params.get("text").is_none() {
            s.text_clipboard = None;
        }
        select(&mut s, 2, 0);
        if at != At::SelectedCell {
            let st = s.active_mut().unwrap();
            st.selection.cells = None;
            if at == At::Outside {
                st.selection.text = Some(TextSel { cell: None, ..st.selection.text.unwrap() });
            }
        }
        let before = s.doc().unwrap().doc.story(sid).unwrap().clone();
        let result = s.execute(command, &params);
        let case = format!("{at:?} {command} {params}: {result:?}");
        assert_eq!(result.is_ok(), first.is_some(), "{case}");
        let story = s.doc().unwrap().doc.story(sid).unwrap();
        assert_eq!(story.tables.len(), 1, "no table pastes or nests: {case}");
        assert_eq!(story.text.contains(rows), at == At::Outside && first.is_some(), "the text itself at a caret outside cells: {case}");
        let t = tbl(&s, sid, tid);
        assert_eq!(t.cell(2, 0).unwrap().text.text, first.unwrap_or("old"), "{case}");
        assert!(t.cell(2, 0).unwrap().text.tables.is_empty(), "{case}");
        assert_eq!(t.cell(2, 0).unwrap().fill, before.tables[&tid].cell(2, 0).unwrap().fill, "the cell keeps its fill: {case}");
        if first.is_none() {
            assert_eq!(texts(&t), texts(&before.tables[&tid]), "{case}");
        }
    }
}

/// Every line and paragraph separator lands in a cell, at a caret in a cell, and in a new frame as
/// it does at a caret in a story; a vertical tab is a forced line break there.
#[test]
fn separators_in_outside_text_are_the_same_in_a_cell_as_in_a_story() {
    for (outside, stored) in [
        ("a\u{B}b", Some("a\u{2028}b")),
        ("a\u{2028}b", Some("a\u{2028}b")),
        ("a\u{C}b", None),
        ("a\u{85}b", None),
        ("a\u{2029}b", None),
        ("a\u{B}\u{B}b\u{B}", Some("a\u{2028}\u{2028}b\u{2028}")),
        ("a\r\nb", Some("a\nb")),
        ("a\rb\u{B}c", Some("a\nb\u{2028}c")),
    ] {
        for command in ["edit.paste", "edit.pasteWithoutFormatting"] {
            let (mut s, sid, tid) = table(2, 2);
            let plain_text = command != "edit.paste";
            let caret = |s: &mut Session| s.active_mut().unwrap().selection.cells = None;
            let new_frame = |s: &mut Session| {
                let r = s.execute("edit.paste", &json!({"plainText": plain_text, "text": outside})).unwrap();
                let doc = &s.doc().unwrap().doc;
                let story = doc.item(designcraft_doc::ItemId(r["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
                doc.story(story).unwrap().text.clone()
            };
            // At a caret in a story without other text.
            let r = s.execute("frame.create", &json!({"rect": [36, 520, 336, 600], "content": "text"})).unwrap();
            let plain = StoryId(r["story"].as_u64().unwrap());
            s.execute("text.select", &json!({"story": plain.0, "anchor": 0, "focus": 0})).unwrap();
            s.execute(command, &json!({"text": outside})).unwrap();
            let story = s.doc().unwrap().doc.story(plain).unwrap().text.clone();
            if let Some(stored) = stored {
                assert_eq!(story, stored, "{command} {outside:?}");
            }
            // A quoted field over the selected cells, with formatting and as plain text.
            s.execute("table.select", &json!({"story": sid.0, "table": tid, "rows": [0, 0], "cols": [0, 0]})).unwrap();
            s.execute("edit.paste", &json!({"plainText": plain_text, "text": format!("\"{outside}\"\tx")})).unwrap();
            assert_eq!(tbl(&s, sid, tid).cell(0, 0).unwrap().text.text, story, "{command} quoted {outside:?}");
            // At a caret in an empty cell.
            select(&mut s, 1, 0);
            s.execute("table.clearCells", &json!({})).unwrap();
            select(&mut s, 1, 0);
            caret(&mut s);
            s.execute(command, &json!({"text": outside})).unwrap();
            assert_eq!(tbl(&s, sid, tid).cell(1, 0).unwrap().text.text, story, "{command} caret in a cell {outside:?}");
            // With no insertion point.
            s.execute("edit.deselectAll", &json!({})).unwrap();
            assert_eq!(new_frame(&mut s), story, "{command} new frame {outside:?}");
            s.doc().unwrap().doc.check().unwrap();
        }
    }
}

/// A header row or a footer row copied alone pastes at a caret as a body row with the look its table
/// had there: the region style as a direct style, no alternating fill or stroke. It keeps that look
/// through a save, through IDML, next to a row added on the body's side of it, and as a header or
/// footer row again. Pasted over cells, the rows there keep their kinds.
#[test]
fn a_header_or_footer_row_copied_alone_pastes_as_a_body_row_with_its_look() {
    use designcraft_doc::RowKind;
    // Without `styled` the header and footer rows are on the body style alone.
    for (row, style, fill, styled) in [(0, "Head", "[None]", true), (3, "Foot", "[None]", true), (0, "Body", "[Black]", false)] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 400], "content": "text"})).unwrap();
        let sid = StoryId(r["story"].as_u64().unwrap());
        let made = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1, "footerRows": 1})).unwrap();
        let tid = made["table"].as_u64().unwrap();
        s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "insets": 3})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Head", "fill": "[None]", "insets": 9})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Foot", "fill": "[None]"})).unwrap();
        s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
        if styled {
            s.execute("style.table.edit", &json!({"name": "Data", "header": "Head", "footer": "Foot"})).unwrap();
        }
        s.execute("style.table.apply", &json!({"name": "Data", "table": tid})).unwrap();
        s.edit(|d, _| {
            let t = d.story_mut(sid).unwrap().find_table_mut(tid).unwrap();
            let paper = designcraft_doc::AltFills { first: 1, next: 1, first_color: "[Paper]".into(), ..Default::default() };
            t.options.alt_rows = Some(paper);
            t.options.row_strokes = Some(designcraft_doc::AltStrokes { first: 1, next: 1, ..Default::default() });
            // Left from when it was a body row; layout ignores both on header and footer rows.
            t.rows[row].start = designcraft_doc::StartParagraph::NextFrame;
            t.rows[row].keep_with_next = true;
            Ok(())
        })
        .unwrap();
        s.execute("table.setCell", &json!({"table": tid, "row": row, "col": 0, "text": "Name"})).unwrap();
        s.execute("table.setCell", &json!({"table": tid, "row": row, "col": 1, "insets": 7})).unwrap();
        let source = tbl(&s, sid, tid);
        s.execute("table.select", &json!({"table": tid, "rows": [row, row], "cols": [0, 1]})).unwrap();
        let copied = json!({"text": s.execute("edit.copy", &json!({})).unwrap()["text"]});
        let look = |t: &Table, r: usize| {
            let cell = |c: usize| t.cell(r, c).unwrap();
            let drawn = |c| t.drawn_fill(r, c).map(|(name, tint)| (name.to_string(), tint));
            [0, 1].map(|c| (cell(c).fill.clone(), cell(c).insets, cell(c).text.text.clone(), drawn(c)))
        };
        let want = look(&source, row);
        assert_eq!((want[0].0.as_str(), want[1].1), (fill, [7.0; 4]), "the source row");

        let r = s.execute("frame.create", &json!({"rect": [36, 420, 336, 600], "content": "text"})).unwrap();
        let to = StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": to.0, "anchor": 0, "focus": 0})).unwrap();
        let before = s.doc().unwrap().doc.stories.clone();
        s.execute("edit.paste", &copied).unwrap();
        let only = |d: &designcraft_doc::Document| (**d.story(to).unwrap().tables.values().next().unwrap()).clone();
        let holds = |t: &Table, what: &str| {
            assert_eq!(t.rows.iter().map(|r| r.kind).collect::<Vec<_>>(), [RowKind::Body], "{what}");
            assert_eq!((t.rows[0].start, t.rows[0].keep_with_next), (designcraft_doc::StartParagraph::Anywhere, false), "{style} {what}");
            assert_eq!(look(t, 0), want, "{style} {what}");
            for cell in &t.cells {
                assert_eq!((cell.style.as_str(), cell.style_direct), (style, styled), "{style} {what}");
            }
        };
        let d = &s.doc().unwrap().doc;
        d.check().unwrap();
        holds(&only(d), "pasted at a caret");
        holds(&only(&designcraft_format::load(&designcraft_format::save(d).unwrap()).unwrap()), "saved and opened");
        let back = designcraft_idml::import_idml(&designcraft_idml::export_idml(d)).unwrap();
        back.check().unwrap();
        let tables = back.stories.values().flat_map(|st| st.tables.values()).filter(|t| t.nrows() == 1).collect::<Vec<_>>();
        assert_eq!(tables.len(), 1, "one through IDML");
        holds(tables[0], "through IDML");

        // Another row on the side where the source has its body rows.
        let pasted = only(d).id;
        let (side, at, convert, kinds) = if row == 0 {
            ("below", 0, "table.convertRowsToHeader", [RowKind::Header, RowKind::Body])
        } else {
            ("above", 1, "table.convertRowsToFooter", [RowKind::Body, RowKind::Footer])
        };
        s.execute("table.insertRow", &json!({"story": to.0, "table": pasted, "rows": [0, 0], "where": side})).unwrap();
        let t = only(&s.doc().unwrap().doc);
        assert_eq!(look(&t, at), want, "{style} beside another row");
        assert_eq!(t.options.alt_rows.as_ref().unwrap().fill_for(1 - at, 2), Some(("[Paper]", 0.2)), "{style}: the pattern goes on with that row");
        s.execute(convert, &json!({"story": to.0, "table": pasted, "rows": [at, at]})).unwrap();
        let t = only(&s.doc().unwrap().doc);
        assert_eq!(t.rows.iter().map(|r| r.kind).collect::<Vec<_>>(), kinds, "{style}");
        assert_eq!(look(&t, at), want, "{style} with its old kind again");
        for _ in 0..3 {
            s.execute("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.doc().unwrap().doc.stories, before, "undone");

        s.execute("table.select", &json!({"story": sid.0, "table": tid, "rows": [1, 1], "cols": [0, 1]})).unwrap();
        s.execute("edit.paste", &copied).unwrap();
        let t = tbl(&s, sid, tid);
        assert_eq!(t.rows.iter().map(|r| r.kind).collect::<Vec<_>>(), [RowKind::Header, RowKind::Body, RowKind::Body, RowKind::Footer]);
        let landed = t.cell(1, 0).unwrap();
        assert_eq!((landed.text.text.as_str(), landed.style.as_str(), landed.style_direct), ("Name", "Body", false), "the body style applies there");
    }
}

/// Cells of a pasted HTML table take what the HTML leaves unset from the cell style [Basic Table]
/// gives them, rather than keeping the built-in values as overrides.
#[test]
fn a_pasted_html_table_takes_the_basic_table_cell_style() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]", "insets": 8})).unwrap();
    s.execute("style.table.edit", &json!({"name": "[Basic Table]", "body": "Body"})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    let sid = StoryId(r["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.execute("edit.paste", &json!({"text": "a\tb", "html": "<table><tr><td>a</td><td>b</td></tr></table>"})).unwrap();
    let st = s.doc().unwrap().doc.story(sid).unwrap();
    let t = st.tables.values().next().unwrap();
    for c in &t.cells {
        assert_eq!((c.style.as_str(), c.fill.as_str(), c.insets), ("Body", "[Black]", [8.0; 4]));
    }
}

/// A copied cell that lands under a merge is left out, so the condition only it is under doesn't
/// come into the other document.
#[test]
fn copied_cells_left_out_under_a_merge_bring_no_conditions() {
    for merged in [false, true] {
        let (mut s, sid, tid) = table(1, 2);
        s.edit(|d, _| {
            d.conditions.push(designcraft_doc::Condition { name: "Answers".into(), color: [200, 0, 0], visible: false });
            let text = &mut d.story_mut(sid).unwrap().table_mut(tid).unwrap().cell_mut(0, 1).unwrap().text;
            text.format_chars(0..3, |f| f.over.conditions = Some(vec!["Answers".into()]));
            Ok(())
        })
        .unwrap();
        s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap();
        let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
        s.execute("file.new", &json!({"pages": 1})).unwrap();
        s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
        if merged {
            s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap();
            s.execute("table.merge", &json!({})).unwrap();
        }
        select(&mut s, 0, 0);
        let r = s.execute("edit.paste", &json!({"text": text})).unwrap();
        assert_eq!(r["skipped"], usize::from(merged), "{r}");
        assert_eq!(s.doc().unwrap().doc.conditions.is_empty(), merged, "merged: {merged}");
        s.doc().unwrap().doc.check().unwrap();
    }
}

/// Pasted cells leave the copied table's own options behind, so the swatch only its border names
/// doesn't come into the other document; the one a cell is filled with does.
#[test]
fn copied_cells_bring_no_swatch_of_their_tables_options() {
    use designcraft_color::Color;
    use designcraft_color::swatch::{Swatch, SwatchValue};
    let (mut s, _, _) = table(1, 2);
    s.edit(|d, _| {
        for name in ["Edge", "Shade"] {
            d.swatches.push(Swatch {
                name: name.into(),
                value: SwatchValue::Color { color: Color::rgb(1.0, 0.0, 0.0), color_type: designcraft_color::ColorType::Process },
                locked: false,
                named: true,
                hidden: false,
            });
        }
        Ok(())
    })
    .unwrap();
    s.execute("table.options", &json!({"border": {"weight": 2, "color": "Edge"}})).unwrap();
    s.execute("table.setCell", &json!({"rows": [0, 0], "cols": [0, 0], "fill": "Shade"})).unwrap();
    select(&mut s, 0, 0);
    let text = s.execute("edit.copy", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
    select(&mut s, 0, 0);
    s.execute("edit.paste", &json!({"text": text})).unwrap();
    let has = |name: &str| s.doc().unwrap().doc.swatches.iter().any(|w| w.name == name);
    assert_eq!((has("Edge"), has("Shade")), (false, true));
}
