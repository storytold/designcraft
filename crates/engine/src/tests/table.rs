use serde_json::{Value, json};

use super::{Session, doc};
use crate::Result;

fn session_with_frame() -> (Session, u64, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let r = s.execute("frame.create", &json!({"rect": [36, 36, 336, 500], "content": "text"})).unwrap();
    let sid = r["story"].as_u64().unwrap();
    let fid = r["id"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Intro"})).unwrap();
    (s, sid, fid)
}

fn check(s: &Session) {
    s.doc().unwrap().doc.check().unwrap();
}

#[test]
fn table_id_without_story_rejects_multiple_matching_stories() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let first = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
    let first_story = first["story"].as_u64().unwrap();
    let shared_id = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let second = s.execute("frame.create", &json!({"rect": [320, 36, 580, 200], "content": "text"})).unwrap();
    let second_story = second["story"].as_u64().unwrap();
    let second_id = s.execute("table.insert", &json!({"rows": 2, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.edit(|d, _| {
        let story = d.story_mut(doc::StoryId(second_story)).unwrap();
        let mut table = (*story.tables.remove(&second_id).unwrap()).clone();
        table.id = shared_id;
        story.tables.insert(shared_id, std::sync::Arc::new(table));
        for para in &mut story.paras {
            if para.table == Some(second_id) {
                para.table = Some(shared_id);
            }
        }
        Ok(())
    })
    .unwrap();
    check(&s);

    let error = s.execute("table.get", &json!({"table": shared_id})).unwrap_err();
    assert!(error.to_string().contains("multiple stories"), "{error}");
    assert!(error.to_string().contains("story"), "{error}");
    assert_eq!(s.execute("table.get", &json!({"story": first_story, "table": shared_id})).unwrap()["rows"].as_array().unwrap().len(), 1);
    assert_eq!(s.execute("table.get", &json!({"story": second_story, "table": shared_id})).unwrap()["rows"].as_array().unwrap().len(), 2);
}

#[test]
fn table_target_rejects_wrong_typed_story_and_table_ids() {
    let (mut s, story, _) = session_with_frame();
    let table = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    for (key, value) in [
        ("story", json!("other")),
        ("story", json!("")),
        ("story", json!(-1)),
        ("story", json!(1.5)),
        ("story", Value::Null),
        ("table", json!("other")),
        ("table", json!("")),
        ("table", json!(-1)),
        ("table", json!(1.5)),
        ("table", Value::Null),
    ] {
        let mut params = json!({"story": story, "table": table});
        params[key] = value;
        let error = s.execute("table.get", &params).unwrap_err();
        assert!(error.to_string().contains(&format!("`{key}`")), "{key}: {error}");
    }
    let undo = s.doc().unwrap().history.undo.len();
    let error = s.execute("table.setCell", &json!({"story": null, "table": table, "insets": 7})).unwrap_err();
    assert!(error.to_string().contains("`story`"), "{error}");
    assert_eq!(s.doc().unwrap().history.undo.len(), undo);
    for params in [json!({"story": story, "table": u64::MAX}), json!({"story": u64::MAX, "table": table})] {
        let error = s.execute("table.get", &params).unwrap_err();
        assert!(error.to_string().contains("no table"), "{error}");
    }
    // With nothing in a table selected, a malformed `table` is refused as such, not as disabled.
    s.execute("edit.deselectAll", &json!({})).unwrap();
    for id in ["table.selectTable", "table.insertRow"] {
        for value in [json!("other"), json!(-1), Value::Null] {
            let error = s.execute(id, &json!({ "table": value })).unwrap_err();
            assert!(!matches!(error, crate::EngineError::Disabled(..)) && error.to_string().contains("`table`"), "{id} {value}: {error}");
        }
    }
    assert_eq!(s.doc().unwrap().history.undo.len(), undo);
}

#[test]
fn table_text_replacement_floors_utf8_selection_and_allows_quote_typing() {
    for (original, (a, b), replacement, (after_a, after_b), quoted) in [
        ("a", (1, 1), "é", (0, 0), Some("“é")), // Exact caret/quote baseline.
        ("abc", (3, 3), "🙂", (0, 0), Some("“🙂")),
        ("ab", (1, 2), "éX", (0, 2), None),
        ("ab", (2, 1), "éX", (2, 0), None),
        ("abcdef", (3, 5), "🙂éX", (0, 4), None),
        ("abcdef", (5, 3), "🙂éX", (4, 0), None),
        ("abc", (1, 2), "🙂", (0, 0), None),     // Both endpoints floor to the same boundary.
        ("abcdef", (2, 6), "é🙂", (2, 6), None), // Valid Unicode endpoints stay fixed.
        ("abcdef", (1, 4), "ABCDEF", (1, 4), None),
        ("abcdef", (4, 1), "ABCDEF", (4, 1), None),
        ("abcdef", (6, 6), "é", (2, 2), None), // Shortening clamps to EOF.
        ("abc", (1, 3), "", (0, 0), None),
    ] {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": ""})).unwrap();
        let sid = frame["story"].as_u64().unwrap();
        let fid = frame["id"].as_u64().unwrap();
        let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        s.execute("text.insert", &json!({"text": original, "raw": true})).unwrap();
        // Real commands position the child selection; text.select addresses parent stories.
        for _ in a..original.len() {
            s.execute("text.move", &json!({"dir": "left"})).unwrap();
        }
        let (dir, steps) = if b >= a { ("right", b - a) } else { ("left", a - b) };
        for _ in 0..steps {
            s.execute("text.move", &json!({"dir": dir, "extend": true})).unwrap();
        }
        let mut expected = s.doc().unwrap().selection.clone();
        let selected = expected.text.as_mut().unwrap();
        assert_eq!((selected.anchor, selected.focus), (a, b));
        assert_eq!(selected.frame, Some(doc::ItemId(fid)));
        assert_eq!(selected.cell, Some(doc::CellAddr { table: tid, row: 0, col: 0 }));
        (selected.anchor, selected.focus) = (after_a, after_b);
        let parent = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().text.clone();
        s.execute("table.setCell", &json!({"text": replacement})).unwrap();
        assert_eq!(table_for(&s, sid, tid).cell(0, 0).unwrap().text.text, replacement);
        assert_eq!(s.doc().unwrap().selection, expected, "{original}: {a}->{b}, replacement {replacement}");
        assert!(replacement.is_char_boundary(after_a) && replacement.is_char_boundary(after_b));
        assert_eq!(s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().text, parent);
        if let Some(quoted) = quoted {
            assert!(s.prefs.typographers_quotes);
            s.execute("text.insert", &json!({"text": "\""})).unwrap();
            assert_eq!(table_for(&s, sid, tid).cell(0, 0).unwrap().text.text, quoted);
            let selected = expected.text.as_mut().unwrap();
            (selected.anchor, selected.focus) = (3, 3); // Opening curly quote is three bytes.
            assert_eq!(s.doc().unwrap().selection, expected);
        }
        check(&s);
    }
}

#[test]
fn table_edit_after_anchor_removal_floors_parent_caret() {
    for (original, (a, b), replacement, pos, quoted, typed_pos) in [("ab", (1, 2), "é", 0, "“é\n", 3), ("abcde", (5, 1), "é🙂", 2, "é”🙂\n", 5)]
    {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let other = s.execute("frame.create", &json!({"rect": [320, 36, 580, 200], "content": "text"})).unwrap();
        let other_sid = other["story"].as_u64().unwrap();
        let other_tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        s.execute("text.insert", &json!({"text": "keep", "raw": true})).unwrap();
        let mut expected_other = table_for(&s, other_sid, other_tid).clone();
        expected_other.cell_mut(0, 0).unwrap().insets = [7.0; 4];

        let frame = s.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text"})).unwrap();
        let sid = frame["story"].as_u64().unwrap();
        let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        s.execute("text.insert", &json!({"text": original, "raw": true})).unwrap();
        for _ in a..original.len() {
            s.execute("text.move", &json!({"dir": "left"})).unwrap();
        }
        let (dir, steps) = if b >= a { ("right", b - a) } else { ("left", a - b) };
        for _ in 0..steps {
            s.execute("text.move", &json!({"dir": dir, "extend": true})).unwrap();
        }
        let mut expected = s.doc().unwrap().selection.clone();
        let selected = expected.text.unwrap();
        assert_eq!((selected.anchor, selected.focus), (a, b));
        assert_eq!(selected.frame, Some(doc::ItemId(frame["id"].as_u64().unwrap())));
        assert_eq!(selected.cell, Some(doc::CellAddr { table: tid, row: 0, col: 0 }));
        // Explicit parent replacement removes its anchor, leaving the child address stale. The return
        // after it is matched too: a match of the anchor alone is passed over.
        let (find, change) = (format!("{}^p", doc::TABLE_ANCHOR), format!("{replacement}^p"));
        assert_eq!(s.execute("find.change", &json!({"story": sid, "find": find, "change": change})).unwrap()["count"], 1);
        let parent = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap();
        assert_eq!(parent.text, format!("{replacement}\n"));
        assert!(!parent.tables.contains_key(&tid));
        assert_eq!(s.doc().unwrap().selection, expected);
        assert!(!parent.text.is_char_boundary(selected.anchor));
        // An explicit edit to the surviving table reaches the disappeared-table fallback.
        s.execute("table.setCell", &json!({"story": other_sid, "table": other_tid, "insets": 7})).unwrap();
        let selected = expected.text.as_mut().unwrap();
        (selected.anchor, selected.focus, selected.cell) = (pos, pos, None); // Both floor the OLD anchor.
        assert_eq!(s.doc().unwrap().selection, expected);
        assert_eq!(s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().text, format!("{replacement}\n"));
        assert_eq!(table_for(&s, other_sid, other_tid), &expected_other);
        s.execute("text.insert", &json!({"text": "\""})).unwrap();
        assert_eq!(s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().text, quoted);
        let selected = expected.text.as_mut().unwrap();
        (selected.anchor, selected.focus) = (typed_pos, typed_pos);
        assert_eq!(s.doc().unwrap().selection, expected);
        assert_eq!(table_for(&s, other_sid, other_tid), &expected_other);
        check(&s);
    }
}

/// Footnote text is addressed as a cell, but the table commands don't take it for one.
#[test]
fn the_cell_commands_refuse_footnote_text() {
    let (mut s, sid, _) = session_with_frame();
    s.execute("story.setText", &json!({"story": sid, "text": "Hello"})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 5, "focus": 5})).unwrap();
    s.execute("footnote.insert", &json!({"text": "Note"})).unwrap();
    let before = s.doc().unwrap().selection.clone();
    assert!(before.text.and_then(|t| t.cell).and_then(|c| c.footnote_id()).is_some(), "the caret is in the footnote");
    for cmd in ["table.toggleSelection", "table.prevCell", "table.nextCell"] {
        assert!(s.execute(cmd, &json!({})).is_err(), "{cmd}");
    }
    assert_eq!(s.doc().unwrap().selection, before);
    // A Tab there is typed into the footnote, not taken for the next cell.
    s.execute("text.insert", &json!({"text": "\t"})).unwrap();
    let notes = s.execute("footnote.list", &json!({})).unwrap();
    assert!(notes[0]["text"].as_str().is_some_and(|t| t.contains('\t')), "{notes}");
}

/// Esc in a table toggles between the text and the cell (InDesign's Esc): the caret in a cell
/// selects that cell, and selected cells select the first one's text; Shift+Tab goes back a cell.
#[test]
fn escape_toggles_text_and_cell_selection() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.nextCell", &json!({})).unwrap();
    s.execute("text.insert", &json!({"text": "Phone"})).unwrap();
    let cell = designcraft_doc::CellAddr { table: tid, row: 0, col: 1 };
    assert_eq!(s.execute("table.toggleSelection", &json!({})).unwrap(), json!({"cells": true}));
    let sel = s.doc().unwrap().selection.clone();
    let cells = sel.cells.unwrap();
    assert_eq!((cells.story.0, cells.table, cells.range), (sid, tid, designcraft_doc::CellRange::cell(0, 1)));
    assert_eq!(sel.text.unwrap().cell, Some(cell));
    assert_eq!(s.execute("table.toggleSelection", &json!({})).unwrap(), json!({"cells": false}));
    let sel = s.doc().unwrap().selection.clone();
    assert!(sel.cells.is_none());
    let t = sel.text.unwrap();
    assert_eq!((t.cell, t.range()), (Some(cell), 0..5), "the cell's text is selected");
    s.execute("table.prevCell", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().selection.text.unwrap().cell, Some(designcraft_doc::CellAddr { col: 0, ..cell }));
    // With the cell selected, typing replaces its text and leaves the caret after it.
    s.execute("table.nextCell", &json!({})).unwrap();
    s.execute("table.toggleSelection", &json!({})).unwrap();
    s.execute("text.insert", &json!({"text": "Fax"})).unwrap();
    let t = s.execute("table.get", &json!({"table": tid})).unwrap();
    assert_eq!(t["cells"][1]["text"], "Fax");
    let sel = s.doc().unwrap().selection.clone();
    assert!(sel.cells.is_none());
    assert_eq!(sel.text.unwrap().range(), 3..3);
    // Moving the caret leaves the cell selection: typing inserts at the caret, not over the cell.
    s.execute("table.toggleSelection", &json!({})).unwrap();
    s.execute("text.move", &json!({"dir": "right"})).unwrap();
    assert!(s.doc().unwrap().selection.cells.is_none());
    s.execute("text.insert", &json!({"text": "!"})).unwrap();
    assert_eq!(s.execute("table.get", &json!({"table": tid})).unwrap()["cells"][1]["text"], "F!ax");
    // A selection that starts inside a merged cell goes back to the merged cell's text.
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 0]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    s.execute("table.select", &json!({"rows": [1, 1], "cols": [0, 1]})).unwrap();
    s.execute("table.toggleSelection", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().selection.text.unwrap().cell, Some(designcraft_doc::CellAddr { row: 0, col: 0, ..cell }));
    // Outside a table there is nothing to toggle.
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    assert!(s.execute("table.toggleSelection", &json!({})).is_err());
}

#[test]
fn a_cell_gradient_goes_to_the_selected_cells_only() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    let cells = |s: &mut Session| s.execute("table.get", &json!({})).unwrap()["cells"].as_array().unwrap().clone();
    let before = cells(&mut s);
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 0]})).unwrap();
    s.execute("object.gradient", &json!({"cells": true, "angle": 90})).unwrap();
    let after = cells(&mut s);
    let swatches = s.doc().unwrap().doc.swatches.clone();
    for (old, new) in before.iter().zip(&after) {
        if new["col"] == 0 {
            let fill = new["fill"].as_str().unwrap();
            assert!(designcraft_color::swatch::resolve_gradient(&swatches, fill).is_some(), "selected cell gets a gradient: {new}");
            assert_eq!(new["gradientAngle"], json!(90.0), "selected cell gets the angle");
        } else {
            assert_eq!(new, old, "a cell outside the selection is unchanged");
        }
    }
    // The same gradient again, or a colour the cells already have, changes nothing and records no undo step.
    let undo = |s: &Session| s.doc().unwrap().history.undo.len();
    let steps = undo(&s);
    s.execute("object.gradient", &json!({"cells": true, "angle": 90})).unwrap();
    assert_eq!(undo(&s), steps, "a repeated gradient makes no undo step");
    s.execute("object.color", &json!({"color": "#ff0000", "cells": true})).unwrap();
    let steps = undo(&s);
    assert!(steps > 0, "the first colour is an undo step");
    s.execute("object.color", &json!({"color": "#ff0000", "cells": true})).unwrap();
    assert_eq!(undo(&s), steps, "a repeated colour makes no undo step");
    check(&s);
}

fn selected_merged_table(column: bool) -> (Session, u64, u64, u64) {
    let (mut s, sid, fid) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    for (i, text) in ["A", "B", "C", "D"].iter().enumerate() {
        s.execute("text.insert", &json!({"text": text})).unwrap();
        if i < 3 {
            s.execute("table.nextCell", &json!({})).unwrap();
        }
    }
    let merge = if column { json!({"rows": [0, 0], "cols": [0, 1]}) } else { json!({"rows": [0, 1], "cols": [0, 0]}) };
    s.execute("table.select", &merge).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    s.execute("table.select", &json!({"rows": [1, 1], "cols": [1, 1]})).unwrap();
    s.execute(if column { "table.selectColumn" } else { "table.selectRow" }, &json!({})).unwrap();
    (s, sid, tid, fid)
}

#[test]
fn selected_merged_owners_receive_text_formatting_and_character_styles() {
    for column in [true, false] {
        let (mut s, sid, tid, _) = selected_merged_table(column);
        let selected = s.doc().unwrap().selection.clone();
        assert_eq!(selected.cells.unwrap().range, if column { doc::CellRange::new(0, 1, 1, 1) } else { doc::CellRange::new(1, 0, 1, 1) });
        let before = table_for(&s, sid, tid).clone();
        let neighbor = if column { (1, 0) } else { (0, 1) };
        s.execute("type.char", &json!({"attrs": {"size": 23}})).unwrap();
        for (r, c) in [(0, 0), (1, 1)] {
            let cell = table_for(&s, sid, tid).cell(r, c).unwrap();
            assert!(cell.text.runs().all(|(_, f)| f.over.size == Some(23.0)), "all runs of owner {r},{c}");
            assert_eq!(cell.text.text, before.cell(r, c).unwrap().text.text);
        }
        assert_eq!(table_for(&s, sid, tid).cell(neighbor.0, neighbor.1), before.cell(neighbor.0, neighbor.1));
        assert_eq!(s.doc().unwrap().selection, selected);
        s.execute("style.character.create", &json!({"name": "Selected owners", "chars": {"tracking": 37}})).unwrap();
        s.execute("style.character.apply", &json!({"name": "Selected owners"})).unwrap();
        for (r, c) in [(0, 0), (1, 1)] {
            assert!(table_for(&s, sid, tid).cell(r, c).unwrap().text.runs().all(|(_, f)| f.style == "Selected owners"));
        }
        let after = table_for(&s, sid, tid);
        assert_eq!(after.cell(neighbor.0, neighbor.1), before.cell(neighbor.0, neighbor.1));
        assert_eq!(after.rows, before.rows);
        assert_eq!(after.columns, before.columns);
        assert_eq!(s.doc().unwrap().selection, selected, "formatting preserves the original grid rectangle");
        check(&s);
    }
}

#[test]
fn selected_merged_owners_receive_cell_options_and_unique_style_counts() {
    for column in [true, false] {
        let (mut s, sid, tid, _) = selected_merged_table(column);
        let range = s.doc().unwrap().selection.cells.unwrap().range;
        let before = table_for(&s, sid, tid).clone();
        let neighbor = if column { (1, 0) } else { (0, 1) };
        let covered = if column { (0, 1) } else { (1, 0) };
        s.execute("table.setCell", &json!({"fill": "[Black]", "insets": 7, "text": "REPLACED"})).unwrap();
        for (r, c) in [(0, 0), (1, 1)] {
            let cell = table_for(&s, sid, tid).cell(r, c).unwrap();
            assert_eq!(serde_json::to_value(&cell.fill).unwrap(), json!("[Black]"));
            assert_eq!(cell.insets, [7.0; 4]);
            assert_eq!(cell.text.text, "REPLACED");
        }
        s.execute("style.cell.create", &json!({"name": "Selected cell owners", "insets": 9})).unwrap();
        // The owners' insets of 7 are their own, which a plain apply keeps.
        assert_eq!(s.execute("style.cell.apply", &json!({"name": "Selected cell owners", "clearOverrides": true})).unwrap()["cells"], 2);
        let after = table_for(&s, sid, tid);
        for (r, c) in [(0, 0), (1, 1)] {
            assert_eq!(after.cell(r, c).unwrap().style, "Selected cell owners");
            assert_eq!(after.cell(r, c).unwrap().insets, [9.0; 4]);
        }
        assert_eq!(after.cell(neighbor.0, neighbor.1), before.cell(neighbor.0, neighbor.1));
        // The cell a merge covers takes the style with its owner, so an unmerge shows the same look.
        let covered_after = after.cell(covered.0, covered.1).unwrap();
        assert_eq!((covered_after.style.as_str(), covered_after.insets), ("Selected cell owners", [9.0; 4]));
        assert_eq!(covered_after.text, before.cell(covered.0, covered.1).unwrap().text, "its text stays");
        assert_eq!(after.rows, before.rows);
        assert_eq!(after.columns, before.columns);
        assert_eq!(s.doc().unwrap().selection.cells.unwrap().range, range);
        let merged = if column { json!({"rows": [0, 0], "cols": [0, 1]}) } else { json!({"rows": [0, 1], "cols": [0, 0]}) };
        s.execute("table.select", &merged).unwrap();
        assert_eq!(s.execute("style.cell.apply", &json!({"name": "Selected cell owners"})).unwrap()["cells"], 1);
        check(&s);
    }
}

#[test]
fn selecting_part_of_a_merged_cell_strokes_its_whole_outline() {
    // Row 0 is one merged cell; selecting its second grid position selects the whole cell, so
    // all four of its edges are outer edges.
    for rtl in [false, true] {
        for outer in [false, true] {
            let (mut s, sid, tid, _) = selected_merged_table(true);
            if rtl {
                s.execute("table.options", &json!({"direction": "rightToLeft"})).unwrap();
            }
            s.execute("table.select", &json!({"rows": [0, 0], "cols": [1, 1]})).unwrap();
            let before = table_for(&s, sid, tid).clone();
            let edges = if outer { "outer" } else { "inner" };
            s.execute("table.setCell", &json!({"stroke": {"weight": 3, "edges": edges}})).unwrap();
            let after = table_for(&s, sid, tid);
            let owner = after.cell(0, 0).unwrap();
            if outer {
                assert_eq!(owner.border_overrides, [true; 4]);
                assert_eq!(owner.stroke_defined, [true; 4]);
                assert!(owner.strokes.iter().all(|e| e.weight == 3.0));
                assert_eq!(owner.stroke_priorities, [1; 4]);
            } else {
                assert_eq!(Some(owner), before.cell(0, 0), "a single merged cell has no inner edges");
            }
            for (r, c) in [(0, 1), (1, 0), (1, 1)] {
                assert_eq!(after.cell(r, c), before.cell(r, c), "strict merged/covered mirror guard preserves {r},{c}");
            }
            let shown = s.execute("table.getCellStroke", &json!({"edges": "outer"})).unwrap();
            assert!(shown["edges"].as_u64().unwrap() >= 4, "the merged cell's outline is read: {shown}");
            if outer {
                assert_eq!(shown["weight"], 3.0);
            }
            assert_eq!(s.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::cell(0, 1));
            check(&s);
        }
    }
}

#[test]
fn cell_style_sampling_resolves_covered_point_but_retains_upper_left_policy() {
    let (mut s, sid, tid, _) = selected_merged_table(true);
    s.execute("table.setCell", &json!({"row": 0, "col": 0, "insets": 7})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 0], "cols": [1, 1]})).unwrap();
    let selection = s.doc().unwrap().selection.clone();
    let before = table_for(&s, sid, tid).clone();
    s.execute("style.cell.create", &json!({"name": "Covered", "fromSelection": true})).unwrap();
    assert_eq!(s.doc().unwrap().doc.styles.cell.iter().find(|c| c.name == "Covered").unwrap().insets, Some([7.0; 4]));
    assert_eq!(table_for(&s, sid, tid), &before);
    assert_eq!(s.doc().unwrap().selection, selection);

    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [1, 1]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    for (row, col, insets, size) in [(0, 1, 7, 17), (1, 0, 11, 29)] {
        s.execute("table.setCell", &json!({"row": row, "col": col, "text": "Text", "insets": insets})).unwrap();
        s.execute("table.select", &json!({"rows": [row, row], "cols": [col, col]})).unwrap();
        s.execute("type.char", &json!({"attrs": {"size": size}})).unwrap();
    }
    s.execute("table.selectRow", &json!({})).unwrap();
    let before = table_for(&s, sid, tid).clone();
    let selection = s.doc().unwrap().selection.clone();
    // Row-major owners are [(0,1),(1,0)], while the rectangle starts at (1,0).
    assert_eq!(s.execute("type.selectionAttrs", &json!({})).unwrap()["chars"]["size"], 17.0);
    s.execute("style.cell.create", &json!({"name": "Upper left", "fromSelection": true})).unwrap();
    assert_eq!(s.doc().unwrap().doc.styles.cell.iter().find(|c| c.name == "Upper left").unwrap().insets, Some([11.0; 4]));
    assert_eq!(table_for(&s, sid, tid), &before);
    assert_eq!(s.doc().unwrap().selection, selection);
}

#[test]
fn selected_merged_owners_convert_graphics_back_to_text() {
    let png = designcraft_render::Rendered { width: 1, height: 1, pixels: vec![255, 0, 0, 255] }.to_png();
    let image = crate::cmd::base64_encode(&png);
    for column in [true, false] {
        let (mut s, sid, tid, _) = selected_merged_table(column);
        let neighbor = if column { (1, 0) } else { (0, 1) };
        let covered = if column { (0, 1) } else { (1, 0) };
        for (r, c) in [covered, (1, 1), neighbor] {
            let placed = s.execute("table.placeGraphic", &json!({"row": r, "col": c, "base64": image, "name": "cell.png"})).unwrap();
            if (r, c) == covered {
                assert_eq!((placed["row"].as_u64(), placed["col"].as_u64()), (Some(0), Some(0)));
            }
        }
        let before = table_for(&s, sid, tid).clone();
        let selected = s.doc().unwrap().selection.cells.unwrap();
        s.execute("table.textCell", &json!({})).unwrap();
        let after = table_for(&s, sid, tid);
        for (r, c) in [(0, 0), (1, 1)] {
            assert!(before.cell(r, c).unwrap().graphic.is_some());
            assert!(after.cell(r, c).unwrap().graphic.is_none());
            assert_eq!(after.cell(r, c).unwrap().text, before.cell(r, c).unwrap().text);
        }
        assert_eq!(after.cell(neighbor.0, neighbor.1), before.cell(neighbor.0, neighbor.1));
        assert_eq!(after.cell(covered.0, covered.1), before.cell(covered.0, covered.1));
        assert_eq!(s.doc().unwrap().selection.cells, Some(selected));
        check(&s);
    }
}

