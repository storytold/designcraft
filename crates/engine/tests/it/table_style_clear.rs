//! Clearing cell attributes no style defines, and breaking the link to a cell or table style.

use designcraft_doc::{Cell, StoryId, Table};
use designcraft_engine::Session;
use serde_json::json;

/// A 2×2 table on [Basic Table] at the start of a new text frame: its story and id.
fn new_table(s: &mut Session) -> (StoryId, u64) {
    let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
    let sid = made["story"].as_u64().unwrap();
    s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
    let table = s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    (StoryId(sid), table)
}

fn table(s: &Session, (sid, id): (StoryId, u64)) -> Table {
    (*s.doc().unwrap().doc.story(sid).unwrap().tables[&id]).clone()
}

#[test]
fn clear_undefined_resets_only_attributes_the_style_leaves_open() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let at = new_table(&mut s);
    let id = at.1;
    s.execute("style.cell.create", &json!({"name": "Roomy", "insets": 6})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Roomy", "table": id, "row": 0, "col": 0})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Shaded", "table": id, "row": 0, "col": 1})).unwrap();
    for col in [0, 1] {
        s.execute("table.setCell", &json!({"table": id, "row": 0, "col": col, "fill": "[Paper]"})).unwrap();
    }
    let before = table(&s, at);

    s.execute("style.cell.clearUndefined", &json!({"table": id, "row": 0, "cols": [0, 1]})).unwrap();
    let t = table(&s, at);
    let (open, defined) = (t.cell(0, 0).unwrap(), t.cell(0, 1).unwrap());
    assert_eq!(open.fill, Cell::default().fill, "Roomy defines no fill, so the cell's fill goes back to a new cell's");
    assert_eq!(defined.fill, before.cell(0, 1).unwrap().fill, "Shaded defines a fill, so the cell's own fill there is an override and stays");
}

#[test]
fn clear_undefined_drops_an_edge_conflict_priority_with_the_edge() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let at = new_table(&mut s);
    let (sid, id) = at;
    s.edit(|d, _| {
        let story = d.story_mut(sid).unwrap();
        let t = std::sync::Arc::make_mut(story.tables.get_mut(&id).unwrap());
        t.cell_mut(0, 0).unwrap().stroke_priorities = [5; 4];
        Ok(())
    })
    .unwrap();
    s.execute("style.cell.clearUndefined", &json!({"table": id, "row": 0, "col": 0})).unwrap();
    assert_eq!(table(&s, at).cell(0, 0).unwrap().stroke_priorities, Cell::default().stroke_priorities, "a reset edge holds no imported priority");
}

#[test]
fn a_broken_link_stops_style_edits_reaching_the_cell_or_table() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let at = new_table(&mut s);
    let id = at.1;
    // The cells take Body as the body region style of Data, not as a direct style.
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": id})).unwrap();
    s.execute("style.cell.breakLink", &json!({"table": id, "row": 0, "col": 0})).unwrap();
    let before = table(&s, at);

    s.execute("style.cell.edit", &json!({"name": "Body", "fill": "[Paper]"})).unwrap();
    let after = table(&s, at);
    assert_eq!(after.cell(0, 0).unwrap().fill, before.cell(0, 0).unwrap().fill, "the unlinked cell keeps its fill");
    assert_ne!(after.cell(1, 1).unwrap().fill, before.cell(1, 1).unwrap().fill, "a body cell still on the region style follows the edit");

    // A row inserted beside the unlinked cell is a new cell, on the region style again.
    s.execute("table.insertRow", &json!({"table": id, "row": 0, "where": "above"})).unwrap();
    s.execute("style.cell.edit", &json!({"name": "Body", "insets": 9})).unwrap();
    let t = table(&s, at);
    assert_ne!(t.cell(0, 0).unwrap().insets, t.cell(1, 0).unwrap().insets, "the new cell follows the edit, the unlinked one does not");

    // A second table stays on Data and shows the edit does reach tables using it.
    let linked = new_table(&mut s);
    s.execute("style.table.apply", &json!({"name": "Data", "table": linked.1})).unwrap();
    s.execute("style.table.breakLink", &json!({"table": id})).unwrap();
    let (broken_before, linked_before) = (table(&s, at).options, table(&s, linked).options);
    s.execute("style.table.edit", &json!({"name": "Data", "spaceBefore": 24})).unwrap();
    assert_eq!(table(&s, at).options, broken_before, "the table whose link broke keeps its options");
    assert_ne!(table(&s, linked).options, linked_before, "a table on Data follows the edit");
}

