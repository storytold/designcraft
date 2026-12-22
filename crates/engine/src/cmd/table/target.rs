use super::{
    CellAddr, CellRange, Document, Result, Selection, Session, StoryId, Table, TableSel, TextSel, Value, bad, compose, floor_char_boundary, has_doc,
    str_param, table_story,
};

// ---------- enablement and targeting ----------

pub(super) fn in_table(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    let st = s.active().ok_or("no document open")?;
    // Footnote text is addressed as a cell too, but isn't in a table.
    if st.selection.cells.is_some() || st.selection.text.is_some_and(|t| t.cell.is_some_and(|c| c.footnote_id().is_none())) {
        return Ok(());
    }
    if let Some(t) = st.selection.text
        && t.cell.is_none()
        && st.doc.story(t.story).is_some_and(|x| x.table_at(t.focus).is_some())
    {
        return Ok(());
    }
    Err("place the insertion point in a table".into())
}

pub(super) fn in_table_or_ids(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)
}

pub(super) fn in_cell(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    // Footnote text is addressed as a cell too, but isn't in a table.
    let in_table = |c: CellAddr| c.footnote_id().is_none();
    if s.active().is_some_and(|d| d.selection.text.is_some_and(|t| t.cell.is_some_and(in_table))) {
        Ok(())
    } else {
        Err("not in a table cell".into())
    }
}

/// The table a command acts on and its target cell range.
pub(super) struct Tgt {
    pub(super) story: StoryId,
    pub(super) table: u64,
    pub(super) range: CellRange,
}

fn find_table(doc: &Document, id: u64, cmd: &str) -> Result<StoryId> {
    let mut stories = doc.stories.iter().filter(|(_, story)| story.tables.contains_key(&id)).map(|(sid, _)| *sid);
    let first = stories.next().ok_or_else(|| bad(cmd, format!("no table {id}")))?;
    if stories.next().is_some() {
        return Err(bad(cmd, format!("table {id} exists in multiple stories; specify `story`")));
    }
    Ok(first)
}

fn id_param(p: &Value, key: &str, cmd: &str) -> Result<Option<u64>> {
    match p.get(key) {
        None => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a nonnegative integer"))),
    }
}

fn index(value: &Value, key: &str, cmd: &str) -> Result<usize> {
    value.as_u64().and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(cmd, format!("`{key}` must be a nonnegative integer")))
}

fn pair(p: &Value, many: &str, one: &str, cmd: &str) -> Result<Option<(usize, usize)>> {
    // A supplied singular selector is validated even when the plural one is there and takes precedence.
    let single = match p.get(one) {
        Some(value) => Some(index(value, one, cmd)?),
        None => None,
    };
    if let Some(value) = p.get(many) {
        let a = value
            .as_array()
            .filter(|a| (1..=2).contains(&a.len()))
            .ok_or_else(|| bad(cmd, format!("`{many}` must be an array of one or two nonnegative integers")))?;
        let a0 = index(&a[0], many, cmd)?;
        let a1 = match a.get(1) {
            Some(v) => index(v, many, cmd)?,
            None => a0,
        };
        return Ok(Some((a0.min(a1), a0.max(a1))));
    }
    Ok(single.map(|v| (v, v)))
}

pub(super) fn target(s: &Session, p: &Value, cmd: &str) -> Result<Tgt> {
    let st = s.doc()?;
    let doc = &st.doc;
    let explicit_table = id_param(p, "table", cmd)?;
    let explicit_story = table_story(p, cmd)?.map(StoryId);
    let (story, table, range) = if let Some(tid) = explicit_table {
        let sid = match explicit_story {
            Some(sid) => sid,
            None => find_table(doc, tid, cmd)?,
        };
        (sid, tid, None)
    } else if let Some(c) = st.selection.cells {
        (c.story, c.table, Some(c.range))
    } else if let Some(t) = st.selection.text {
        match t.cell {
            Some(c) if c.footnote_id().is_some() => return Err(bad(cmd, "place the insertion point in a table")),
            Some(c) => (t.story, c.table, Some(CellRange::cell(c.row, c.col))),
            None => {
                let tid = doc.story(t.story).and_then(|x| x.table_at(t.focus)).ok_or_else(|| bad(cmd, "the insertion point is not in a table"))?;
                (t.story, tid, None)
            }
        }
    } else {
        return Err(bad(cmd, "place the insertion point in a table"));
    };
    let t = doc.story(story).and_then(|x| x.tables.get(&table)).ok_or_else(|| bad(cmd, format!("no table {table}")))?;
    let (nr, nc) = (t.nrows(), t.ncols());
    let mut range = range.unwrap_or(CellRange { r0: 0, c0: 0, r1: nr - 1, c1: nc - 1 });
    if let Some((a, b)) = pair(p, "rows", "row", cmd)? {
        range.r0 = a;
        range.r1 = b;
    }
    if let Some((a, b)) = pair(p, "cols", "col", cmd)? {
        range.c0 = a;
        range.c1 = b;
    }
    if range.r1 >= nr || range.c1 >= nc {
        return Err(bad(cmd, format!("cell range out of bounds ({nr}×{nc} table)")));
    }
    Ok(Tgt { story, table, range })
}

/// Edit the target table; afterwards selections pointing into it are clamped to its new shape.
pub(super) fn edit_table<T>(s: &mut Session, g: &Tgt, cmd: &str, f: impl FnOnce(&mut Table) -> Result<T>) -> Result<T> {
    let cmd = cmd.to_string();
    s.edit(|d, sel| {
        let st = d.story_mut(g.story).ok_or_else(|| bad(&cmd, "no story"))?;
        let t = st.table_mut(g.table).ok_or_else(|| bad(&cmd, "no table"))?;
        let r = f(t)?;
        clamp_selection(d, sel);
        Ok(r)
    })
}

