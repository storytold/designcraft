use super::cell::StrokeEdit;
use super::structure::{MAX_BODY_ROWS, MAX_COLUMNS, MAX_HEADER_FOOTER_ROWS};
use super::target::{Tgt, clamp_selection, color_param, target};
use super::{AltFills, CellRange, Result, Selection, Session, StoryId, Table, Value, bad, compose, f64_or, json};
use designcraft_doc::{Break, CaptionPosition, CellStroke, HeaderSide, StrokeOrder};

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

const CMD: &str = "table.options";

/// An enum parameter by its serde name; an unknown value errors with the accepted names.
fn enum_param<T: serde::de::DeserializeOwned>(p: &Value, key: &str, accepted: &str) -> Result<Option<T>> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|_| bad(CMD, format!("`{key}` must be {accepted}"))),
    }
}

/// A count parameter: a non-negative number, rounded down and clamped into `lo..=hi`.
fn count_param(p: &Value, key: &str, lo: u64, hi: u64) -> Result<Option<usize>> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() && n >= 0.0 => Ok(Some(usize::try_from((n.floor().min(hi as f64) as u64).max(lo)).unwrap_or(usize::MAX))),
            _ => Err(bad(CMD, format!("`{key}` must be a whole number from {lo} to {hi}"))),
        },
    }
}

/// The `caption` parameter of `table.options`, checked before anything is edited.
pub(super) struct CaptionEdit {
    /// The number of caption paragraphs wanted (0–20).
    pub(super) paragraphs: Option<usize>,
    pub(super) position: Option<CaptionPosition>,
    /// The paragraph style of the paragraphs this edit adds; `None` copies the anchor paragraph's format.
    pub(super) style: Option<String>,
}

fn parse_caption(s: &Session, p: &Value) -> Result<Option<CaptionEdit>> {
    let Some(c) = p.get("caption").filter(|v| !v.is_null()) else { return Ok(None) };
    if !c.is_object() {
        return Err(bad(CMD, "`caption` must be an object {paragraphs?, position?, style?}"));
    }
    let style = match c.get("style").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => {
            let name = v.as_str().ok_or_else(|| bad(CMD, "`caption.style` must be a paragraph style name"))?;
            if s.doc()?.doc.styles.para(name).is_none() {
                return Err(bad(CMD, format!("no paragraph style `{name}`")));
            }
            Some(name.to_string())
        }
    };
    let paragraphs = count_param(c, "paragraphs", 0, MAX_CAPTION_PARAGRAPHS)
        .map_err(|_| bad(CMD, format!("`caption.paragraphs` must be a whole number from 0 to {MAX_CAPTION_PARAGRAPHS}")))?;
    let position = enum_param(c, "position", "before or after").map_err(|_| bad(CMD, "`caption.position` must be before or after"))?;
    Ok(Some(CaptionEdit { paragraphs, position, style }))
}

pub(super) const MAX_CAPTION_PARAGRAPHS: u64 = 20;

