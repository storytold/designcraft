use designcraft_doc::{AltStrokes, CellStroke, TextDirection};

use super::cell::StrokeEdit;
use super::structure::{MAX_BODY_ROWS, MAX_COLUMNS, MAX_HEADER_FOOTER_ROWS};
use super::target::{Tgt, clamp_selection, color_param, target};
use super::{AltFills, CellRange, Document, Result, Selection, Session, StoryId, Table, Value, bad, compose, f64_or, json};
use designcraft_doc::{Break, CaptionPosition, HeaderSide, StrokeOrder};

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

/// The patterns `preserveLocal` names, in the order [`preserve_local`] returns them.
const PRESERVE_KEYS: [&str; 5] = ["altRows", "altCols", "rowStrokes", "columnStrokes", "border"];

/// `preserveLocal`, per pattern of [`PRESERVE_KEYS`]: a bool for every pattern, or an object with a bool per pattern, a
/// missing key keeping that pattern's local formatting.
fn preserve_local(p: &Value) -> Result<[bool; 5]> {
    const MSG: &str = "preserveLocal must be true, false or {altRows?, altCols?, rowStrokes?, columnStrokes?, border?: bool}";
    match p.get("preserveLocal") {
        None | Some(Value::Null) => Ok([true; 5]),
        Some(Value::Bool(b)) => Ok([*b; 5]),
        Some(Value::Object(o)) => {
            if o.keys().any(|k| !PRESERVE_KEYS.contains(&k.as_str())) {
                return Err(bad(CMD, MSG));
            }
            let mut out = [true; 5];
            for (keep, key) in out.iter_mut().zip(PRESERVE_KEYS) {
                if let Some(v) = o.get(key) {
                    *keep = v.as_bool().ok_or_else(|| bad(CMD, MSG))?;
                }
            }
            Ok(out)
        }
        Some(_) => Err(bad(CMD, MSG)),
    }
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

/// An enum parameter by its serde name, or a bool; an unknown value errors with the accepted names.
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

/// A table size parameter: a non-negative number, rounded down, refused outside `lo..=hi`.
fn size_param(p: &Value, key: &str, lo: u64, hi: u64) -> Result<Option<usize>> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(v) => match v.as_f64().filter(|n| n.is_finite()).map(f64::floor) {
            Some(n) if n >= lo as f64 && n <= hi as f64 => Ok(Some(usize::try_from(n as u64).unwrap_or(usize::MAX))),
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
    let doc = &s.doc()?.doc;
    let border = match p.get("border").filter(|v| !v.is_null()) {
        Some(b) => Some(StrokeEdit::parse(doc, b, CMD)?),
        None => None,
    };
    let row_strokes = StrokesEdit::parse(doc, p, "rowStrokes")?;
    let column_strokes = StrokesEdit::parse(doc, p, "columnStrokes")?;
    let [keep_rows, keep_cols, keep_row_strokes, keep_column_strokes, keep_border] = preserve_local(p)?;
    let set = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    let what = Release {
        row_fills: set("altRows") && !keep_rows,
        column_fills: set("altCols") && !keep_cols,
        row_strokes: set("rowStrokes") && !keep_row_strokes,
        column_strokes: set("columnStrokes") && !keep_column_strokes,
        border: border.is_some() && !keep_border,
    };
    let release = (what.row_fills || what.column_fills || what.row_strokes || what.column_strokes || what.border).then_some(what);
    let current = doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or_else(|| bad(CMD, "no table"))?;
    let header_break: Option<Break> = enum_param(p, "headerBreak", "everyColumn, oncePerFrame or oncePerPage")?;
    let footer_break: Option<Break> = enum_param(p, "footerBreak", "everyColumn, oncePerFrame or oncePerPage")?;
    let stroke_order: Option<StrokeOrder> = enum_param(p, "strokeOrder", "bestJoins, rowsInFront, columnsInFront or legacy")?;
    let fit_to_frame: Option<bool> = enum_param(p, "fitToFrame", "true or false")?;
    let header_side: Option<HeaderSide> = enum_param(p, "headerColumnsSide", "left or right")?;
    let header_cols = count_param(p, "headerColumns", 0, MAX_COLUMNS)?;
    // A table imported or grown past the caps keeps its size: counts up to it are allowed.
    let as_u64 = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    let body_rows = size_param(p, "bodyRows", 1, MAX_BODY_ROWS.max(as_u64(current.body_rows().len())))?;
    let columns = size_param(p, "columns", 1, MAX_COLUMNS.max(as_u64(current.ncols())))?;
    let header_rows = count_param(p, "headerRows", 0, MAX_HEADER_FOOTER_ROWS)?;
    let footer_rows = count_param(p, "footerRows", 0, MAX_HEADER_FOOTER_ROWS)?;
    let caption = parse_caption(s, p)?;
    let apply = |t: &mut Table, moves: &mut Moves| -> Result<Value> {
        let set_columns = |t: &mut Table, moves: &mut Moves, n: usize| -> Result<()> {
            let before = t.ncols();
            let at = t.set_column_count(n).map_err(|e| bad(CMD, e))?;
            moves.cols.push(Shift::of(before, t.ncols(), at, at));
            Ok(())
        };
        let set_body = |t: &mut Table, moves: &mut Moves, n: usize| -> Result<()> {
            let (body, before) = (t.body_rows(), t.nrows());
            t.set_body_row_count(n).map_err(|e| bad(CMD, e))?;
            moves.rows.push(Shift::of(before, t.nrows(), body.end, body.start + n));
            Ok(())
        };
        // Every shrink before any growth, so the cell limit each growth checks sees the final
        // size: columns that go, then header and footer counts that drop (their rows turn into
        // body rows), then body rows that go; then header and footer rows that come, body rows
        // that come, and columns that come.
        let shrink = columns.filter(|&n| n < t.ncols());
        if let Some(n) = shrink {
            set_columns(t, moves, n)?;
        }
        let (h, f) = (t.header_rows(), t.footer_rows());
        let (header, footer) = (header_rows.unwrap_or(h), footer_rows.unwrap_or(f));
        if header < h || footer < f {
            t.set_header_footer_counts(header.min(h), footer.min(f)).map_err(|e| bad(CMD, e))?;
        }
        if let Some(n) = body_rows.filter(|&n| n < t.body_rows().len()) {
            set_body(t, moves, n)?;
        }
        if header > h || footer > f {
            t.set_header_footer_counts(header, footer).map_err(|e| bad(CMD, e))?;
            moves.rows.push(Shift::Insert(0, header.saturating_sub(h)));
        }
        if let Some(n) = body_rows.filter(|&n| n > t.body_rows().len()) {
            set_body(t, moves, n)?;
        }
        if let Some(n) = columns.filter(|_| shrink.is_none()) {
            set_columns(t, moves, n)?;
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
        o.space_before = f64_or(p, "spaceBefore", o.space_before).clamp(-MAX_TABLE_SPACE, MAX_TABLE_SPACE);
        o.space_after = f64_or(p, "spaceAfter", o.space_after).clamp(-MAX_TABLE_SPACE, MAX_TABLE_SPACE);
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
        if let Some(b) = fit_to_frame {
            o.fit_to_frame = b;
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
        if let Some(e) = &row_strokes {
            o.row_strokes = e.as_ref().map(|e| e.apply(o.row_strokes.as_ref()));
        }
        if let Some(e) = &column_strokes {
            o.column_strokes = e.as_ref().map(|e| e.apply(o.column_strokes.as_ref()));
        }
        // After the header and footer rows are set: they decide which rows are body rows.
        if let Some(r) = &release {
            release_local(t, r);
        }
        Ok(json!({"options": t.options}))
    };
    // The edit runs once, on a copy, which then replaces the table: a large table is copied once.
    // A call that changes nothing (a repeat) leaves the table, and the undo history, alone.
    let mut table = current.clone();
    let mut moves = Moves::default();
    let mut out = doc.styles.keep_region_styles(&mut table, |t| apply(t, &mut moves))?;
    if table != *current {
        replace_table_following(s, &g, table, &moves)?;
    }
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

/// Replace the target table with `table`, an edited copy, in one edit that may have inserted or
/// deleted rows and columns (`moves`): the selection follows the cells it was in, and only a
/// selection in removed cells moves to a neighbour.
fn replace_table_following(s: &mut Session, g: &Tgt, table: Table, moves: &Moves) -> Result<()> {
    s.edit(|d, sel| {
        let st = d.story_mut(g.story).ok_or_else(|| bad(CMD, "no story"))?;
        // The slot itself, not `find_table_mut`, which would copy the table only to overwrite it.
        let slot = st.table_host_mut(g.table).and_then(|host| host.tables.get_mut(&g.table)).ok_or_else(|| bad(CMD, "no table"))?;
        *slot = std::sync::Arc::new(table);
        moves.follow(sel, g.story, g.table);
        clamp_selection(d, sel);
        Ok(())
    })
}

/// The owner cells, sorted and deduplicated, that any composed fragment of `t` marks overset
/// (repeated header and footer copies, and fragments nested in cells, included).
pub(crate) fn overset_owners(cs: &compose::ComposedStory, t: &Table) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = cs
        .frames
        .iter()
        .flat_map(|ft| compose::placed_table_frags(ft, t.id))
        .flat_map(|(f, ..)| &f.cells)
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
                let mut v = json!({"row": r, "col": c, "rowSpan": cell.row_span, "colSpan": cell.col_span, "text": cell.text.text, "fill": cell.fill,
                    "insets": cell.insets, "vj": cell.vj, "firstBaseline": cell.first_baseline, "firstBaselineMin": cell.first_baseline_min, "rotation": cell.rotation, "style": cell.style, "diagonal": cell.diagonal,
                    "tables": tables});
                if let Some(a) = cell.gradient_angle {
                    v["gradientAngle"] = json!(a);
                }
                if cell.direct_style().is_some() {
                    v["direct"] = json!(true);
                }
                if cell.unlinked {
                    v["unlinked"] = json!(true);
                }
                Some(v)
            })
            .collect();
        out["cells"] = json!(cells);
    }
    Ok(out)
}