#[test]
fn a_placed_graphic_grows_its_at_least_row() {
    let (mut s, sid, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
    let row_height = |s: &Session| {
        let st = s.doc().unwrap();
        let cs = s.cache.get(&st.doc, doc::StoryId(sid), None);
        cs.frames[0].tables[0].cell(0, 0).unwrap().rect.height()
    };
    let before = row_height(&s);
    let png = designcraft_render::Rendered { width: 40, height: 40, pixels: vec![255; 40 * 40 * 4] }.to_png();
    s.execute("table.placeGraphic", &json!({"row": 0, "col": 0, "base64": crate::cmd::base64_encode(&png), "name": "square.png"})).unwrap();
    assert!(row_height(&s) > before, "the At Least row grows to the graphic");
    check(&s);
}

#[test]
fn covered_selected_owner_drag_keeps_merged_move_restrictions_atomic() {
    for column in [true, false] {
        let (mut s, sid, _, fid) = selected_merged_table(column);
        let before = s.doc().unwrap().doc.clone();
        let selection = s.doc().unwrap().selection.clone();
        let revision = s.doc().unwrap().revision;
        let undo = s.doc().unwrap().history.undo.len();
        let redo = s.doc().unwrap().history.redo.len();
        let cs = s.cache.get(&before, doc::StoryId(sid), None);
        let cells = &cs.frames[0].tables[0].cells;
        let point = |row, col| {
            let cell = cells.iter().find(|c| c.row == row && c.col == col).unwrap();
            before.text_xf(before.item(doc::ItemId(fid)).unwrap()) * cell.rect.center()
        };
        let from = point(0, 0);
        let to = if column { point(1, 0) } else { point(0, 1) };
        let err = s.execute("table.dropCells", &json!({"frame": fid, "from": [from.x, from.y], "to": [to.x, to.y]})).unwrap_err();
        assert!(err.to_string().contains(if column { "unmerge cells that span columns" } else { "unmerge cells that span rows" }), "{err}");
        let st = s.doc().unwrap();
        assert_eq!(st.doc, before);
        assert_eq!(st.selection, selection);
        assert_eq!(st.revision, revision);
        assert_eq!((st.history.undo.len(), st.history.redo.len()), (undo, redo));
    }
}

#[test]
fn insert_type_in_cells_and_tab() {
    let (mut s, sid, _) = session_with_frame();
    let r = s.execute("table.insert", &json!({"rows": 2, "cols": 3, "headerRows": 1})).unwrap();
    let tid = r["table"].as_u64().unwrap();
    check(&s);
    // The caret is in the first cell; typing goes there.
    s.execute("text.insert", &json!({"text": "Name"})).unwrap();
    s.execute("text.insert", &json!({"text": "\t"})).unwrap();
    s.execute("text.insert", &json!({"text": "Value"})).unwrap();
    check(&s);
    let t = s.execute("table.get", &json!({})).unwrap();
    assert_eq!(t["table"], tid);
    assert_eq!(t["headerRows"], 1);
    assert_eq!(t["cells"][0]["text"], "Name");
    assert_eq!(t["cells"][1]["text"], "Value");
    // The story text holds only the anchor.
    let story = s.execute("story.get", &json!({"story": sid})).unwrap();
    assert!(story["text"].as_str().unwrap().contains(designcraft_doc::TABLE_ANCHOR));
    assert!(!story["text"].as_str().unwrap().contains("Name"));
    // Backspace edits the cell.
    s.execute("text.delete", &json!({})).unwrap();
    assert_eq!(s.execute("table.get", &json!({})).unwrap()["cells"][1]["text"], "Valu");
    // Tab in the last cell adds a row.
    for _ in 0..8 {
        s.execute("table.nextCell", &json!({})).unwrap();
    }
    assert_eq!(s.execute("table.get", &json!({})).unwrap()["rows"].as_array().unwrap().len(), 4);
    check(&s);
    // Undo restores the previous shape.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.execute("table.get", &json!({"table": tid})).unwrap()["rows"].as_array().unwrap().len(), 3);
}

#[test]
fn rows_columns_merge_and_options() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap();
    s.execute("table.insertRow", &json!({"where": "below", "count": 2})).unwrap();
    s.execute("table.insertColumnLeft", &json!({})).unwrap();
    check(&s);
    let t = s.execute("table.get", &json!({})).unwrap();
    assert_eq!((t["rows"].as_array().unwrap().len(), t["columns"].as_array().unwrap().len()), (5, 4));
    // The caret's cell moved right with the inserted column.
    assert_eq!(s.doc().unwrap().selection.text.unwrap().cell.unwrap().col, 1);
    s.execute("table.select", &json!({"rows": [1, 2], "cols": [1, 2]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    check(&s);
    let t = s.execute("table.get", &json!({})).unwrap();
    let m = t["cells"].as_array().unwrap().iter().find(|c| c["row"] == 1 && c["col"] == 1).unwrap().clone();
    assert_eq!((m["rowSpan"].as_u64(), m["colSpan"].as_u64()), (Some(2), Some(2)));
    s.execute("table.unmerge", &json!({})).unwrap();
    check(&s);
    s.execute("table.select", &json!({"what": "row", "rows": [0, 0]})).unwrap();
    s.execute("table.setCell", &json!({"fill": "[Black]", "tint": 0.3, "insets": 6, "vj": "center", "stroke": {"weight": 2, "edges": "bottom"}}))
        .unwrap();
    s.execute("table.setRowHeight", &json!({"height": 30, "mode": "exactly"})).unwrap();
    s.execute("table.setColumnWidth", &json!({"cols": [0, 0], "width": 40})).unwrap();
    s.execute(
        "table.options",
        &json!({"headerRows": 1, "altRows": {"first": 1, "firstColor": "[Black]", "firstTint": 0.1, "next": 1}, "border": {"weight": 2}}),
    )
    .unwrap();
    check(&s);
    let t = s.execute("table.get", &json!({})).unwrap();
    assert_eq!(t["headerRows"], 1);
    assert_eq!(t["rows"][0]["mode"], "exactly");
    assert_eq!(t["rows"][0]["height"], 30.0);
    assert_eq!(t["columns"][0]["width"], 40.0);
    assert_eq!(t["cells"][0]["fill"], "[Black]");
    assert_eq!(t["options"]["border"]["weight"], 2.0);
    // Composition reflects the fixed row height.
    let st = s.doc().unwrap();
    let sid = st.selection.text.unwrap().story;
    let cs = s.cache.get(&st.doc, sid, None);
    let tf = &cs.frames[0].tables[0];
    assert!((tf.cell(0, 1).unwrap().rect.height() - 30.0).abs() < 1e-6);
    assert!(tf.cell(1, 0).unwrap().fill.is_some());
    // Delete a row and a column, then the whole table.
    s.execute("table.deleteRow", &json!({"rows": [4, 4]})).unwrap();
    s.execute("table.deleteColumn", &json!({"cols": [0, 0]})).unwrap();
    check(&s);
    let t = s.execute("table.get", &json!({})).unwrap();
    // Five body rows, one header row added by `headerRows`, one row deleted.
    assert_eq!((t["rows"].as_array().unwrap().len(), t["columns"].as_array().unwrap().len()), (5, 3));
    s.execute("table.delete", &json!({})).unwrap();
    check(&s);
    let st = s.doc().unwrap();
    assert!(st.doc.stories.values().all(|x| x.tables.is_empty()));
    assert_eq!(st.doc.story(sid).unwrap().text, "Intro");
}

/// A table command given `story` and `table` acts on that table with nothing selected, the caret
/// outside the table, or a selection it can't act on, and a table that isn't there is refused.
#[test]
fn table_commands_run_on_a_named_table_without_a_table_selection() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let size = |s: &mut Session| {
        let t = s.execute("table.get", &json!({"story": sid, "table": tid})).unwrap();
        (t["rows"].as_array().unwrap().len(), t["columns"].as_array().unwrap().len())
    };
    assert_eq!(size(&mut s), (2, 2));
    s.execute("edit.deselectAll", &json!({})).unwrap();
    s.execute("table.insertRow", &json!({"story": sid, "table": tid, "where": "below"})).unwrap();
    assert_eq!(size(&mut s), (3, 2));
    s.execute("table.insertColumnRight", &json!({"table": tid})).unwrap();
    assert_eq!(size(&mut s), (3, 3));
    s.execute("table.convertRowsToHeader", &json!({"story": sid, "table": tid, "rows": [0, 0]})).unwrap();
    assert_eq!(s.execute("table.get", &json!({"table": tid})).unwrap()["headerRows"], 1);
    // A selected header row can't become a header, but the named rows can.
    s.execute("table.select", &json!({"table": tid, "rows": [0, 0], "what": "row"})).unwrap();
    assert!(!crate::cmd::find_command("table.convertRowsToHeader").unwrap().info(&s).enabled);
    s.execute("table.convertRowsToHeader", &json!({"table": tid, "rows": [1, 1]})).unwrap();
    assert_eq!(s.execute("table.get", &json!({"table": tid})).unwrap()["headerRows"], 2);
    // The caret in the story's text, outside the table.
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.deleteRow", &json!({"story": sid, "table": tid, "rows": [2, 2]})).unwrap();
    assert_eq!(size(&mut s), (2, 3));
    check(&s);
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let disabled = |r: Result<Value>| match r {
        Err(crate::EngineError::Disabled(_, why)) => why,
        other => panic!("expected Disabled, got {other:?}"),
    };
    assert_eq!(disabled(s.execute("table.insertRow", &json!({"table": tid + 100}))), format!("no table {}", tid + 100));
    assert_eq!(disabled(s.execute("table.insertRow", &json!({"story": sid + 100, "table": tid}))), format!("no table {tid}"));
    for story in [json!("x"), json!(-1), json!(null)] {
        let r = s.execute("table.insertRow", &json!({"story": story, "table": tid}));
        assert!(matches!(r, Err(crate::EngineError::BadParams { .. })), "{r:?}");
    }
    assert_eq!(size(&mut s), (2, 3));
}

/// A `story` that is not a non-negative integer is refused the same way whether or not a table is
/// selected, and the table is left unchanged.
#[test]
fn a_bad_story_is_refused_with_or_without_a_table_selection() {
    let (mut s, _, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let rows = |s: &mut Session| s.execute("table.get", &json!({"table": tid})).unwrap()["rows"].as_array().unwrap().len();
    for select in [json!({"table": tid, "rows": [0, 0], "what": "row"}), json!(null)] {
        if select.is_null() {
            s.execute("edit.deselectAll", &json!({})).unwrap();
        } else {
            s.execute("table.select", &select).unwrap();
        }
        for story in [json!("x"), json!(-1), json!(1.5), json!(null)] {
            let r = s.execute("table.insertRow", &json!({"story": story, "table": tid}));
            assert!(matches!(r, Err(crate::EngineError::BadParams { .. })), "{select} {story}: {r:?}");
        }
        assert_eq!(rows(&mut s), 2, "{select}");
    }
}

/// An edit to a named table leaves a caret in footnote text where it was.
#[test]
fn a_named_table_edit_keeps_a_footnote_caret() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("footnote.insert", &json!({"text": "Note"})).unwrap();
    let before = s.doc().unwrap().selection.clone();
    assert!(before.text.and_then(|t| t.cell).and_then(|c| c.footnote_id()).is_some(), "the caret is in the footnote");
    s.execute("table.insertRow", &json!({"table": tid})).unwrap();
    assert_eq!(s.execute("table.get", &json!({"table": tid})).unwrap()["rows"].as_array().unwrap().len(), 3);
    assert_eq!(s.doc().unwrap().selection, before);
    check(&s);
}

/// A caret in footnote text is not in a table: the table commands that need one are disabled
/// there, also when the caret's offset in the footnote falls on a table's paragraph in the main
/// story, and a call that names a table still runs.
#[test]
fn table_commands_are_disabled_in_footnote_text() {
    let in_table = ["table.insertRow", "table.deleteColumn", "table.merge", "table.options", "table.selectTable", "style.table.apply"];
    let info = |s: &Session, id: &str| crate::cmd::find_command(id).unwrap().info(s);
    for on_table in [false, true] {
        let (mut s, sid, _) = session_with_frame();
        let tid = if on_table {
            s.execute("story.setText", &json!({"story": sid, "text": "Hello"})).unwrap();
            s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
            let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
            let end = s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text.len();
            s.execute("text.select", &json!({"story": sid, "anchor": end, "focus": end})).unwrap();
            s.execute("footnote.insert", &json!({})).unwrap();
            tid
        } else {
            let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
            s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
            s.execute("footnote.insert", &json!({"text": "Note"})).unwrap();
            tid
        };
        let before = s.doc().unwrap().selection.clone();
        let caret = before.text.unwrap();
        assert!(caret.cell.and_then(|c| c.footnote_id()).is_some(), "the caret is in the footnote");
        let story = s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap();
        assert_eq!(story.table_at(caret.focus).is_some(), on_table, "focus {}", caret.focus);
        for id in in_table {
            let i = info(&s, id);
            assert!(!i.enabled, "{id} {on_table}");
            assert_eq!(i.disabled_reason.as_deref(), Some("place the insertion point in a table"), "{id} {on_table}");
            assert!(matches!(s.execute(id, &json!({})), Err(crate::EngineError::Disabled(..))), "{id} {on_table}");
        }
        // A query that takes any selection and names no table is told where to put the caret.
        let error = s.execute("table.get", &json!({})).unwrap_err().to_string();
        assert!(error.contains("place the insertion point in a table"), "{on_table}: {error}");
        assert_eq!(s.doc().unwrap().selection, before);
        s.execute("table.insertRow", &json!({"table": tid})).unwrap();
        assert_eq!(s.execute("table.get", &json!({"table": tid})).unwrap()["rows"].as_array().unwrap().len(), 3);
        assert_eq!(s.doc().unwrap().selection, before);
        check(&s);
    }
}

/// With nothing selected, the table commands stay disabled for menus and for calls that name no
/// table.
#[test]
fn table_commands_stay_disabled_with_nothing_selected() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    let in_table = ["table.insertRow", "table.deleteColumn", "table.merge", "table.options", "table.selectTable", "style.table.apply"];
    let in_cell = ["table.convertRowsToHeader", "table.nextCell"];
    let info = |s: &Session, id: &str| crate::cmd::find_command(id).unwrap().info(s);
    for id in in_table.iter().chain(&in_cell) {
        assert!(info(&s, id).enabled, "{id} is enabled with the caret in a cell");
    }
    s.execute("edit.deselectAll", &json!({})).unwrap();
    for (ids, reason) in [(&in_table[..], "place the insertion point in a table"), (&in_cell[..], "not in a table cell")] {
        for id in ids {
            let i = info(&s, id);
            assert!(!i.enabled, "{id}");
            assert_eq!(i.disabled_reason.as_deref(), Some(reason), "{id}");
            assert!(matches!(s.execute(id, &json!({})), Err(crate::EngineError::Disabled(..))), "{id}");
        }
    }
}

/// `table.insert` styles the table in the same step; a style that isn't there, or isn't a name,
/// leaves the story alone. Its dimensions stop at the documented limits.
#[test]
fn insert_table_with_a_style_is_one_step() {
    let (mut s, sid, _) = session_with_frame();
    s.execute("style.table.create", &json!({"name": "Grid"})).unwrap();
    for bad in [json!("Missing"), json!(7)] {
        assert!(s.execute("table.insert", &json!({"tableStyle": bad})).is_err(), "{bad}");
    }
    assert!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().tables.is_empty());
    for over in [json!({"rows": 501}), json!({"cols": 201}), json!({"headerRows": 101})] {
        assert!(s.execute("table.insert", &over).is_err(), "{over}");
    }
    let r = s.execute("table.insert", &json!({"rows": 500, "cols": 200, "headerRows": 100, "tableStyle": "Grid"})).unwrap();
    let t = s.execute("table.get", &json!({"table": r["table"]})).unwrap();
    assert_eq!(t["style"], "Grid");
    let n = |k: &str| t[k].as_array().unwrap().len() as u64;
    use crate::cmd::table::{MAX_BODY_ROWS, MAX_COLUMNS, MAX_HEADER_FOOTER_ROWS};
    assert_eq!((n("rows"), n("columns")), (MAX_BODY_ROWS + MAX_HEADER_FOOTER_ROWS, MAX_COLUMNS));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().tables.is_empty(), "one undo");
}

#[test]
fn convert_text_to_table_and_back() {
    let (mut s, sid, _) = session_with_frame();
    s.execute("story.setText", &json!({"story": sid, "text": "Ink\tCoverage\nPlum\t80%\nSunset\t45%\nAfter"})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 25})).unwrap();
    let r = s.execute("table.convertFromText", &json!({})).unwrap();
    assert_eq!(r["rows"], 3);
    check(&s);
    let t = s.execute("table.get", &json!({"table": r["table"]})).unwrap();
    assert_eq!(t["columns"].as_array().unwrap().len(), 2);
    assert_eq!(t["cells"][3]["text"], "80%");
    let story = s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text.clone();
    assert_eq!(story, format!("{}\nAfter", designcraft_doc::TABLE_ANCHOR));
    s.execute("table.convertToText", &json!({"table": r["table"]})).unwrap();
    check(&s);
    assert_eq!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text, "Ink\tCoverage\nPlum\t80%\nSunset\t45%\nAfter");
}

/// InDesign's Convert Text to Table and Convert Table to Text separators: tab, comma, paragraph or
/// any characters; with one separator for both, rows of Number of Columns cells; a Table Style.
#[test]
fn convert_text_to_table_with_indesigns_separators() {
    let (mut s, sid, _) = session_with_frame();
    let convert = |s: &mut Session, text: &str, p: Value| -> Result<Value> {
        s.execute("story.setText", &json!({"story": sid, "text": format!("{text}\nAfter")})).unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": text.len()})).unwrap();
        s.execute("table.convertFromText", &p)
    };
    let cells = |s: &mut Session, r: &Value| -> (usize, Vec<String>) {
        let t = s.execute("table.get", &json!({"table": r["table"]})).unwrap();
        let texts = t["cells"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap().to_string()).collect();
        (t["columns"].as_array().unwrap().len(), texts)
    };
    // Comma-separated columns, paragraphs for rows.
    let r = convert(&mut s, "Ink, Coverage\nPlum, 80%", json!({"columnSeparator": "comma"})).unwrap();
    assert_eq!(cells(&mut s, &r), (2, vec!["Ink".into(), "Coverage".into(), "Plum".into(), "80%".into()]));
    check(&s);
    // The lesson's list: one paragraph per cell; with two columns, two cells a row.
    let list = "Name:\nAddress:\nCity:\nState:";
    let r = convert(&mut s, list, json!({"columnSeparator": "paragraph", "rowSeparator": "paragraph", "columns": 2})).unwrap();
    assert_eq!(r["rows"], 2);
    assert_eq!(cells(&mut s, &r).0, 2);
    let r = convert(&mut s, list, json!({"columnSeparator": "tab"})).unwrap();
    assert_eq!((r["rows"].as_u64(), cells(&mut s, &r).0), (Some(4), 1), "a column of paragraphs");
    // Any characters separate: here " | " between columns and ";" between rows.
    let r = convert(&mut s, "a | b;c | d", json!({"columnSeparator": " | ", "rowSeparator": ";"})).unwrap();
    assert_eq!(cells(&mut s, &r), (2, vec!["a".into(), "b".into(), "c".into(), "d".into()]));
    // A table style is applied to the new table.
    s.execute("style.table.create", &json!({"name": "Grid"})).unwrap();
    let r = convert(&mut s, "x\ty", json!({"tableStyle": "Grid"})).unwrap();
    assert_eq!(s.execute("table.get", &json!({"table": r["table"]})).unwrap()["style"], "Grid");
    // A short last row: its padding cell takes the text's format too.
    let r = convert(&mut s, "a\nb\nc", json!({"columnSeparator": "paragraph", "rowSeparator": "paragraph", "columns": 2})).unwrap();
    let t = s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().tables[&r["table"].as_u64().unwrap()].clone();
    let fmt = |c: usize| t.cell(1, c).unwrap().text.chars[0].format.clone();
    assert_eq!(fmt(1), fmt(0), "the padding cell's format is the text's");
    for bad in [
        json!({"columnSeparator": ""}),
        json!({"rowSeparator": 3}),
        json!({"columns": 0}),
        json!({"columns": crate::cmd::table::MAX_COLUMNS + 1}),
        json!({"tableStyle": "Missing"}),
        json!({"tableStyle": 123}),
    ] {
        assert!(convert(&mut s, "p\tq", bad.clone()).is_err(), "{bad}");
    }
    // Text that would make too wide or too big a table is refused, and stays as it was.
    use crate::cmd::table::{MAX_COLUMNS, MAX_CONVERTED_CELLS};
    let wide = vec!["x"; MAX_COLUMNS as usize + 1].join("\t");
    assert!(convert(&mut s, &wide, json!({})).is_err(), "a row wider than a table can be");
    let long = vec!["a\tb"; MAX_CONVERTED_CELLS as usize / 2 + 1].join("\n");
    assert!(convert(&mut s, &long, json!({})).is_err(), "more cells than a table can have");
    assert_eq!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text, format!("{long}\nAfter"));
    let tall = vec!["a"; designcraft_doc::MAX_TABLE_ROWS + 1].join("\n");
    assert!(convert(&mut s, &tall, json!({})).is_err(), "more rows than a table can have");
    assert_eq!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text, format!("{tall}\nAfter"), "no text is dropped");
    let at_most = vec!["x"; MAX_COLUMNS as usize].join("\t");
    assert!(convert(&mut s, &at_most, json!({})).is_ok(), "a row as wide as a table can be");
    check(&s);
    // Back to text with a comma between columns and a tab between rows.
    let r = convert(&mut s, "Plum\t80%\nSunset\t45%", json!({})).unwrap();
    s.execute("table.convertToText", &json!({"table": r["table"], "columnSeparator": "comma", "rowSeparator": "tab"})).unwrap();
    check(&s);
    assert_eq!(s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text, "Plum,80%\tSunset,45%\nAfter");
}

#[test]
fn caret_placement_in_cells_and_cell_formatting() {
    let (mut s, sid, fid) = session_with_frame();
    let r = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    let tid = r["table"].as_u64().unwrap();
    s.execute("table.setCell", &json!({"rows": [1, 1], "cols": [1, 1], "text": "Hello"})).unwrap();
    // Click inside cell (1,1): spread coordinates = frame inner space here.
    let (rect, _) = {
        let st = s.doc().unwrap();
        let cs = s.cache.get(&st.doc, designcraft_doc::StoryId(sid), None);
        let c = cs.frames[0].tables[0].cell(1, 1).unwrap().clone();
        (c.rect, c)
    };
    let r = s.execute("text.placeCaret", &json!({"frame": fid, "point": [rect.x1 - 1.0, rect.center().y]})).unwrap();
    assert_eq!(r["cell"]["row"], 1);
    assert_eq!(r["cell"]["col"], 1);
    assert_eq!(r["pos"], 5);
    s.execute("text.insert", &json!({"text": "!"})).unwrap();
    assert_eq!(s.execute("table.get", &json!({"table": tid})).unwrap()["cells"][3]["text"], "Hello!");
    // Formatting at a cell caret/selection goes to the cell story.
    s.execute("edit.selectAll", &json!({})).unwrap();
    s.execute("type.char", &json!({"attrs": {"size": 20}})).unwrap();
    assert_eq!(s.execute("type.selectionAttrs", &json!({})).unwrap()["chars"]["size"], 20.0);
    check(&s);
    // Selected cells format whole cells.
    s.execute("table.select", &json!({"table": tid, "what": "table"})).unwrap();
    s.execute("type.para", &json!({"attrs": {"align": "center"}})).unwrap();
    let st = s.doc().unwrap();
    let t = &st.doc.story(designcraft_doc::StoryId(sid)).unwrap().tables[&tid];
    assert!(t.cells.iter().all(|c| c.text.paras[0].para.align == Some(designcraft_doc::Align::Center)));
    // Typing after the table starts a new paragraph instead of hiding text in the anchor paragraph.
    let a = st.doc.story(designcraft_doc::StoryId(sid)).unwrap().table_anchor(tid).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": a + 3, "focus": a + 3})).unwrap();
    s.execute("text.insert", &json!({"text": "Tail"})).unwrap();
    check(&s);
    let text = s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().text.clone();
    assert!(text.contains(&format!("{}\nTail", designcraft_doc::TABLE_ANCHOR)), "{text:?}");
}

