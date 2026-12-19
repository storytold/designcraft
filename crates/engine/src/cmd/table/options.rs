use designcraft_doc::{AltStrokes, CellStroke, TextDirection};

use super::cell::StrokeEdit;
use super::target::{color_param, edit_table, target};
use super::{AltFills, Document, Result, Session, Table, Value, bad, compose, f64_or, json};

const CMD: &str = "table.options";

fn parse_alt(v: &Value) -> Option<AltFills> {
    if v.is_null() {
        return None;
    }
    let d = AltFills::default();
    Some(AltFills {
        first: v.get("first").and_then(Value::as_u64).map_or(d.first, |x| u32::try_from(x).unwrap_or(u32::MAX)),
        first_color: color_param(v, "firstColor").unwrap_or(d.first_color),
        first_tint: v.get("firstTint").and_then(Value::as_f64).map_or(d.first_tint, |x| x as f32),
        next: v.get("next").and_then(Value::as_u64).map_or(d.next, |x| u32::try_from(x).unwrap_or(u32::MAX)),
        next_color: color_param(v, "nextColor").unwrap_or(d.next_color),
        next_tint: v.get("nextTint").and_then(Value::as_f64).map_or(d.next_tint, |x| x as f32),
        skip_first: v.get("skipFirst").and_then(Value::as_u64).map_or(0, |x| u32::try_from(x).unwrap_or(u32::MAX)),
        skip_last: v.get("skipLast").and_then(Value::as_u64).map_or(0, |x| u32::try_from(x).unwrap_or(u32::MAX)),
    })
}

/// A stroke pattern's run or skip count, as the Alternating Strokes dialogs allow it.
fn count_in(v: &Value, key: &str) -> Result<Option<u32>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x
            .as_u64()
            .filter(|n| *n <= 9999)
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| bad(CMD, "first, next, skipFirst and skipLast must be whole numbers from 0 to 9999")),
    }
}

/// A `rowStrokes` / `columnStrokes` edit: the fields it names, laid over the table's current
/// pattern (or the default one when it has none).
struct StrokesEdit {
    first: Option<u32>,
    next: Option<u32>,
    skip_first: Option<u32>,
    skip_last: Option<u32>,
    first_stroke: Option<StrokeEdit>,
    next_stroke: Option<StrokeEdit>,
}

impl StrokesEdit {
    /// `None` when `key` is absent; `Some(None)` when it is null (the pattern is turned off).
    fn parse(doc: &Document, p: &Value, key: &str) -> Result<Option<Option<StrokesEdit>>> {
        let v = match p.get(key) {
            None => return Ok(None),
            Some(Value::Null) => return Ok(Some(None)),
            Some(v) if v.is_object() => v,
            Some(_) => return Err(bad(CMD, format!("{key} must be an object or null"))),
        };
        let stroke = |k: &str| -> Result<Option<StrokeEdit>> {
            match v.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(s) => StrokeEdit::parse(doc, s, CMD).map(Some),
            }
        };
        Ok(Some(Some(StrokesEdit {
            first: count_in(v, "first")?,
            next: count_in(v, "next")?,
            skip_first: count_in(v, "skipFirst")?,
            skip_last: count_in(v, "skipLast")?,
            first_stroke: stroke("firstStroke")?,
            next_stroke: stroke("nextStroke")?,
        })))
    }

    fn apply(&self, current: Option<&AltStrokes>) -> AltStrokes {
        let mut a = current.cloned().unwrap_or(AltStrokes { first: 1, next: 1, ..AltStrokes::default() });
        let set = |field: &mut u32, v: Option<u32>| {
            if let Some(v) = v {
                *field = v;
            }
        };
        set(&mut a.first, self.first);
        set(&mut a.next, self.next);
        set(&mut a.skip_first, self.skip_first);
        set(&mut a.skip_last, self.skip_last);
        if let Some(e) = &self.first_stroke {
            a.first_stroke = e.apply(a.first_stroke.clone());
        }
        if let Some(e) = &self.next_stroke {
            a.next_stroke = e.apply(a.next_stroke.clone());
        }
        a
    }
}

/// Whether row, column or line `i` of `n` lies outside a pattern's skips.
fn unskipped(i: usize, n: usize, skip_first: u32, skip_last: u32) -> bool {
    i >= skip_first as usize && i < n.saturating_sub(skip_last as usize)
}

