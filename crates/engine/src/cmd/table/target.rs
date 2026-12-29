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

/// The story whose tree holds table `id` (in its text or nested in its cells).
pub(super) fn find_table(doc: &Document, id: u64, cmd: &str) -> Result<StoryId> {
    let mut stories = doc.stories.iter().filter(|(_, story)| story.find_table(id).is_some()).map(|(sid, _)| *sid);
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

fn first_table(doc: &Document, sid: StoryId) -> Option<u64> {
    doc.story(sid).and_then(|x| x.paras.iter().find_map(|p| p.table))
}

/// A `many` pair (`[a, b]`, either end first) or a `one` index as an inclusive range; `None` when
/// both are missing or null, and an error when either is anything else. `many` wins over `one`.
fn pair(p: &Value, many: &str, one: &str, cmd: &str) -> Result<Option<(usize, usize)>> {
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let index = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let one = match given(one) {
        None => None,
        Some(v) => Some(index(v).ok_or_else(|| bad(cmd, format!("`{one}` must be a non-negative integer")))?),
    };
    let Some(v) = given(many) else { return Ok(one.map(|n| (n, n))) };
    let ends = match v.as_array().map(Vec::as_slice) {
        Some([a, b]) => index(a).zip(index(b)),
        _ => None,
    };
    let (a, b) = ends.ok_or_else(|| bad(cmd, format!("`{many}` must be a pair [a, b] of non-negative integers")))?;
    Ok(Some((a.min(b), a.max(b))))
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
    } else if let Some(c) = st.selection.cells.filter(|c| explicit_story.is_none_or(|e| e == c.story)) {
        (c.story, c.table, Some(c.range))
    } else if let Some(t) = st.selection.text.filter(|t| explicit_story.is_none_or(|e| e == t.story)) {
        match t.cell {
            Some(c) if c.footnote_id().is_some() => return Err(bad(cmd, "place the insertion point in a table")),
            Some(c) => (t.story, c.table, Some(CellRange::cell(c.row, c.col))),
            None => {
                let at = doc.story(t.story).and_then(|x| x.table_at(t.focus));
                let tid = at.or_else(|| explicit_story.and_then(|_| first_table(doc, t.story)));
                (t.story, tid.ok_or_else(|| bad(cmd, "the insertion point is not in a table"))?, None)
            }
        }
    } else if let Some(sid) = explicit_story {
        let tid = first_table(doc, sid).ok_or_else(|| bad(cmd, format!("no table in story {}", sid.0)))?;
        (sid, tid, None)
    } else {
        return Err(bad(cmd, "place the insertion point in a table"));
    };
    let t = doc.story(story).and_then(|x| x.find_table(table)).ok_or_else(|| bad(cmd, format!("no table {table}")))?;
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
/// Cells keep the region styles of where they end ([`designcraft_doc::Styles::keep_region_styles`]),
/// so `f` must not read or set cell styles: commands that do use [`edit_table_styles`].
pub(super) fn edit_table<T>(s: &mut Session, g: &Tgt, cmd: &str, f: impl FnOnce(&mut Table) -> Result<T>) -> Result<T> {
    edit_table_with(s, g, cmd, true, f)
}

/// [`edit_table`] for a command that sets cell or table styles itself, and so moves cells between
/// styles on its own.
pub(super) fn edit_table_styles<T>(s: &mut Session, g: &Tgt, cmd: &str, f: impl FnOnce(&mut Table) -> Result<T>) -> Result<T> {
    edit_table_with(s, g, cmd, false, f)
}

fn edit_table_with<T>(s: &mut Session, g: &Tgt, cmd: &str, regions: bool, f: impl FnOnce(&mut Table) -> Result<T>) -> Result<T> {
    let cmd = cmd.to_string();
    s.edit(|d, sel| {
        let styles = std::sync::Arc::clone(&d.styles);
        let st = d.story_mut(g.story).ok_or_else(|| bad(&cmd, "no story"))?;
        let t = st.find_table_mut(g.table).ok_or_else(|| bad(&cmd, "no table"))?;
        let r = if regions { styles.keep_region_styles(t, f)? } else { f(t)? };
        clamp_selection(d, sel);
        Ok(r)
    })
}

/// Keep text/cell selections valid after the table changed shape (or disappeared).
pub(super) fn clamp_selection(d: &Document, sel: &mut Selection) {
    if let Some(ts) = sel.cells {
        match d.story(ts.story).and_then(|x| x.find_table(ts.table)) {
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
        match story.and_then(|x| x.find_table(c.table)) {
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

/// `count` (default 1): a whole number from 1 to `max`, the table's limit on that axis; anything else is refused,
/// not clamped. Any count that fits the table is one command, so it is one Undo.
pub(super) fn count(p: &Value, cmd: &str, max: usize) -> Result<usize> {
    let Some(v) = p.get("count") else { return Ok(1) };
    match v.as_f64() {
        Some(n) if n.fract() == 0.0 && n >= 1.0 && n <= max as f64 => Ok(n as usize),
        _ => Err(bad(cmd, format!("count: a whole number from 1 to {max}"))),
    }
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

/// Default width of a table inserted at `t`: the text column at the caret minus the paragraph's
/// resolved left and right indents, at least 3 pt per column of the table.
pub(super) fn insert_width(s: &Session, t: &TextSel, cols: usize) -> f64 {
    (column_width(s, t) - para_indents(s, t)).max(3.0 * cols as f64)
}

/// The resolved left plus right indent of the paragraph at `t`, which a table set there keeps
/// clear of.
pub(super) fn para_indents(s: &Session, t: &TextSel) -> f64 {
    s.active()
        .and_then(|st| {
            let story = st.doc.text_story(t.story, t.cell)?;
            let pf = story.paras.get(story.para_at(t.range().start))?;
            let (pp, _) = st.doc.styles.resolve_para(pf);
            Some(pp.left_indent + pp.right_indent)
        })
        .unwrap_or(0.0)
}

/// The direction of the paragraph at `offset` in `story` (in `cell`'s text when set), as
/// composition resolves it (its style chain, then local overrides). A table created there takes it.
pub(super) fn para_direction(d: &Document, story: StoryId, cell: Option<CellAddr>, offset: usize) -> designcraft_doc::TextDirection {
    d.text_story(story, cell)
        .and_then(|st| st.paras.get(st.para_at(offset)))
        .map_or(designcraft_doc::TextDirection::LeftToRight, |pf| d.styles.resolve_para(pf).0.direction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A malformed row or column was ignored, so the command acted on the whole table (#4769).
    #[test]
    fn a_malformed_row_or_column_is_refused_and_only_a_missing_one_means_all() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [36, 36, 336, 300], "content": "text"})).unwrap();
        let table = s.execute("table.insert", &json!({"rows": 3, "cols": 4})).unwrap()["table"].clone();
        let range = |p: Value| target(&s, &crate::cmd::with_param(&p, "table", table.clone()), "table.setCell").map(|g| g.range);
        let index = [json!(-1), json!(0.5), json!("0"), json!(true), json!([0]), json!({}), json!(1e30)];
        let pairs = [json!(1), json!("all"), json!([]), json!([0]), json!([0, 1, 2]), json!([-1, 1]), json!([0, 0.5]), json!([0, null]), json!({})];
        for (keys, values) in [(["row", "col"], index.as_slice()), (["rows", "cols"], pairs.as_slice())] {
            for (key, value) in keys.iter().flat_map(|k| values.iter().map(move |v| (*k, v))) {
                let got = range(json!({key: value}));
                assert!(matches!(got, Err(crate::EngineError::BadParams { .. })), "{key} {value}: {got:?}");
            }
        }
        assert!(range(json!({"rows": [0, 1], "row": -1})).is_err(), "the one that doesn't count is checked too");
        assert!(range(json!({"row": 3})).is_err() && range(json!({"cols": [0, 4]})).is_err(), "past the table");
        let all = CellRange::new(0, 0, 2, 3);
        for (p, want) in [
            (json!({}), all),
            (json!({"rows": null, "row": null, "cols": null, "col": null}), all),
            (json!({"row": 1}), CellRange::new(1, 0, 1, 3)),
            (json!({"rows": [2, 1], "row": 0, "col": 3}), CellRange::new(1, 3, 2, 3)),
            (json!({"rows": null, "row": 2, "cols": [1, 1]}), CellRange::new(2, 1, 2, 1)),
        ] {
            assert_eq!(range(p.clone()).unwrap(), want, "{p}");
        }
    }
}