#[test]
fn file_roundtrip_keeps_tables() {
    let (mut s, sid, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    s.execute("text.insert", &json!({"text": "A1"})).unwrap();
    let d = s.doc().unwrap().doc.clone();
    let bytes = crate::cmd::file_bytes(&d).unwrap();
    let back = crate::cmd::file_from(&bytes).unwrap();
    back.check().unwrap();
    let st = back.story(designcraft_doc::StoryId(sid)).unwrap();
    assert_eq!(st.tables.values().next().unwrap().cells[0].text.text, "A1");
}

#[test]
fn backspace_and_paste_between_tables_keep_both_and_the_file_reopens() {
    let n = designcraft_doc::TABLE_ANCHOR.len_utf8();
    let anchor_of = |s: &Session, sid: u64, tid: u64| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().table_anchor(tid).unwrap();
    let reopens_with = |s: &Session, sid: u64, ids: &[u64]| {
        let back = crate::cmd::file_from(&crate::cmd::file_bytes(&s.doc().unwrap().doc).unwrap()).unwrap();
        let st = back.story(doc::StoryId(sid)).unwrap();
        assert!(ids.iter().all(|id| st.table_anchor(*id).is_some()), "{:?}", st.tables.keys());
        assert_eq!(st.tables.len(), ids.len());
    };
    // Backspace at the start of the second of two consecutive tables.
    let (mut s, sid, _) = session_with_frame();
    let t1 = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let len = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().len();
    s.execute("text.select", &json!({"story": sid, "anchor": len})).unwrap();
    let t2 = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let a2 = anchor_of(&s, sid, t2);
    s.execute("text.select", &json!({"story": sid, "anchor": a2})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
    check(&s);
    reopens_with(&s, sid, &[t1, t2]);
    // Pasting a copy of a table right after its anchor.
    let (mut s, sid, _) = session_with_frame();
    let t1 = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let a1 = anchor_of(&s, sid, t1);
    s.execute("text.select", &json!({"story": sid, "anchor": a1, "focus": a1 + n})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": a1 + n})).unwrap();
    let pasted = s.execute("edit.paste", &json!({})).unwrap();
    check(&s);
    assert_eq!(pasted["pos"], a1 + 2 * n + 1);
    let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let copy = st.tables.keys().copied().find(|id| *id != t1).unwrap();
    assert_eq!((st.table_anchor(t1), st.table_anchor(copy)), (Some(a1), Some(a1 + n + 1)));
    reopens_with(&s, sid, &[t1, copy]);
}

fn table_for(s: &Session, sid: u64, tid: u64) -> &doc::Table {
    s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().tables.get(&tid).unwrap()
}

#[test]
fn explicit_cell_edges_win_imported_priorities_and_keep_undo_and_file_roundtrip() {
    for (direction, neighbors) in [
        (doc::TextDirection::LeftToRight, [(0, 1, 2), (1, 0, 3), (1, 2, 1), (2, 1, 0)]),
        (doc::TextDirection::RightToLeft, [(0, 1, 2), (1, 0, 1), (1, 2, 3), (2, 1, 0)]),
    ] {
        for imported_priority in [-7, 41, i32::MAX] {
            let (mut s, sid, _) = session_with_frame();
            let r = s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap();
            let tid = r["table"].as_u64().unwrap();
            s.edit(|d, _| {
                let t = d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap();
                t.options.border = doc::CellStroke::none();
                t.options.direction = direction;
                for cell in &mut t.cells {
                    cell.strokes = std::array::from_fn(|_| doc::CellStroke::none());
                }
                t.cell_mut(0, 0).unwrap().stroke_priorities[0] = -9;
                for (row, col, edge) in neighbors {
                    let cell = t.cell_mut(row, col).unwrap();
                    cell.strokes[edge] = doc::CellStroke { weight: 7.0, ..Default::default() };
                    cell.stroke_defined[edge] = true;
                    cell.stroke_priorities[edge] = imported_priority;
                }
                Ok(())
            })
            .unwrap();
            let before = table_for(&s, sid, tid).clone();
            s.execute("table.setCell", &json!({"row": 1, "col": 1, "stroke": {"weight": 0, "edges": "all"}})).unwrap();
            let after = table_for(&s, sid, tid).clone();
            assert_eq!(after.cell(0, 0).unwrap().stroke_priorities[0], -9, "unrelated signed priorities are preserved");
            let edited = after.cell(1, 1).unwrap();
            let priority = if imported_priority == i32::MAX { 2 } else { imported_priority.max(0) + 1 };
            assert_eq!(edited.stroke_defined, [true; 4]);
            assert_eq!(edited.border_overrides, [true; 4]);
            assert_eq!(edited.stroke_priorities, [priority; 4]);
            for (row, col, edge) in neighbors {
                let neighbor = after.cell(row, col).unwrap();
                assert_eq!(neighbor.strokes[edge].weight, 0.0);
                assert!(neighbor.stroke_defined[edge]);
                assert!(neighbor.border_overrides[edge]);
                assert_eq!(neighbor.stroke_priorities[edge], priority);
            }
            let composed = s.cache.get(&s.doc().unwrap().doc, doc::StoryId(sid), None);
            assert!(composed.frames.iter().flat_map(|f| &f.tables).all(|t| t.strokes.is_empty()));
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(table_for(&s, sid, tid), &before);
            s.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(table_for(&s, sid, tid), &after);
            let bytes = crate::cmd::file_bytes(&s.doc().unwrap().doc).unwrap();
            let back = crate::cmd::file_from(&bytes).unwrap();
            assert_eq!(back.story(doc::StoryId(sid)).unwrap().tables.get(&tid).unwrap().as_ref(), &after);
            check(&s);
        }
    }
}

#[test]
fn perimeter_edits_override_imported_sides_and_a_border_edit_reaches_every_side() {
    let (mut s, sid, _) = session_with_frame();
    let r = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    let tid = r["table"].as_u64().unwrap();
    s.edit(|d, _| {
        let t = d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap();
        t.options.border.weight = 4.0;
        t.options.borders = std::array::from_fn(|_| Some(doc::CellStroke { weight: 9.0, ..Default::default() }));
        Ok(())
    })
    .unwrap();
    s.execute("table.setCell", &json!({"stroke": {"tint": 0.25, "edges": "left"}})).unwrap();
    let t = table_for(&s, sid, tid);
    let cell = t.cell(0, 0).unwrap();
    assert_eq!(cell.stroke_defined, [false, true, false, false]);
    assert_eq!(cell.border_overrides, [false, true, false, false]);
    assert_eq!(cell.strokes[1].weight, 9.0, "partial edits preserve the visible perimeter base");
    assert_eq!(cell.strokes[1].tint, 0.25);
    let before = t.clone();
    s.execute("table.options", &json!({"border": {"weight": 3}})).unwrap();
    let t = table_for(&s, sid, tid);
    assert!(t.options.borders.iter().all(|b| b.as_ref().is_some_and(|b| b.weight == 3.0)), "every side takes the edited weight");
    assert_eq!(t.options.border.weight, 3.0);
    let composed = s.cache.get(&s.doc().unwrap().doc, doc::StoryId(sid), None);
    let frag = composed.frames.iter().flat_map(|f| &f.tables).next().unwrap();
    assert_eq!(frag.strokes.iter().filter(|s| s.stroke.weight == 3.0).count(), 3);
    assert_eq!(frag.strokes.iter().filter(|s| s.stroke.weight == 9.0 && s.stroke.tint == 0.25).count(), 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(table_for(&s, sid, tid), &before);
}

#[test]
fn inherited_cell_and_table_styles_apply_and_follow_base_edits() {
    let (mut s, sid, _) = session_with_frame();
    let r = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
    let tid = r["table"].as_u64().unwrap();
    s.execute("style.cell.create", &json!({"name": "Cell Base", "insets": 7, "stroke": {"weight": 2}})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Cell Child", "basedOn": "Cell Base", "fill": "[Paper]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Cell Child", "table": tid})).unwrap();
    let t = table_for(&s, sid, tid);
    assert!(t.cells.iter().all(|cell| cell.style == "Cell Child" && cell.insets == [7.0; 4] && cell.strokes[0].weight == 2.0));
    s.execute("style.cell.edit", &json!({"name": "Cell Base", "insets": 5})).unwrap();
    assert!(table_for(&s, sid, tid).cells.iter().all(|cell| cell.insets == [5.0; 4]));
    s.execute("style.table.create", &json!({"name": "Table Base", "body": "Cell Child", "border": {"weight": 6}, "spaceBefore": 8})).unwrap();
    s.execute("style.table.create", &json!({"name": "Table Child", "basedOn": "Table Base", "spaceAfter": 3})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Table Child"})).unwrap();
    let t = table_for(&s, sid, tid);
    assert_eq!(t.style, "Table Child");
    assert_eq!(t.options.border_for(0).weight, 6.0);
    assert_eq!(t.options.space_before, 8.0);
    assert_eq!(t.options.space_after, 3.0);
    assert!(t.cells.iter().all(|cell| cell.style == "Cell Child" && cell.insets == [5.0; 4]));
    s.execute("style.table.edit", &json!({"name": "Table Base", "border": {"weight": 4}, "spaceBefore": 10})).unwrap();
    let t = table_for(&s, sid, tid);
    assert_eq!(t.options.border_for(0).weight, 4.0);
    assert_eq!(t.options.space_before, 10.0);
    assert_eq!(t.options.space_after, 3.0);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(table_for(&s, sid, tid).options.border_for(0).weight, 6.0);
}

#[test]
fn uniform_style_edits_replace_imported_per_side_attributes() {
    let (mut s, sid, _) = session_with_frame();
    let r = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    let tid = r["table"].as_u64().unwrap();
    s.edit(|d, _| {
        d.styles_mut().cell.push(doc::CellStyle {
            name: "Imported Cell".into(),
            strokes: std::array::from_fn(|_| doc::CellStrokeAttrs { weight: Some(9.0), ..Default::default() }),
            inset_overrides: [Some(12.0); 4],
            ..Default::default()
        });
        d.styles_mut().table.push(doc::TableStyle {
            name: "Imported Table".into(),
            borders: std::array::from_fn(|_| doc::CellStrokeAttrs { weight: Some(10.0), ..Default::default() }),
            ..Default::default()
        });
        Ok(())
    })
    .unwrap();
    s.execute("style.cell.apply", &json!({"name": "Imported Cell"})).unwrap();
    s.execute("style.cell.edit", &json!({"name": "Imported Cell", "stroke": {"weight": 2}, "insets": 3})).unwrap();
    let cell = table_for(&s, sid, tid).cell(0, 0).unwrap();
    assert!(cell.strokes.iter().all(|edge| edge.weight == 2.0));
    assert_eq!(cell.insets, [3.0; 4]);
    s.execute("style.table.apply", &json!({"name": "Imported Table"})).unwrap();
    s.execute("style.table.edit", &json!({"name": "Imported Table", "border": {"weight": 4}})).unwrap();
    let t = table_for(&s, sid, tid);
    assert!((0..4).all(|edge| t.options.border_for(edge).weight == 4.0));
}

#[test]
fn rtl_cell_edge_selection_uses_physical_sides() {
    let (mut s, sid, _) = session_with_frame();
    let r = s.execute("table.insert", &json!({"rows": 1, "cols": 3})).unwrap();
    let tid = r["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"direction": "rightToLeft", "border": {"weight": 0}})).unwrap();
    s.execute("table.setCell", &json!({"cols": [0, 2], "stroke": {"weight": 0}})).unwrap();
    s.execute("table.setCell", &json!({"row": 0, "col": 0, "stroke": {"weight": 2, "edges": "left"}})).unwrap();
    let t = table_for(&s, sid, tid);
    assert_eq!(t.cell(0, 0).unwrap().strokes[1].weight, 2.0);
    assert_eq!(t.cell(0, 1).unwrap().strokes[3].weight, 2.0);
    assert_eq!(t.cell(0, 1).unwrap().strokes[1].weight, 0.0);
    s.execute("table.setCell", &json!({"cols": [0, 2], "stroke": {"weight": 5, "edges": "outer"}})).unwrap();
    let t = table_for(&s, sid, tid);
    assert_eq!(t.cell(0, 0).unwrap().strokes[3].weight, 5.0);
    assert_eq!(t.cell(0, 2).unwrap().strokes[1].weight, 5.0);
    assert_eq!(t.cell(0, 0).unwrap().strokes[1].weight, 2.0);
    assert_eq!(t.cell(0, 2).unwrap().strokes[3].weight, 0.0);
    s.execute("table.setCell", &json!({"cols": [0, 2], "stroke": {"weight": 0, "edges": "inner"}})).unwrap();
    let t = table_for(&s, sid, tid);
    assert_eq!(t.cell(0, 0).unwrap().strokes[3].weight, 5.0);
    assert_eq!(t.cell(0, 2).unwrap().strokes[1].weight, 5.0);
    assert_eq!(t.cell(0, 0).unwrap().strokes[1].weight, 0.0);
    assert_eq!(t.cell(0, 1).unwrap().strokes[3].weight, 0.0);
}

#[test]
fn editing_beside_a_merged_cell_only_changes_the_selected_edge_segment() {
    for direction in [doc::TextDirection::LeftToRight, doc::TextDirection::RightToLeft] {
        for imported_priority in [41, i32::MAX] {
            let (mut s, sid, _) = session_with_frame();
            let r = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
            let tid = r["table"].as_u64().unwrap();
            s.execute("table.merge", &json!({"row": 0, "cols": [0, 1]})).unwrap();
            s.edit(|d, _| {
                let t = d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap();
                t.options.direction = direction;
                t.options.border = doc::CellStroke::none();
                for cell in &mut t.cells {
                    cell.strokes = std::array::from_fn(|_| doc::CellStroke::none());
                }
                let merged = t.cell_mut(0, 0).unwrap();
                merged.strokes[2] = doc::CellStroke { weight: 7.0, ..Default::default() };
                merged.stroke_defined[2] = true;
                merged.stroke_priorities[2] = imported_priority;
                t.cell_mut(1, 1).unwrap().stroke_priorities[2] = 7;
                Ok(())
            })
            .unwrap();
            let before = table_for(&s, sid, tid).clone();
            s.execute("table.setCell", &json!({"row": 1, "col": 0, "stroke": {"weight": 0, "edges": "top"}})).unwrap();
            let t = table_for(&s, sid, tid);
            assert_eq!(t.cell(0, 0).unwrap().strokes[2].weight, 7.0, "the merged edge itself must not be erased");
            let priorities =
                [t.cell(1, 1).unwrap().stroke_priorities[2], t.cell(0, 0).unwrap().stroke_priorities[2], t.cell(1, 0).unwrap().stroke_priorities[0]];
            assert_eq!(priorities, if imported_priority == i32::MAX { [1, 2, 3] } else { [7, 41, 42] });
            let composed = s.cache.get(&s.doc().unwrap().doc, doc::StoryId(sid), None);
            let frag = composed.frames.iter().flat_map(|f| &f.tables).next().unwrap();
            let unselected = frag.cell(1, 1).unwrap().rect;
            let visible: Vec<_> = frag.strokes.iter().filter(|s| s.stroke.weight == 7.0).collect();
            assert_eq!(visible.len(), 1);
            assert_eq!(visible[0].a, designcraft_geom::Point::new(unselected.x0, unselected.y0));
            assert_eq!(visible[0].b, designcraft_geom::Point::new(unselected.x1, unselected.y0));
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(table_for(&s, sid, tid), &before);
        }
    }
}

#[test]
fn cell_stroke_gap_colour_on_inner_horizontal_edges_of_a_selection_undoes_and_saves() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.select", &json!({"what": "table"})).unwrap();
    let before = table_for(&s, sid, tid).clone();
    let cyan = "C=100 M=0 Y=0 K=0";
    let stroke = json!({"weight": 3, "type": "dashed", "gapColor": cyan, "gapTint": 0.5, "edges": ["innerHorizontal"]});
    s.execute("table.setCell", &json!({ "stroke": stroke })).unwrap();
    let t = table_for(&s, sid, tid).clone();
    let edge = |r: usize, c: usize, side: usize| t.cell(r, c).unwrap().strokes[side].clone();
    for (r, c, side) in [(0, 0, 2), (0, 1, 2), (1, 0, 0), (1, 1, 0)] {
        let e = edge(r, c, side);
        assert_eq!((e.weight, e.gap_color.as_str(), e.gap_tint), (3.0, cyan, 0.5), "inner horizontal {r},{c} side {side}");
        assert!(matches!(e.kind, doc::StrokeType::Dashed { .. }));
    }
    for (r, c, side) in [(0, 0, 0), (0, 0, 1), (0, 0, 3), (1, 1, 2), (1, 1, 1), (0, 1, 3)] {
        assert_eq!(&edge(r, c, side), &before.cell(r, c).unwrap().strokes[side], "{r},{c} side {side} keeps its stroke");
    }
    // The query reports the chosen edges, and mixed values as null.
    let inner = s.execute("table.getCellStroke", &json!({"edges": "innerHorizontal"})).unwrap();
    assert_eq!((inner["weight"].as_f64(), inner["gapColor"].as_str(), inner["edges"].as_u64()), (Some(3.0), Some(cyan), Some(2)));
    let all = s.execute("table.getCellStroke", &json!({})).unwrap();
    assert!(all["weight"].is_null() && all["gapColor"].is_null());
    // Bad values are errors and change nothing.
    for bad in
        [json!({"gapTint": 2}), json!({"gapColor": "No Such Swatch"}), json!({"weight": -1}), json!({"type": "zigzag"}), json!({"edges": "middle"})]
    {
        assert!(s.execute("table.setCell", &json!({ "stroke": bad })).is_err(), "{bad}");
        assert_eq!(table_for(&s, sid, tid), &t);
    }
    let bytes = crate::cmd::file_bytes(&s.doc().unwrap().doc).unwrap();
    let back = crate::cmd::file_from(&bytes).unwrap();
    assert_eq!(back.story(doc::StoryId(sid)).unwrap().tables.get(&tid).unwrap().as_ref(), &t);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(table_for(&s, sid, tid), &before);
}

#[test]
fn shared_edge_edits_and_queries_start_from_the_drawn_stroke() {
    let cyan = "C=100 M=0 Y=0 K=0";
    let thin = doc::CellStroke { weight: 0.25, color: cyan.into(), ..Default::default() };
    // The higher-priority copy of a shared edge is drawn: 2 pt cyan over 0.5 pt black.
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.edit(|d, _| {
        let t = d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap();
        let upper = t.cell_mut(0, 0).unwrap();
        upper.strokes[2] = doc::CellStroke { weight: 2.0, color: cyan.into(), ..Default::default() };
        (upper.stroke_defined[2], upper.stroke_priorities[2]) = (true, 5);
        let lower = t.cell_mut(1, 0).unwrap();
        lower.strokes[0] = doc::CellStroke { weight: 0.5, ..Default::default() };
        (lower.stroke_defined[0], lower.stroke_priorities[0]) = (true, 1);
        Ok(())
    })
    .unwrap();
    let q = s.execute("table.getCellStroke", &json!({"table": tid, "edges": "innerHorizontal"})).unwrap();
    assert_eq!((q["weight"].as_f64(), q["color"].as_str(), q["edges"].as_u64()), (Some(2.0), Some(cyan), Some(1)));
    s.execute("table.setCell", &json!({"table": tid, "stroke": {"color": "[Paper]", "edges": "innerHorizontal"}})).unwrap();
    let t = table_for(&s, sid, tid);
    for e in [&t.cell(0, 0).unwrap().strokes[2], &t.cell(1, 0).unwrap().strokes[0]] {
        assert_eq!((e.weight, e.color.as_str()), (2.0, "[Paper]"));
    }
    let composed = s.cache.get(&s.doc().unwrap().doc, doc::StoryId(sid), None);
    let frag = composed.frames.iter().flat_map(|f| &f.tables).next().unwrap();
    assert!(frag.strokes.iter().any(|x| x.stroke.weight == 2.0 && x.stroke.color == "[Paper]"));
    assert!(!frag.strokes.iter().any(|x| x.stroke.weight == 0.5), "the edge stays 2 pt");

    // An interior edge no cell supplies is drawn from the table's row pattern.
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.edit(|d, _| {
        let t = d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap();
        t.options.row_strokes = Some(doc::AltStrokes { first: 1, next: 0, first_stroke: thin.clone(), ..Default::default() });
        for cell in &mut t.cells {
            (cell.stroke_defined, cell.border_overrides, cell.stroke_priorities) = ([false; 4], [false; 4], [0; 4]);
        }
        Ok(())
    })
    .unwrap();
    let q = s.execute("table.getCellStroke", &json!({"table": tid, "edges": "innerHorizontal"})).unwrap();
    assert_eq!((q["weight"].as_f64(), q["color"].as_str(), q["edges"].as_u64()), (Some(0.25), Some(cyan), Some(2)));
    s.execute("table.setCell", &json!({"table": tid, "stroke": {"color": "[Paper]", "edges": "innerHorizontal"}})).unwrap();
    let t = table_for(&s, sid, tid);
    for (r, c, side) in [(0, 0, 2), (0, 1, 2), (1, 0, 0), (1, 1, 0)] {
        let e = &t.cell(r, c).unwrap().strokes[side];
        assert_eq!((e.weight, e.color.as_str()), (0.25, "[Paper]"), "{r},{c} side {side}");
    }
}

#[test]
fn degenerate_dash_patterns_are_rejected() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let before = table_for(&s, sid, tid).clone();
    for pattern in [json!([1e-6, 1e-6]), json!([0.05, 3]), json!([]), json!([0, 0]), json!(vec![1.0; 65]), json!([20000, 1])] {
        let stroke = json!({"table": tid, "stroke": {"type": {"kind": "dashed", "pattern": pattern}}});
        assert!(s.execute("table.setCell", &stroke).is_err(), "{pattern}");
        assert_eq!(table_for(&s, sid, tid), &before);
        assert!(s.execute("strokeStyle.new", &json!({"name": "Fine", "type": "dash", "pattern": pattern})).is_err(), "{pattern}");
    }
    s.execute("table.setCell", &json!({"table": tid, "stroke": {"type": {"kind": "dashed", "pattern": [0.1, 0, 3]}}})).unwrap();
}

#[test]
fn cell_and_table_style_strokes_take_type_and_gap_colour_with_validation() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let stroke = json!({"weight": 2, "type": "dotted", "gapColor": "[Paper]", "gapTint": 0.4});
    s.execute("style.cell.create", &json!({"name": "Dotted", "stroke": stroke})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Dotted", "table": tid})).unwrap();
    let edges = s.execute("table.getCellStroke", &json!({"table": tid})).unwrap();
    assert_eq!((edges["weight"].as_f64(), edges["type"]["kind"].as_str()), (Some(2.0), Some("dotted")));
    assert_eq!((edges["gapColor"].as_str(), edges["gapTint"].as_f64().map(|t| (t * 10.0).round())), (Some("[Paper]"), Some(4.0)));
    s.execute("style.table.create", &json!({"name": "Framed", "border": {"type": "thickThin", "gapSwatch": "[Black]"}})).unwrap();
    let framed = s.doc().unwrap().doc.styles.table.iter().find(|t| t.name == "Framed").unwrap().border.clone().unwrap();
    assert_eq!((framed.kind, framed.gap_color.as_str()), (doc::StrokeType::ThickThin, "[Black]"));
    let styles = s.doc().unwrap().doc.styles.clone();
    let table = table_for(&s, sid, tid).clone();
    for (cmd, p) in [
        ("style.cell.edit", json!({"name": "Dotted", "stroke": {"gapTint": 3}})),
        ("style.cell.create", json!({"name": "Bad", "stroke": {"type": "zigzag"}})),
        ("style.table.edit", json!({"name": "Framed", "border": {"gapColor": "No Such Swatch"}})),
        ("style.table.create", json!({"name": "Bad", "border": {"weight": -2}})),
    ] {
        assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}");
        assert_eq!(s.doc().unwrap().doc.styles, styles, "{cmd} changed the styles");
        assert_eq!(table_for(&s, sid, tid), &table);
    }
}

#[test]
fn split_selected_row_or_column_splits_both_cells() {
    for horizontal in [true, false] {
        let (mut s, sid, _) = session_with_frame();
        let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        let params = if horizontal { json!({"rows": [0, 0], "cols": [0, 1]}) } else { json!({"rows": [0, 1], "cols": [0, 0]}) };
        s.execute("table.select", &params).unwrap();
        let command = if horizontal { "table.splitHorizontally" } else { "table.splitVertically" };
        s.execute(command, &json!({})).unwrap();
        let table = table_for(&s, sid, tid);
        assert_eq!((table.nrows(), table.ncols()), if horizontal { (3, 2) } else { (2, 3) });
        for r in 0..2 {
            for c in 0..2 {
                assert_eq!(table.owner(r, c), (r, c), "both selected cells have independent halves");
            }
        }
        check(&s);
    }
}

#[test]
fn split_selected_block_and_merged_cells_preserves_geometry_and_history() {
    for horizontal in [true, false] {
        for merged in [false, true] {
            assert_split_case(horizontal, merged);
        }
    }
}

fn assert_split_case(horizontal: bool, merged: bool) {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 4, "cols": 4, "width": 240})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.setRowHeight", &json!({"table": tid, "height": 60, "mode": "exactly"})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Neighbor", "fill": "[Paper]", "insets": 3})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Chosen", "fill": "[Black]", "tint": 0.15, "insets": 2})).unwrap();
    s.execute("style.cell.apply", &json!({"table": tid, "name": "Neighbor"})).unwrap();
    for r in 0..4 {
        for c in 0..4 {
            s.execute("table.setCell", &json!({"row": r, "col": c, "text": format!("{r},{c}")})).unwrap();
        }
    }
    let range = if !merged {
        doc::CellRange::new(1, 1, 2, 2)
    } else if horizontal {
        doc::CellRange::new(0, 0, 2, 1)
    } else {
        doc::CellRange::new(0, 0, 1, 2)
    };
    let selection = json!({"rows": [range.r0, range.r1], "cols": [range.c0, range.c1]});
    s.execute("table.select", &selection).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Chosen"})).unwrap();
    if merged {
        let merge = if horizontal { json!({"rows": [0, 2], "cols": [1, 1]}) } else { json!({"rows": [1, 1], "cols": [0, 2]}) };
        s.execute("table.merge", &merge).unwrap();
        s.execute("table.select", &selection).unwrap();
    }
    let before_doc = s.doc().unwrap().doc.clone();
    let before_selection = s.doc().unwrap().selection.clone();
    let before = table_for(&s, sid, tid).clone();
    let before_layout = s.cache.get(&before_doc, doc::StoryId(sid), None);
    let before_fragment = before_layout.frames.iter().flat_map(|f| &f.tables).find(|t| t.table == tid).unwrap();
    let undo_len = s.doc().unwrap().history.undo.len();
    let command = if horizontal { "table.splitHorizontally" } else { "table.splitVertically" };
    s.execute(command, &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_len + 1, "one split command creates one undo entry");
    let after_doc = s.doc().unwrap().doc.clone();
    let after_selection = s.doc().unwrap().selection.clone();
    let after = table_for(&s, sid, tid).clone();
    let after_layout = s.cache.get(&after_doc, doc::StoryId(sid), None);
    let after_fragment = after_layout.frames.iter().flat_map(|f| &f.tables).find(|t| t.table == tid).unwrap();
    assert_eq!(after_fragment.rect, before_fragment.rect, "splitting does not resize the table");
    assert_eq!(after_fragment.cells.len(), before_fragment.cells.len() + 4, "four original owners split once");
    assert_split_cells(&before, &after, before_fragment, after_fragment, range, horizontal);
    let text = s.doc().unwrap().selection.text.unwrap();
    let address = text.cell.unwrap();
    assert_eq!(after.owner(address.row, address.col), (address.row, address.col));
    assert!(text.focus <= after.cell(address.row, address.col).unwrap().text.len());
    let cells = s.doc().unwrap().selection.cells.unwrap();
    assert!(cells.range.r1 < after.nrows() && cells.range.c1 < after.ncols());
    check(&s);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&s.doc().unwrap().doc, &before_doc));
    assert_eq!(s.doc().unwrap().selection, before_selection);
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_len);
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&s.doc().unwrap().doc, &after_doc));
    assert_eq!(s.doc().unwrap().selection, after_selection);
    let bytes = crate::cmd::file_bytes(&s.doc().unwrap().doc).unwrap();
    let reopened = crate::cmd::file_from(&bytes).unwrap();
    reopened.check().unwrap();
    assert_eq!(reopened.story(doc::StoryId(sid)).unwrap().tables.get(&tid).unwrap().as_ref(), &after);
}

fn assert_split_cells(
    before: &designcraft_doc::Table,
    after: &designcraft_doc::Table,
    before_fragment: &designcraft_compose::TableFrag,
    after_fragment: &designcraft_compose::TableFrag,
    range: doc::CellRange,
    horizontal: bool,
) {
    for placed in &before_fragment.cells {
        let original = before.cell(placed.row, placed.col).unwrap();
        let matches: Vec<_> = after_fragment.cells.iter().filter(|c| c.source == placed.source).collect();
        assert_eq!(matches.len(), 1, "original cell text survives once: {}", placed.source);
        let surviving = matches[0];
        let cell = after.cell(surviving.row, surviving.col).unwrap();
        let mut normalized = cell.clone();
        normalized.row_span = original.row_span;
        normalized.col_span = original.col_span;
        assert_eq!(&normalized, original, "existing cell text and formatting are preserved");
        if !range.contains(placed.row, placed.col) {
            assert_eq!(surviving.rect, placed.rect, "unselected neighbor geometry is unchanged");
            continue;
        }
        let second_addr = if horizontal {
            (surviving.row + cell.row_span as usize, surviving.col)
        } else {
            (surviving.row, surviving.col + cell.col_span as usize)
        };
        let second = after.cell(second_addr.0, second_addr.1).unwrap();
        assert_eq!(after.owner(second_addr.0, second_addr.1), second_addr);
        assert!(second.text.is_empty());
        assert_eq!(second.style, original.style);
        assert_eq!(second.insets, original.insets);
        assert_eq!(second.fill, original.fill);
        assert_eq!(second.fill_tint, original.fill_tint);
        let second_rect = after_fragment.cell(second_addr.0, second_addr.1).unwrap().rect;
        assert_eq!(surviving.rect.union(second_rect), placed.rect, "the halves exactly cover the original cell");
        if horizontal {
            assert_eq!(surviving.rect.y1, second_rect.y0);
        } else {
            assert_eq!(surviving.rect.x1, second_rect.x0);
        }
    }
}

fn header_footer(s: &mut Session) -> (u64, u64) {
    let t = s.execute("table.get", &json!({})).unwrap();
    (t["headerRows"].as_u64().unwrap(), t["footerRows"].as_u64().unwrap())
}

fn convert_enabled(s: &Session, to: &str) -> bool {
    crate::cmd::find_command(&format!("table.convertRowsTo{to}")).unwrap().info(s).enabled
}

fn select_rows(s: &mut Session, a: usize, b: usize) {
    s.execute("table.select", &json!({"what": "row", "rows": [a, b]})).unwrap();
}

#[test]
fn convert_rows_follows_the_table_edges() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 6, "cols": 2})).unwrap();
    // Rows at the top become header rows, in one undo step.
    select_rows(&mut s, 0, 1);
    let undo = s.doc().unwrap().history.undo.len();
    s.execute("table.convertRowsToHeader", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (2, 0));
    assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (0, 0));
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (2, 0));
    // A row with a body row between it and the header rows can't become a header row.
    select_rows(&mut s, 3, 3);
    assert!(!convert_enabled(&s, "Header"));
    assert!(s.execute("table.convertRowsToHeader", &json!({})).is_err());
    assert_eq!(header_footer(&mut s), (2, 0));
    // The row right after the header rows can.
    select_rows(&mut s, 2, 2);
    s.execute("table.convertRowsToHeader", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (3, 0));
    // Footer rows come from the bottom.
    select_rows(&mut s, 3, 3);
    assert!(!convert_enabled(&s, "Footer"));
    select_rows(&mut s, 5, 5);
    s.execute("table.convertRowsToFooter", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (3, 1));
    select_rows(&mut s, 4, 4);
    s.execute("table.convertRowsToFooter", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (3, 2));
    // The last body row stays a body row.
    select_rows(&mut s, 3, 3);
    assert!(!convert_enabled(&s, "Header") && !convert_enabled(&s, "Footer") && !convert_enabled(&s, "Body"));
    // Back to body: only header rows next to the body, and footer rows next to it.
    select_rows(&mut s, 0, 0);
    assert!(!convert_enabled(&s, "Body"));
    select_rows(&mut s, 1, 2);
    s.execute("table.convertRowsToBody", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (1, 2));
    select_rows(&mut s, 5, 5);
    assert!(!convert_enabled(&s, "Body"));
    select_rows(&mut s, 4, 4);
    s.execute("table.convertRowsToBody", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (1, 1));
    // Header rows can't jump to the footer, nor footer rows to the header.
    select_rows(&mut s, 0, 0);
    assert!(!convert_enabled(&s, "Footer"));
    select_rows(&mut s, 5, 5);
    assert!(!convert_enabled(&s, "Header"));
    // The whole table back to body rows.
    s.execute("table.select", &json!({"what": "table"})).unwrap();
    s.execute("table.convertRowsToBody", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (0, 0));
    check(&s);
}

#[test]
fn convert_rows_keeps_merged_cells_on_one_side() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 4, "cols": 2})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [1, 1]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    // Row 0 alone would split the merged cell between header and body.
    select_rows(&mut s, 0, 0);
    assert!(!convert_enabled(&s, "Header"));
    select_rows(&mut s, 0, 1);
    s.execute("table.convertRowsToHeader", &json!({})).unwrap();
    assert_eq!(header_footer(&mut s), (2, 0));
    // Likewise back: row 1 alone would leave half of it in the header.
    select_rows(&mut s, 1, 1);
    assert!(!convert_enabled(&s, "Body"));
    check(&s);
}

#[test]
fn alternating_fill_counts_saturate_instead_of_wrapping() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 3, "cols": 2})).unwrap();
    s.execute("table.options", &json!({"altRows": {"first": 4294967297u64, "next": 1, "skipFirst": 4294967296u64, "skipLast": 9999999999u64}}))
        .unwrap();
    let t = s.execute("table.get", &json!({})).unwrap();
    let a = &t["options"]["altRows"];
    assert_eq!(a["first"], u32::MAX);
    assert_eq!(a["skipFirst"], u32::MAX);
    assert_eq!(a["skipLast"], u32::MAX);
    assert_eq!(a["next"], 1);
}

#[test]
fn index_next_paragraphs_saturates_instead_of_wrapping() {
    let (mut s, _, _) = session_with_frame();
    s.execute("index.addReference", &json!({"topic": "Intro", "range": "nextParagraphs", "paragraphs": 4294967296u64})).unwrap();
    let l = s.execute("index.list", &json!({})).unwrap();
    assert_eq!(l[0]["range"]["type"], "nextParagraphs");
    assert_eq!(l[0]["range"]["value"], u32::MAX);
}