pub(super) fn options(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, CMD)?;
    let border = match p.get("border").filter(|v| !v.is_null()) {
        Some(b) => Some(StrokeEdit::parse(&s.doc()?.doc, b, CMD)?),
        None => None,
    };
    let header_break: Option<Break> = enum_param(p, "headerBreak", "everyColumn, oncePerFrame or oncePerPage")?;
    let footer_break: Option<Break> = enum_param(p, "footerBreak", "everyColumn, oncePerFrame or oncePerPage")?;
    let stroke_order: Option<StrokeOrder> = enum_param(p, "strokeOrder", "bestJoins, rowsInFront, columnsInFront or legacy")?;
    let header_side: Option<HeaderSide> = enum_param(p, "headerColumnsSide", "left or right")?;
    let header_cols = count_param(p, "headerColumns", 0, MAX_COLUMNS)?;
    let body_rows = count_param(p, "bodyRows", 1, MAX_BODY_ROWS)?;
    let columns = count_param(p, "columns", 1, MAX_COLUMNS)?;
    let header_rows = count_param(p, "headerRows", 0, MAX_HEADER_FOOTER_ROWS)?;
    let footer_rows = count_param(p, "footerRows", 0, MAX_HEADER_FOOTER_ROWS)?;
    let caption = parse_caption(s, p)?;
    let p = p.clone();
    let mut out = edit_table_following(s, &g, |t, moves| {
        // Header and footer counts first: lowering one turns rows into body rows, which the body
        // count then settles.
        if header_rows.is_some() || footer_rows.is_some() {
            let h = t.header_rows();
            let header = header_rows.unwrap_or(h);
            t.set_header_footer_counts(header, footer_rows.unwrap_or(t.footer_rows())).map_err(|e| bad(CMD, e))?;
            moves.rows.push(Shift::Insert(0, header.saturating_sub(h)));
        }
        if let Some(n) = body_rows {
            let (body, before) = (t.body_rows(), t.nrows());
            t.set_body_row_count(n);
            moves.rows.push(Shift::of(before, t.nrows(), body.end, body.start + n));
        }
        if let Some(n) = columns {
            let before = t.ncols();
            let at = t.set_column_count(n);
            moves.cols.push(Shift::of(before, t.ncols(), at, at));
        }
        let ncols = t.ncols();
        let o = &mut t.options;
        if let Some(v) = p.get("direction") {
            o.direction = serde_json::from_value(v.clone()).map_err(|e| bad(CMD, e.to_string()))?;
        }
        if let Some(b) = &border {
            // Each side keeps the properties the edit leaves alone.
            let sides: [Option<CellStroke>; 4] = std::array::from_fn(|i| Some(b.apply(o.border_for(i).clone())));
            o.border = b.apply(o.border.clone());
            o.borders = sides;
        }
        o.space_before = f64_or(&p, "spaceBefore", o.space_before).clamp(-MAX_TABLE_SPACE, MAX_TABLE_SPACE);
        o.space_after = f64_or(&p, "spaceAfter", o.space_after).clamp(-MAX_TABLE_SPACE, MAX_TABLE_SPACE);
        if let Some(b) = p.get("repeatHeader").and_then(Value::as_bool) {
            o.repeat_header = b;
        }
        if let Some(b) = p.get("repeatFooter").and_then(Value::as_bool) {
            o.repeat_footer = b;
        }
        if let Some(b) = header_break {
            o.header_break = b;
        }
        if let Some(b) = footer_break {
            o.footer_break = b;
        }
        if let Some(b) = p.get("skipFirstHeader").and_then(Value::as_bool) {
            o.skip_first_header = b;
        }
        if let Some(b) = p.get("skipLastFooter").and_then(Value::as_bool) {
            o.skip_last_footer = b;
        }
        if let Some(v) = stroke_order {
            o.stroke_order = v;
        }
        if let Some(v) = header_side {
            o.header_cols_side = v;
        }
        if let Some(n) = header_cols {
            o.header_cols = u32::try_from(n).unwrap_or(u32::MAX);
        }
        o.header_cols = o.header_cols.min(u32::try_from(ncols.saturating_sub(1)).unwrap_or(u32::MAX));
        if let Some(v) = p.get("altRows") {
            o.alt_rows = parse_alt(v);
        }
        if let Some(v) = p.get("altCols") {
            o.alt_cols = parse_alt(v);
        }
        Ok(json!({"options": t.options}))
    })?;
    if let Some(c) = &caption {
        super::caption::apply(s, &g, c)?;
    }
    let st = s.doc()?;
    let table = st.doc.story(g.story).and_then(|x| x.find_table(g.table));
    let position = table.map(|t| t.options.caption_position);
    // The options as the caption edit left them.
    if let Some(t) = table {
        out["options"] = json!(t.options);
    }
    let paragraphs = super::caption::paragraphs(&st.doc, g.story, g.table).len();
    out["caption"] = json!({"position": position, "paragraphs": paragraphs});
    Ok(out)
}

/// Space Before / Space After limit, in points.
const MAX_TABLE_SPACE: f64 = 1000.0;

/// How a structure change moves a table's rows or columns.
#[derive(Clone, Copy)]
enum Shift {
    /// `n` were inserted before index `at`.
    Insert(usize, usize),
    /// `n` were deleted from index `at` on. A selection in them goes to the one before.
    Delete(usize, usize),
}

impl Shift {
    /// The change from `before` to `now` rows or columns: an insertion at `ins` or a deletion
    /// from `del`.
    fn of(before: usize, now: usize, ins: usize, del: usize) -> Self {
        if now >= before { Shift::Insert(ins, now - before) } else { Shift::Delete(del, before - now) }
    }

    fn map(self, i: usize) -> usize {
        match self {
            Shift::Insert(at, n) if i >= at => i + n,
            Shift::Delete(at, n) if i >= at + n => i - n,
            Shift::Delete(at, _) if i >= at => at.saturating_sub(1),
            _ => i,
        }
    }
}