#[test]
fn body_rows_added_by_table_options_follow_the_region_style_after_a_broken_link() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let at = new_table(&mut s);
    let id = at.1;
    s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Black]"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Data", "body": "Body"})).unwrap();
    s.execute("style.table.apply", &json!({"name": "Data", "table": id})).unwrap();
    // The last body row, which the added rows copy, is unlinked.
    s.execute("style.cell.breakLink", &json!({"table": id, "row": 1, "cols": [0, 1]})).unwrap();
    s.execute("table.options", &json!({"table": id, "bodyRows": 3})).unwrap();

    s.execute("style.cell.edit", &json!({"name": "Body", "insets": 9})).unwrap();
    let t = table(&s, at);
    assert_eq!(t.nrows(), 3);
    assert_ne!(t.cell(2, 0).unwrap().insets, t.cell(1, 0).unwrap().insets, "the added row follows the edit, the unlinked row it copied does not");
}

/// An edit of an edge between two cells is stored in both. Clearing either cell brings back what
/// the pair drew before the edit, on every side, in both directions, with region styles that
/// differ across the edge, beside a merged cell and one with a broken link, in one Undo step.
#[test]
fn clearing_a_cell_clears_the_edges_it_shares() {
    let edges = ["top", "left", "bottom", "right"];
    let looks = |s: &mut Session, id: u64| -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        for (row, col) in (0..4).flat_map(|r| (0..4).map(move |c| (r, c))) {
            for edge in edges {
                out.push(s.execute("table.getCellStroke", &json!({"table": id, "rows": [row, row], "cols": [col, col], "edges": [edge]})).unwrap());
            }
        }
        out
    };
    let clears = [
        ("style.cell.clearOverrides", json!({})),
        ("style.cell.apply", json!({"name": "Direct", "clearOverrides": true})),
        ("style.table.apply", json!({"name": "Data", "clearOverrides": true})),
        ("style.cell.clearUndefined", json!({})),
    ];
    for (command, params) in &clears {
        let undefined = *command == "style.cell.clearUndefined";
        for (i, (dr, dc)) in [(-1i64, 0i64), (0, -1), (1, 0), (0, 1)].into_iter().enumerate() {
            for (rtl, state) in [(false, "plain"), (true, "plain"), (false, "broken"), (false, "merged")] {
                let mut s = Session::new();
                s.execute("file.new", &json!({})).unwrap();
                let made = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
                s.execute("text.select", &json!({"story": made["story"], "anchor": 0, "focus": 0})).unwrap();
                let direction = if rtl { "rightToLeft" } else { "leftToRight" };
                let made = s.execute("table.insert", &json!({"rows": 4, "cols": 4, "headerRows": 1, "direction": direction})).unwrap();
                let id = made["table"].as_u64().unwrap();
                if !undefined {
                    for (name, weight) in [("Head", 3), ("Side", 4), ("Main", 5), ("Direct", 6)] {
                        s.execute("style.cell.create", &json!({"name": name, "stroke": {"weight": weight, "color": "[Black]"}})).unwrap();
                    }
                    let regions = json!({"name": "Data", "header": "Head", "body": "Main", "leftColumn": "Side", "rightColumn": "Side"});
                    s.execute("style.table.create", &regions).unwrap();
                    s.execute("style.table.apply", &json!({"name": "Data", "table": id})).unwrap();
                    if *command == "style.cell.apply" {
                        s.execute("style.cell.apply", &json!({"name": "Direct", "table": id, "row": 1, "col": 1})).unwrap();
                    }
                }
                let sign = if rtl { -1 } else { 1 };
                let other = (usize::try_from(1 + dr).unwrap(), usize::try_from(1 + dc * sign).unwrap());
                let at = |(row, col): (usize, usize)| json!({"table": id, "rows": [row, row], "cols": [col, col]});
                match state {
                    // The cell grows along the edge, over a second facing cell.
                    "merged" => {
                        let (r, c) = if dr != 0 { ([1, 1], [1, 2]) } else { ([1, 2], [1, 1]) };
                        s.execute("table.merge", &json!({"table": id, "rows": r, "cols": c})).unwrap();
                    }
                    "broken" if !undefined => {
                        s.execute("style.cell.breakLink", &at(other)).unwrap();
                    }
                    _ => {}
                }
                let before = looks(&mut s, id);
                for (cell, edge) in [((1, 1), i), (other, (i + 2) % 4)] {
                    // An edit beside a merged cell stays in the edited cell: it is that cell's own.
                    if state == "merged" && cell == other {
                        continue;
                    }
                    let case = format!("{command}, {} of {cell:?}, rtl {rtl}, {state}", edges[edge]);
                    let mut edit = at(cell);
                    edit["stroke"] = json!({"weight": 9, "color": "[Paper]", "edges": [edges[edge]]});
                    s.execute("table.setCell", &edit).unwrap();
                    assert_ne!(looks(&mut s, id), before, "{case}: the edit shows");
                    let edited = s.doc().unwrap().doc.clone();
                    let mut p = at((1, 1));
                    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
                    s.execute(command, &p).unwrap();
                    // An unlinked neighbour gives up the copy; its styles no longer give it one.
                    if state != "broken" {
                        assert_eq!(looks(&mut s, id), before, "{case}");
                    }
                    let edge_now =
                        s.execute("table.getCellStroke", &json!({"table": id, "rows": [1, 1], "cols": [1, 1], "edges": [edges[i]]})).unwrap();
                    assert_ne!(edge_now["weight"], 9.0, "{case}");
                    s.doc().unwrap().doc.check().unwrap();
                    s.execute("edit.undo", &json!({})).unwrap();
                    assert_eq!(s.doc().unwrap().doc.stories, edited.stories, "{case}: one Undo brings the edit back");
                    s.execute("edit.undo", &json!({})).unwrap();
                    assert_eq!(looks(&mut s, id), before, "{case}: undone");
                }
            }
        }
    }
}