#[test]
fn pointer_edge_clicks_and_drags_select_columns_rows_and_table() {
    use designcraft_tools::{Mods, PointerEvent, PointerKind};

    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [72, 72, 432, 400], "content": "text", "text": ""})).unwrap();
    let fid = frame["id"].as_u64().unwrap();
    let sid = frame["story"].as_u64().unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    s.set_tool("type");

    let v = crate::ViewInfo::at_zoom(1.0);
    let (frag_rect, col_centers, row_centers, xf) = {
        let st = s.doc().unwrap();
        let layout = s.layout();
        let item_id = doc::ItemId(fid);
        let loc = st.doc.find(item_id).unwrap();
        let it = st.doc.item_at(&loc).unwrap();
        let xf = layout.xf(loc.spread) * st.doc.parent_xf(&loc) * st.doc.text_xf(it);
        let cs = s.cache.get(&st.doc, doc::StoryId(sid), None);
        let frag = &cs.frames[0].tables[0];
        let cols: Vec<f64> = (0..3).map(|c| frag.cell(0, c).unwrap().rect.center().x).collect();
        let rows: Vec<f64> = (0..3).map(|r| frag.cell(r, 0).unwrap().rect.center().y).collect();
        (frag.rect, cols, rows, xf)
    };

    // Clicking the top edge with nothing selected selects the column and records the frame.
    let col1 = xf * designcraft_geom::Point::new(col_centers[1], frag_rect.y0 - 2.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, col1.x, col1.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, col1.x, col1.y), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 1, 2, 1));
    assert_eq!(s.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0), Some(fid));

    // Shift+click on column 2 extends the column selection.
    let col2 = xf * designcraft_geom::Point::new(col_centers[2], frag_rect.y0 - 2.0);
    s.pointer(&PointerEvent::new(PointerKind::Down, col2.x, col2.y).with_mods(Mods { shift: true, ..Mods::default() }), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, col2.x, col2.y), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 1, 2, 2));

    // Dragging along the start edge selects rows 0..=2.
    let row0 = xf * designcraft_geom::Point::new(frag_rect.x0 - 2.0, row_centers[0]);
    let row2 = xf * designcraft_geom::Point::new(frag_rect.x0 - 2.0, row_centers[2]);
    s.pointer(&PointerEvent::new(PointerKind::Down, row0.x, row0.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, row2.x, row2.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, row2.x, row2.y), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 0, 2, 2));

    // Clicking the top-start corner selects the whole table.
    s.pointer(&PointerEvent::new(PointerKind::Down, col1.x, col1.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, col1.x, col1.y), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 1, 2, 1));
    let corner = xf * designcraft_geom::Point::new(frag_rect.x0 - 2.5, frag_rect.y0 - 2.5);
    s.pointer(&PointerEvent::new(PointerKind::Down, corner.x, corner.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, corner.x, corner.y), v).unwrap();
    assert_eq!(s.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 0, 2, 2));

    // Selecting column 1 and deleting it removes that single column.
    s.pointer(&PointerEvent::new(PointerKind::Down, col1.x, col1.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, col1.x, col1.y), v).unwrap();
    s.execute("table.deleteColumn", &json!({})).unwrap();
    assert_eq!(table_for(&s, sid, tid).ncols(), 2);

    // `table.select` refuses malformed or foreign `frame` parameters.
    let other = s.execute("frame.create", &json!({"rect": [72, 420, 200, 500], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    for bad in [json!("bad"), json!(-1), Value::Null, json!(other)] {
        assert!(s.execute("table.select", &json!({"story": sid, "table": tid, "frame": bad, "what": "table"})).is_err(), "{bad}");
    }

    // Dragging from a row edge in frame 1 to a continuation fragment in threaded frame 2 extends across frames.
    let mut s2 = Session::new();
    s2.execute("file.new", &json!({"pages": 1})).unwrap();
    let f1 = s2.execute("frame.create", &json!({"rect": [72, 72, 272, 130], "content": "text", "text": ""})).unwrap();
    let f2 = s2.execute("frame.create", &json!({"rect": [72, 200, 272, 320], "content": "text", "text": ""})).unwrap();
    let f1_id = f1["id"].as_u64().unwrap();
    let f2_id = f2["id"].as_u64().unwrap();
    let sid2 = s2.execute("text.thread", &json!({"from": f1_id, "to": f2_id})).unwrap()["story"].as_u64().unwrap();
    s2.execute("text.select", &json!({"story": sid2, "anchor": 0, "focus": 0})).unwrap();
    s2.execute("table.insert", &json!({"rows": 4, "cols": 2})).unwrap();
    for r in 0..4 {
        s2.execute("table.setRowHeight", &json!({"row": r, "height": 20, "mode": "exactly"})).unwrap();
    }
    s2.set_tool("type");
    let (p_start, p_mid, p_past) = {
        let st = s2.doc().unwrap();
        let layout = s2.layout();
        let cs = s2.cache.get(&st.doc, doc::StoryId(sid2), None);
        let frag1 = &cs.frames[0].tables[0];
        let frag2 = &cs.frames[1].tables[0];
        let xf1 = layout.xf(st.doc.find(doc::ItemId(f1_id)).unwrap().spread) * st.doc.text_xf(st.doc.item(doc::ItemId(f1_id)).unwrap());
        let xf2 = layout.xf(st.doc.find(doc::ItemId(f2_id)).unwrap().spread) * st.doc.text_xf(st.doc.item(doc::ItemId(f2_id)).unwrap());
        let row1 = frag1.rows.last().unwrap();
        let row2 = &frag2.rows[0];
        (
            xf1 * designcraft_geom::Point::new(frag1.rect.x0 - 2.0, (row1.1 + row1.2) / 2.0),
            xf2 * designcraft_geom::Point::new(frag2.rect.x0 + 10.0, (row2.1 + row2.2) / 2.0),
            xf2 * designcraft_geom::Point::new(frag2.rect.x0 - 20.0, frag2.rect.y1 + 20.0),
        )
    };
    s2.pointer(&PointerEvent::new(PointerKind::Down, p_start.x, p_start.y), v).unwrap();
    s2.pointer(&PointerEvent::new(PointerKind::Drag, p_mid.x, p_mid.y), v).unwrap();
    assert_eq!(s2.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(1, 0, 2, 1));
    assert_eq!(s2.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0), Some(f2_id));
    s2.pointer(&PointerEvent::new(PointerKind::Drag, p_past.x, p_past.y), v).unwrap();
    s2.pointer(&PointerEvent::new(PointerKind::Up, p_past.x, p_past.y), v).unwrap();
    assert_eq!(s2.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(1, 0, 3, 1));
    assert_eq!(s2.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0), Some(f2_id));

    assert_repeated_header_drag_updates_frame(v);
    assert_document_switch_cancels_edge_drag(v);
}

#[test]
fn a_typed_frame_break_in_a_row_starts_that_row_in_the_next_frame() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let f1 = s.execute("frame.create", &json!({"rect": [72, 72, 272, 300], "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
    let f2 = s.execute("frame.create", &json!({"rect": [72, 400, 272, 628], "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
    let sid = s.execute("text.thread", &json!({"from": f1, "to": f2})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 6, "cols": 1})).unwrap();
    s.execute("table.setRowHeight", &json!({"rows": [0, 5], "height": 20, "mode": "exactly"})).unwrap();
    s.execute("table.setCell", &json!({"rows": [3, 3], "text": "Four"})).unwrap();
    let frame_of = |s: &Session, row: usize| {
        let st = s.doc().unwrap();
        let cs = s.cache.get(&st.doc, doc::StoryId(sid), None);
        cs.frames.iter().position(|f| f.tables.iter().any(|t| t.rows.iter().any(|r| r.0 == row))).unwrap()
    };
    assert_eq!(frame_of(&s, 3), frame_of(&s, 2), "every row fits the first frame");
    // Tab three times: row 3's cell, its text selected.
    for _ in 0..3 {
        s.execute("text.insert", &json!({"text": "\t"})).unwrap();
    }
    let r = s.execute("text.insert", &json!({"text": doc::FRAME_BREAK.to_string()})).unwrap();
    assert_eq!(r["start"], "nextFrame", "{r}");
    assert_eq!(s.execute("table.get", &json!({})).unwrap()["cells"][3]["text"], "Four");
    assert!(frame_of(&s, 3) > frame_of(&s, 2));
    // The undo step is the Start Row change, not typing.
    assert_eq!(s.doc().unwrap().history.undo.last().map(|e| e.label.as_str()), Some("Keep Options"));
    // Again: nothing changes, so the result names no Start Row for the window to announce.
    let steps = s.doc().unwrap().history.undo.len();
    let r = s.execute("text.insert", &json!({"text": doc::FRAME_BREAK.to_string()})).unwrap();
    assert!(r["changed"] == 0 && r.get("start").is_none(), "{r}");
    assert_eq!(s.doc().unwrap().history.undo.len(), steps);
    // The next typing is a typing step again.
    s.execute("text.insert", &json!({"text": "!"})).unwrap();
    assert_eq!(s.doc().unwrap().history.undo.last().map(|e| e.label.as_str()), Some("Type"));
    check(&s);
}

/// Two threaded frames holding a 2x2 table with a 3x1 table nested in its first cell, the caret
/// text in each nested row and the caret in its last: (session, story, outer table, nested table).
fn nested_table_in_threaded_frames() -> (Session, u64, u64, u64) {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let f1 = s.execute("frame.create", &json!({"rect": [72, 72, 320, 300], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    let f2 = s.execute("frame.create", &json!({"rect": [72, 400, 320, 700], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    let sid = s.execute("text.thread", &json!({"from": f1, "to": f2})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let outer = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let inner = s.execute("table.insert", &json!({"rows": 3, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    for (i, text) in ["A", "B", "C"].iter().enumerate() {
        if i > 0 {
            s.execute("text.insert", &json!({"text": "\t"})).unwrap();
        }
        s.execute("text.insert", &json!({"text": text})).unwrap();
    }
    (s, sid, outer, inner)
}

/// A nested table is set inside its cell and never moves on to another column or frame, so a
/// break character typed in its cell goes into the text and every row stays placed.
#[test]
fn a_break_character_in_a_nested_table_is_typed_and_hides_no_rows() {
    let breaks = [doc::COLUMN_BREAK, doc::FRAME_BREAK, doc::PAGE_BREAK, doc::ODD_PAGE_BREAK, doc::EVEN_PAGE_BREAK];
    for c in breaks {
        let (mut s, sid, _, inner) = nested_table_in_threaded_frames();
        // Back to the nested table's second row ("B").
        s.execute("table.prevCell", &json!({})).unwrap();
        let r = s.execute("text.insert", &json!({"text": c.to_string()})).unwrap();
        assert!(r.get("startRow").is_none(), "{c:?}: {r}");
        let t = nested_table(&s, sid, inner);
        assert_eq!(t.rows[1].start, doc::StartParagraph::Anywhere, "{c:?}");
        assert!(t.cells[1].text.text.contains(c), "{c:?}: {:?}", t.cells[1].text.text);
        let layout = s.execute("table.layout", &json!({"story": sid, "table": inner})).unwrap();
        assert_eq!(layout["overset"], json!([]), "{c:?}: {layout}");
        check(&s);
    }
}

/// Start Row is refused on a nested table, by both commands that set it, and a value already in
/// the model (from a file) moves no row.
#[test]
fn a_nested_table_takes_no_start_row() {
    let (mut s, sid, outer, inner) = nested_table_in_threaded_frames();
    let before = nested_table(&s, sid, inner);
    for (id, p) in [
        ("table.setKeepOptions", json!({"story": sid, "table": inner, "row": 1, "start": "nextFrame"})),
        ("table.setKeepOptions", json!({"story": sid, "table": inner, "row": 2, "start": "nextColumn", "keepWithNext": true})),
        ("table.setCell", json!({"story": sid, "table": inner, "row": 1, "rowOptions": {"start": "nextPage"}})),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
        assert_eq!(nested_table(&s, sid, inner), before, "{id} {p}");
    }
    // Keep with Next is not a Start Row: it still applies.
    s.execute("table.setKeepOptions", &json!({"story": sid, "table": inner, "row": 0, "keepWithNext": true})).unwrap();
    // A start option already stored on the nested table's rows does nothing in layout.
    let st = s.active_mut().unwrap();
    let mut d = (*st.doc).clone();
    let t = d.story_mut(doc::StoryId(sid)).unwrap().find_table_mut(inner).unwrap();
    t.rows[1].start = doc::StartParagraph::NextFrame;
    t.rows[2].start = doc::StartParagraph::NextColumn;
    st.doc = std::sync::Arc::new(d);
    st.bump_revision();
    let layout = s.execute("table.layout", &json!({"story": sid, "table": inner})).unwrap();
    assert_eq!(layout["overset"], json!([]), "{layout}");
    // The table that holds it still takes one.
    let r = s.execute("table.setKeepOptions", &json!({"story": sid, "table": outer, "row": 1, "start": "nextFrame"})).unwrap();
    assert_eq!(r["start"], "nextFrame", "{r}");
}

/// A start stored on a nested table's row (from an old file) can be cleared, by both commands
/// that set it; any other start stays refused.
#[test]
fn a_stored_start_on_a_nested_table_can_be_cleared() {
    let (mut s, sid, _, inner) = nested_table_in_threaded_frames();
    let store = |s: &mut Session| {
        let st = s.active_mut().unwrap();
        let mut d = (*st.doc).clone();
        d.story_mut(doc::StoryId(sid)).unwrap().find_table_mut(inner).unwrap().rows[1].start = doc::StartParagraph::NextFrame;
        st.doc = std::sync::Arc::new(d);
        st.bump_revision();
    };
    for (id, p) in [
        ("table.setKeepOptions", json!({"story": sid, "table": inner, "row": 1, "start": "anywhere"})),
        ("table.setCell", json!({"story": sid, "table": inner, "row": 1, "rowOptions": {"start": "anywhere"}})),
    ] {
        store(&mut s);
        assert!(s.execute("table.setKeepOptions", &json!({"story": sid, "table": inner, "row": 1, "start": "nextPage"})).is_err());
        assert_eq!(nested_table(&s, sid, inner).rows[1].start, doc::StartParagraph::NextFrame);
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(nested_table(&s, sid, inner).rows[1].start, doc::StartParagraph::Anywhere, "{id}");
    }
}

#[test]
fn header_rows_take_no_start_option() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    let r = s.execute("table.setKeepOptions", &json!({"rows": [0, 2], "start": "nextColumn"})).unwrap();
    assert!(r["skipped"].as_u64().unwrap() > 0);
    assert_eq!(table_for(&s, sid, tid).rows[0].start, doc::StartParagraph::Anywhere);
    assert!(s.execute("table.setKeepOptions", &json!({"row": 0, "start": "nextFrame"})).is_err());
}

/// A row inside cells merged across rows takes Keep with Next but no Start Row, and the result
/// says no Start Row was set (the window announces one only when it was).
#[test]
fn a_row_inside_a_row_merge_takes_keep_with_next_but_no_start_row() {
    let (mut s, sid, tid, _) = selected_merged_table(false);
    let r = s.execute("table.setKeepOptions", &json!({"row": 1, "start": "nextPage", "keepWithNext": true})).unwrap();
    assert!(r["changed"].as_u64().unwrap() > 0, "{r}");
    assert!(r.get("start").is_none(), "{r}");
    // Merged rows are counted apart from the header and footer rows.
    assert_eq!((&r["skipped"], &r["merged"]), (&json!(0), &json!(1)), "{r}");
    let t = table_for(&s, sid, tid);
    assert!(t.rows[1].keep_with_next);
    assert_eq!(t.rows[1].start, doc::StartParagraph::Anywhere);
    let r = s.execute("table.setKeepOptions", &json!({"row": 0, "start": "nextPage"})).unwrap();
    assert_eq!(r["start"], "nextPage", "{r}");
}

#[test]
fn keep_options_refuse_junk() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let before = table_for(&s, sid, tid).clone();
    for p in [json!({"start": 7}), json!({"start": "sideways"}), json!({"keepWithNext": "yes"}), json!({})] {
        assert!(s.execute("table.setKeepOptions", &p).is_err(), "{p}");
        assert_eq!(*table_for(&s, sid, tid), before, "{p}");
    }
}

fn assert_repeated_header_drag_updates_frame(v: crate::ViewInfo) {
    use designcraft_tools::{PointerEvent, PointerKind};

    // Dragging from header row 0 in frame 1 to repeated header row 0 in frame 2 updates TextSel.frame even though range stays [0,0].
    let mut s3 = Session::new();
    s3.execute("file.new", &json!({"pages": 1})).unwrap();
    let h1_id = s3.execute("frame.create", &json!({"rect": [72, 72, 272, 130], "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
    let h2_id = s3.execute("frame.create", &json!({"rect": [72, 200, 272, 320], "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
    let sid3 = s3.execute("text.thread", &json!({"from": h1_id, "to": h2_id})).unwrap()["story"].as_u64().unwrap();
    s3.execute("text.select", &json!({"story": sid3, "anchor": 0, "focus": 0})).unwrap();
    s3.execute("table.insert", &json!({"rows": 3, "cols": 2, "headerRows": 1})).unwrap();
    for r in 0..4 {
        s3.execute("table.setRowHeight", &json!({"row": r, "height": 20, "mode": "exactly"})).unwrap();
    }
    s3.set_tool("type");
    let (h_start, h_repeat) = {
        let st = s3.doc().unwrap();
        let layout = s3.layout();
        let cs = s3.cache.get(&st.doc, doc::StoryId(sid3), None);
        let frag1 = &cs.frames[0].tables[0];
        let frag2 = &cs.frames[1].tables[0];
        assert!(frag2.cell(0, 0).unwrap().repeated);
        let xf1 = layout.xf(st.doc.find(doc::ItemId(h1_id)).unwrap().spread) * st.doc.text_xf(st.doc.item(doc::ItemId(h1_id)).unwrap());
        let xf2 = layout.xf(st.doc.find(doc::ItemId(h2_id)).unwrap().spread) * st.doc.text_xf(st.doc.item(doc::ItemId(h2_id)).unwrap());
        (
            xf1 * designcraft_geom::Point::new(frag1.rect.x0 - 2.0, frag1.rect.y0 + 10.0),
            xf2 * designcraft_geom::Point::new(frag2.rect.x0 - 2.0, frag2.rect.y0 + 10.0),
        )
    };
    s3.pointer(&PointerEvent::new(PointerKind::Down, h_start.x, h_start.y), v).unwrap();
    assert_eq!(s3.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 0, 0, 1));
    assert_eq!(s3.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0), Some(h1_id));
    s3.pointer(&PointerEvent::new(PointerKind::Drag, h_repeat.x, h_repeat.y), v).unwrap();
    s3.pointer(&PointerEvent::new(PointerKind::Up, h_repeat.x, h_repeat.y), v).unwrap();
    assert_eq!(s3.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 0, 0, 1));
    assert_eq!(s3.doc().unwrap().selection.text.and_then(|t| t.frame).map(|f| f.0), Some(h2_id));
}

fn assert_document_switch_cancels_edge_drag(v: crate::ViewInfo) {
    use designcraft_tools::{PointerEvent, PointerKind};

    // Switching the active document mid-drag cancels the transient edge gesture so Document B's selection stays untouched.
    let mut s4 = Session::new();
    s4.execute("file.new", &json!({"pages": 1})).unwrap();
    let d0_f = s4.execute("frame.create", &json!({"rect": [72, 72, 432, 400], "content": "text", "text": ""})).unwrap();
    let d0_fid = d0_f["id"].as_u64().unwrap();
    let d0_sid = d0_f["story"].as_u64().unwrap();
    s4.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap();
    s4.execute("edit.deselectAll", &json!({})).unwrap();
    let (d0_col0, d0_col2) = {
        let st = s4.doc().unwrap();
        let layout = s4.layout();
        let loc = st.doc.find(doc::ItemId(d0_fid)).unwrap();
        let xf = layout.xf(loc.spread) * st.doc.text_xf(st.doc.item_at(&loc).unwrap());
        let frag = &s4.cache.get(&st.doc, doc::StoryId(d0_sid), None).frames[0].tables[0];
        (
            xf * designcraft_geom::Point::new(frag.cell(0, 0).unwrap().rect.center().x, frag.rect.y0 - 2.0),
            xf * designcraft_geom::Point::new(frag.cell(0, 2).unwrap().rect.center().x, frag.rect.y0 - 2.0),
        )
    };
    s4.execute("file.new", &json!({"pages": 1})).unwrap();
    let d1_f = s4.execute("frame.create", &json!({"rect": [72, 72, 432, 400], "content": "text", "text": ""})).unwrap();
    let d1_sid = d1_f["story"].as_u64().unwrap();
    let d1_tid = s4.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    s4.execute("table.select", &json!({"story": d1_sid, "table": d1_tid, "rows": [2, 2], "cols": [2, 2]})).unwrap();

    s4.execute("file.activate", &json!({"index": 0})).unwrap();
    s4.set_tool("type");
    s4.pointer(&PointerEvent::new(PointerKind::Down, d0_col0.x, d0_col0.y), v).unwrap();
    assert!(s4.tool_busy());
    assert_eq!(s4.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 0, 2, 0));

    s4.execute("file.activate", &json!({"index": 1})).unwrap();
    assert!(!s4.tool_busy());
    s4.pointer(&PointerEvent::new(PointerKind::Drag, d0_col2.x, d0_col2.y), v).unwrap();
    s4.pointer(&PointerEvent::new(PointerKind::Up, d0_col2.x, d0_col2.y), v).unwrap();
    assert_eq!(s4.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(2, 2, 2, 2));
    s4.execute("file.activate", &json!({"index": 0})).unwrap();
    assert!(s4.doc().unwrap().interaction.is_none());
    assert_eq!(s4.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 0, 2, 0));

    assert_edge_escape_and_empty_frame(v);
    assert_edge_edit_settles_gesture(v);
    assert_stale_edge_press_settled_on_next_press(v);
    assert_doc_switch_clears_text_drag(v);
    assert_doc_switch_preserves_interactions_and_ime(v);
}

fn assert_stale_edge_press_settled_on_next_press(v: crate::ViewInfo) {
    use designcraft_tools::{PointerEvent, PointerKind};

    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let f1 = s.execute("frame.create", &json!({"rect": [72, 72, 432, 260], "content": "text", "text": ""})).unwrap();
    let fid1 = doc::ItemId(f1["id"].as_u64().unwrap());
    let sid1 = doc::StoryId(f1["story"].as_u64().unwrap());
    s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap();

    let f2 = s.execute("frame.create", &json!({"rect": [72, 300, 432, 420], "content": "text", "text": "hello world"})).unwrap();
    let fid2 = doc::ItemId(f2["id"].as_u64().unwrap());
    let sid2 = doc::StoryId(f2["story"].as_u64().unwrap());
    s.set_tool("type");

    let (col0, p0, p5) = {
        let st = s.doc().unwrap();
        let layout = s.layout();
        let loc1 = st.doc.find(fid1).unwrap();
        let xf1 = layout.xf(loc1.spread) * st.doc.parent_xf(&loc1) * st.doc.text_xf(st.doc.item_at(&loc1).unwrap());
        let frag = &s.cache.get(&st.doc, sid1, None).frames[0].tables[0];
        let col0 = xf1 * designcraft_geom::Point::new(frag.cell(0, 0).unwrap().rect.center().x, frag.rect.y0 - 2.0);

        let loc2 = st.doc.find(fid2).unwrap();
        let xf2 = layout.xf(loc2.spread) * st.doc.parent_xf(&loc2) * st.doc.text_xf(st.doc.item_at(&loc2).unwrap());
        let cs2 = s.cache.get(&st.doc, sid2, None);
        let line = &cs2.frames[0].lines[0];
        let g0 = &line.glyphs[0];
        let g5 = &line.glyphs[5];
        (
            col0,
            xf2 * designcraft_geom::Point::new(g0.x + g0.adv * 0.5, line.baseline - 2.0),
            xf2 * designcraft_geom::Point::new(g5.x + g5.adv * 0.5, line.baseline - 2.0),
        )
    };

    // Lost edge release followed by pressing, dragging, and typing in ordinary text keeps undo intact.
    s.pointer(&PointerEvent::new(PointerKind::Down, col0.x, col0.y), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_some());
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_none());
    s.pointer(&PointerEvent::new(PointerKind::Drag, p5.x, p5.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, p5.x, p5.y), v).unwrap();
    assert!(!s.doc().unwrap().selection.text.unwrap().range().is_empty());
    let undo_before = s.doc().unwrap().history.undo.len();
    s.execute("text.insert", &json!({"text": "Z"})).unwrap();
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_before + 1);
    assert_ne!(s.doc().unwrap().doc.story(sid2).unwrap().text, "hello world");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().doc.story(sid2).unwrap().text, "hello world");

    // Lost edge release followed by clicking empty page also closes the stale interaction.
    s.pointer(&PointerEvent::new(PointerKind::Down, col0.x, col0.y), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_some());
    s.pointer(&PointerEvent::new(PointerKind::Down, 500.0, 500.0), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_none());
    s.pointer(&PointerEvent::new(PointerKind::Up, 500.0, 500.0), v).unwrap();

    // Lost edge release followed by switching tools also closes the stale interaction.
    s.pointer(&PointerEvent::new(PointerKind::Down, col0.x, col0.y), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_some());
    s.set_tool("selection");
    assert!(s.doc().unwrap().interaction.is_none());
}

fn assert_edge_edit_settles_gesture(v: crate::ViewInfo) {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};

    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let f = s.execute("frame.create", &json!({"rect": [72, 72, 432, 400], "content": "text", "text": ""})).unwrap();
    let fid = f["id"].as_u64().unwrap();
    let sid = doc::StoryId(f["story"].as_u64().unwrap());
    let tid = s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    s.set_tool("type");

    let (col0, col2) = {
        let st = s.doc().unwrap();
        let layout = s.layout();
        let loc = st.doc.find(doc::ItemId(fid)).unwrap();
        let xf = layout.xf(loc.spread) * st.doc.parent_xf(&loc) * st.doc.text_xf(st.doc.item_at(&loc).unwrap());
        let frag = &s.cache.get(&st.doc, sid, None).frames[0].tables[0];
        (
            xf * designcraft_geom::Point::new(frag.cell(0, 0).unwrap().rect.center().x, frag.rect.y0 - 2.0),
            xf * designcraft_geom::Point::new(frag.cell(0, 2).unwrap().rect.center().x, frag.rect.y0 - 2.0),
        )
    };
    let cell_text = |s: &Session| s.doc().unwrap().doc.story(sid).unwrap().tables[&tid].cell(0, 0).unwrap().text.text.clone();
    let undo_before = s.doc().unwrap().history.undo.len();

    s.pointer(&PointerEvent::new(PointerKind::Down, col0.x, col0.y), v).unwrap();
    s.execute("text.insert", &json!({"text": "x"})).unwrap();
    assert!(s.doc().unwrap().interaction.is_none());
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_before + 1);
    assert_eq!(cell_text(&s), "x");
    s.pointer(&PointerEvent::new(PointerKind::Drag, col2.x, col2.y), v).unwrap();
    s.tool_key(ToolKey::Escape, Mods::default(), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, col2.x, col2.y), v).unwrap();
    assert_eq!(cell_text(&s), "x");
    assert!(s.doc().unwrap().interaction.is_none());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(cell_text(&s), "");

    s.pointer(&PointerEvent::new(PointerKind::Down, col0.x, col0.y), v).unwrap();
    s.tool_preedit("あ", None, v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, col2.x, col2.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, col2.x, col2.y), v).unwrap();
    s.tool_ime_commit("あ", v).unwrap();
    assert_eq!(cell_text(&s), "あ");
    assert!(s.doc().unwrap().interaction.is_none());
}

fn assert_doc_switch_clears_text_drag(v: crate::ViewInfo) {
    use designcraft_tools::{Mods, PointerEvent, PointerKind};

    let glyph_pt = |s: &Session, fid: doc::ItemId, sid: doc::StoryId, idx: usize| {
        let st = s.doc().unwrap();
        let layout = s.layout();
        let loc = st.doc.find(fid).unwrap();
        let xf = layout.xf(loc.spread) * st.doc.parent_xf(&loc) * st.doc.text_xf(st.doc.item_at(&loc).unwrap());
        let cs = s.cache.get(&st.doc, sid, None);
        let line = &cs.frames[0].lines[0];
        let g = &line.glyphs[idx];
        xf * designcraft_geom::Point::new(g.x + g.adv * 0.5, line.baseline - 2.0)
    };

    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let f0 = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "hello world"})).unwrap();
    let (fid0, sid0) = (doc::ItemId(f0["id"].as_u64().unwrap()), doc::StoryId(f0["story"].as_u64().unwrap()));
    s.execute("text.select", &json!({"story": sid0.0, "anchor": 0, "focus": 5})).unwrap();
    s.set_tool("type");

    let p0 = glyph_pt(&s, fid0, sid0, 2);
    s.pointer(&PointerEvent::new(PointerKind::Down, p0.x, p0.y), v).unwrap();
    assert!(s.text_drag, "pressing inside selected text starts text_drag");

    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let f1 = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "alpha beta"})).unwrap();
    let (fid1, sid1) = (doc::ItemId(f1["id"].as_u64().unwrap()), doc::StoryId(f1["story"].as_u64().unwrap()));
    s.execute("text.select", &json!({"story": sid1.0, "anchor": 0, "focus": 0})).unwrap();

    let p1 = glyph_pt(&s, fid1, sid1, 8);
    s.pointer(&PointerEvent::new(PointerKind::Down, p1.x, p1.y).with_mods(Mods { shift: true, ..Mods::default() }), v).unwrap();
    assert!(!s.text_drag, "switching documents cleared Doc 0 text_drag");
    s.pointer(&PointerEvent::new(PointerKind::Up, p1.x, p1.y), v).unwrap();
    assert!(s.doc().unwrap().selection.text.unwrap().focus > 0);
    assert_eq!(s.doc().unwrap().doc.story(sid1).unwrap().text, "alpha beta");
}