/// The owner cells of `t`, each once, with their last row and last logical column.
fn owner_cells(t: &Table) -> Vec<(usize, usize, usize, usize)> {
    let (nr, nc) = (t.nrows(), t.ncols());
    let owners = t.owners();
    (0..nr)
        .flat_map(|r| (0..nc).map(move |c| (r, c)))
        .filter(|&(r, c)| owners.get(r * nc + c) == Some(&(r, c)))
        .filter_map(|(r, c)| {
            let cell = t.cell(r, c)?;
            let last_row = (r + cell.row_span.max(1) as usize).min(nr) - 1;
            let last_col = (c + cell.col_span.max(1) as usize).min(nc) - 1;
            Some((r, c, last_row, last_col))
        })
        .collect()
}

/// Edge `side` (top, left, bottom, right) of the cell at (r, c) no longer supplies its stroke, so
/// the table's pattern or border draws there. The stroke resets too: IDML export writes any
/// non-default edge and import defines it again, and the edge would return once the pattern is off.
fn release_edge(t: &mut Table, r: usize, c: usize, side: usize) {
    if let Some(cell) = t.cell_mut(r, c) {
        cell.strokes[side] = CellStroke::default();
        cell.stroke_defined[side] = false;
        cell.border_overrides[side] = false;
        cell.stroke_priorities[side] = 0;
    }
}

fn clear_fill(t: &mut Table, r: usize, c: usize) {
    if let Some(cell) = t.cell_mut(r, c) {
        cell.fill = designcraft_color::swatch::NONE.into();
        cell.fill_tint = 1.0;
        cell.gradient_angle = None;
    }
}

/// Which keys of a `preserveLocal: false` call clear the cells' own formatting.
#[derive(Default)]
struct Release {
    row_fills: bool,
    column_fills: bool,
    row_strokes: bool,
    column_strokes: bool,
    border: bool,
}

/// Preserve Local Formatting off: the cells' own fills and edges give way where the table's new
/// patterns and border (already in `t.options`) govern.
fn release_local(t: &mut Table, what: &Release) {
    let body = t.body_rows();
    let (nb, nc) = (body.len(), t.ncols());
    // Physical side indices of a logical column's start and end edges.
    let (start, end) = if t.options.direction == TextDirection::RightToLeft { (3, 1) } else { (1, 3) };
    let cells = owner_cells(t);
    let o = t.options.clone();
    for &(r, c, last_row, last_col) in &cells {
        let row_fill =
            what.row_fills && o.alt_rows.as_ref().is_some_and(|a| body.contains(&r) && unskipped(r - body.start, nb, a.skip_first, a.skip_last));
        let column_fill = what.column_fills && o.alt_cols.as_ref().is_some_and(|a| unskipped(c, nc, a.skip_first, a.skip_last));
        if row_fill || column_fill {
            clear_fill(t, r, c);
        }
        if let Some(a) = o.row_strokes.as_ref().filter(|_| what.row_strokes) {
            // Body row i governs the line below it, for every body row but the last.
            let governs = |row: usize| body.contains(&row) && row + 1 < body.end && a.stroke_for(row - body.start, nb.saturating_sub(1)).is_some();
            if governs(last_row) {
                release_edge(t, r, c, 2);
            }
            if r > 0 && governs(r - 1) {
                release_edge(t, r, c, 0);
            }
        }
        if let Some(a) = o.column_strokes.as_ref().filter(|_| what.column_strokes) {
            // Logical column j governs the line on its end side, for every column but the last.
            let governs = |col: usize| col + 1 < nc && a.stroke_for(col, nc.saturating_sub(1)).is_some();
            if governs(last_col) {
                release_edge(t, r, c, end);
            }
            if c > 0 && governs(c - 1) {
                release_edge(t, r, c, start);
            }
        }
        if what.border {
            let perimeter = [(0, r == 0), (start, c == 0), (2, last_row + 1 == t.nrows()), (end, last_col + 1 == nc)];
            for (side, on) in perimeter {
                if on && let Some(cell) = t.cell_mut(r, c) {
                    cell.border_overrides[side] = false;
                }
            }
        }
    }
}