/// The facing cell keeps its other edges and formatting, and an edge of its own that runs on along
/// a cell the clear doesn't name.
#[test]
fn clearing_a_cell_leaves_what_is_the_neighbours_own() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let at = new_table(&mut s);
    let id = at.1;
    s.execute("style.cell.create", &json!({"name": "Ruled", "stroke": {"weight": 3}})).unwrap();
    s.execute("style.cell.apply", &json!({"name": "Ruled", "table": id, "rows": [0, 1], "cols": [0, 1]})).unwrap();
    let own = json!({"table": id, "row": 0, "col": 1, "fill": "[Black]", "stroke": {"weight": 7, "edges": ["top", "bottom"]}});
    s.execute("table.setCell", &own).unwrap();
    let before = table(&s, at);
    s.execute("table.setCell", &json!({"table": id, "row": 0, "col": 0, "stroke": {"weight": 9, "edges": ["right"]}})).unwrap();
    s.execute("style.cell.clearOverrides", &json!({"table": id, "row": 0, "col": 0})).unwrap();
    assert_eq!(table(&s, at).cell(0, 1), before.cell(0, 1));

    s.execute("table.merge", &json!({"table": id, "rows": [0, 1], "cols": [1, 1]})).unwrap();
    s.execute("table.setCell", &json!({"table": id, "rows": [0, 1], "cols": [0, 1], "stroke": {"weight": 9, "edges": ["all"]}})).unwrap();
    let before = table(&s, at);
    s.execute("style.cell.clearOverrides", &json!({"table": id, "row": 0, "col": 0})).unwrap();
    assert_eq!(table(&s, at).cell(0, 1), before.cell(0, 1), "its left edge runs along the cell below too");
}