fn assert_edge_escape_and_empty_frame(v: crate::ViewInfo) {
    use designcraft_tools::{Mods, PointerEvent, PointerKind, ToolKey};

    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let f1 = s.execute("frame.create", &json!({"rect": [72, 72, 320, 280], "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
    let f2 = s.execute("frame.create", &json!({"rect": [72, 320, 320, 460], "content": "text", "text": ""})).unwrap()["id"].as_u64().unwrap();
    let sid = s.execute("text.thread", &json!({"from": f1, "to": f2})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    s.set_tool("type");

    // `f2` belongs to `sid` but shows no fragment of `tid`, so `table.select` refuses it while accepting `f1`.
    assert!(s.execute("table.select", &json!({"story": sid, "table": tid, "frame": f2, "what": "table"})).is_err());
    s.execute("table.select", &json!({"story": sid, "table": tid, "frame": f1, "cols": [1, 1], "what": "column"})).unwrap();

    let (row0, row2, in_cell, on_border, border_dragged) = {
        let st = s.doc().unwrap();
        let layout = s.layout();
        let loc = st.doc.find(doc::ItemId(f1)).unwrap();
        let xf = layout.xf(loc.spread) * st.doc.parent_xf(&loc) * st.doc.text_xf(st.doc.item_at(&loc).unwrap());
        let frag = &s.cache.get(&st.doc, doc::StoryId(sid), None).frames[0].tables[0];
        let c11 = frag.cell(1, 1).unwrap().rect;
        let c10 = frag.cell(1, 0).unwrap().rect;
        let mid = (c10.y0 + c10.y1) / 2.0;
        (
            xf * designcraft_geom::Point::new(frag.rect.x0 - 2.0, frag.cell(0, 0).unwrap().rect.center().y),
            xf * designcraft_geom::Point::new(frag.rect.x0 - 2.0, frag.cell(2, 0).unwrap().rect.center().y),
            xf * c11.center(),
            xf * designcraft_geom::Point::new(c10.x1 + 1.0, mid),
            xf * designcraft_geom::Point::new(c10.x1 + 21.0, mid),
        )
    };
    // Press, drag, Escape on the start edge puts back the selection the gesture began with:
    // a cell selection, a caret in the story's own text, and a caret in a cell.
    let cancel_row_drag = |s: &mut Session| {
        let before = s.doc().unwrap().selection.clone();
        let undo_before = s.doc().unwrap().history.undo.len();
        s.pointer(&PointerEvent::new(PointerKind::Down, row0.x, row0.y), v).unwrap();
        s.pointer(&PointerEvent::new(PointerKind::Drag, row2.x, row2.y), v).unwrap();
        assert_eq!(s.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 0, 2, 2));
        assert!(s.tool_key(ToolKey::Escape, Mods::default(), v).unwrap());
        s.pointer(&PointerEvent::new(PointerKind::Up, row2.x, row2.y), v).unwrap();
        assert_eq!(s.doc().unwrap().selection, before);
        assert!(s.doc().unwrap().interaction.is_none());
        assert_eq!(s.doc().unwrap().history.undo.len(), undo_before);
    };
    cancel_row_drag(&mut s);
    assert_eq!(s.doc().unwrap().selection.cells.unwrap().range, doc::CellRange::new(0, 1, 2, 1));

    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let caret = s.doc().unwrap().selection.text.unwrap();
    assert!(caret.is_caret() && caret.cell.is_none(), "{caret:?}");
    cancel_row_drag(&mut s);

    s.pointer(&PointerEvent::new(PointerKind::Down, in_cell.x, in_cell.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Up, in_cell.x, in_cell.y), v).unwrap();
    let caret = s.doc().unwrap().selection.text.unwrap();
    assert!(caret.is_caret() && caret.cell.is_some_and(|c| (c.row, c.col) == (1, 1)), "{caret:?}");
    assert!(s.doc().unwrap().selection.cells.is_none());
    cancel_row_drag(&mut s);

    // Escape still cancels an ordinary border resize: the column keeps its width.
    let widths = |s: &Session| table_for(s, sid, tid).columns.clone();
    let (cols_before, undo_before) = (widths(&s), s.doc().unwrap().history.undo.len());
    s.pointer(&PointerEvent::new(PointerKind::Down, on_border.x, on_border.y), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, border_dragged.x, border_dragged.y), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_some());
    assert_ne!(widths(&s), cols_before);
    assert!(s.tool_key(ToolKey::Escape, Mods::default(), v).unwrap());
    s.pointer(&PointerEvent::new(PointerKind::Up, border_dragged.x, border_dragged.y), v).unwrap();
    assert_eq!(widths(&s), cols_before);
    assert!(s.doc().unwrap().interaction.is_none());
    assert_eq!(s.doc().unwrap().history.undo.len(), undo_before);
}

fn assert_doc_switch_preserves_interactions_and_ime(v: crate::ViewInfo) {
    use designcraft_tools::{PointerEvent, PointerKind};

    // Returning to a document after switching away preserves its interaction-owning drag so Up still commits cleanly.
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.set_active(0);
    s.set_tool("rectangle");
    s.pointer(&PointerEvent::new(PointerKind::Down, 20.0, 20.0), v).unwrap();
    s.pointer(&PointerEvent::new(PointerKind::Drag, 100.0, 90.0), v).unwrap();
    assert!(s.doc().unwrap().interaction.is_some());
    s.set_active(1);
    s.set_active(0);
    s.pointer(&PointerEvent::new(PointerKind::Up, 100.0, 90.0), v).unwrap();
    let st = s.doc().unwrap();
    assert!(st.interaction.is_none());
    assert_eq!(st.history.undo.len(), 1);

    // A New Document preview that preserves the active IME composition keeps it intact until committed.
    let f = s.execute("frame.create", &json!({"rect": [120, 120, 320, 220], "content": "text", "text": ""})).unwrap();
    let sid = doc::StoryId(f["story"].as_u64().unwrap());
    s.set_tool("type");
    s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
    s.tool_preedit("あ", None, v).unwrap();
    assert!(s.tool_composing());
    s.preview_new_document(&json!({"pages": 1})).unwrap();
    s.end_new_document_preview().unwrap();
    assert!(s.tool_composing());
    s.tool_ime_commit("あ", v).unwrap();
    assert!(!s.tool_composing());
    assert_eq!(s.doc().unwrap().doc.story(sid).unwrap().text, "あ");
}

// TBL-P05 navigation

fn cell_range(s: &Session) -> doc::CellRange {
    s.doc().unwrap().selection.cells.expect("a cell selection").range
}

#[test]
fn shift_arrows_grow_and_shrink_the_cell_range_from_its_anchor() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 3, "cols": 4})).unwrap();
    s.execute("text.insert", &json!({"text": "A"})).unwrap();
    let shift = |s: &mut Session, dir: &str| {
        s.execute("text.move", &json!({"dir": dir, "extend": true})).unwrap();
    };
    shift(&mut s, "right");
    let start = cell_range(&s);
    assert_eq!((start.r1 - start.r0 + 1) * (start.c1 - start.c0 + 1), 2, "the cell and its right neighbour: {start:?}");
    shift(&mut s, "right");
    shift(&mut s, "right");
    shift(&mut s, "left");
    let r = cell_range(&s);
    assert_eq!((r.r0, r.r1, r.c0), (start.r0, start.r1, start.c0), "the anchor corner stays: {r:?}");
    assert_eq!(r.c1 - r.c0, start.c1 - start.c0 + 1, "one column wider than the start: {r:?}");
    shift(&mut s, "down");
    let grown = cell_range(&s);
    assert!(grown.r1 > r.r1 && (grown.c0, grown.c1) == (r.c0, r.c1), "{grown:?}");
}

#[test]
fn reversing_an_extension_across_a_merged_cell_returns_to_the_anchor_cell() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 3, "cols": 2})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 2], "cols": [1, 1]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    s.execute("table.select", &json!({"rows": [1, 1], "cols": [0, 0]})).unwrap();
    s.execute("table.toggleSelection", &json!({})).unwrap();
    let anchor = s.doc().unwrap().selection.text.unwrap().cell.unwrap();
    s.execute("table.extendSelection", &json!({"dir": "right"})).unwrap();
    let wide = cell_range(&s);
    assert!(wide.r0 < anchor.row && wide.r1 > anchor.row, "the merged cell widens the rows: {wide:?}");
    s.execute("table.extendSelection", &json!({"dir": "left"})).unwrap();
    let back = cell_range(&s);
    assert_eq!((back.r0, back.r1, back.c0, back.c1), (anchor.row, anchor.row, anchor.col, anchor.col), "{back:?}");
}

#[test]
fn row_in_frame_moves_stay_inside_the_frame_s_rows() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
    let a = s.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": ""})).unwrap();
    let b = s.execute("frame.create", &json!({"spread": 1, "rect": [72, 72, 400, 250], "content": "unassigned"})).unwrap();
    s.execute("text.thread", &json!({"from": a["id"], "to": b["id"]})).unwrap();
    s.execute("text.select", &json!({"story": a["story"], "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 20, "cols": 2, "headerRows": 1})).unwrap();
    for row in 0..21 {
        s.execute("table.setRowHeight", &json!({"row": row, "height": 20, "mode": "exactly"})).unwrap();
    }
    // The page of each table row (body row n is table row n): 1 in frame a, 2 in frame b, null overset.
    let mut pages = vec![json!(1)];
    for n in 1..=20 {
        pages.push(s.execute("table.goToRow", &json!({"row": n})).unwrap()["page"].clone());
    }
    let in_b = pages.iter().position(|p| *p == json!(2)).expect("a row in frame b");
    let overset = pages.iter().position(Value::is_null).expect("an overset row");

    // Go to Row leaves the caret in the row's first cell, shown in frame b.
    s.execute("table.goToRow", &json!({"row": in_b})).unwrap();
    let first = s.execute("table.moveToCell", &json!({"to": "firstRowInFrame"})).unwrap();
    assert_eq!(first["frame"], b["id"]);
    let last = s.execute("table.moveToCell", &json!({"to": "lastRowInFrame"})).unwrap();
    assert_eq!(last["frame"], b["id"]);
    let (first, last) = (first["row"].as_u64().unwrap() as usize, last["row"].as_u64().unwrap() as usize);
    assert!(first <= in_b && in_b <= last, "{first} ≤ {in_b} ≤ {last}");
    assert!(pages[first] == json!(2) && pages[last] == json!(2), "rows frame b shows, not the repeated header: {first}, {last}");
    assert_eq!(pages[first - 1], json!(1), "the row before is in frame a");
    assert!(s.doc().unwrap().selection.cells.is_none());

    s.execute("table.goToRow", &json!({"row": overset})).unwrap();
    let before = s.doc().unwrap().selection.clone();
    for to in ["firstRowInFrame", "lastRowInFrame"] {
        assert!(s.execute("table.moveToCell", &json!({"to": to})).is_err(), "{to} from an overset row");
        assert_eq!(s.doc().unwrap().selection, before);
    }
}

#[test]
fn cell_moves_refuse_junk_directions() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    s.execute("text.insert", &json!({"text": "A"})).unwrap();
    let before = s.doc().unwrap().selection.clone();
    for (id, key) in [("table.moveToCell", "to"), ("table.extendSelection", "dir")] {
        for junk in [None, Some(json!(null)), Some(json!(3)), Some(json!(["left"])), Some(json!("sideways")), Some(json!(""))] {
            let mut p = json!({});
            if let Some(v) = junk {
                p[key] = v;
            }
            assert!(s.execute(id, &p).is_err(), "{id} {p}");
            assert_eq!(s.doc().unwrap().selection, before, "{id} {p} leaves the selection");
        }
    }
}

// TBL-P05 arrows

/// A table of `rows` x `cols` after "Intro", with cell (r, c) holding the text `texts[r * cols + c]`.
fn arrow_table(rows: usize, cols: usize, texts: &[&str]) -> (Session, u64, u64) {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": rows, "cols": cols})).unwrap()["table"].as_u64().unwrap();
    for (i, text) in texts.iter().enumerate() {
        if i > 0 {
            s.execute("table.nextCell", &json!({})).unwrap();
        }
        s.execute("text.insert", &json!({"text": text})).unwrap();
    }
    (s, sid, tid)
}

/// Puts a caret at the end of cell (row, col)'s text.
fn caret_at_cell_end(s: &mut Session, row: usize, col: usize) {
    s.execute("table.select", &json!({"rows": [row, row], "cols": [col, col]})).unwrap();
    s.execute("text.move", &json!({"dir": "storyEnd"})).unwrap();
}

fn caret_cell(s: &Session) -> Option<(usize, usize)> {
    s.doc().unwrap().selection.text.unwrap().cell.map(|c| (c.row, c.col))
}

#[test]
fn arrows_wrap_from_a_row_or_column_end_to_its_start() {
    let (mut s, _, _) = arrow_table(2, 3, &["A", "B", "C", "D", "E", "F"]);
    caret_at_cell_end(&mut s, 1, 2);
    s.execute("text.move", &json!({"dir": "right"})).unwrap();
    assert_eq!(caret_cell(&s), Some((1, 0)), "Right past a row's last cell goes to that row's first cell");
    caret_at_cell_end(&mut s, 1, 1);
    s.execute("text.move", &json!({"dir": "down"})).unwrap();
    assert_eq!(caret_cell(&s), Some((0, 1)), "Down past a column's last cell goes to that column's first row");
}

#[test]
fn left_arrow_at_the_first_cell_leaves_the_table_for_text_before_it() {
    let (mut s, sid, tid) = arrow_table(2, 2, &["A"]);
    let anchor = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().table_anchor(tid).unwrap();
    let before = anchor(&s);
    s.execute("text.move", &json!({"dir": "storyStart"})).unwrap();
    s.execute("text.move", &json!({"dir": "left"})).unwrap();
    assert_eq!(caret_cell(&s), None, "the caret left the table");
    s.execute("text.insert", &json!({"text": "Intro"})).unwrap();
    assert!(anchor(&s) > before, "the new text went before the table");
    assert_eq!(s.execute("table.get", &json!({"table": tid})).unwrap()["cells"][0]["text"], "A");
}

#[test]
fn arrows_step_over_a_merged_cell_once() {
    let (mut s, _, _) = arrow_table(2, 4, &[]);
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [1, 2]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    caret_at_cell_end(&mut s, 0, 0);
    s.execute("text.move", &json!({"dir": "right"})).unwrap();
    assert_eq!(caret_cell(&s), Some((0, 1)), "Right enters the merged cell's owner");
    s.execute("text.move", &json!({"dir": "right"})).unwrap();
    let (_, col) = caret_cell(&s).unwrap();
    assert!(col > 2, "the next Right goes past the merged cell, not into its covered columns");
}

#[test]
fn left_arrow_in_a_right_to_left_table_moves_to_a_higher_column() {
    let (mut s, _, _) = arrow_table(1, 3, &[]);
    s.execute("table.options", &json!({"direction": "rightToLeft"})).unwrap();
    caret_at_cell_end(&mut s, 0, 0);
    s.execute("text.move", &json!({"dir": "left"})).unwrap();
    let (_, col) = caret_cell(&s).expect("the caret stays in the table");
    assert!(col > 0);
}

#[test]
fn shift_right_before_a_table_selects_its_anchor() {
    let (mut s, sid, tid) = arrow_table(2, 2, &["A"]);
    let a = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().table_anchor(tid).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": a, "focus": a})).unwrap();
    s.execute("text.move", &json!({"dir": "right", "extend": true})).unwrap();
    let t = s.doc().unwrap().selection.text.unwrap();
    assert_eq!((t.cell, t.range()), (None, a..a + designcraft_doc::TABLE_ANCHOR.len_utf8()));
    s.execute("text.delete", &json!({})).unwrap();
    let st = s.doc().unwrap();
    let story = st.doc.story(doc::StoryId(sid)).unwrap();
    assert!(story.tables.is_empty() && !story.text.contains(designcraft_doc::TABLE_ANCHOR));
}

// TBL-P05 clear and tab

#[test]
fn a_raw_tab_stays_in_the_cell_and_a_plain_one_moves_on() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    let caret = |s: &Session| s.doc().unwrap().selection.text.unwrap();
    let before = caret(&s);
    let cell = before.cell.unwrap();
    let len = |s: &Session| s.doc().unwrap().doc.text_story(before.story, Some(cell)).unwrap().len();
    let len_before = len(&s);
    s.execute("text.insert", &json!({"text": "\t", "raw": true})).unwrap();
    assert!(len(&s) > len_before, "the tab is typed into the cell");
    assert_eq!(caret(&s).cell, Some(cell), "the caret stays in its cell");
    s.execute("text.insert", &json!({"text": "\t"})).unwrap();
    assert_ne!(caret(&s).cell, Some(cell), "the Tab key moves to another cell");
}

#[test]
fn delete_with_cells_selected_empties_exactly_those_cells() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap();
    for row in 0..3 {
        for col in 0..3 {
            s.execute("table.setCell", &json!({"row": row, "col": col, "text": format!("r{row}c{col}")})).unwrap();
        }
    }
    let rows = |s: &mut Session| s.execute("table.get", &json!({})).unwrap()["rows"].as_array().map(Vec::len);
    let rows_before = rows(&mut s);
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 1]})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
    let t = s.execute("table.get", &json!({})).unwrap();
    for c in t["cells"].as_array().unwrap() {
        let (row, col) = (c["row"].as_u64().unwrap(), c["col"].as_u64().unwrap());
        if row <= 1 && col <= 1 {
            assert_eq!(c["text"], "", "selected cell ({row}, {col}) is emptied");
        } else {
            assert_eq!(c["text"], format!("r{row}c{col}"), "cell ({row}, {col}) outside the selection keeps its text");
        }
    }
    assert_eq!(rows(&mut s), rows_before, "rows stay");
}

// TBL-P05 graphic cells

#[test]
fn a_click_in_a_graphic_cell_selects_the_cell() {
    let (mut s, sid, fid) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let png = designcraft_render::Rendered { width: 1, height: 1, pixels: vec![255, 0, 0, 255] }.to_png();
    s.execute("table.placeGraphic", &json!({"row": 1, "col": 1, "base64": crate::cmd::base64_encode(&png), "name": "cell.png"})).unwrap();
    let rect = {
        let st = s.doc().unwrap();
        let cs = s.cache.get(&st.doc, doc::StoryId(sid), None);
        cs.frames[0].tables[0].cell(1, 1).unwrap().rect
    };
    let r = s.execute("text.placeCaret", &json!({"frame": fid, "point": [rect.center().x, rect.center().y]})).unwrap();
    assert_eq!(r["graphicCell"], true);
    let cells = s.doc().unwrap().selection.cells.expect("the click selects the graphic cell");
    assert_eq!((cells.table, cells.range), (tid, designcraft_doc::CellRange::cell(1, 1)));
    assert!(s.execute("text.insert", &json!({"text": "x"})).is_err());
    let cell = designcraft_doc::CellAddr { table: tid, row: 1, col: 1 };
    assert!(s.doc().unwrap().doc.text_story(doc::StoryId(sid), Some(cell)).unwrap().text.is_empty(), "the hidden text stays empty");
}

#[test]
fn backspace_after_typing_over_a_cell_range_removes_only_the_typed_text() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    for row in 0..2 {
        for col in 0..2 {
            s.execute("table.setCell", &json!({"row": row, "col": col, "text": format!("r{row}c{col}")})).unwrap();
        }
    }
    s.execute("table.select", &json!({"rows": [0, 1], "cols": [0, 1]})).unwrap();
    s.execute("text.insert", &json!({"text": "x"})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
    for c in s.execute("table.get", &json!({})).unwrap()["cells"].as_array().unwrap() {
        let (row, col) = (c["row"].as_u64().unwrap(), c["col"].as_u64().unwrap());
        assert_eq!(c["text"], format!("r{row}c{col}"), "cell ({row}, {col}) keeps its text");
    }
}

/// The one table in the session's document.
fn only_table(s: &Session) -> doc::Table {
    let st = s.doc().unwrap();
    (**st.doc.stories.values().flat_map(|x| x.tables.values()).next().unwrap()).clone()
}

#[test]
fn turning_off_preserve_local_clears_only_governed_cells() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 4, "cols": 2})).unwrap();
    // Rows 0 and 1 get their own fill and bottom edge; the patterns skip body row 0.
    for row in [0, 1] {
        s.execute("table.setCell", &json!({"row": row, "col": 0, "fill": "[Black]", "stroke": {"weight": 2, "edges": "bottom"}})).unwrap();
    }
    let patterns = json!({"altRows": {"first": 1, "next": 1, "skipFirst": 1}, "rowStrokes": {"skipFirst": 1}});
    let state = |s: &Session| {
        let t = only_table(s);
        let c = |r: usize| t.cell(r, 0).unwrap().clone();
        ((c(0).has_fill(), c(0).stroke_defined[2]), (c(1).has_fill(), c(1).stroke_defined[2], c(2).stroke_defined[0]))
    };
    s.execute("table.options", &patterns).unwrap();
    assert_eq!(state(&s), ((true, true), (true, true, true)), "preserveLocal omitted keeps every cell's own formatting");
    let mut strokes_only = patterns.clone();
    strokes_only["preserveLocal"] = json!({"rowStrokes": false});
    s.execute("table.options", &strokes_only).unwrap();
    assert_eq!(state(&s), ((true, true), (true, false, false)), "the object form clears only the pattern it names");
    let mut off = patterns.clone();
    off["preserveLocal"] = json!(false);
    s.execute("table.options", &off).unwrap();
    assert_eq!(state(&s), ((true, true), (false, false, false)), "the skipped row keeps its fill and edge; the governed one loses both");
    let t = only_table(&s);
    let fresh = doc::Cell::default().strokes[2].clone();
    let edge = |r: usize, side: usize| t.cell(r, 0).unwrap().strokes[side].clone();
    assert_ne!(edge(0, 2), fresh, "the skipped row's own edge stays");
    assert!(edge(1, 2) == fresh && edge(2, 0) == fresh, "the governed edge resets, so it can't return through IDML or when the pattern is off");
}

#[test]
fn pattern_counts_refuse_junk() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap();
    let before = only_table(&s);
    for junk in [json!(-1), json!(1.5), json!("2"), json!(10000)] {
        for (axis, key) in [("rowStrokes", "first"), ("columnStrokes", "next"), ("rowStrokes", "skipLast")] {
            let r = s.execute("table.options", &json!({axis: {key: junk.clone()}, "preserveLocal": false}));
            assert!(r.is_err(), "{axis}.{key} = {junk} is refused");
        }
    }
    assert_eq!(only_table(&s), before);
}

#[test]
fn header_columns_track_column_edits() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 5})).unwrap()["table"].as_u64().unwrap();
    let header_cols = |s: &mut Session| s.execute("table.get", &json!({"story": sid, "table": tid})).unwrap()["headerColumns"].as_u64().unwrap();
    let at = |cols: [usize; 2]| json!({"story": sid, "table": tid, "cols": cols});

    s.execute("table.convertColumnsToHeader", &at([0, 0])).unwrap();
    let one = header_cols(&mut s);
    assert!(one > 0);
    s.execute("table.convertColumnsToHeader", &at([1, 1])).unwrap();
    let two = header_cols(&mut s);
    assert!(two > one);
    assert!(s.execute("table.convertColumnsToHeader", &at([3, 3])).is_err(), "a range in the middle is refused");
    assert_eq!(header_cols(&mut s), two);

    s.execute("table.insertColumn", &json!({"story": sid, "table": tid, "cols": [0, 0], "where": "right"})).unwrap();
    let inserted = header_cols(&mut s);
    assert!(inserted > two);
    s.execute("table.deleteColumn", &at([1, 1])).unwrap();
    assert!(header_cols(&mut s) < inserted);

    // Header columns on the right stay as they are when Table Setup adds columns.
    s.execute("table.options", &json!({"story": sid, "table": tid, "headerColumnsSide": "right"})).unwrap();
    let right = header_cols(&mut s);
    s.execute("table.options", &json!({"story": sid, "table": tid, "columns": 8})).unwrap();
    assert_eq!(header_cols(&mut s), right);
    check(&s);
}

#[test]
fn raising_header_rows_inserts_rows_and_keeps_body_text() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 2, "cols": 1})).unwrap();
    s.execute("text.insert", &json!({"text": "First"})).unwrap();
    let rows = |t: &Value| t["rows"].as_array().map_or(0, Vec::len);
    let row_of_first =
        |t: &Value| t["cells"].as_array().and_then(|cells| cells.iter().find(|c| c["text"] == "First")).and_then(|c| c["row"].as_u64());
    let before = s.execute("table.get", &json!({})).unwrap();
    s.execute("table.options", &json!({"headerRows": 1})).unwrap();
    let raised = s.execute("table.get", &json!({})).unwrap();
    assert!(rows(&raised) > rows(&before));
    assert!(row_of_first(&raised).is_some_and(|r| Some(r) >= raised["headerRows"].as_u64()), "the old first row is a body row: {raised}");
    let caret_row = s.doc().unwrap().selection.text.and_then(|t| t.cell).map(|c| c.row as u64);
    assert_eq!(caret_row, row_of_first(&raised), "the caret stays in the cell it was typing in");
    s.execute("table.options", &json!({"headerRows": 0})).unwrap();
    let lowered = s.execute("table.get", &json!({})).unwrap();
    assert_eq!(lowered["headerRows"], 0);
    assert_eq!(rows(&lowered), rows(&raised), "lowering keeps the rows and their text");
    assert!(row_of_first(&lowered).is_some());
    check(&s);
}

fn inserted_table_width(indent: bool) -> f64 {
    let (mut s, sid, _) = session_with_frame();
    if indent {
        s.execute("type.para", &json!({"attrs": {"leftIndent": 40, "rightIndent": 10}})).unwrap();
    }
    let id = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let d = &s.doc().unwrap().doc;
    d.story(doc::StoryId(sid)).unwrap().tables[&id].width()
}

#[test]
fn a_new_table_takes_the_paragraph_indents_into_account() {
    assert!(inserted_table_width(true) < inserted_table_width(false));
}

#[test]
fn a_table_inserted_past_a_caption_fits_the_indents_of_the_paragraph_it_goes_into() {
    for position in ["before", "after"] {
        let (mut s, sid, _) = session_with_frame();
        let first = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
        s.execute("table.options", &json!({"story": sid, "table": first, "caption": {"paragraphs": 1, "position": position}})).unwrap();
        let at = story(&s).para_ranges()[story(&s).caption_paras(first)[0]].start;
        s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
        s.execute("text.insert", &json!({"text": "Cap"})).unwrap();
        s.execute("type.para", &json!({"attrs": {"leftIndent": 100}})).unwrap();
        // The caret at the anchor paragraph's captioned edge: the new table goes past the caption.
        let st = story(&s);
        let anchor = st.para_ranges()[st.paras.iter().position(|p| p.table == Some(first)).unwrap()].clone();
        let edge = if position == "before" { anchor.start } else { anchor.end };
        s.execute("text.select", &json!({"story": sid, "anchor": edge})).unwrap();

        let made = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        let d = &s.doc().unwrap().doc;
        let st = d.story(doc::StoryId(sid)).unwrap();
        let indents = |id: u64| {
            let pf = st.paras.iter().find(|p| p.table == Some(id)).unwrap();
            let (pp, _) = d.styles.resolve_para(pf);
            pp.left_indent + pp.right_indent
        };
        assert!(indents(made) > indents(first), "{position}: the new table's paragraph takes the caption paragraph's indent");
        // The first table spans its paragraph's text column.
        let column = st.tables[&first].width() + indents(first);
        let width = st.tables[&made].width();
        assert!(width + indents(made) <= column + 1e-6, "{position}: the {width} pt table fits its paragraph's {column} pt column less its indents");
        check(&s);
    }
}

#[test]
fn a_drawn_table_fits_its_new_frame() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let items = |s: &Session| s.doc().unwrap().doc.spreads[0].items.len();
    let before = items(&s);
    assert!(s.execute("table.insert", &json!({})).is_err(), "without a caret or `rect` there is nowhere to put the table");
    let journal = s.journal.len();
    let made = s.execute("table.insert", &json!({"rect": [100, 100, 400, 260], "rows": 3, "cols": 4, "headerRows": 1})).unwrap();
    assert_eq!(items(&s), before + 1, "one new frame");
    let journaled: Vec<&str> = s.journal[journal..].iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(journaled, ["table.insert"], "a replay makes the frame once");
    assert!(made["frame"].as_u64().is_some(), "{made}");
    let t = s.execute("table.get", &json!({"story": made["story"], "table": made["table"]})).unwrap();
    let sum = |key: &str, field: &str| t[key].as_array().map_or(0.0, |a| a.iter().filter_map(|x| x[field].as_f64()).sum::<f64>());
    let (width, height) = (sum("columns", "width"), sum("rows", "height"));
    assert!(width > 0.0 && width <= 300.0, "the table is inside the frame's width: {width}");
    assert!(height > 0.0 && height <= 160.0, "the rows fill at most the frame's height: {height}");
    // A frame too short for its rows: each row's least height still holds its cells' insets.
    let made = s.execute("table.insert", &json!({"rect": [100, 300, 400, 310], "rows": 4, "cols": 2})).unwrap();
    let st = s.doc().unwrap().doc.story(doc::StoryId(made["story"].as_u64().unwrap())).unwrap();
    let t = &st.tables[&made["table"].as_u64().unwrap()];
    for (r, row) in t.rows.iter().enumerate() {
        let insets = (0..t.ncols()).filter_map(|c| t.cell(r, c)).map(|c| c.insets[0] + c.insets[2]).fold(0.0, f64::max);
        assert!(insets > 0.0 && row.height > insets, "row {r}: {} pt for {insets} pt of insets", row.height);
    }
    check(&s);
}

#[test]
fn a_drawn_frame_of_the_insert_row_height_holds_rows_with_a_first_baseline_minimum() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Low", "firstBaselineMin": 60})).unwrap();
    s.execute("style.table.create", &json!({"name": "Low", "body": "Low"})).unwrap();
    let params = json!({"rows": 3, "cols": 2, "tableStyle": "Low"});
    // A point to spare, as the table cursor's click gives.
    let row = crate::cmd::table::insert_row_height(&s.doc().unwrap().doc, &params, 0, 0, 2) + 1.0;
    let rect = [100.0, 100.0, 244.0, 100.0 + 3.0 * row];
    let made = s.execute("table.insert", &json!({"rect": rect, "rows": 3, "cols": 2, "tableStyle": "Low"})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let sid = doc::StoryId(made["story"].as_u64().unwrap());
    assert!(
        doc.story(sid).unwrap().tables[&made["table"].as_u64().unwrap()].cells.iter().all(|c| c.first_baseline_min > 0.0),
        "the cells take the cell style's minimum"
    );
    assert!(crate::compose::Cache::new().get(doc, sid, None).overset_at.is_none(), "the table outgrows its {} pt frame", rect[3] - rect[1]);
}

#[test]
fn table_options_and_insert_refuse_or_clamp_junk() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 3})).unwrap()["table"].clone();
    let target = json!({"story": sid, "table": tid});
    for junk in [json!({"headerColumns": 1e12}), json!({"caption": {"paragraphs": -1}}), json!({"strokeOrder": 5}), json!({"headerBreak": ""})] {
        let mut p = target.clone();
        if let (Some(p), Some(junk)) = (p.as_object_mut(), junk.as_object()) {
            p.extend(junk.clone());
        }
        let r = s.execute("table.options", &p);
        let t = s.execute("table.get", &target).unwrap();
        let ncols = t["columns"].as_array().map_or(0, Vec::len) as u64;
        assert!(r.is_err() || t["headerColumns"].as_u64().is_some_and(|n| n < ncols), "{junk}: {t}");
        assert!(junk.get("headerColumns").is_some() || r.is_err(), "{junk} is refused");
    }
    for rect in [json!([f64::NAN, 0, 100, 100]), json!([0, 0, 0.5, 100]), json!([1, 2, 3]), json!("wide")] {
        assert!(s.execute("table.insert", &json!({"rect": rect})).is_err(), "{rect}");
    }
    // Reversed corners name the same rectangle.
    let made = s.execute("table.insert", &json!({"rect": [400, 300, 100, 100]})).unwrap();
    let t = s.execute("table.get", &json!({"story": made["story"], "table": made["table"]})).unwrap();
    let width: f64 = t["columns"].as_array().map_or(0.0, |a| a.iter().filter_map(|c| c["width"].as_f64()).sum());
    assert!(width > 0.0 && width <= 300.0, "{width}");
    check(&s);
}