pub(super) fn options(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, CMD)?;
    let doc = &s.doc()?.doc;
    let border = match p.get("border").filter(|v| !v.is_null()) {
        Some(b) => Some(StrokeEdit::parse(doc, b, CMD)?),
        None => None,
    };
    let row_strokes = StrokesEdit::parse(doc, p, "rowStrokes")?;
    let column_strokes = StrokesEdit::parse(doc, p, "columnStrokes")?;
    let preserve_local = match p.get("preserveLocal") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(CMD, "preserveLocal must be true or false")),
    };
    let set = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    let release = (!preserve_local).then(|| Release {
        row_fills: set("altRows"),
        column_fills: set("altCols"),
        row_strokes: set("rowStrokes"),
        column_strokes: set("columnStrokes"),
        border: border.is_some(),
    });
    let current = doc.story(g.story).and_then(|x| x.tables.get(&g.table)).ok_or_else(|| bad(CMD, "no table"))?;
    let mut t = (**current).clone();
    let o = &mut t.options;
    if let Some(v) = p.get("direction") {
        o.direction = serde_json::from_value(v.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    }
    if let Some(b) = &border {
        o.border = b.apply(o.border.clone());
        o.borders = Default::default();
    }
    o.space_before = f64_or(p, "spaceBefore", o.space_before);
    o.space_after = f64_or(p, "spaceAfter", o.space_after);
    if let Some(b) = p.get("repeatHeader").and_then(Value::as_bool) {
        o.repeat_header = b;
    }
    if let Some(b) = p.get("repeatFooter").and_then(Value::as_bool) {
        o.repeat_footer = b;
    }
    if let Some(v) = p.get("altRows") {
        o.alt_rows = parse_alt(v);
    }
    if let Some(v) = p.get("altCols") {
        o.alt_cols = parse_alt(v);
    }
    if let Some(e) = row_strokes {
        o.row_strokes = e.map(|e| e.apply(o.row_strokes.as_ref()));
    }
    if let Some(e) = column_strokes {
        o.column_strokes = e.map(|e| e.apply(o.column_strokes.as_ref()));
    }
    // At most 100 of each, as in `table.insert`: the rows the table lacks are added below.
    let h = p.get("headerRows").and_then(Value::as_u64).map(|v| v.min(100) as usize);
    let f = p.get("footerRows").and_then(Value::as_u64).map(|v| v.min(100) as usize);
    if h.is_some() || f.is_some() {
        let (h, f) = (h.unwrap_or(t.header_rows()), f.unwrap_or(t.footer_rows()));
        // Add rows when there aren't enough for the requested header/footer plus one body row.
        let need = h + f + 1;
        if t.nrows() < need {
            let at = t.nrows();
            t.insert_rows(at, need - at);
        }
        t.set_header_footer(h, f);
    }
    // After the header and footer rows are set: they decide which rows are body rows.
    if let Some(r) = &release {
        release_local(&mut t, r);
    }
    // A call that changes nothing (a repeat) leaves the document, and the undo history, alone.
    if t == **current {
        return Ok(json!({"options": t.options}));
    }
    edit_table(s, &g, CMD, move |table| {
        *table = t;
        Ok(json!({"options": table.options}))
    })
}

/// The owner cells, sorted and deduplicated, that any composed fragment of `t` marks overset
/// (repeated header and footer copies included).
pub(crate) fn overset_owners(cs: &compose::ComposedStory, t: &Table) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = cs
        .frames
        .iter()
        .flat_map(|f| &f.tables)
        .filter(|f| f.table == t.id)
        .flat_map(|f| &f.cells)
        .filter(|c| c.overset)
        .map(|c| (c.row, c.col))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

pub(super) fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, "table.get")?;
    let st = s.doc()?;
    let t = st.doc.story(g.story).and_then(|x| x.tables.get(&g.table)).ok_or_else(|| bad("table.get", "no table"))?;
    let mut out = json!({
        "story": g.story.0, "table": g.table, "anchor": st.doc.story(g.story).and_then(|x| x.table_anchor(g.table)),
        "rows": t.rows, "columns": t.columns, "headerRows": t.header_rows(), "footerRows": t.footer_rows(),
        "options": t.options, "range": g.range, "style": t.style,
        "oversetCells": overset_owners(&s.cache.get(&st.doc, g.story, None), t),
    });
    if p.get("cells").and_then(Value::as_bool) != Some(false) {
        let owners = t.owners();
        let cells: Vec<Value> = (0..t.nrows())
            .flat_map(|r| (0..t.ncols()).map(move |c| (r, c)))
            .filter(|&(r, c)| owners[r * t.ncols() + c] == (r, c))
            .filter_map(|(r, c)| {
                let cell = t.cell(r, c)?;
                let mut v = json!({"row": r, "col": c, "rowSpan": cell.row_span, "colSpan": cell.col_span, "text": cell.text.text, "fill": cell.fill,
                    "insets": cell.insets, "vj": cell.vj, "firstBaseline": cell.first_baseline, "firstBaselineMin": cell.first_baseline_min, "rotation": cell.rotation, "style": cell.style, "diagonal": cell.diagonal});
                if let Some(a) = cell.gradient_angle {
                    v["gradientAngle"] = json!(a);
                }
                Some(v)
            })
            .collect();
        out["cells"] = json!(cells);
    }
    Ok(out)
}