/// Keep text/cell selections valid after the table changed shape (or disappeared).
pub(super) fn clamp_selection(d: &Document, sel: &mut Selection) {
    if let Some(ts) = sel.cells {
        match d.story(ts.story).and_then(|x| x.tables.get(&ts.table)) {
            Some(t) => {
                let (mr, mc) = (t.nrows() - 1, t.ncols() - 1);
                let r = ts.range;
                sel.cells = Some(TableSel { range: CellRange::new(r.r0.min(mr), r.c0.min(mc), r.r1.min(mr), r.c1.min(mc)), ..ts });
            }
            None => sel.cells = None,
        }
    }
    // Footnote text is addressed as a cell too, but isn't in a table.
    if let Some(t) = sel.text
        && let Some(c) = t.cell
        && c.footnote_id().is_none()
    {
        let story = d.story(t.story);
        match story.and_then(|x| x.tables.get(&c.table)) {
            Some(tb) => {
                let (r, col) = tb.owner(c.row.min(tb.nrows() - 1), c.col.min(tb.ncols() - 1));
                let text = tb.cell(r, col).map_or("", |x| x.text.text.as_str());
                sel.text = Some(TextSel {
                    anchor: floor_char_boundary(text, t.anchor),
                    focus: floor_char_boundary(text, t.focus),
                    cell: Some(CellAddr { table: c.table, row: r, col }),
                    ..t
                });
            }
            None => {
                let pos = story.map_or(0, |x| floor_char_boundary(&x.text, t.anchor));
                sel.text = Some(TextSel { anchor: pos, focus: pos, cell: None, ..t });
            }
        }
    }
}

pub(super) fn count(p: &Value) -> usize {
    p.get("count").and_then(Value::as_u64).unwrap_or(1).clamp(1, 1000) as usize
}

pub(super) fn color_param(p: &Value, key: &str) -> Option<String> {
    str_param(p, key).map(str::to_string)
}

// ---------- create / convert ----------

/// Width of the text column at the caret (the new table spans it).
pub(super) fn column_width(s: &Session, t: &TextSel) -> f64 {
    let Some(st) = s.active() else { return 300.0 };
    let specs = compose::frame_specs(&st.doc, t.story);
    let spec = t.frame.and_then(|f| specs.iter().find(|x| x.id == f)).or(specs.first());
    spec.and_then(|f| f.columns().first().map(|c| c.width())).unwrap_or(300.0)
}

/// The direction of the paragraph at `offset` in `story`, as composition resolves it (its style
/// chain, then local overrides). A table created there takes it.
pub(super) fn para_direction(d: &Document, story: StoryId, offset: usize) -> designcraft_doc::TextDirection {
    d.story(story)
        .and_then(|st| st.paras.get(st.para_at(offset)))
        .map_or(designcraft_doc::TextDirection::LeftToRight, |pf| d.styles.resolve_para(pf).0.direction)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    fn session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        s
    }

    fn table(s: &mut Session) -> serde_json::Value {
        s.execute("table.get", &json!({"cells": false})).unwrap()
    }

    #[test]
    fn invalid_row_and_column_indices_are_errors_not_the_whole_table() {
        let mut s = session();
        let before = table(&mut s);
        for params in [
            json!({"row": -1}),
            json!({"row": "1"}),
            json!({"row": 1.5}),
            json!({"row": null}),
            json!({"rows": [-1, 1]}),
            json!({"rows": ["0", 1]}),
            json!({"rows": [0, 1.5]}),
            json!({"rows": "all"}),
            json!({"rows": []}),
            json!({"rows": [0, 1, 1]}),
            json!({"col": -1}),
            json!({"cols": [0, "1"]}),
            json!({"rows": [0, 1], "row": -1}),
            json!({"rows": [0, 1], "row": null}),
            json!({"cols": [0, 1], "col": "0"}),
        ] {
            let mut p = params.clone();
            p["height"] = json!(10);
            let e = s.execute("table.setRowHeight", &p).unwrap_err().to_string();
            assert!(e.contains("must be"), "{params}: {e}");
            let mut p = params.clone();
            p["width"] = json!(10);
            let e = s.execute("table.setColumnWidth", &p).unwrap_err().to_string();
            assert!(e.contains("must be"), "{params}: {e}");
            assert_eq!(table(&mut s), before, "{params}");
        }
        s.execute("table.setRowHeight", &json!({"row": 1, "height": 10, "mode": "exactly"})).unwrap();
        assert_eq!(table(&mut s)["rows"][1]["height"], json!(10.0));
        assert_eq!(table(&mut s)["rows"][0]["height"], before["rows"][0]["height"]);
        s.execute("table.setColumnWidth", &json!({"cols": [0, 1], "width": 44})).unwrap();
        assert_eq!(table(&mut s)["columns"][1]["width"], json!(44.0));
        // Both aliases valid: the plural selector wins over the singular one.
        s.execute("table.setRowHeight", &json!({"rows": [0, 0], "row": 1, "height": 12, "mode": "exactly"})).unwrap();
        assert_eq!(table(&mut s)["rows"][0]["height"], json!(12.0));
        assert_eq!(table(&mut s)["rows"][1]["height"], json!(10.0));
        s.execute("table.setColumnWidth", &json!({"cols": [0, 0], "col": 1, "width": 33})).unwrap();
        assert_eq!(table(&mut s)["columns"][0]["width"], json!(33.0));
        assert_eq!(table(&mut s)["columns"][1]["width"], json!(44.0));
    }
}