#[test]
fn caption_paragraphs_follow_count_and_position() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let anchor_para = |st: &doc::Story| st.paras.iter().position(|p| p.table == Some(tid)).unwrap();
    let flagged = |st: &doc::Story| st.paras.iter().enumerate().filter(|(_, p)| p.caption_of == Some(tid)).map(|(i, _)| i).collect::<Vec<_>>();
    let para_text = |st: &doc::Story, i: usize| st.text[st.para_ranges()[i].clone()].to_string();
    let caption = |s: &mut Session, c: Value| s.execute("table.options", &json!({"story": sid, "table": tid, "caption": c})).unwrap();

    caption(&mut s, json!({"paragraphs": 2, "position": "before"}));
    let st = story(&s);
    let a = anchor_para(&st);
    assert_eq!(flagged(&st), [a - 2, a - 1]);
    for (i, text) in [(a - 1, "Inner"), (a - 2, "Outer")] {
        let at = story(&s).para_ranges()[i].start;
        s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
        s.execute("text.insert", &json!({"text": text})).unwrap();
    }

    caption(&mut s, json!({"paragraphs": 1}));
    let st = story(&s);
    let a = anchor_para(&st);
    assert_eq!(flagged(&st), [a - 1]);
    assert_eq!(para_text(&st, a - 1), "Inner");
    let outer = (0..st.paras.len()).find(|&i| para_text(&st, i) == "Outer").expect("the outer paragraph's text stays");
    assert_eq!(st.paras[outer].caption_of, None);

    caption(&mut s, json!({"position": "after"}));
    let st = story(&s);
    let a = anchor_para(&st);
    assert_eq!(flagged(&st), [a + 1]);
    assert_eq!(para_text(&st, a + 1), "Inner", "the caption's text moves with it");
    check(&s);
}

#[test]
fn an_empty_after_caption_keeps_its_flag_when_shortened() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let caption = |s: &mut Session, c: Value| s.execute("table.options", &json!({"story": sid, "table": tid, "caption": c})).unwrap();
    caption(&mut s, json!({"paragraphs": 2, "position": "after"}));
    caption(&mut s, json!({"paragraphs": 1}));
    let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    assert_eq!(st.caption_paras(tid).len(), 1, "{:?}", st.paras.iter().map(|p| p.caption_of).collect::<Vec<_>>());
    check(&s);
}

#[test]
fn a_moved_table_leaves_no_stale_caption_link() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1}})).unwrap();
    let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    assert!(story(&s).paras.iter().any(|p| p.caption_of == Some(tid)));

    // Cut the table's paragraph, leaving its caption behind, and paste it at the start of the story.
    let a = story(&s).table_anchor(tid).unwrap();
    let n = designcraft_doc::TABLE_ANCHOR.len_utf8();
    s.execute("text.select", &json!({"story": sid, "anchor": a, "focus": a + n + 1})).unwrap();
    s.execute("edit.cut", &json!({})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();

    let st = story(&s);
    assert!(!st.tables.is_empty(), "the table was pasted");
    for (i, p) in st.paras.iter().enumerate() {
        if let Some(id) = p.caption_of {
            assert!(st.caption_paras(id).contains(&i), "paragraph {i} names table {id}, which is not next to it");
        }
    }
    check(&s);
}

#[test]
fn tables_are_not_set_on_a_path() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.edit(|d, _| {
        let t = d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap();
        t.cell_mut(0, 0).unwrap().text.insert(0, "Alpha");
        t.cell_mut(0, 1).unwrap().text.insert(0, "Beta");
        Ok(())
    })
    .unwrap();
    let a = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().table_anchor(tid).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": a, "focus": a + designcraft_doc::TABLE_ANCHOR.len_utf8()})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let line = s.execute("line.create", &json!({"a": [100, 600], "b": [400, 600]})).unwrap()["id"].as_u64().unwrap();
    let path = doc::StoryId(s.execute("type.onPath", &json!({"id": line, "text": "On the line"})).unwrap()["story"].as_u64().unwrap());
    let text = |s: &Session| s.doc().unwrap().doc.story(path).unwrap().text.clone();
    let before = text(&s);
    assert!(s.execute("table.insert", &json!({"rows": 2, "cols": 2})).is_err());
    assert_eq!(text(&s), before);
    let pasted = s.execute("edit.paste", &json!({})).unwrap();
    assert!(pasted["warnings"].as_array().is_some_and(|w| !w.is_empty()), "the window is told: {pasted}");
    check(&s);
    let st = s.doc().unwrap().doc.story(path).unwrap();
    assert!(st.tables.is_empty() && !st.text.contains(designcraft_doc::TABLE_ANCHOR), "{:?}", st.text);
    assert!(st.text.contains("Alpha") && st.text.contains("Beta"), "{:?}", st.text);
}

#[test]
fn a_nested_table_is_found_and_edited_through_its_parent_cell() {
    let (mut s, _, _) = session_with_frame();
    let outer = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    // The caret is in the outer table's first cell, so the second table goes into that cell.
    let made = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    let inner = made["table"].as_u64().unwrap();
    check(&s);
    assert_eq!(made["parent"], json!({"table": outer, "row": 0, "col": 0}));
    assert_eq!(s.doc().unwrap().selection.text.and_then(|t| t.cell).map(|c| c.table), Some(inner), "the caret is in the new table");
    let outer_before = s.execute("table.get", &json!({"table": outer})).unwrap();
    assert_eq!(outer_before["cells"][0]["tables"], json!([inner]));
    let inner_before = s.execute("table.get", &json!({"table": inner})).unwrap();
    assert_eq!(inner_before["parent"]["table"], outer);

    s.execute("table.setCell", &json!({"table": inner, "fill": "[Black]"})).unwrap();
    check(&s);
    let inner_after = s.execute("table.get", &json!({"table": inner})).unwrap();
    assert_ne!(inner_after["cells"], inner_before["cells"], "the nested table changed");
    assert_eq!(s.execute("table.get", &json!({"table": outer})).unwrap(), outer_before, "the outer table did not");
}

#[test]
fn duplicate_table_ids_are_repaired_on_open() {
    let (mut s, sid, _) = session_with_frame();
    let outer = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    // The nested table takes its parent's id, as a file written before ids were unique per story
    // tree can have it.
    s.edit(|d, _| {
        let cell = d.text_story_mut(doc::StoryId(sid), Some(doc::CellAddr { table: outer, row: 0, col: 0 })).unwrap();
        let mut t = (*cell.tables.remove(&inner).unwrap()).clone();
        t.id = outer;
        cell.tables.insert(outer, std::sync::Arc::new(t));
        for p in &mut cell.paras {
            if p.table == Some(inner) {
                p.table = Some(outer);
            }
        }
        Ok(())
    })
    .unwrap();

    let back = crate::cmd::file_from(&crate::cmd::file_bytes(&s.doc().unwrap().doc).unwrap()).unwrap();
    back.check().unwrap();
    let st = back.story(doc::StoryId(sid)).unwrap();
    let first = st.tables.get(&outer).expect("the first table in anchor order keeps its id");
    let nested: Vec<u64> = first.cell(0, 0).unwrap().text.tables.keys().copied().collect();
    assert_eq!(nested.len(), 1, "the nested table is still there");
    assert_ne!(nested[0], outer, "and has an id of its own");
    assert_eq!(st.table_parent(nested[0]), Some(Some(doc::CellAddr { table: outer, row: 0, col: 0 })));
}

#[test]
fn a_table_at_the_id_ceiling_reopens_after_the_next_save() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    // A hand-made file can give a table the largest id the counter may reach.
    s.edit(|d, _| {
        let st = d.story_mut(doc::StoryId(sid)).unwrap();
        let mut t = (*st.tables.remove(&tid).unwrap()).clone();
        t.id = doc::MAX_NEXT_ID;
        st.tables.insert(t.id, std::sync::Arc::new(t));
        for p in &mut st.paras {
            if p.table == Some(tid) {
                p.table = Some(doc::MAX_NEXT_ID);
            }
        }
        Ok(())
    })
    .unwrap();
    let mut back = crate::cmd::file_from(&crate::cmd::file_bytes(&s.doc().unwrap().doc).unwrap()).unwrap();
    // A new object after opening, then a save: the file opens again, and the table is still there.
    back.alloc();
    let again = crate::cmd::file_from(&crate::cmd::file_bytes(&back).unwrap()).expect("the saved file reopens");
    assert_eq!(again.story(doc::StoryId(sid)).unwrap().tables.len(), 1);
}

#[test]
fn converting_a_table_to_text_keeps_its_nested_tables() {
    let (mut s, sid, _) = session_with_frame();
    let outer = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Inner"})).unwrap();
    s.execute("table.convertToText", &json!({"table": outer})).unwrap();
    check(&s);
    let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap();
    assert!(st.find_table(outer).is_none(), "the outer table became text");
    assert_eq!(st.table_parent(inner), Some(None), "the nested table is anchored in the story's own text");
    assert_eq!(st.tables[&inner].cell(0, 0).unwrap().text.text, "Inner", "with its content");
}

#[test]
fn converting_a_table_to_text_keeps_a_nested_tables_caption() {
    for position in ["before", "after"] {
        let (mut s, sid, _) = session_with_frame();
        let outer = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        s.execute("table.options", &json!({"story": sid, "table": inner, "caption": {"paragraphs": 1, "position": position}})).unwrap();
        let caption = |s: &Session| {
            let d = &s.doc().unwrap().doc;
            let host = d.story(doc::StoryId(sid)).unwrap().table_host(inner).unwrap();
            host.caption_paras(inner).len()
        };
        assert_eq!(caption(&s), 1, "{position}: the nested table has its caption");
        s.execute("table.convertToText", &json!({"table": outer})).unwrap();
        check(&s);
        assert_eq!(caption(&s), 1, "{position}: and keeps it once it moves into the story's text");
    }
}

#[test]
fn tab_in_the_last_cell_of_a_full_nested_table_adds_no_row() {
    let (mut s, sid, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.edit(|d, _| {
        let t = d.story_mut(doc::StoryId(sid)).unwrap().find_table_mut(inner).unwrap();
        let n = t.nrows();
        t.insert_rows(n, doc::MAX_TABLE_ROWS - n);
        Ok(Value::Null)
    })
    .unwrap();
    caret_in_cell(&mut s, sid, inner, doc::MAX_TABLE_ROWS - 1, 0);
    assert!(s.execute("table.nextCell", &json!({})).is_err());
    let rows = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().find_table(inner).unwrap().nrows();
    assert_eq!(rows, doc::MAX_TABLE_ROWS, "the table stays within the row limit");
}

#[test]
fn a_nested_table_fits_its_cell() {
    // The width of a table inserted into the first cell of a two-column table whose cells have
    // `insets`, and that cell's content width.
    let nested = |insets: Option<f64>| {
        let (mut s, sid, _) = session_with_frame();
        let outer = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        if let Some(n) = insets {
            s.execute("table.setCell", &json!({"table": outer, "row": 0, "col": 0, "insets": n})).unwrap();
        }
        let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap();
        let o = st.find_table(outer).unwrap();
        let c = o.cell(0, 0).unwrap();
        (st.find_table(inner).unwrap().columns.iter().map(|c| c.width).sum::<f64>(), o.columns[0].width - c.insets[1] - c.insets[3])
    };
    let (plain, content) = nested(None);
    assert!(plain <= content + 1e-6, "the nested table fits its cell: {plain} in {content}");
    let (padded, padded_content) = nested(Some(20.0));
    assert!(padded <= padded_content + 1e-6, "also with larger insets: {padded} in {padded_content}");
    assert!(padded < plain, "larger insets make the nested table narrower: {padded} < {plain}");
}

/// Every table id in `st`'s tree, nested tables included.
fn tree_table_ids(st: &doc::Story) -> Vec<u64> {
    st.tables.values().flat_map(|t| std::iter::once(t.id).chain(t.cells.iter().flat_map(|c| tree_table_ids(&c.text)))).collect()
}

fn caret_in_cell(s: &mut Session, sid: u64, table: u64, row: usize, col: usize) {
    let cell = Some(doc::CellAddr { table, row, col });
    let text = doc::TextSel { cell, ..doc::TextSel::caret(doc::StoryId(sid), 0) };
    s.doc_mut().unwrap().selection = doc::Selection { text: Some(text), ..Default::default() };
}

/// Copy a table that holds one nested table, whole, then put the caret at the start of a new,
/// empty story. Returns that story.
fn copy_a_table_with_a_nested_table(s: &mut Session) -> u64 {
    let src = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    s.execute("table.selectTable", &json!({"table": src})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let sid = s.execute("frame.create", &json!({"rect": [36, 520, 336, 760], "content": "text"})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0})).unwrap();
    sid
}

#[test]
fn pasting_a_table_twice_into_cells_gives_distinct_ids() {
    let (mut s, _, _) = session_with_frame();
    let sid = copy_a_table_with_a_nested_table(&mut s);
    // In the empty story the copy takes the ids free there. A paste into its own empty cell would
    // get the same ids from that cell's story if only the cell's story were checked.
    s.execute("edit.paste", &json!({})).unwrap();
    let outer = *s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().tables.keys().next().unwrap();
    caret_in_cell(&mut s, sid, outer, 0, 1);
    s.execute("edit.paste", &json!({})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    check(&s);

    let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap();
    let mut ids = tree_table_ids(st);
    let all = ids.len();
    assert_eq!(all, 6, "the copy in the story and the two in its cell, each with its nested table: {ids:?}");
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all, "every table id in the story's tree is its own");
    let pasted: Vec<u64> = st.find_table(outer).unwrap().cell(0, 1).unwrap().text.paras.iter().filter_map(|p| p.table).collect();
    let [first, second] = pasted[..] else { panic!("two tables pasted into the cell: {pasted:?}") };

    let get = |s: &mut Session, table: u64| s.execute("table.get", &json!({"story": sid, "table": table})).unwrap();
    let (first_before, second_before) = (get(&mut s, first), get(&mut s, second));
    s.execute("table.setCell", &json!({"story": sid, "table": first, "fill": "[Black]"})).unwrap();
    assert_ne!(get(&mut s, first), first_before, "the edited copy changed");
    assert_eq!(get(&mut s, second), second_before, "the other copy did not");
}

#[test]
fn a_paste_that_would_nest_too_deep_is_refused() {
    let (mut s, _, _) = session_with_frame();
    let sid = copy_a_table_with_a_nested_table(&mut s);
    // Each table goes into the first cell of the one before: chain[k] is k + 1 deep.
    let chain: Vec<u64> = (0..7).map(|_| s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap()).collect();
    let story = |s: &Session| serde_json::to_value(s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap()).unwrap();

    // The copy is two deep, so in a cell of a table 7 deep its nested table would be 9 deep.
    caret_in_cell(&mut s, sid, chain[6], 0, 1);
    let before = story(&s);
    let err = s.execute("edit.paste", &json!({})).unwrap_err().to_string();
    assert!(err.contains("tables nest at most 8 deep"), "{err}");
    assert_eq!(story(&s), before, "the refused paste changed nothing");

    // One level up it reaches the limit exactly, which is allowed.
    caret_in_cell(&mut s, sid, chain[5], 0, 1);
    s.execute("edit.paste", &json!({})).unwrap();
    check(&s);
    assert_eq!(s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().table_tree_depth(), doc::MAX_TABLE_NESTING);
}

/// `story.replaceRange` with `cell` edits that cell's text only: the outer story and the other cells keep their text,
/// and the cell's untouched text keeps its character format.
#[test]
fn replace_range_in_a_cell_touches_only_that_cell() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Alpha"})).unwrap();
    s.execute("table.nextCell", &json!({})).unwrap();
    s.execute("text.insert", &json!({"text": "Beta"})).unwrap();
    let cell = doc::CellAddr { table: tid, row: 0, col: 0 };
    let text = doc::TextSel { anchor: 0, focus: 5, cell: Some(cell), ..doc::TextSel::caret(doc::StoryId(sid), 0) };
    s.doc_mut().unwrap().selection = doc::Selection { text: Some(text), ..Default::default() };
    s.execute("type.char", &json!({"attrs": {"size": 20}})).unwrap();
    let texts = |s: &Session| {
        let d = &s.doc().unwrap().doc;
        let outer = d.story(doc::StoryId(sid)).unwrap().text.clone();
        let cells: Vec<String> = d.story(doc::StoryId(sid)).unwrap().find_table(tid).unwrap().cells.iter().map(|c| c.text.text.clone()).collect();
        (outer, cells)
    };
    let format = |s: &Session| s.doc().unwrap().doc.text_story(doc::StoryId(sid), Some(cell)).unwrap().char_format_at(0).clone();
    let (outer, cells) = texts(&s);
    let before = format(&s);

    let r = s.execute("story.replaceRange", &json!({"story": sid, "cell": {"table": tid, "row": 0, "col": 0}, "start": 5, "end": 5, "text": " One"}));
    assert_eq!(r.unwrap()["length"], json!("Alpha One".len()));
    check(&s);
    let (outer_after, cells_after) = texts(&s);
    assert_eq!(outer_after, outer, "the outer story is unchanged");
    assert_eq!(cells_after[0], "Alpha One");
    assert_eq!(cells_after[1..], cells[1..], "the other cells are unchanged");
    assert_eq!(format(&s), before, "the cell's untouched text keeps its format");
}

/// `story.replaceRange` refuses a cell it can't edit and a bad range in a cell, and changes nothing.
#[test]
fn replace_range_refuses_bad_cell_addresses() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let cell = |row: usize, col: usize| json!({"table": tid, "row": row, "col": col});
    s.execute("story.replaceRange", &json!({"story": sid, "cell": cell(1, 0), "start": 0, "end": 0, "text": "é"})).unwrap();
    s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap();
    s.execute("table.merge", &json!({})).unwrap();
    let bad = [
        json!({"story": sid, "cell": cell(0, 1), "start": 0, "end": 0, "text": "x"}),
        json!({"story": sid, "cell": cell(9, 0), "start": 0, "end": 0, "text": "x"}),
        json!({"story": sid, "cell": {"table": u64::MAX, "row": 0, "col": 0}, "start": 0, "end": 0, "text": "x"}),
        json!({"story": sid, "cell": cell(1, 0), "start": 1, "end": 1, "text": "x"}),
        json!({"story": sid, "cell": cell(1, 0), "start": 2, "end": 0, "text": "x"}),
    ];
    for params in bad {
        let before = s.doc().unwrap().revision;
        assert!(s.execute("story.replaceRange", &params).is_err(), "refused: {params}");
        assert_eq!(s.doc().unwrap().revision, before, "a refusal changes nothing: {params}");
    }
}

/// A `story.replaceRange` that deletes the nested table holding the caret puts the caret at the edit point.
#[test]
fn replace_range_deleting_the_caret_s_nested_table_moves_the_caret_to_the_edit() {
    let (mut s, sid, _) = session_with_frame();
    let outer = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    // The caret is in the nested table's cell, past the typed text.
    s.execute("text.insert", &json!({"text": "Nested"})).unwrap();
    let cell = doc::CellAddr { table: outer, row: 0, col: 0 };
    let len = s.doc().unwrap().doc.text_story(doc::StoryId(sid), Some(cell)).unwrap().text.len();
    let at = s.doc().unwrap().selection.text.unwrap();
    assert!(at.cell.is_some_and(|c| c.table == inner) && at.focus > 0, "the caret starts inside the nested table's text");

    s.execute(
        "story.replaceRange",
        &json!({"story": sid, "cell": {"table": outer, "row": 0, "col": 0}, "start": 0, "end": len, "text": "Plain text"}),
    )
    .unwrap();
    check(&s);
    let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap();
    assert!(st.find_table(inner).is_none(), "the edit deleted the nested table");
    let t = s.doc().unwrap().selection.text.unwrap();
    assert_eq!(t.cell, Some(cell), "the caret moves to the edited cell");
    assert_eq!((t.anchor, t.focus), (0, 0), "at the edit's start");
}

/// A `story.replaceRange` before the caret, in the story or in the caret's cell, keeps the caret at its character.
#[test]
fn replace_range_before_the_caret_shifts_it() {
    let (mut s, sid, _) = session_with_frame();
    let caret = |s: &Session| s.doc().unwrap().selection.text.map(|t| (t.anchor, t.focus)).unwrap();
    s.execute("text.insert", &json!({"text": "Lead"})).unwrap();
    let (before, _) = caret(&s);
    s.execute("story.replaceRange", &json!({"story": sid, "start": 0, "end": 0, "text": "XY"})).unwrap();
    assert_eq!(caret(&s), (before + 2, before + 2), "the story caret stays after \"Lead\"");

    let outer = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "ABCDE"})).unwrap();
    let cell = json!({"table": outer, "row": 0, "col": 0});
    let (before, _) = caret(&s);
    s.execute("story.replaceRange", &json!({"story": sid, "cell": cell, "start": 0, "end": 0, "text": "XY"})).unwrap();
    check(&s);
    assert_eq!(caret(&s), (before + 2, before + 2), "the cell caret stays after \"ABCDE\"");
}

#[test]
fn deleting_a_whole_caption_paragraph_leaves_the_paragraph_after_it_uncaptioned() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "after"}})).unwrap();
    let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let st = story(&s);
    let end = st.para_ranges()[st.caption_paras(tid)[0]].end;
    s.execute("text.select", &json!({"story": sid, "anchor": end})).unwrap();
    s.execute("text.insert", &json!({"text": "Cap\nBody"})).unwrap();

    // The caption paragraph with its return, so only the paragraph after it is left.
    let st = story(&s);
    let r = st.para_ranges()[st.caption_paras(tid)[0]].clone();
    s.execute("text.select", &json!({"story": sid, "anchor": r.start, "focus": r.end + 1})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();

    let st = story(&s);
    let ranges = st.para_ranges();
    let body = (0..st.paras.len()).find(|&i| &st.text[ranges[i].clone()] == "Body").expect("the paragraph after the caption stays");
    assert_eq!(st.paras[body].caption_of, None, "the paragraph after the caption does not become the caption");
    check(&s);
}

#[test]
fn typing_over_the_return_after_a_captioned_table_keeps_the_caption() {
    let setup = |seed: &str, paras: usize| {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "CaptionStyle"})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [36, 36, 480, 480], "content": "text", "text": "A\nBlink"})).unwrap();
        let sid = f["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 1})).unwrap();
        let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        s.execute(
            "table.options",
            &json!({"story": sid, "table": tid, "caption": {"paragraphs": paras, "position": "after", "style": "CaptionStyle"}}),
        )
        .unwrap();
        if !seed.is_empty() {
            let at = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().para_ranges()[2].start;
            s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
            s.execute("text.insert", &json!({"text": seed})).unwrap();
        }
        (s, sid, tid)
    };
    let story = |s: &Session, sid: u64| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let caption = |s: &mut Session, sid: u64, tid: u64| {
        s.execute("table.get", &json!({"story": sid, "table": tid, "cells": false})).unwrap()["caption"]["paragraphs"].clone()
    };

    // Issue #4780: selecting the return after the table anchor (5..6) and typing "X" keeps the
    // caption association, its paragraph style, hyperlinks, undo/redo, and native reopen.
    for seed in ["", "Café"] {
        let (mut s, sid, tid) = setup(seed, 1);
        if !seed.is_empty() {
            s.execute("text.select", &json!({"story": sid, "anchor": 6, "focus": 6 + seed.len()})).unwrap();
            s.execute("hyperlink.create", &json!({"url": "https://example.test/cap"})).unwrap();
            let blink = 6 + seed.len() + 1;
            s.execute("text.select", &json!({"story": sid, "anchor": blink, "focus": blink + 5})).unwrap();
            s.execute("hyperlink.create", &json!({"url": "https://example.test/blink"})).unwrap();
        }
        let before = story(&s, sid);
        assert_eq!(before.text.as_bytes()[5], b'\n');
        s.execute("text.select", &json!({"story": sid, "anchor": 5, "focus": 6})).unwrap();
        let inserted = s.execute("text.insert", &json!({"text": "X"})).unwrap();
        assert_eq!(inserted["pos"], 7);

        let after = story(&s, sid);
        assert_eq!(after.text, format!("A\n{}\nX{seed}\nBlink", doc::TABLE_ANCHOR));
        assert_eq!(caption(&mut s, sid, tid), json!([{"index": 2, "text": format!("X{seed}")}]));
        assert_eq!(after.paras[2].style, "CaptionStyle");
        if !seed.is_empty() {
            let link_texts: Vec<String> = s
                .doc()
                .unwrap()
                .doc
                .hyperlinks
                .iter()
                .filter_map(|h| match h.source {
                    doc::HyperlinkSource::Text { story: id, start, end } if id.0 == sid => Some(after.text[start..end].to_string()),
                    _ => None,
                })
                .collect();
            assert_eq!(link_texts, vec![seed.to_string(), "Blink".to_string()]);
        }
        check(&s);

        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(story(&s, sid), before);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(story(&s, sid), after);
        assert_eq!(caption(&mut s, sid, tid), json!([{"index": 2, "text": format!("X{seed}")}]));

        let reopened = crate::cmd::file_from(&crate::cmd::file_bytes(&s.doc().unwrap().doc).unwrap()).unwrap();
        reopened.check().unwrap();
        let rst = reopened.story(doc::StoryId(sid)).unwrap();
        assert_eq!(rst.caption_paras(tid), vec![2]);
        assert_eq!(rst.paras[2].style, "CaptionStyle");

        // Control: Find/Change on the same return also preserves the caption.
        let (mut fs, fsid, ftid) = setup(seed, 1);
        fs.execute("text.select", &json!({"story": fsid, "anchor": 5, "focus": 6})).unwrap();
        let changed = fs.execute("find.change", &json!({"scope": "selection", "find": "^p", "change": "X"})).unwrap();
        assert_eq!(changed["count"], 1);
        assert_eq!(caption(&mut fs, fsid, ftid), json!([{"index": 2, "text": format!("X{seed}")}]));
        check(&fs);
    }

    // Replacing the return after the table with a return keeps the caption and its style.
    let (mut s, sid, tid) = setup("Café", 1);
    s.execute("text.select", &json!({"story": sid, "anchor": 5, "focus": 6})).unwrap();
    let r = s.execute("text.insert", &json!({"text": "\n"})).unwrap();
    assert_eq!(r["pos"], 6);
    assert_eq!(caption(&mut s, sid, tid), json!([{"index": 2, "text": "Café"}]));
    assert_eq!(story(&s, sid).paras[2].style, "CaptionStyle");
    check(&s);

    // Extending the selection from the return into part of the caption keeps the caption.
    let (mut s, sid, tid) = setup("Café", 1);
    s.execute("text.select", &json!({"story": sid, "anchor": 5, "focus": 8})).unwrap();
    s.execute("text.insert", &json!({"text": "X"})).unwrap();
    assert_eq!(caption(&mut s, sid, tid), json!([{"index": 2, "text": "Xfé"}]));
    assert_eq!(story(&s, sid).paras[2].style, "CaptionStyle");
    check(&s);

    // Replacing the return and the entire single caption paragraph (including its own return) leaves
    // the following body paragraph uncaptioned.
    let (mut s, sid, tid) = setup("Café", 1);
    s.execute("text.select", &json!({"story": sid, "anchor": 5, "focus": 12})).unwrap();
    s.execute("text.insert", &json!({"text": "X"})).unwrap();
    assert_eq!(story(&s, sid).text, format!("A\n{}\nXBlink", doc::TABLE_ANCHOR));
    assert_eq!(caption(&mut s, sid, tid), json!([]));
    check(&s);

    // With two caption paragraphs, replacing the return and the first caption paragraph keeps the
    // surviving second caption paragraph as the table's caption.
    let (mut s, sid, tid) = setup("Cap1", 2);
    let second_at = story(&s, sid).para_ranges()[3].start;
    s.execute("text.select", &json!({"story": sid, "anchor": second_at})).unwrap();
    s.execute("text.insert", &json!({"text": "Cap2"})).unwrap();
    let end_first = story(&s, sid).para_ranges()[2].end + 1;
    s.execute("text.select", &json!({"story": sid, "anchor": 5, "focus": end_first})).unwrap();
    s.execute("text.insert", &json!({"text": "X"})).unwrap();
    assert_eq!(caption(&mut s, sid, tid), json!([{"index": 2, "text": "XCap2"}]));
    check(&s);
}