/// The row and column moves of one `table.options` call, in the order they happened.
#[derive(Default)]
struct Moves {
    rows: Vec<Shift>,
    cols: Vec<Shift>,
}

impl Moves {
    fn row(&self, r: usize) -> usize {
        self.rows.iter().fold(r, |r, s| s.map(r))
    }

    fn col(&self, c: usize) -> usize {
        self.cols.iter().fold(c, |c, s| s.map(c))
    }

    /// Keep the cell selection and a caret in table `table` on the cells they were in.
    fn follow(&self, sel: &mut Selection, story: StoryId, table: u64) {
        if let Some(ts) = sel.cells.as_mut().filter(|ts| ts.story == story && ts.table == table) {
            let r = ts.range;
            ts.range = CellRange::new(self.row(r.r0), self.col(r.c0), self.row(r.r1), self.col(r.c1));
        }
        if let Some(c) =
            sel.text.as_mut().filter(|t| t.story == story).and_then(|t| t.cell.as_mut()).filter(|c| c.table == table && c.footnote_id().is_none())
        {
            c.row = self.row(c.row);
            c.col = self.col(c.col);
        }
    }
}

/// `edit_table` for an edit that may insert or delete rows and columns: the selection follows
/// the cells it was in, and only a selection in removed cells moves to a neighbour.
fn edit_table_following<T>(s: &mut Session, g: &Tgt, f: impl FnOnce(&mut Table, &mut Moves) -> Result<T>) -> Result<T> {
    s.edit(|d, sel| {
        let st = d.story_mut(g.story).ok_or_else(|| bad(CMD, "no story"))?;
        let t = st.find_table_mut(g.table).ok_or_else(|| bad(CMD, "no table"))?;
        let mut moves = Moves::default();
        let r = f(t, &mut moves)?;
        moves.follow(sel, g.story, g.table);
        clamp_selection(d, sel);
        Ok(r)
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
    let story = st.doc.story(g.story).ok_or_else(|| bad("table.get", "no story"))?;
    let t = story.find_table(g.table).ok_or_else(|| bad("table.get", "no table"))?;
    // A nested table's anchor is in its parent cell's text.
    let parent = story.table_parent(g.table).flatten();
    let anchor = st.doc.text_story(g.story, parent).and_then(|x| x.table_anchor(g.table));
    let mut out = json!({
        "story": g.story.0, "table": g.table, "anchor": anchor,
        "parent": parent.map(|c| json!({"table": c.table, "row": c.row, "col": c.col})),
        "rows": t.rows, "columns": t.columns, "headerRows": t.header_rows(), "footerRows": t.footer_rows(),
        "bodyRows": t.nrows().saturating_sub(t.header_rows() + t.footer_rows()),
        "headerColumns": t.options.header_cols, "headerColumnsSide": t.options.header_cols_side,
        "options": t.options, "range": g.range, "style": t.style,
        "oversetCells": overset_owners(&s.cache.get(&st.doc, g.story, None), t),
    });
    let host = story.table_host(g.table);
    let ranges = host.map(designcraft_doc::Story::para_ranges).unwrap_or_default();
    let caption: Vec<Value> = super::caption::paragraphs(&st.doc, g.story, g.table)
        .into_iter()
        .map(|i| {
            let text = host.zip(ranges.get(i)).and_then(|(h, r)| h.text.get(r.clone())).unwrap_or_default();
            json!({"index": i, "text": text})
        })
        .collect();
    out["caption"] = json!({"position": t.options.caption_position, "paragraphs": caption});
    if p.get("cells").and_then(Value::as_bool) != Some(false) {
        let owners = t.owners();
        let cells: Vec<Value> = (0..t.nrows())
            .flat_map(|r| (0..t.ncols()).map(move |c| (r, c)))
            .filter(|&(r, c)| owners[r * t.ncols() + c] == (r, c))
            .filter_map(|(r, c)| {
                let cell = t.cell(r, c)?;
                let tables: Vec<u64> = cell.text.paras.iter().filter_map(|p| p.table).filter(|id| cell.text.tables.contains_key(id)).collect();
                Some(json!({"row": r, "col": c, "rowSpan": cell.row_span, "colSpan": cell.col_span, "text": cell.text.text, "fill": cell.fill,
                    "insets": cell.insets, "vj": cell.vj, "firstBaseline": cell.first_baseline, "firstBaselineMin": cell.first_baseline_min, "rotation": cell.rotation, "style": cell.style, "diagonal": cell.diagonal,
                    "tables": tables}))
            })
            .collect();
        out["cells"] = json!(cells);
    }
    Ok(out)
}