#[test]
fn typing_over_the_return_before_a_captioned_table_keeps_the_caption() {
    let setup = |seed: &str| {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "CaptionStyle"})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [36, 36, 480, 480], "content": "text", "text": "A\nBlink"})).unwrap();
        let sid = f["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 1})).unwrap();
        let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "before", "style": "CaptionStyle"}}))
            .unwrap();
        if !seed.is_empty() {
            let at = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().para_ranges()[1].start;
            s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
            s.execute("text.insert", &json!({"text": seed})).unwrap();
        }
        (s, sid, tid)
    };
    let story = |s: &Session, sid: u64| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let caption = |s: &mut Session, sid: u64, tid: u64| {
        s.execute("table.get", &json!({"story": sid, "table": tid, "cells": false})).unwrap()["caption"]["paragraphs"].clone()
    };

    for seed in ["", "Cap"] {
        let (mut s, sid, tid) = setup(seed);
        let before = story(&s, sid);
        let anchor = before.table_anchor(tid).unwrap();
        assert_eq!(before.text.as_bytes()[anchor - 1], b'\n');
        s.execute("text.select", &json!({"story": sid, "anchor": anchor - 1, "focus": anchor})).unwrap();
        let r = s.execute("text.insert", &json!({"text": "X"})).unwrap();
        assert_eq!(r["pos"], anchor);

        let after = story(&s, sid);
        assert_eq!(after.text, format!("A\n{seed}X\n{}\nBlink", doc::TABLE_ANCHOR));
        assert_eq!(caption(&mut s, sid, tid), json!([{"index": 1, "text": format!("{seed}X")}]));
        assert_eq!(after.paras[1].style, "CaptionStyle");
        check(&s);

        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(story(&s, sid), before);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(story(&s, sid), after);
    }

    // Replacing the return before the table with a return leaves the caption intact and puts the
    // caret right before the table anchor.
    let (mut s, sid, tid) = setup("Cap");
    let anchor = story(&s, sid).table_anchor(tid).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": anchor - 1, "focus": anchor})).unwrap();
    let r = s.execute("text.insert", &json!({"text": "\n"})).unwrap();
    assert_eq!(r["pos"], anchor);
    assert_eq!(caption(&mut s, sid, tid), json!([{"index": 1, "text": "Cap"}]));
    assert_eq!(story(&s, sid).paras[1].style, "CaptionStyle");
    check(&s);

    // Replacing the whole before-caption paragraph together with the return before the table keeps
    // the caption paragraph separated from the table anchor.
    let (mut s, sid, tid) = setup("Cap");
    let st = story(&s, sid);
    let cap_start = st.para_ranges()[1].start;
    let anchor = st.table_anchor(tid).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": cap_start, "focus": anchor})).unwrap();
    s.execute("text.insert", &json!({"text": "X"})).unwrap();
    assert_eq!(story(&s, sid).text, format!("A\nX\n{}\nBlink", doc::TABLE_ANCHOR));
    assert_eq!(caption(&mut s, sid, tid), json!([{"index": 1, "text": "X"}]));
    assert_eq!(story(&s, sid).paras[1].style, "CaptionStyle");
    check(&s);
}

#[test]
fn typing_over_a_table_return_with_track_changes_nested_and_adjacent_tables() {
    let story = |s: &Session, sid: u64| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let caption = |s: &mut Session, sid: u64, tid: u64| {
        s.execute("table.get", &json!({"story": sid, "table": tid, "cells": false})).unwrap()["caption"]["paragraphs"].clone()
    };

    // Track Changes: typing over the return after or before a captioned table inserts into the
    // caption without duplicating returns; accepting keeps it and rejecting restores the original.
    for (position, seed, accept_text) in [("after", "", "X"), ("after", "Cap", "XCap"), ("before", "Cap", "CapX")] {
        for accept in [true, false] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let f = s.execute("frame.create", &json!({"rect": [36, 36, 480, 480], "content": "text", "text": "A\nBlink"})).unwrap();
            let sid = f["story"].as_u64().unwrap();
            s.execute("text.select", &json!({"story": sid, "anchor": 1})).unwrap();
            let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
            s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": position}})).unwrap();
            if !seed.is_empty() {
                let ci = story(&s, sid).caption_paras(tid)[0];
                let at = story(&s, sid).para_ranges()[ci].start;
                s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
                s.execute("text.insert", &json!({"text": seed})).unwrap();
            }
            s.execute("changes.track", &json!({"on": true})).unwrap();
            let a = story(&s, sid).table_anchor(tid).unwrap();
            let (sel_start, sel_end) =
                if position == "after" { (a + doc::TABLE_ANCHOR.len_utf8(), a + doc::TABLE_ANCHOR.len_utf8() + 1) } else { (a - 1, a) };
            s.execute("text.select", &json!({"story": sid, "anchor": sel_start, "focus": sel_end})).unwrap();
            s.execute("text.insert", &json!({"text": "X"})).unwrap();
            assert_eq!(story(&s, sid).paras.len(), 4, "{position} {seed}: no extra return");
            s.execute(if accept { "changes.acceptAll" } else { "changes.rejectAll" }, &json!({})).unwrap();
            let want = if accept { accept_text } else { seed };
            let want_idx = if position == "after" { 2 } else { 1 };
            assert_eq!(caption(&mut s, sid, tid), json!([{"index": want_idx, "text": want}]), "{position} {seed} accept={accept}");
            check(&s);
        }
    }

    // Nested table with a caption inside a cell: replacing the return after the nested anchor
    // keeps its caption in the parent cell.
    let (mut s, sid, _) = session_with_frame();
    let outer = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": inner, "caption": {"paragraphs": 1, "position": "after"}})).unwrap();
    let cell = doc::CellAddr { table: outer, row: 0, col: 0 };
    let after_inner =
        s.doc().unwrap().doc.text_story(doc::StoryId(sid), Some(cell)).unwrap().table_anchor(inner).unwrap() + doc::TABLE_ANCHOR.len_utf8();
    s.doc_mut().unwrap().selection.text = Some(doc::TextSel {
        story: doc::StoryId(sid),
        anchor: after_inner,
        focus: after_inner + 1,
        frame: s.doc().unwrap().selection.text.and_then(|t| t.frame),
        cell: Some(cell),
    });
    s.execute("text.insert", &json!({"text": "X"})).unwrap();
    assert_eq!(caption(&mut s, sid, inner), json!([{"index": 1, "text": "X"}]));
    check(&s);

    // Two adjacent tables: typing over the return between them keeps both tables separated, and
    // replacing the first table with its trailing return leaves no extra blank paragraph.
    let make_adjacent = || {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let f = s.execute("frame.create", &json!({"rect": [36, 36, 480, 480], "content": "text", "text": "A\nBlink"})).unwrap();
        let sid = f["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 1})).unwrap();
        let t1 = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        let after1 = story(&s, sid).table_anchor(t1).unwrap() + doc::TABLE_ANCHOR.len_utf8() + 1;
        s.execute("text.select", &json!({"story": sid, "anchor": after1})).unwrap();
        let t2 = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        (s, sid, t1, t2)
    };
    let (mut s, sid, t1, _t2) = make_adjacent();
    let sep = story(&s, sid).table_anchor(t1).unwrap() + doc::TABLE_ANCHOR.len_utf8();
    s.execute("text.select", &json!({"story": sid, "anchor": sep, "focus": sep + 1})).unwrap();
    let r = s.execute("text.insert", &json!({"text": "X"})).unwrap();
    assert_eq!(r["pos"], sep + 2);
    assert_eq!(story(&s, sid).text, format!("A\n{}\nX\n{}\nBlink", doc::TABLE_ANCHOR, doc::TABLE_ANCHOR));
    check(&s);

    let (mut s, sid, t1, _t2) = make_adjacent();
    let sep = story(&s, sid).table_anchor(t1).unwrap() + doc::TABLE_ANCHOR.len_utf8();
    s.execute("text.select", &json!({"story": sid, "anchor": sep, "focus": sep + 1})).unwrap();
    s.execute("text.insert", &json!({"text": "\n"})).unwrap();
    assert_eq!(story(&s, sid).text, format!("A\n{}\n{}\nBlink", doc::TABLE_ANCHOR, doc::TABLE_ANCHOR));
    check(&s);

    let (mut s, sid, t1, _t2) = make_adjacent();
    let a1 = story(&s, sid).table_anchor(t1).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": a1, "focus": a1 + doc::TABLE_ANCHOR.len_utf8() + 1})).unwrap();
    s.execute("text.insert", &json!({"text": "X"})).unwrap();
    assert_eq!(story(&s, sid).text, format!("A\nX\n{}\nBlink", doc::TABLE_ANCHOR));
    check(&s);

    // Track Changes over adjacent tables: replacing `<T1>\n` or `A\n<T1>\n` keeps the insertion
    // in its own paragraph before `<T2>`, accepting cleanly without an extra blank paragraph.
    for (start_at_zero, want_accept) in [(false, format!("A\nX\n{}\nBlink", doc::TABLE_ANCHOR)), (true, format!("X\n{}\nBlink", doc::TABLE_ANCHOR))] {
        for accept in [true, false] {
            let (mut s, sid, t1, _t2) = make_adjacent();
            let before_text = story(&s, sid).text.clone();
            s.execute("changes.track", &json!({"on": true})).unwrap();
            let a1 = story(&s, sid).table_anchor(t1).unwrap();
            let start = if start_at_zero { 0 } else { a1 };
            let end = a1 + doc::TABLE_ANCHOR.len_utf8() + 1;
            s.execute("text.select", &json!({"story": sid, "anchor": start, "focus": end})).unwrap();
            s.execute("text.insert", &json!({"text": "X"})).unwrap();
            assert_eq!(story(&s, sid).text, format!("A\n{}\nX\n{}\nBlink", doc::TABLE_ANCHOR, doc::TABLE_ANCHOR));
            s.execute(if accept { "changes.acceptAll" } else { "changes.rejectAll" }, &json!({})).unwrap();
            assert_eq!(story(&s, sid).text, if accept { want_accept.as_str() } else { before_text.as_str() });
            check(&s);
        }
    }
}

#[test]
fn moving_a_caption_keeps_its_text_anchor_ids() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "after"}})).unwrap();
    s.edit(|d, _| {
        let st = d.story_mut(doc::StoryId(sid)).unwrap();
        let at = st.para_ranges()[st.caption_paras(tid)[0]].start;
        st.insert_anchor(at, "In the caption");
        // Made later, outside the caption, so it holds the higher id.
        st.insert_anchor(0, "In the intro");
        Ok(())
    })
    .unwrap();
    let ids = |s: &Session| {
        let mut ids: Vec<u64> = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().anchors.iter().map(|a| a.id).collect();
        ids.sort_unstable();
        ids
    };
    let before = ids(&s);
    assert_eq!(before.len(), 2);

    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"position": "before"}})).unwrap();
    assert_eq!(ids(&s), before, "references to the caption's anchor still resolve");
    check(&s);
}

#[test]
fn pasting_a_table_at_a_captioned_table_edge_keeps_the_caption() {
    let n = designcraft_doc::TABLE_ANCHOR.len_utf8();
    for position in ["before", "after"] {
        let (mut s, sid, _) = session_with_frame();
        let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
        s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": position}})).unwrap();
        let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
        let st = story(&s);
        let at = st.para_ranges()[st.caption_paras(tid)[0]].start;
        s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
        s.execute("text.insert", &json!({"text": "Cap"})).unwrap();

        // A copy of the table, pasted at the edge of the table's paragraph that the caption is on.
        let a = story(&s).table_anchor(tid).unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": a, "focus": a + n})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        let edge = if position == "before" { a } else { a + n };
        s.execute("text.select", &json!({"story": sid, "anchor": edge})).unwrap();
        s.execute("edit.paste", &json!({})).unwrap();

        let st = story(&s);
        assert_eq!(st.tables.len(), 2, "{position}: the copy was pasted");
        let ranges = st.para_ranges();
        let caption: Vec<&str> = st.caption_paras(tid).iter().map(|&i| &st.text[ranges[i].clone()]).collect();
        assert_eq!(caption, ["Cap"], "{position}: the caption stays next to its table");
        check(&s);
    }
}

#[test]
fn a_copy_that_starts_with_a_before_caption_keeps_it_in_a_new_text_frame() {
    let n = designcraft_doc::TABLE_ANCHOR.len_utf8();
    let (mut s, sid, _) = session_with_frame();
    // A table before it, so the captioned table's id is not the first one a new story gives out.
    s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
    let len = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().len();
    s.execute("text.select", &json!({"story": sid, "anchor": len})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "before"}})).unwrap();
    let story = |s: &Session, sid: u64| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let st = story(&s, sid);
    let at = st.para_ranges()[st.caption_paras(tid)[0]].start;
    s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
    s.execute("text.insert", &json!({"text": "Cap"})).unwrap();

    // Copy from the caption through the table, and paste with no insertion point: a new text frame.
    let st = story(&s, sid);
    let (start, a) = (st.para_ranges()[st.caption_paras(tid)[0]].start, st.table_anchor(tid).unwrap());
    s.execute("text.select", &json!({"story": sid, "anchor": start, "focus": a + n})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let plain = s.text_clipboard.as_ref().unwrap().1.clone();
    s.execute("edit.deselectAll", &json!({})).unwrap();
    let pasted = s.execute("edit.paste", &json!({"text": plain})).unwrap()["story"].as_u64().unwrap();

    let st = story(&s, pasted);
    let &copy = st.tables.keys().next().expect("the table was pasted");
    let ranges = st.para_ranges();
    let caption: Vec<&str> = st.caption_paras(copy).iter().map(|&i| &st.text[ranges[i].clone()]).collect();
    assert_eq!(caption, ["Cap"], "the pasted table keeps its caption: {:?}", st.paras.iter().map(|p| p.caption_of).collect::<Vec<_>>());
    check(&s);
}

#[test]
fn merging_cells_keeps_a_nested_table() {
    let (mut s, sid, _) = session_with_frame();
    let outer = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    // The caret is in cell (0, 0), so the owner of the merge has text of its own.
    s.execute("text.insert", &json!({"text": "A1"})).unwrap();
    caret_in_cell(&mut s, sid, outer, 0, 1);
    let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.merge", &json!({"story": sid, "table": outer, "row": 0, "cols": [0, 1]})).unwrap();
    check(&s);
    let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap();
    assert!(st.find_table(inner).is_some(), "the nested table survives the merge");
    assert_eq!(st.table_parent(inner), Some(Some(doc::CellAddr { table: outer, row: 0, col: 0 })));
    let back = crate::cmd::file_from(&crate::cmd::file_bytes(&s.doc().unwrap().doc).unwrap()).unwrap();
    back.check().unwrap();
}

#[test]
fn rows_and_cells_copied_in_a_nested_table_paste_into_that_table() {
    let (mut s, sid, _) = session_with_frame();
    let outer = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    // The caret is in the outer table's first cell, so the second table goes into that cell.
    let inner = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Copied"})).unwrap();
    let table = |s: &Session, id: u64| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().find_table(id).unwrap().clone();
    let (outer_before, inner_before) = (table(&s, outer), table(&s, inner));

    s.execute("table.selectRow", &json!({"table": inner, "row": 0})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("table.pasteAfter", &json!({})).unwrap();
    check(&s);
    assert!(table(&s, inner).nrows() > inner_before.nrows(), "the nested table gained rows");
    assert_eq!(table(&s, outer).nrows(), outer_before.nrows(), "the outer table did not");

    // One cell copied and pasted over another cell of the nested table.
    s.execute("table.select", &json!({"table": inner, "row": 0, "col": 0, "what": "cell"})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let t = table(&s, inner);
    let (last_row, last_col) = (t.nrows() - 1, t.ncols() - 1);
    assert!(!t.cell(last_row, last_col).unwrap().text.text.contains("Copied"));
    s.execute("table.select", &json!({"table": inner, "row": last_row, "col": last_col, "what": "cell"})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    check(&s);
    assert!(table(&s, inner).cell(last_row, last_col).unwrap().text.text.contains("Copied"), "the cell took the copied text");
    assert_eq!(table(&s, outer).nrows(), outer_before.nrows());
}

#[test]
fn a_caret_at_the_end_of_a_caption_that_ends_the_story_moves_with_it() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "after"}})).unwrap();
    let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let st = story(&s);
    let at = st.para_ranges()[st.caption_paras(tid)[0]].start;
    s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
    s.execute("text.insert", &json!({"text": "X"})).unwrap();
    // Nothing after the caption, so it ends the story.
    let st = story(&s);
    let end = st.para_ranges()[st.caption_paras(tid)[0]].end;
    if end < st.len() {
        s.execute("text.select", &json!({"story": sid, "anchor": end, "focus": st.len()})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
    }
    let len = story(&s).len();
    assert_eq!(story(&s).para_ranges()[story(&s).caption_paras(tid)[0]].end, len, "the caption ends the story");
    s.execute("text.select", &json!({"story": sid, "anchor": len})).unwrap();

    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"position": "before"}})).unwrap();
    let st = story(&s);
    let cap = st.para_ranges()[st.caption_paras(tid)[0]].clone();
    assert_eq!(&st.text[cap.clone()], "X");
    let caret = s.doc().unwrap().selection.text.unwrap();
    assert_eq!((caret.anchor, caret.focus), (cap.end, cap.end), "the caret stays at the end of the caption's text");
    check(&s);
}

#[test]
fn moving_a_before_caption_of_a_table_that_ends_the_story_keeps_text_ranges_inside_it() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    // Nothing after the table's paragraph, so the table ends the story.
    let st = story(&s);
    let a = st.paras.iter().position(|p| p.table == Some(tid)).unwrap();
    let end = st.para_ranges()[a].end;
    if end < st.len() {
        s.execute("text.select", &json!({"story": sid, "anchor": end, "focus": st.len()})).unwrap();
        s.execute("text.delete", &json!({})).unwrap();
    }
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "before"}})).unwrap();
    let at = story(&s).para_ranges()[story(&s).caption_paras(tid)[0]].start;
    s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
    s.execute("text.insert", &json!({"text": "Cap"})).unwrap();
    let st = story(&s);
    let cap = st.para_ranges()[st.caption_paras(tid)[0]].clone();
    let anchor = st.para_ranges()[st.paras.iter().position(|p| p.table == Some(tid)).unwrap()].clone();
    assert_eq!(anchor.end, st.len(), "the table ends the story");
    // One link on the caption's text, one that ends at the anchor paragraph's start.
    for (from, to, url) in [(cap.start, cap.end, "https://example.org/cap"), (cap.start + 1, anchor.start, "https://example.org/edge")] {
        s.execute("text.select", &json!({"story": sid, "anchor": from, "focus": to})).unwrap();
        s.execute("hyperlink.create", &json!({"url": url})).unwrap();
    }

    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"position": "after"}})).unwrap();
    let st = story(&s);
    let cap = st.para_ranges()[st.caption_paras(tid)[0]].clone();
    assert_eq!(&st.text[cap.clone()], "Cap", "the caption's text moves with it");
    let links: Vec<(usize, usize)> = s
        .doc()
        .unwrap()
        .doc
        .hyperlinks
        .iter()
        .filter_map(|h| match h.source {
            doc::HyperlinkSource::Text { start, end, .. } => Some((start, end)),
            _ => None,
        })
        .collect();
    assert_eq!(links.len(), 2, "both links stay");
    for &(start, end) in &links {
        assert!(start <= end && end <= st.len(), "link {start}..{end} lies within the story of {} bytes", st.len());
    }
    assert!(
        links.iter().any(|&(start, end)| start <= cap.start && end >= cap.end),
        "a link still covers the caption's text: {links:?}, caption {cap:?}"
    );
    check(&s);
}

#[test]
fn a_moved_caption_keeps_the_ids_of_its_footnotes() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "before"}})).unwrap();
    let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let st = story(&s);
    let at = st.para_ranges()[st.caption_paras(tid)[0]].start;
    s.execute("text.select", &json!({"story": sid, "anchor": at})).unwrap();
    s.execute("footnote.insert", &json!({"text": "Held"})).unwrap();
    // A later footnote outside the caption, so a new id differs from the moved one.
    s.execute("text.select", &json!({"story": sid, "anchor": 0})).unwrap();
    s.execute("footnote.insert", &json!({"text": "Other"})).unwrap();
    let held = |s: &Session| story(s).notes.iter().find(|n| n.text.text.contains("Held")).map(|n| n.id);
    let before = held(&s);
    assert!(before.is_some());

    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"position": "after"}})).unwrap();
    assert_eq!(story(&s).caption_paras(tid).len(), 1, "the caption moved");
    assert_eq!(held(&s), before, "a selection on the footnote still finds it");
    check(&s);
}

#[test]
fn a_moved_caption_holding_the_only_footnotes_keeps_all_their_ids() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "before"}})).unwrap();
    let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    // A footnote outside the caption takes the lowest id, then goes, so the caption's two
    // footnotes hold the story's only ids and they don't start at the lowest.
    s.execute("text.select", &json!({"story": sid, "anchor": 0})).unwrap();
    s.execute("footnote.insert", &json!({"text": "Gone"})).unwrap();
    let st = story(&s);
    let at = st.para_ranges()[st.caption_paras(tid)[0]].start;
    let mark = doc::FOOTNOTE_REF.len_utf8();
    for (k, text) in ["First", "Second"].into_iter().enumerate() {
        s.execute("text.select", &json!({"story": sid, "anchor": at + k * mark})).unwrap();
        s.execute("footnote.insert", &json!({"text": text})).unwrap();
    }
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": mark})).unwrap();
    s.execute("text.delete", &json!({})).unwrap();
    let ids = |s: &Session| story(s).notes.iter().map(|n| (n.text.text.clone(), n.id)).collect::<Vec<_>>();
    let before = ids(&s);
    assert_eq!(before.iter().map(|n| n.0.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
    assert!(before.iter().all(|n| n.1 > 1), "the caption's footnotes don't hold the lowest id");

    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"position": "after"}})).unwrap();
    assert_eq!(story(&s).caption_paras(tid).len(), 1, "the caption moved");
    assert_eq!(ids(&s), before, "each footnote keeps its id");
    check(&s);
}

/// A frame whose story holds an `outer` table with an `inner` table nested in its first cell.
fn nested_tables(outer: (usize, usize), inner: (usize, usize)) -> (Session, u64, u64, u64) {
    let (mut s, sid, _) = session_with_frame();
    let o = s.execute("table.insert", &json!({"rows": outer.0, "cols": outer.1})).unwrap()["table"].as_u64().unwrap();
    // The caret is in the outer table's first cell, so the second table goes into that cell.
    let i = s.execute("table.insert", &json!({"rows": inner.0, "cols": inner.1})).unwrap()["table"].as_u64().unwrap();
    assert_eq!(s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().table_parent(i).flatten().map(|c| c.table), Some(o));
    (s, sid, o, i)
}

fn nested_table(s: &Session, sid: u64, id: u64) -> doc::Table {
    s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().find_table(id).unwrap().clone()
}

#[test]
fn a_row_inserted_in_a_nested_table_goes_into_that_table() {
    let (mut s, sid, outer, inner) = nested_tables((2, 2), (2, 2));
    let (outer_rows, inner_rows) = (nested_table(&s, sid, outer).nrows(), nested_table(&s, sid, inner).nrows());
    s.execute("table.insertRow", &json!({"table": inner, "row": 0, "where": "below"})).unwrap();
    check(&s);
    assert!(nested_table(&s, sid, inner).nrows() > inner_rows, "the nested table gained a row");
    assert_eq!(nested_table(&s, sid, outer).nrows(), outer_rows, "the outer table did not");
}

#[test]
fn cell_options_of_a_nested_cell_read_and_write_that_cell() {
    let (mut s, sid, outer, inner) = nested_tables((2, 2), (2, 2));
    let outer_fill = nested_table(&s, sid, outer).cell(1, 1).unwrap().fill.clone();
    s.execute("table.setCell", &json!({"table": inner, "row": 1, "col": 1, "fill": "[Black]"})).unwrap();
    let got = s.execute("table.getCellOptions", &json!({"table": inner, "rows": [1, 1], "cols": [1, 1]})).unwrap();
    assert_eq!(got["fill"], "[Black]", "the nested cell reports the fill it took");
    assert_ne!(nested_table(&s, sid, inner).cell(1, 1).unwrap().fill, outer_fill, "the nested cell changed");
    assert_eq!(nested_table(&s, sid, outer).cell(1, 1).unwrap().fill, outer_fill, "the outer cell did not");
}

#[test]
fn table_options_and_a_caption_apply_to_a_nested_table_in_its_cell() {
    let (mut s, sid, outer, inner) = nested_tables((2, 2), (3, 2));
    s.execute("table.options", &json!({"table": inner, "headerRows": 1, "caption": {"paragraphs": 1}})).unwrap();
    check(&s);
    assert!(nested_table(&s, sid, inner).header_rows() > 0, "the nested table took a header row");
    assert_eq!(nested_table(&s, sid, outer).header_rows(), 0, "the outer table did not");
    let story = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    assert_eq!(story.table_host(inner).unwrap().caption_paras(inner).len(), 1, "the caption is in the parent cell's text");
    assert!(story.caption_paras(outer).is_empty(), "the outer table has no caption");
    let got = s.execute("table.get", &json!({"table": inner, "cells": false})).unwrap();
    assert_eq!(got["caption"]["paragraphs"].as_array().map(Vec::len), Some(1));
}

#[test]
fn a_table_style_from_a_nested_table_takes_its_options_and_applies_to_it() {
    let (mut s, sid, outer, inner) = nested_tables((2, 2), (2, 2));
    s.execute("table.options", &json!({"table": outer, "spaceBefore": 20})).unwrap();
    let outer_style = nested_table(&s, sid, outer).style.clone();
    s.execute("table.select", &json!({"table": inner, "row": 0, "col": 0, "what": "cell"})).unwrap();
    let name = s.execute("style.table.create", &json!({"name": "From Nested", "fromSelection": true})).unwrap()["name"].as_str().unwrap().to_string();
    let space = s.doc().unwrap().doc.styles.table.iter().find(|t| t.name == name).unwrap().space_before;
    assert_eq!(space, Some(nested_table(&s, sid, inner).options.space_before), "the style follows the nested table");
    assert_ne!(space, Some(nested_table(&s, sid, outer).options.space_before), "not the outer one");
    s.execute("style.table.apply", &json!({"table": inner, "name": name})).unwrap();
    check(&s);
    assert_eq!(nested_table(&s, sid, inner).style, name, "the nested table took the style");
    assert_eq!(nested_table(&s, sid, outer).style, outer_style, "the outer table did not");
}

#[test]
fn sorting_a_nested_table_sorts_its_rows_only() {
    let (mut s, sid, outer, inner) = nested_tables((3, 1), (3, 1));
    for (r, text) in ["z", "y"].into_iter().enumerate() {
        s.execute("table.setCell", &json!({"table": outer, "row": r + 1, "col": 0, "text": text})).unwrap();
    }
    for (r, text) in ["c", "a", "b"].into_iter().enumerate() {
        s.execute("table.setCell", &json!({"table": inner, "row": r, "col": 0, "text": text})).unwrap();
    }
    s.execute("table.sortRows", &json!({"table": inner, "column": 0})).unwrap();
    check(&s);
    let column = |t: &doc::Table| (0..t.nrows()).map(|r| t.cell(r, 0).unwrap().text.text.clone()).collect::<Vec<_>>();
    let inner_texts = column(&nested_table(&s, sid, inner));
    assert!(inner_texts.windows(2).all(|w| w[0] <= w[1]), "the nested rows are in order: {inner_texts:?}");
    let outer_texts = column(&nested_table(&s, sid, outer));
    assert_eq!(outer_texts[1..], ["z", "y"], "the outer rows kept their order");
}

#[test]
fn a_return_at_a_captions_outer_end_types_past_it() {
    // The table alone in its story, so the caption is the
    // story's last (after) or first (before) paragraph.
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let sid = s.execute("frame.create", &json!({"rect": [72, 72, 432, 400], "content": "text"})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2, "headerRows": 0})).unwrap()["table"].as_u64().unwrap();
    let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let caption = |s: &Session| story(s).caption_paras(tid);
    let dump = |s: &Session| {
        let st = story(s);
        st.para_ranges()
            .iter()
            .zip(&st.paras)
            .map(|(r, p)| format!("{:?} table={:?} caption_of={:?}", &st.text[r.clone()], p.table, p.caption_of))
            .collect::<Vec<_>>()
    };
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "after"}})).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("text.move", &json!({"dir": "storyEnd"})).unwrap();
    s.execute("text.insert", &json!({"text": "Table caption"})).unwrap();
    assert_eq!(caption(&s).len(), 1, "{:?}", dump(&s));

    // After: the outer end is the end of the caption's last paragraph.
    let end = story(&s).para_ranges()[caption(&s)[0]].end;
    s.execute("text.select", &json!({"story": sid, "anchor": end, "focus": end})).unwrap();
    s.execute("text.insert", &json!({"text": "\n"})).unwrap();
    assert_eq!(caption(&s).len(), 1, "{:?}", dump(&s));

    // Before: the outer end is the start of the caption's first paragraph.
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"position": "before"}})).unwrap();
    let start = story(&s).para_ranges()[caption(&s)[0]].start;
    s.execute("text.select", &json!({"story": sid, "anchor": start, "focus": start})).unwrap();
    s.execute("text.insert", &json!({"text": "\n"})).unwrap();
    assert_eq!(caption(&s).len(), 1, "{:?}", dump(&s));
    check(&s);
}

#[test]
fn table_layout_places_a_nested_table_inside_its_container_cell() {
    let (mut s, sid, outer, inner) = nested_tables((2, 2), (2, 2));
    let rect = |v: &Value| -> Vec<f64> { v["rect"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect() };
    let outer_out = s.execute("table.layout", &json!({"story": sid, "table": outer})).unwrap();
    let host = outer_out["cells"].as_array().unwrap().iter().find(|c| c["row"] == 0 && c["col"] == 0).map(rect).unwrap();
    let out = s.execute("table.layout", &json!({"story": sid, "table": inner})).unwrap();
    let cells = out["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 4, "every nested cell is placed: {out}");
    let e = 0.01;
    for c in cells.iter().map(rect) {
        assert!(c[2] > 0.0 && c[3] > 0.0);
        assert!(
            c[0] >= host[0] - e && c[1] >= host[1] - e && c[0] + c[2] <= host[0] + host[2] + e && c[1] + c[3] <= host[1] + host[3] + e,
            "nested cell {c:?} inside its container cell {host:?}"
        );
    }
}

#[test]
fn table_layout_reports_a_nested_table_in_a_repeated_header_as_repeated() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    let id = |v: Value| v["id"].as_u64().unwrap();
    let f1 = id(s.execute("frame.create", &json!({"rect": [72, 72, 320, 220], "content": "text", "text": ""})).unwrap());
    let f2 = id(s.execute("frame.create", &json!({"rect": [72, 320, 320, 700], "content": "text", "text": ""})).unwrap());
    let sid = s.execute("text.thread", &json!({"from": f1, "to": f2})).unwrap()["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    s.execute("table.insert", &json!({"rows": 16, "cols": 2, "headerRows": 1})).unwrap()["table"].as_u64().unwrap();
    // The caret is in the header row's first cell, so the second table goes into that cell.
    let inner = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let out = s.execute("table.layout", &json!({"story": sid, "table": inner})).unwrap();
    let cells = out["cells"].as_array().unwrap();
    let second: Vec<_> = cells.iter().filter(|c| c["frame"] == f2).collect();
    assert!(!second.is_empty(), "the outer header repeats in the second frame, with its nested table: {out}");
    assert!(second.iter().all(|c| c["repeated"] == true), "the nested table's copy in a repeated header is a repeat: {out}");
    assert!(cells.iter().filter(|c| c["frame"] == f1).all(|c| c["repeated"] == false), "the first copy is not");
    assert!(out["rows"].as_array().unwrap().iter().filter(|r| r["frame"] == f2).all(|r| r["repeated"] == true));
}

/// Every table in `st`'s tree, with whether its caption paragraphs are linked to it.
fn tables_in_tree(st: &doc::Story) -> Vec<(u64, bool)> {
    let mut out = Vec::new();
    for (id, t) in &st.tables {
        out.push((*id, !st.caption_paras(*id).is_empty()));
        for c in &t.cells {
            out.extend(tables_in_tree(&c.text));
        }
    }
    out
}

#[test]
fn pasted_rows_and_cells_give_their_nested_tables_ids_and_captions_of_their_own() {
    let (mut s, sid, outer, inner) = nested_tables((3, 2), (1, 1));
    s.execute("table.options", &json!({"story": sid, "table": inner, "caption": {"paragraphs": 1}})).unwrap();
    s.execute("table.selectRow", &json!({"table": outer, "row": 0})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("table.pasteAfter", &json!({})).unwrap();
    s.execute("table.select", &json!({"table": outer, "row": 0, "col": 0, "what": "cell"})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("table.select", &json!({"table": outer, "row": 3, "col": 1, "what": "cell"})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    check(&s);
    let tables = tables_in_tree(s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap());
    let mut ids: Vec<u64> = tables.iter().map(|(id, _)| *id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), tables.len(), "every table in the tree has an id of its own: {tables:?}");
    let captioned = tables.iter().filter(|(_, c)| *c).count();
    assert_eq!(captioned, 3, "the nested table and both pasted copies keep their captions: {tables:?}");
}

#[test]
fn a_gradient_on_nested_cells_fills_those_cells() {
    let (mut s, sid, outer, inner) = nested_tables((2, 2), (2, 2));
    let outer_fill = nested_table(&s, sid, outer).cell(0, 0).unwrap().fill.clone();
    s.execute("table.select", &json!({"table": inner, "rows": [0, 1], "cols": [0, 0]})).unwrap();
    s.execute("object.gradient", &json!({"cells": true, "angle": 90})).unwrap();
    check(&s);
    let swatches = s.doc().unwrap().doc.swatches.clone();
    let fill = nested_table(&s, sid, inner).cell(1, 0).unwrap().fill.clone();
    assert!(designcraft_color::swatch::resolve_gradient(&swatches, &fill).is_some(), "the nested cell took a gradient: {fill}");
    assert_eq!(nested_table(&s, sid, outer).cell(0, 0).unwrap().fill, outer_fill, "the container cell did not");
}

#[test]
fn frame_relative_jumps_work_in_a_nested_table() {
    let (mut s, _, _, inner) = nested_tables((1, 1), (3, 2));
    // The caret is in the nested table's first cell.
    let last = s.execute("table.moveToCell", &json!({"to": "lastRowInFrame"})).unwrap();
    assert_eq!(last["row"].as_u64(), Some(2), "the nested table's last row: {last}");
    assert_eq!(s.doc().unwrap().selection.text.and_then(|t| t.cell).map(|c| c.table), Some(inner), "the caret stays in the nested table");
    let first = s.execute("table.moveToCell", &json!({"to": "firstRowInFrame"})).unwrap();
    assert_eq!(first["row"].as_u64(), Some(0));
}

#[test]
fn rows_and_cells_holding_a_table_do_not_paste_past_the_nesting_limit() {
    let (mut s, sid, _) = session_with_frame();
    // Each table goes into the first cell of the one before it, the caret's cell.
    let chain: Vec<u64> =
        (0..doc::MAX_TABLE_NESTING).map(|_| s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap()).collect();
    let (holder, deepest) = (chain[chain.len() - 2], chain[chain.len() - 1]);
    let depth = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().table_tree_depth();
    assert_eq!(depth(&s), doc::MAX_TABLE_NESTING);

    s.execute("table.selectRow", &json!({"table": holder, "row": 0})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("table.selectRow", &json!({"table": deepest, "row": 0})).unwrap();
    assert!(s.execute("table.pasteAfter", &json!({})).is_err(), "a row holding a table is refused in the deepest table");

    s.execute("table.select", &json!({"table": holder, "row": 0, "col": 0, "what": "cell"})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("table.select", &json!({"table": deepest, "row": 1, "col": 1, "what": "cell"})).unwrap();
    assert!(s.execute("edit.paste", &json!({})).is_err(), "a cell holding a table is refused in the deepest table");
    check(&s);
    assert_eq!(depth(&s), doc::MAX_TABLE_NESTING, "nothing was pasted");
}

#[test]
fn a_table_pasted_on_a_path_brings_the_text_of_the_tables_nested_in_it() {
    let (mut s, sid, outer, inner) = nested_tables((1, 2), (1, 1));
    s.edit(|d, _| {
        let st = d.story_mut(doc::StoryId(sid)).unwrap();
        st.find_table_mut(inner).unwrap().cell_mut(0, 0).unwrap().text.insert(0, "Inner");
        st.find_table_mut(outer).unwrap().cell_mut(0, 1).unwrap().text.insert(0, "Outer");
        Ok(())
    })
    .unwrap();
    let a = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().table_anchor(outer).unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": a, "focus": a + designcraft_doc::TABLE_ANCHOR.len_utf8()})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    let line = s.execute("line.create", &json!({"a": [100, 600], "b": [400, 600]})).unwrap()["id"].as_u64().unwrap();
    let path = doc::StoryId(s.execute("type.onPath", &json!({"id": line, "text": "On the line"})).unwrap()["story"].as_u64().unwrap());
    s.execute("edit.paste", &json!({})).unwrap();
    check(&s);
    let st = s.doc().unwrap().doc.story(path).unwrap();
    assert!(st.tables.is_empty() && !st.text.contains(designcraft_doc::TABLE_ANCHOR), "{:?}", st.text);
    assert!(st.text.contains("Inner") && st.text.contains("Outer"), "{:?}", st.text);
}

#[test]
fn text_on_a_path_threads_into_a_frame_whose_table_stays_in_that_frame() {
    let (mut s, _, fid) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    let line = s.execute("line.create", &json!({"a": [100, 600], "b": [400, 600]})).unwrap()["id"].as_u64().unwrap();
    s.execute("type.onPath", &json!({"id": line, "text": "On the line"})).unwrap();
    let sid = s.execute("text.thread", &json!({"from": line, "to": fid})).unwrap()["story"].as_u64().unwrap();
    check(&s);
    let d = &s.doc().unwrap().doc;
    assert_eq!(d.story(doc::StoryId(sid)).unwrap().frames, [doc::ItemId(line), doc::ItemId(fid)]);
    let cs = designcraft_compose::compose_story(d, doc::StoryId(sid), &Default::default());
    assert!(!cs.is_overset());
    let with_table: Vec<usize> = cs.frames.iter().enumerate().filter(|(_, f)| !f.tables.is_empty()).map(|(i, _)| i).collect();
    assert_eq!(with_table, [1], "the table is set in the frame, not on the path");
}

#[test]
fn a_frame_pasted_at_a_cell_caret_is_anchored_in_that_cell() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [400, 36, 460, 156]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [frame]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    caret_in_cell(&mut s, sid, tid, 1, 0);
    s.execute("edit.paste", &json!({})).unwrap();
    check(&s);
    let list = s.execute("anchored.list", &json!({"story": sid})).unwrap();
    let objects = list.as_array().unwrap();
    assert_eq!(objects.len(), 1);
    assert_eq!((objects[0]["table"].as_u64(), objects[0]["row"].as_u64(), objects[0]["col"].as_u64()), (Some(tid), Some(1), Some(0)));
    let height = objects[0]["size"][1].as_f64().unwrap();
    // The row grows to the object's height.
    let st = s.doc().unwrap();
    let cs = s.cache.get(&st.doc, doc::StoryId(sid), None);
    let tf = &cs.frames[0].tables[0];
    assert!(tf.cell(1, 0).unwrap().rect.height() >= height);
    // The caret follows the objects, in the same cell.
    let caret = st.selection.text.unwrap();
    assert_eq!(caret.cell, Some(doc::CellAddr { table: tid, row: 1, col: 0 }));
    assert!(caret.focus > 0);
}

#[test]
fn a_frame_pasted_into_a_selected_cell_leaves_a_caret() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let frame = s.execute("frame.create", &json!({"rect": [400, 36, 460, 156]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [frame]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("table.select", &json!({"story": sid, "table": tid, "row": 1, "col": 0})).unwrap();
    assert!(s.doc().unwrap().selection.cells.is_some());
    s.execute("edit.paste", &json!({})).unwrap();
    // A cell selection left behind would make the next Delete clear the whole cell.
    let sel = &s.doc().unwrap().selection;
    assert!(sel.cells.is_none());
    assert_eq!(sel.text.unwrap().cell, Some(doc::CellAddr { table: tid, row: 1, col: 0 }));
}

#[test]
fn an_object_in_a_cell_of_an_anchored_frame_in_a_locked_frame_is_left_alone() {
    let (mut s, outer, frame) = session_with_frame();
    // A text frame holding a table, with an object anchored in a cell, anchored in turn in the outer story.
    let r = s.execute("frame.create", &json!({"rect": [400, 200, 560, 400], "content": "text", "text": ""})).unwrap();
    let (inner_frame, inner) = (r["id"].as_u64().unwrap(), r["story"].as_u64().unwrap());
    s.execute("text.select", &json!({"story": inner, "anchor": 0})).unwrap();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    paste_frame_in_cell(&mut s, inner, tid, 0, 0);
    s.execute("anchored.insert", &json!({"ids": [inner_frame], "story": outer, "pos": 0})).unwrap();
    let object = json!({"story": inner, "index": 0, "table": tid, "row": 0, "col": 0});
    s.execute("anchored.select", &object).unwrap();
    s.edit(|d, _| {
        d.item_mut(doc::ItemId(frame)).unwrap().locked = true;
        Ok(Value::Null)
    })
    .unwrap();
    assert!(s.execute("anchored.select", &object).is_err());
}

/// Paste a copied frame at the start of cell `(row, col)` of table `tid` in story `sid`, as an
/// anchored object.
fn paste_frame_in_cell(s: &mut Session, sid: u64, tid: u64, row: usize, col: usize) {
    let frame = s.execute("frame.create", &json!({"rect": [400, 36, 460, 156]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [frame]})).unwrap();
    s.execute("edit.copy", &json!({})).unwrap();
    caret_in_cell(s, sid, tid, row, col);
    s.execute("edit.paste", &json!({})).unwrap();
}

/// Each anchored object `anchored.list` lists in story `sid`: its cell (`None` in the story's own
/// text) and its item id.
fn anchored_items(s: &mut Session, sid: u64) -> Vec<(Option<doc::CellAddr>, u64)> {
    let list = s.execute("anchored.list", &json!({"story": sid})).unwrap();
    let d = &s.doc().unwrap().doc;
    list.as_array()
        .unwrap()
        .iter()
        .map(|o| {
            let cell = o["table"].as_u64().map(|table| doc::CellAddr {
                table,
                row: o["row"].as_u64().unwrap() as usize,
                col: o["col"].as_u64().unwrap() as usize,
            });
            let st = d.text_story(doc::StoryId(sid), cell).unwrap();
            (cell, st.objects[o["index"].as_u64().unwrap() as usize].item.id.0)
        })
        .collect()
}

#[test]
fn merging_cells_keeps_their_anchored_objects() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    // The caret is in cell (0, 0), so the owner of the merge has text of its own.
    s.execute("text.insert", &json!({"text": "A1"})).unwrap();
    paste_frame_in_cell(&mut s, sid, tid, 0, 1);
    let before = anchored_items(&mut s, sid);
    assert_eq!(before.len(), 1);
    s.execute("table.merge", &json!({"story": sid, "table": tid, "row": 0, "cols": [0, 1]})).unwrap();
    check(&s);
    let after = anchored_items(&mut s, sid);
    assert_eq!(after.len(), 1, "the merged-away cell's object is still listed");
    assert_eq!(after[0].0, Some(doc::CellAddr { table: tid, row: 0, col: 0 }), "in the merged cell");
    assert_eq!(after[0].1, before[0].1, "as the same item");
}

#[test]
fn converting_a_table_to_text_keeps_its_anchored_objects() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "A1"})).unwrap();
    paste_frame_in_cell(&mut s, sid, tid, 0, 1);
    let before = anchored_items(&mut s, sid);
    assert_eq!(before.len(), 1);
    s.execute("table.convertToText", &json!({"table": tid})).unwrap();
    check(&s);
    let after = anchored_items(&mut s, sid);
    assert_eq!(after.len(), 1, "the cell's object is still listed");
    assert_eq!(after[0].0, None, "in the story's own text");
    assert_eq!(after[0].1, before[0].1, "as the same item");
}

/// An image whose caption is an object anchored in a table caption keeps that caption when the
/// table caption moves to the other side of the table.
#[test]
fn an_image_keeps_its_caption_object_when_the_table_caption_moves() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"paragraphs": 1, "position": "after"}})).unwrap();
    let (image, caption) = s
        .edit(|d, _| {
            let lid = d.default_layer();
            // The caption: an anchored text frame in the table caption's paragraph.
            let rect = designcraft_geom::Rect::new(0.0, 0.0, 60.0, 20.0);
            let (caption, _) = d.add_text_frame(doc::SpreadRef::Doc(0), rect, lid, "Figure", doc::ParaFormat::default())?;
            let cap = d.item(caption).cloned().ok_or(doc::DocError::Invalid("no caption frame".into()))?;
            if let Some(sp) = d.spread_mut(doc::SpreadRef::Doc(0)) {
                sp.items.retain(|i| i.id != caption);
            }
            // The image, anchored before the table, captioned by that frame.
            let image = doc::ItemId(d.alloc());
            let mut img = doc::Item::new(image, lid, doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(rect));
            img.content = doc::Content::Graphic(crate::cmd::table::cell_graphic(
                doc::AssetId(999),
                (60.0, 20.0),
                designcraft_geom::Affine::IDENTITY,
                doc::Fitting::FitProportionally,
            ));
            let st = d.story_mut(doc::StoryId(sid)).ok_or(doc::DocError::NoStory(doc::StoryId(sid)))?;
            let at = st.para_ranges()[st.caption_paras(tid)[0]].start;
            st.insert_object(at, doc::AnchoredObject { item: cap, position: Default::default(), caption_id: None });
            st.insert_object(0, doc::AnchoredObject { item: img, position: Default::default(), caption_id: Some(caption) });
            Ok((image, caption))
        })
        .unwrap();
    check(&s);
    s.execute("table.options", &json!({"story": sid, "table": tid, "caption": {"position": "before"}})).unwrap();
    check(&s);
    let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    let img = st.objects.iter().find(|o| o.item.id == image).expect("the image is still anchored");
    assert_eq!(img.caption_id, Some(caption), "the image keeps its caption object");
}

/// A story that runs along a path and through a frame takes a table wherever the caret is, and
/// keeps it through IDML; only a story with no frame but paths turns tables into text.
#[test]
fn a_story_on_a_path_and_in_a_frame_takes_tables() {
    for path_first in [true, false] {
        let (mut s, _, _) = session_with_frame();
        let table = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
        let (source, id) = (table["story"].as_u64().unwrap(), table["table"].as_u64().unwrap());
        let a = s.doc().unwrap().doc.story(doc::StoryId(source)).unwrap().table_anchor(id).unwrap();
        // The path is longer than the frame is wide.
        let line = s.execute("line.create", &json!({"a": [36, 700], "b": [536, 700]})).unwrap()["id"].as_u64().unwrap();
        s.execute("type.onPath", &json!({"id": line, "text": "On"})).unwrap();
        let frame = s.execute("frame.create", &json!({"rect": [360, 36, 560, 400], "content": "text"})).unwrap()["id"].as_u64().unwrap();
        s.execute("text.insert", &json!({"text": "In"})).unwrap();
        let (from, to) = if path_first { (line, frame) } else { (frame, line) };
        let sid = s.execute("text.thread", &json!({"from": from, "to": to})).unwrap()["story"].as_u64().unwrap();
        let story = |s: &Session| s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();

        s.execute("text.select", &json!({"story": source, "anchor": a, "focus": a + designcraft_doc::TABLE_ANCHOR.len_utf8()})).unwrap();
        s.execute("edit.copy", &json!({})).unwrap();
        s.edit(|_, sel| {
            *sel = crate::Selection::text(designcraft_doc::TextSel {
                frame: Some(doc::ItemId(line)),
                ..designcraft_doc::TextSel::caret(doc::StoryId(sid), 1)
            });
            Ok(())
        })
        .unwrap();
        let caret = s.doc().unwrap().selection.clone();
        let pasted = s.execute("edit.paste", &json!({})).unwrap();
        assert!(pasted["warnings"].as_array().is_none_or(Vec::is_empty), "{pasted}");
        s.edit(|_, sel| {
            *sel = caret;
            Ok(())
        })
        .unwrap();
        let made = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
        check(&s);
        let st = story(&s);
        assert_eq!(st.tables.len(), 2, "path first: {path_first}: {:?}", st.text);
        assert!(st.find_table(made).unwrap().width() <= 200.0, "path first: {path_first}: as wide as the frame, not the path");

        let d = &s.doc().unwrap().doc;
        let back = designcraft_idml::import_idml_report(&designcraft_idml::export_idml(d), &|_| None).unwrap();
        assert!(!back.warnings.iter().any(|w| w.contains("converted to text")), "{:?}", back.warnings);
        let kept = back.document.stories.values().any(|b| b.frames.len() == 2 && b.tables.len() == 2);
        assert!(kept, "path first: {path_first}: the tables are read back");
    }
}

/// A table put at a caret that only paths follow doesn't show, and the result says so, whichever way
/// it came; not when a frame that can hold it follows, nor when an ordinary frame is just full.
#[test]
fn a_table_that_only_paths_follow_warns_that_it_does_not_show() {
    let html = "<table><tr><td>a</td><td>b</td></tr></table>";
    for (last, warns) in [("path", true), ("frame", false), ("none", false)] {
        for way in ["insert", "convert", "paste a copy", "paste HTML", "place"] {
            let (mut s, _, _) = session_with_frame();
            let t = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
            let (source, id) = (t["story"].as_u64().unwrap(), t["table"].as_u64().unwrap());
            let a = s.doc().unwrap().doc.story(doc::StoryId(source)).unwrap().table_anchor(id).unwrap();
            let full = s.execute("frame.create", &json!({"rect": [360, 36, 560, 52], "content": "text", "text": "Full"})).unwrap();
            let sid = full["story"].as_u64().unwrap();
            let next = match last {
                "path" => {
                    let line = s.execute("line.create", &json!({"a": [36, 700], "b": [536, 700]})).unwrap()["id"].clone();
                    s.execute("type.onPath", &json!({"id": line, "text": "On the path"})).unwrap();
                    Some(line)
                }
                "frame" => {
                    Some(s.execute("frame.create", &json!({"rect": [360, 100, 560, 400], "content": "text", "text": "In"})).unwrap()["id"].clone())
                }
                _ => None,
            };
            if let Some(next) = next {
                s.execute("text.thread", &json!({"from": full["id"], "to": next})).unwrap();
            }
            s.execute("text.select", &json!({"story": source, "anchor": a, "focus": a + designcraft_doc::TABLE_ANCHOR.len_utf8()})).unwrap();
            let copied = s.execute("edit.copy", &json!({})).unwrap()["text"].clone();
            let end = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().len();
            s.execute("text.select", &json!({"story": sid, "anchor": end, "focus": end})).unwrap();
            let before = s.doc().unwrap().doc.stories.clone();
            let r = match way {
                "insert" => s.execute("table.insert", &json!({"rows": 1, "cols": 2})),
                "convert" => s.execute("table.convertFromText", &json!({})),
                "paste a copy" => s.execute("edit.paste", &json!({"text": copied})),
                "paste HTML" => s.execute("edit.paste", &json!({"text": "a\tb", "html": html})),
                _ => {
                    let dir = std::env::temp_dir().join(format!("dc-past-paths-{}-{last}", std::process::id()));
                    std::fs::create_dir_all(&dir).unwrap();
                    let file = dir.join("t.md");
                    std::fs::write(&file, "| a | b |\n|---|---|\n| c | d |\n").unwrap();
                    s.execute("file.place", &json!({"path": file.to_string_lossy()}))
                }
            };
            let r = r.unwrap_or_else(|e| panic!("{way}, {last}: {e}"));
            check(&s);
            let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
            assert_eq!(st.tables.len(), 1, "{way}, {last}: {:?}", st.text);
            let warned = r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().unwrap().contains("don't show")));
            let shown = {
                let cs = designcraft_compose::compose_story(&s.doc().unwrap().doc, doc::StoryId(sid), &Default::default());
                cs.frames.iter().any(|f| !f.tables.is_empty())
            };
            assert_eq!((warned, shown), (warns, last == "frame"), "{way}, {last}: {r}");
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(s.doc().unwrap().doc.stories, before, "{way}, {last}: undone");
        }
    }
}

/// The footnote command refuses table cells, but an opened file can put a note there.
#[test]
fn convert_table_to_text_keeps_what_a_cells_footnote_holds() {
    let (mut s, sid, _) = session_with_frame();
    let t = s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    s.execute("text.insert", &json!({"text": "Cell"})).unwrap();
    s.edit(|d, _| {
        let cell = d.text_story_mut(doc::StoryId(sid), Some(doc::CellAddr { table: t, row: 0, col: 0 })).unwrap();
        cell.insert_note(4, "Held in the cell", doc::ParaFormat::default()).unwrap();
        Ok(())
    })
    .unwrap();
    s.execute("table.convertToText", &json!({"table": t})).unwrap();
    check(&s);
    let st = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().clone();
    assert!(st.tables.is_empty() && st.text.contains("Cell"), "{:?}", st.text);
    assert!(st.notes.iter().any(|n| n.text.text.contains("Held in the cell")), "the note keeps its text");
}

#[test]
fn table_options_refuses_growth_past_the_cell_limit_and_leaves_the_table_alone() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    // Within the row limit and the column cap of Table Options, but 200 columns would pass the cell limit.
    let rows = designcraft_doc::MAX_TABLE_CELLS / crate::cmd::table::MAX_COLUMNS as usize + 100;
    s.edit(|d, _| {
        d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap().insert_rows(0, rows);
        Ok(())
    })
    .unwrap();
    let before = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().find_table(tid).unwrap().clone();
    let err = s.execute("table.options", &json!({"table": tid, "columns": crate::cmd::table::MAX_COLUMNS})).unwrap_err();
    assert!(err.to_string().contains("cells"), "{err}");
    assert!(s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().find_table(tid).unwrap() == &before);
}

#[test]
fn a_combined_resize_that_ends_within_the_cell_limit_is_not_refused_for_its_order() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    // A wide imported table: 300 rows of 800 columns is within the cell limit, and 500 rows at that
    // width is not. At the final 200 columns, 500 rows fit.
    s.edit(|d, _| {
        let t = d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap();
        t.insert_rows(0, 297);
        t.insert_cols(0, 797, 10.0);
        Ok(())
    })
    .unwrap();
    s.execute("table.options", &json!({"table": tid, "bodyRows": 500, "columns": 200})).unwrap();
    check(&s);
    let t = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().find_table(tid).unwrap().clone();
    assert_eq!((t.nrows(), t.ncols()), (500, 200));
}

#[test]
fn table_options_never_cuts_a_table_larger_than_its_caps_below_the_asked_count() {
    use crate::cmd::table::{MAX_BODY_ROWS, MAX_COLUMNS};
    // Longer, then wider, than Table Options' caps, as an imported table can be.
    for (add_rows, add_cols) in [(MAX_BODY_ROWS as usize, 0), (0, MAX_COLUMNS as usize)] {
        let (mut s, sid, _) = session_with_frame();
        let tid = s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
        s.edit(|d, _| {
            let t = d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap();
            t.insert_rows(0, add_rows);
            t.insert_cols(0, add_cols, 10.0);
            Ok(())
        })
        .unwrap();
        let size = |s: &Session| {
            let t = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().find_table(tid).unwrap();
            (t.body_rows().len(), t.ncols())
        };
        let (rows, cols) = size(&s);
        let long = rows > MAX_BODY_ROWS as usize;
        assert!(long || cols > MAX_COLUMNS as usize);
        s.execute("table.options", &json!({"table": tid, "bodyRows": rows, "columns": cols})).unwrap();
        assert_eq!(size(&s), (rows, cols), "the table's own counts remove nothing");
        let shrunk = if long { (rows - 10, cols) } else { (rows, cols - 10) };
        s.execute("table.options", &json!({"table": tid, "bodyRows": shrunk.0, "columns": shrunk.1})).unwrap();
        assert_eq!(size(&s), shrunk, "a shrink removes only what was asked");
        let past = if long { json!({"table": tid, "bodyRows": rows + 10}) } else { json!({"table": tid, "columns": cols + 10}) };
        assert!(s.execute("table.options", &past).is_err(), "a count past the cap and the table is refused");
        assert_eq!(size(&s), shrunk);
    }
}

#[test]
fn header_rows_added_with_a_shrink_are_checked_at_the_final_size() {
    // 2500 rows of 100 columns fill the cell limit: a header row added with a shrink fits only
    // at the final size, not at the old one.
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    s.edit(|d, _| {
        let t = d.story_mut(doc::StoryId(sid)).unwrap().table_mut(tid).unwrap();
        t.insert_rows(0, 2497);
        t.insert_cols(0, 97, 10.0);
        Ok(())
    })
    .unwrap();
    let table = |s: &Session| {
        let t = s.doc().unwrap().doc.story(doc::StoryId(sid)).unwrap().find_table(tid).unwrap();
        (t.nrows(), t.ncols(), t.header_rows())
    };
    let (rows, cols, _) = table(&s);
    assert_eq!(rows * cols, designcraft_doc::MAX_TABLE_CELLS);
    // One body row fewer: the same number of rows in the end.
    s.execute("table.options", &json!({"table": tid, "headerRows": 1, "bodyRows": rows - 1})).unwrap();
    assert_eq!(table(&s), (rows, cols, 1));
    // The old table stays out of memory: one copy of the table at a time.
    s.execute("edit.history.clear", &json!({})).unwrap();
    // Half the columns: 2501 rows of 50 (125,050 cells).
    s.execute("table.options", &json!({"table": tid, "headerRows": 2, "columns": cols / 2})).unwrap();
    let (nrows, ncols, header) = table(&s);
    assert_eq!((ncols, header), (cols / 2, 2));
    assert!(nrows > rows, "the header row was added");
}

#[test]
fn an_unchanged_caption_edit_on_a_nested_table_adds_no_undo_step() {
    let (mut s, _, _) = session_with_frame();
    s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
    let inner = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    let caption = json!({"table": inner, "caption": {"paragraphs": 1, "position": "before"}});
    s.execute("table.options", &caption).unwrap();
    let undo = s.doc().unwrap().history.undo.len();
    s.execute("table.options", &caption).unwrap();
    assert_eq!(s.doc().unwrap().history.undo.len(), undo);
}

#[test]
fn replace_range_refuses_a_graphic_cell_and_leaves_it_unchanged() {
    let (mut s, sid, _) = session_with_frame();
    let tid = s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    let cell = json!({"table": tid, "row": 0, "col": 0});
    s.execute("story.replaceRange", &json!({"story": sid, "cell": cell, "start": 0, "end": 0, "text": "kept"})).unwrap();
    let png = designcraft_render::Rendered { width: 1, height: 1, pixels: vec![255, 0, 0, 255] }.to_png();
    let image = crate::cmd::base64_encode(&png);
    s.execute("table.placeGraphic", &json!({"row": 0, "col": 0, "base64": image, "name": "cell.png"})).unwrap();
    assert!(table_for(&s, sid, tid).cell(0, 0).unwrap().graphic.is_some());
    let before = table_for(&s, sid, tid).clone();
    let revision = s.doc().unwrap().revision;
    let err = s.execute("story.replaceRange", &json!({"story": sid, "cell": cell, "start": 0, "end": 0, "text": "x"})).unwrap_err();
    assert!(err.to_string().contains("graphic cell"), "{err}");
    assert_eq!(s.doc().unwrap().revision, revision);
    assert!(table_for(&s, sid, tid) == &before);
}
