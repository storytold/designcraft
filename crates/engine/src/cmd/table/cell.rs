use super::sizing::KeepEdit;
use super::target::{Tgt, clamp_selection, target};
use super::{
    CellRange, CellStroke, DiagonalLines, Document, Result, RowHeightMode, Session, StrokeType, Table, Value, VerticalJustification, bad, compose,
    json, str_param,
};
use designcraft_doc::StartParagraph;

/// Refuses an `edges` parameter that `table.setCell` would refuse (unknown names, none chosen),
/// so a caller can check it before changing anything else.
pub(crate) fn check_stroke_edges(v: Option<&Value>, cmd: &str) -> Result<()> {
    EdgeSel::parse(v, cmd).map(|_| ())
}

/// Cell edges chosen for a stroke edit: the target range's four outer sides (physical left and
/// right) and the lines between its rows and columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct EdgeSel {
    top: bool,
    left: bool,
    bottom: bool,
    right: bool,
    inner_h: bool,
    inner_v: bool,
}

impl EdgeSel {
    const ALL: EdgeSel = EdgeSel { top: true, left: true, bottom: true, right: true, inner_h: true, inner_v: true };

    fn parse(v: Option<&Value>, cmd: &str) -> Result<EdgeSel> {
        let names: Vec<&Value> = match v {
            None | Some(Value::Null) => return Ok(EdgeSel::ALL),
            Some(Value::Array(a)) => a.iter().collect(),
            Some(v) => vec![v],
        };
        let mut e = EdgeSel::default();
        for n in names {
            match n.as_str() {
                Some("all") => e = EdgeSel::ALL,
                Some("outer") => (e.top, e.left, e.bottom, e.right) = (true, true, true, true),
                Some("inner") => (e.inner_h, e.inner_v) = (true, true),
                Some("top") => e.top = true,
                Some("left") => e.left = true,
                Some("bottom") => e.bottom = true,
                Some("right") => e.right = true,
                Some("innerHorizontal") => e.inner_h = true,
                Some("innerVertical") => e.inner_v = true,
                _ => return Err(bad(cmd, format!("unknown edge {n}; use all|outer|inner|top|left|bottom|right|innerHorizontal|innerVertical"))),
            }
        }
        if e == EdgeSel::default() {
            return Err(bad(cmd, "no edges chosen"));
        }
        Ok(e)
    }

    /// Which sides (top, left, bottom, right) of the cell at `(r, c)` with `spans` are chosen
    /// within `rg`. Left and right are physical sides, also in RTL tables.
    fn sides(&self, rg: CellRange, (r, c): (usize, usize), spans: (u32, u32), rtl: bool) -> [bool; 4] {
        let last_row = r.saturating_add((spans.0.max(1) - 1) as usize);
        let last_col = c.saturating_add((spans.1.max(1) - 1) as usize);
        let (start, end) = (c <= rg.c0, last_col >= rg.c1);
        let (left_outer, right_outer) = if rtl { (end, start) } else { (start, end) };
        [
            if r <= rg.r0 { self.top } else { self.inner_h },
            if left_outer { self.left } else { self.inner_v },
            if last_row >= rg.r1 { self.bottom } else { self.inner_h },
            if right_outer { self.right } else { self.inner_v },
        ]
    }
}

/// A finite number in `lo..=hi`, or an error naming `key`.
fn num_in(v: &Value, key: &str, lo: f64, hi: f64, cmd: &str) -> Result<Option<f64>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => match x.as_f64() {
            Some(n) if n.is_finite() && (lo..=hi).contains(&n) => Ok(Some(n)),
            _ => Err(bad(cmd, format!("{key} must be a number from {lo} to {hi}"))),
        },
    }
}

/// `true` or `false`, or an error naming `key`.
fn bool_in(v: &Value, key: &str, cmd: &str) -> Result<Option<bool>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(cmd, format!("{key} must be true or false"))),
    }
}

/// The largest cell inset, as in Cell Options.
const MAX_INSET: f64 = 8640.0;

/// An inset edit: the sides it sets (top, left, bottom, right). A number sets all four, `[t,l,b,r]` each, and
/// `{top?,left?,bottom?,right?}` only the sides it names, so one side can be set on cells whose other sides differ.
/// `None` when `key` is absent; `Some(None)` when it is null.
fn insets_in(p: &Value, key: &str, cmd: &str) -> Result<Option<Option<[Option<f64>; 4]>>> {
    let side = |x: &Value| match x.as_f64() {
        Some(n) if n.is_finite() => Ok(n.clamp(0.0, MAX_INSET)),
        _ => Err(bad(cmd, format!("{key} must be numbers"))),
    };
    let sides = match p.get(key) {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(None)),
        Some(n @ Value::Number(_)) => [Some(side(n)?); 4],
        Some(Value::Array(a)) if a.len() == 4 => [Some(side(&a[0])?), Some(side(&a[1])?), Some(side(&a[2])?), Some(side(&a[3])?)],
        Some(Value::Object(o)) => {
            if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "top" | "left" | "bottom" | "right")) {
                return Err(bad(cmd, format!("{key}: unknown side `{k}`; use top, left, bottom or right")));
            }
            let mut out = [None; 4];
            for (i, name) in ["top", "left", "bottom", "right"].into_iter().enumerate() {
                out[i] = match o.get(name) {
                    None | Some(Value::Null) => None,
                    Some(x) => Some(side(x)?),
                };
            }
            out
        }
        Some(_) => return Err(bad(cmd, format!("{key} must be a number, [top, left, bottom, right] or {{top?, left?, bottom?, right?}}"))),
    };
    Ok(Some(Some(sides)))
}

/// `base` with the sides `edit` sets.
fn edit_insets(mut base: [f64; 4], edit: &[Option<f64>; 4]) -> [f64; 4] {
    for (b, e) in base.iter_mut().zip(edit) {
        if let Some(v) = e {
            *b = *v;
        }
    }
    base
}

/// `rowOptions` of `table.setCell`: Cell Options › Rows and Columns for the target rows.
struct RowEdit {
    height: Option<f64>,
    mode: Option<RowHeightMode>,
    max_height: Option<f64>,
    keep_with_next: Option<bool>,
    start: Option<StartParagraph>,
}

impl RowEdit {
    fn parse(v: &Value, cmd: &str) -> Result<RowEdit> {
        if !v.is_object() {
            return Err(bad(cmd, "rowOptions must be an object"));
        }
        let height = match v.get("height") {
            None | Some(Value::Null) => None,
            Some(h) => Some(h.as_f64().filter(|h| h.is_finite()).ok_or_else(|| bad(cmd, "rowOptions.height must be a number"))?.clamp(0.0, 10000.0)),
        };
        let mode = match v.get("mode") {
            None | Some(Value::Null) => None,
            Some(m) => Some(match m.as_str() {
                Some("atLeast") => RowHeightMode::AtLeast,
                Some("exactly") => RowHeightMode::Exactly,
                _ => return Err(bad(cmd, format!("unknown mode `{}`", m.as_str().map_or_else(|| m.to_string(), str::to_owned)))),
            }),
        };
        let max_height = match v.get("maxHeight") {
            None | Some(Value::Null) => None,
            Some(m) => match m.as_f64() {
                Some(n) if n.is_finite() && (0.0..=10000.0).contains(&n) => Some(n),
                _ => return Err(bad(cmd, "rowOptions.maxHeight must be a number from 0 to 10000")),
            },
        };
        let start = match v.get("start") {
            None | Some(Value::Null) => None,
            Some(x) => Some(match x.as_str() {
                Some("anywhere") => StartParagraph::Anywhere,
                Some("nextColumn") => StartParagraph::NextColumn,
                Some("nextFrame") => StartParagraph::NextFrame,
                Some("nextPage") => StartParagraph::NextPage,
                Some("nextOddPage") => StartParagraph::NextOddPage,
                Some("nextEvenPage") => StartParagraph::NextEvenPage,
                _ => return Err(bad(cmd, format!("unknown start `{}`", x.as_str().map_or_else(|| x.to_string(), str::to_owned)))),
            }),
        };
        Ok(RowEdit { height, mode, max_height, keep_with_next: bool_in(v, "keepWithNext", cmd)?, start })
    }

    /// Sets the height options, which every kind of row takes. Keep Options go through
    /// [`RowEdit::keep_edit`].
    fn apply_heights(&self, row: &mut designcraft_doc::Row) {
        if let Some(h) = self.height {
            row.height = h;
        }
        if let Some(m) = self.mode {
            row.mode = m;
        }
        if let Some(m) = self.max_height {
            row.max_height = m;
        }
    }

    /// The Keep Options edit for the rows of `g`, if this edit names one. It is refused where
    /// `table.setKeepOptions` refuses it.
    fn keep_edit(&self, doc: &Document, g: &Tgt, cmd: &str) -> Result<Option<KeepEdit>> {
        if self.start.is_none() && self.keep_with_next.is_none() {
            return Ok(None);
        }
        KeepEdit::plan(doc, g, self.start, self.keep_with_next, cmd).map(Some)
    }
}

/// `columnOptions` of `table.setCell`: the target columns' width.
fn column_width_in(p: &Value, cmd: &str) -> Result<Option<f64>> {
    let Some(v) = p.get("columnOptions").filter(|v| !v.is_null()) else { return Ok(None) };
    if !v.is_object() {
        return Err(bad(cmd, "columnOptions must be an object"));
    }
    match v.get("width") {
        None | Some(Value::Null) => Ok(None),
        Some(w) => {
            let w = w.as_f64().filter(|w| w.is_finite()).ok_or_else(|| bad(cmd, "columnOptions.width must be a number"))?;
            Ok(Some(w.clamp(3.0, 10000.0)))
        }
    }
}

/// A swatch of the document (or [None]), or an error naming `key`.
fn swatch_in(doc: &Document, v: &Value, keys: &[&str], cmd: &str) -> Result<Option<String>> {
    let Some((key, x)) = keys.iter().find_map(|k| v.get(*k).filter(|x| !x.is_null()).map(|x| (*k, x))) else { return Ok(None) };
    let name = x.as_str().ok_or_else(|| bad(cmd, format!("{key} must be a swatch name")))?;
    if name != designcraft_color::swatch::NONE && doc.swatch(name).is_none() {
        return Err(bad(cmd, format!("no swatch `{name}`")));
    }
    Ok(Some(name.to_string()))
}

/// The cell stroke type names of `type`.
const CELL_STROKE_TYPES: &[&str] =
    &["solid", "dashed", "dotted", "thickThin", "thinThick", "thinThin", "thickThick", "thinThickThin", "thickThinThick", "wavy", "hashed"];

/// The attributes a stroke edit sets. A plain `"dashed"` gets a pattern scaled to the
/// resulting weight of each edge.
pub(super) struct StrokeEdit {
    attrs: designcraft_doc::CellStrokeAttrs,
    scaled_dashes: bool,
}

impl StrokeEdit {
    pub(super) fn parse(doc: &Document, v: &Value, cmd: &str) -> Result<StrokeEdit> {
        if !v.is_object() {
            return Err(bad(cmd, "stroke must be an object"));
        }
        let mut attrs = designcraft_doc::CellStrokeAttrs {
            weight: num_in(v, "weight", 0.0, 1000.0, cmd)?,
            color: swatch_in(doc, v, &["color"], cmd)?,
            tint: num_in(v, "tint", 0.0, 1.0, cmd)?.map(|t| t as f32),
            gap_color: swatch_in(doc, v, &["gapColor", "gapSwatch"], cmd)?,
            gap_tint: num_in(v, "gapTint", 0.0, 1.0, cmd)?.map(|t| t as f32),
            kind: None,
            overprint: bool_in(v, "overprint", cmd)?,
            gap_overprint: bool_in(v, "gapOverprint", cmd)?,
        };
        let mut scaled_dashes = false;
        match v.get("type") {
            None | Some(Value::Null) => {}
            Some(Value::String(name)) if name == "dashed" => {
                scaled_dashes = true;
                attrs.kind = Some(StrokeType::Dashed { pattern: Vec::new() });
            }
            Some(Value::String(name)) if CELL_STROKE_TYPES.contains(&name.as_str()) => {
                attrs.kind = Some(serde_json::from_value(json!({"kind": name})).map_err(|e| bad(cmd, e.to_string()))?);
            }
            Some(t @ Value::Object(_)) => {
                let kind: StrokeType = serde_json::from_value(t.clone()).map_err(|e| bad(cmd, format!("bad stroke type: {e}")))?;
                let finite = |v: &[f64]| v.len() <= 64 && v.iter().all(|x| x.is_finite() && *x >= 0.0);
                match &kind {
                    StrokeType::Dashed { pattern } if !StrokeType::valid_dash_pattern(pattern) => {
                        return Err(bad(cmd, "a dash pattern needs 1 to 64 lengths, each 0 or 0.1 to 10000 pt, not all 0"));
                    }
                    StrokeType::Stripes { bands } if bands.len() > 64 || !bands.iter().all(|(a, b)| finite(&[*a, *b])) => {
                        return Err(bad(cmd, "stripes need up to 64 bands of non-negative numbers"));
                    }
                    StrokeType::Style { name } if !doc.stroke_styles.iter().any(|s| s.name == *name) => {
                        return Err(bad(cmd, format!("no stroke style `{name}`")));
                    }
                    _ => {}
                }
                attrs.kind = Some(kind);
            }
            Some(other) => return Err(bad(cmd, format!("unknown stroke type {other}"))),
        }
        Ok(StrokeEdit { attrs, scaled_dashes })
    }

    pub(super) fn apply(&self, mut base: CellStroke) -> CellStroke {
        self.attrs.apply_to(&mut base);
        if self.scaled_dashes {
            let w = base.weight.max(1.0);
            base.kind = StrokeType::Dashed { pattern: vec![w * 3.0, w * 2.0] };
        }
        base
    }
}

/// A `diagonal` edit of `table.setCell`: the lines, their stroke attributes and Draw.
struct DiagonalEdit {
    lines: Option<DiagonalLines>,
    stroke: StrokeEdit,
    in_front: Option<bool>,
}

impl DiagonalEdit {
    fn parse(doc: &Document, v: &Value, cmd: &str) -> Result<DiagonalEdit> {
        if !v.is_object() {
            return Err(bad(cmd, "diagonal must be an object"));
        }
        let lines = match v.get("lines").filter(|l| !l.is_null()) {
            Some(Value::String(name)) => match name.as_str() {
                "none" => Some(DiagonalLines::None),
                "topLeft" => Some(DiagonalLines::TopLeft),
                "topRight" => Some(DiagonalLines::TopRight),
                "crossed" => Some(DiagonalLines::Crossed),
                other => return Err(bad(cmd, format!("unknown diagonal lines `{other}`: none, topLeft, topRight or crossed"))),
            },
            Some(other) => return Err(bad(cmd, format!("diagonal lines must be a string, not {other}"))),
            None => None,
        };
        let in_front = match v.get("inFront").filter(|f| !f.is_null()) {
            Some(Value::Bool(b)) => Some(*b),
            Some(other) => return Err(bad(cmd, format!("inFront must be true or false, not {other}"))),
            None => None,
        };
        Ok(DiagonalEdit { lines, stroke: StrokeEdit::parse(doc, v, cmd)?, in_front })
    }

    fn apply(&self, d: &mut designcraft_doc::CellDiagonal) {
        if let Some(l) = self.lines {
            d.lines = l;
        }
        d.stroke = self.stroke.apply(d.stroke.clone());
        if let Some(f) = self.in_front {
            d.in_front = f;
        }
    }
}

/// The stroke drawn on side `side` of the owner cell at `(r, c)` (where that side meets its
/// first neighbour), as rendering resolves it; the cell's own copy if the side has no stretch.
fn drawn_side(t: &Table, owners: &[(usize, usize)], (r, c): (usize, usize), side: usize) -> Option<CellStroke> {
    let drawn = compose::table::cell_side_strokes(t, owners, (r, c), side).first().map(|s| s.stroke.clone());
    drawn.or_else(|| t.cell(r, c).and_then(|cell| cell.strokes.get(side).cloned()))
}

/// Cell Options › Text › First Baseline: `firstBaseline` (offset method) and `firstBaselineMin` (pt).
pub(super) fn first_baseline_params(p: &Value, id: &str) -> Result<(Option<designcraft_doc::FirstBaseline>, Option<f64>)> {
    let fb = match p.get("firstBaseline").filter(|v| !v.is_null()) {
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|e| bad(id, format!("firstBaseline: {e}")))?),
        None => None,
    };
    let min = match p.get("firstBaselineMin").filter(|v| !v.is_null()) {
        Some(v) => match v.as_f64().filter(|m| m.is_finite() && (0.0..=8640.0).contains(m)) {
            Some(m) => Some(m),
            None => return Err(bad(id, "firstBaselineMin: a number of points from 0 to 8640")),
        },
        None => None,
    };
    Ok((fb, min))
}

fn mirror_edited_cell_edges(
    table: &mut Table,
    range: CellRange,
    table_size: (usize, usize, bool),
    stroke: Option<&(StrokeEdit, EdgeSel)>,
    edited: &std::collections::HashSet<(usize, usize, usize)>,
    owners: &[(usize, usize)],
) {
    let (rows, columns, rtl) = table_size;
    let mirror = |table: &mut Table, from: (usize, usize), edge: usize, to: (usize, usize), opposite: usize| {
        if edited.contains(&(from.0, from.1, edge)) {
            mirror_cell_edge(table, owners, from, edge, to, opposite);
        }
    };
    let Some((_, edges)) = stroke else { return };
    if edges.top
        && let Some(row) = range.r0.checked_sub(1)
    {
        for column in range.c0..=range.c1 {
            mirror(table, (range.r0, column), 0, (row, column), 2);
        }
    }
    if edges.bottom && range.r1.saturating_add(1) < rows {
        for column in range.c0..=range.c1 {
            mirror(table, (range.r1, column), 2, (range.r1 + 1, column), 0);
        }
    }
    if (if rtl { edges.right } else { edges.left })
        && let Some(column) = range.c0.checked_sub(1)
    {
        for row in range.r0..=range.r1 {
            mirror(table, (row, range.c0), if rtl { 3 } else { 1 }, (row, column), if rtl { 1 } else { 3 });
        }
    }
    if (if rtl { edges.left } else { edges.right }) && range.c1.saturating_add(1) < columns {
        for row in range.r0..=range.r1 {
            mirror(table, (row, range.c1), if rtl { 1 } else { 3 }, (row, range.c1 + 1), if rtl { 3 } else { 1 });
        }
    }
}

pub(super) fn set_cell(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.setCell";
    let g = target(s, p, ID)?;
    let doc = &s.doc()?.doc;
    let fill = swatch_in(doc, p, &["fill"], ID)?;
    let tint = num_in(p, "tint", 0.0, 1.0, ID)?.map(|t| t as f32);
    let fill_overprint = bool_in(p, "fillOverprint", ID)?;
    let clip_text = bool_in(p, "clipText", ID)?;
    let clip_graphic = bool_in(p, "clipGraphic", ID)?;
    // Null insets change nothing; null graphic insets follow the text insets again.
    let insets = insets_in(p, "insets", ID)?.flatten();
    let graphic_insets = insets_in(p, "graphicInsets", ID)?;
    let paragraph_spacing_limit = num_in(p, "paragraphSpacingLimit", 0.0, MAX_INSET, ID)?;
    let rows = match p.get("rowOptions").filter(|v| !v.is_null()) {
        Some(v) => Some(RowEdit::parse(v, ID)?),
        None => None,
    };
    let keep_options = match &rows {
        Some(edit) => edit.keep_edit(doc, &g, ID)?,
        None => None,
    };
    let column_width = column_width_in(p, ID)?;
    let vj = match str_param(p, "vj").or_else(|| str_param(p, "verticalJustification")) {
        Some("top") => Some(VerticalJustification::Top),
        Some("center") => Some(VerticalJustification::Center),
        Some("bottom") => Some(VerticalJustification::Bottom),
        Some("justify") => Some(VerticalJustification::Justify),
        Some(o) => return Err(bad(ID, format!("unknown vj `{o}`"))),
        None => None,
    };
    let (first_baseline, first_baseline_min) = first_baseline_params(p, ID)?;
    // Cell Options › Text › Rotation.
    let rotation = match p.get("rotation").filter(|v| !v.is_null()) {
        Some(v) => match v.as_f64().map(|d| d.rem_euclid(360.0)) {
            Some(d) if d == 0.0 || d == 90.0 || d == 180.0 || d == 270.0 => Some(d),
            _ => return Err(bad(ID, "rotation: 0, 90, 180 or 270 degrees")),
        },
        None => None,
    };
    let text = str_param(p, "text").map(|_| crate::cmd::text_param(p, "text"));
    let stroke = match p.get("stroke").filter(|v| !v.is_null()) {
        Some(sv) => Some((StrokeEdit::parse(doc, sv, ID)?, EdgeSel::parse(sv.get("edges"), ID)?)),
        None => None,
    };
    let diagonal = match p.get("diagonal").filter(|v| !v.is_null()) {
        Some(dv) => Some(DiagonalEdit::parse(doc, dv, ID)?),
        None => None,
    };
    let apply = |t: &mut Table| {
        let owners = t.owners();
        let nc = t.ncols();
        let nr = t.nrows();
        let rtl = t.options.direction == designcraft_doc::TextDirection::RightToLeft;
        let rg = g.range;
        // Edges are inner or outer within the selection grown to whole merged cells, so a
        // merged cell selected through one of its grid positions keeps its own outline.
        let outline = t.expand_range(rg);
        // Each chosen edge starts from the stroke drawn there, which both copies of a shared
        // edge then take, so the edit changes only the attributes it names.
        let mut bases = std::collections::HashMap::new();
        if let Some((_, edges)) = &stroke {
            for (r, c) in t.selected_owners(rg) {
                let Some(cell) = t.cell(r, c) else { continue };
                for (i, on) in edges.sides(outline, (r, c), (cell.row_span, cell.col_span), rtl).into_iter().enumerate() {
                    if let Some(base) = drawn_side(t, &owners, (r, c), i).filter(|_| on) {
                        bases.insert((r, c, i), base);
                    }
                }
            }
        }
        // An edge that already shows the edit as its own local stroke, drawn along the whole
        // side, is left as it is; the edit renumbers no edge when every chosen edge is. Edits
        // to other edges of the table do not count. A neighbor that wins a tie on a shared edge,
        // or on one part of a merged cell's side, draws its own stroke, so that edge still takes
        // the edit.
        let mut priority = 0;
        if let Some((edit, _)) = &stroke {
            let shown = |&(r, c, i): &(usize, usize, usize), base: &CellStroke| {
                t.cell(r, c).is_some_and(|cell| {
                    cell.stroke_defined[i]
                        && cell.border_overrides[i]
                        && cell.strokes[i] == edit.apply(base.clone())
                        && compose::table::cell_side_strokes(t, &owners, (r, c), i).iter().all(|side| *side.stroke == cell.strokes[i])
                })
            };
            if bases.iter().all(|(edge, base)| shown(edge, base)) {
                bases.clear();
            } else {
                // Local edits outrank previously imported edges, including explicit zero/None.
                priority = next_cell_stroke_priority(t);
            }
        }
        let mut edited = std::collections::HashSet::new();
        for (r, c) in t.selected_owners(rg) {
            let Some(cell) = t.cell_mut(r, c) else { continue };
            if let Some(f) = &fill {
                cell.fill = f.clone();
            }
            if let Some(ti) = tint {
                cell.fill_tint = ti;
            }
            if let Some(o) = fill_overprint {
                cell.fill_overprint = o;
            }
            if let Some(i) = &insets {
                cell.insets = edit_insets(cell.insets, i);
            }
            // An edit that names no side leaves a cell that follows its text insets following them.
            match &graphic_insets {
                Some(Some(i)) if i.iter().any(Option::is_some) => cell.graphic_insets = Some(edit_insets(cell.graphic_box_insets(), i)),
                Some(None) => cell.graphic_insets = None,
                _ => {}
            }
            if let Some(c) = clip_text {
                cell.clip_text = c;
            }
            if let Some(c) = clip_graphic {
                cell.clip_graphic = c;
            }
            if let Some(l) = paragraph_spacing_limit {
                cell.paragraph_spacing_limit = l;
            }
            if let Some(v) = vj {
                cell.vj = v;
            }
            if let Some(v) = first_baseline {
                cell.first_baseline = v;
            }
            if let Some(v) = first_baseline_min {
                cell.first_baseline_min = v;
            }
            if let Some(v) = rotation {
                cell.rotation = v;
            }
            // A cell that already holds the text keeps its story as it is: replacing it would
            // give every character the first character's format and bump the story's revision.
            if let Some(tx) = &text
                && cell.text.text != *tx
            {
                let len = cell.text.len();
                cell.text.replace(0..len, tx);
            }
            if let Some(edit) = &diagonal {
                edit.apply(&mut cell.diagonal);
            }
            if let Some((edit, _)) = &stroke {
                for i in 0..4 {
                    if let Some(base) = bases.remove(&(r, c, i)) {
                        edited.insert((r, c, i));
                        cell.strokes[i] = edit.apply(base);
                        cell.stroke_defined[i] = true;
                        cell.stroke_priorities[i] = priority;
                        cell.border_overrides[i] = true;
                    }
                }
            }
        }
        // Keep both copies of unmerged shared boundaries consistent, including in RTL tables.
        mirror_edited_cell_edges(t, rg, (nr, nc, rtl), stroke.as_ref(), &edited, &owners);
        // Row and column options apply to the grid rows and columns of the target range.
        if let Some(edit) = &rows {
            t.rows.iter_mut().take(rg.r1.saturating_add(1)).skip(rg.r0).for_each(|row| edit.apply_heights(row));
        }
        if let Some(edit) = &keep_options {
            edit.apply(t);
        }
        if let Some(w) = column_width {
            t.columns.iter_mut().take(rg.c1.saturating_add(1)).skip(rg.c0).for_each(|col| col.width = w);
        }
    };
    // The rows that took no Start Row or Keep with Next Row are reported as `table.setKeepOptions` does.
    let reply = keep_options.as_ref().map_or(Value::Null, KeepEdit::reply);
    // When every value already matches the target cells, the document is left as it is and no
    // undo step is recorded.
    let current = s.doc()?.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
    let mut edited_table = Table::clone(current);
    apply(&mut edited_table);
    if edited_table == *current {
        return Ok(reply);
    }
    // The edited copy takes the table's place, so the table is not copied a second time.
    s.edit(|d, sel| {
        let st = d.story_mut(g.story).and_then(|st| st.table_host_mut(g.table)).ok_or_else(|| bad(ID, "no table"))?;
        let t = st.tables.get_mut(&g.table).ok_or_else(|| bad(ID, "no table"))?;
        *t = std::sync::Arc::new(edited_table);
        clamp_selection(d, sel);
        Ok(reply)
    })
}

/// The shown stroke attributes of the chosen edges of the target cells, and their fill; values
/// that differ are null.
pub(super) fn get_cell_stroke(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.getCellStroke";
    let g = target(s, p, ID)?;
    let edges = EdgeSel::parse(p.get("edges"), ID)?;
    let st = s.doc()?;
    let t = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
    let owners = t.owners();
    let outline = t.expand_range(g.range);
    let rtl = t.options.direction == designcraft_doc::TextDirection::RightToLeft;
    // One value per key, or null once two edges (cells) disagree.
    fn merge(slot: &mut Option<Value>, v: Value) {
        match slot {
            None => *slot = Some(v),
            Some(cur) if *cur != v => *cur = Value::Null,
            _ => {}
        }
    }
    let keys = ["weight", "color", "tint", "type", "gapColor", "gapTint", "overprint", "gapOverprint"];
    let mut stroke: [Option<Value>; 8] = Default::default();
    let (mut fill, mut fill_tint) = (None, None);
    // Each drawn edge once: a shared edge is a side of both its cells.
    let mut seen = std::collections::HashSet::new();
    for (r, c) in t.selected_owners(g.range) {
        let Some(cell) = t.cell(r, c) else { continue };
        merge(&mut fill, json!(cell.fill));
        merge(&mut fill_tint, json!(cell.fill_tint));
        for (i, on) in edges.sides(outline, (r, c), (cell.row_span, cell.col_span), rtl).into_iter().enumerate() {
            if !on {
                continue;
            }
            for side in compose::table::cell_side_strokes(t, &owners, (r, c), i) {
                let (x, y) = (Some((r, c)), side.neighbor);
                if !seen.insert((i % 2, side.boundary, x.min(y), x.max(y))) {
                    continue;
                }
                let e = side.stroke;
                let values = [
                    json!(e.weight),
                    json!(e.color),
                    json!(e.tint),
                    json!(e.kind),
                    json!(e.gap_color),
                    json!(e.gap_tint),
                    json!(e.overprint),
                    json!(e.gap_overprint),
                ];
                for (slot, v) in stroke.iter_mut().zip(values) {
                    merge(slot, v);
                }
            }
        }
    }
    let mut out = serde_json::Map::new();
    for (k, v) in keys.iter().zip(stroke) {
        out.insert((*k).into(), v.unwrap_or(Value::Null));
    }
    out.insert("fill".into(), fill.unwrap_or(Value::Null));
    out.insert("fillTint".into(), fill_tint.unwrap_or(Value::Null));
    out.insert("edges".into(), json!(seen.len()));
    Ok(Value::Object(out))
}

/// The diagonal lines of the target cells and their stroke; values that differ are null. The
/// result also names the target cells (`story`, `table`, `rows`, `cols`).
pub(super) fn get_cell_diagonal(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.getCellDiagonal";
    let g = target(s, p, ID)?;
    let st = s.doc()?;
    let t = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
    let keys = ["lines", "weight", "color", "tint", "type", "gapColor", "gapTint", "overprint", "gapOverprint", "inFront"];
    let mut slots: [Option<Value>; 10] = Default::default();
    for (r, c) in t.selected_owners(g.range) {
        let Some(cell) = t.cell(r, c) else { continue };
        let d = &cell.diagonal;
        let e = &d.stroke;
        let values = [
            json!(d.lines),
            json!(e.weight),
            json!(e.color),
            json!(e.tint),
            json!(e.kind),
            json!(e.gap_color),
            json!(e.gap_tint),
            json!(e.overprint),
            json!(e.gap_overprint),
            json!(d.in_front),
        ];
        for (slot, v) in slots.iter_mut().zip(values) {
            match slot {
                None => *slot = Some(v),
                Some(cur) if *cur != v => *cur = Value::Null,
                _ => {}
            }
        }
    }
    let mut out = serde_json::Map::new();
    for (k, v) in keys.iter().zip(slots) {
        out.insert((*k).into(), v.unwrap_or(Value::Null));
    }
    out.insert("story".into(), json!(g.story.0));
    out.insert("table".into(), json!(g.table));
    out.insert("rows".into(), json!([g.range.r0, g.range.r1]));
    out.insert("cols".into(), json!([g.range.c0, g.range.c1]));
    Ok(Value::Object(out))
}

/// One value per key, or null once two cells, rows or columns disagree.
#[derive(Default)]
struct Merged(serde_json::Map<String, Value>);

impl Merged {
    fn add(&mut self, k: &str, v: Value) {
        match self.0.get_mut(k) {
            None => {
                self.0.insert(k.into(), v);
            }
            Some(cur) if *cur != v => *cur = Value::Null,
            _ => {}
        }
    }

    fn take(&mut self, k: &str) -> Value {
        self.0.remove(k).unwrap_or(Value::Null)
    }
}

/// Cell Options for the target cells, their rows and their columns; values that differ are null, each inset side on its
/// own. `graphicInsets` are the insets of a graphic cell's content box (the text insets where none are set), `overset`
/// counts the target cells the composed story marks overset, and `graphicCells` the target graphic cells. The result
/// also names the target cells (`story`, `table`, `rows`, `cols`).
pub(super) fn get_cell_options(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "table.getCellOptions";
    let g = target(s, p, ID)?;
    let st = s.doc()?;
    let t = st.doc.story(g.story).and_then(|x| x.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
    let rg = g.range;
    let owners = t.selected_owners(rg);
    let mut m = Merged::default();
    let sides = ["top", "left", "bottom", "right"];
    let mut graphic_cells = 0;
    for &(r, c) in &owners {
        let Some(cell) = t.cell(r, c) else { continue };
        graphic_cells += usize::from(cell.graphic.is_some());
        for (i, side) in sides.iter().enumerate() {
            m.add(&format!("inset.{side}"), json!(cell.insets[i]));
            m.add(&format!("graphicInset.{side}"), json!(cell.graphic_box_insets()[i]));
        }
        m.add("vj", json!(cell.vj));
        m.add("paragraphSpacingLimit", json!(cell.paragraph_spacing_limit));
        m.add("firstBaseline", json!(cell.first_baseline));
        m.add("firstBaselineMin", json!(cell.first_baseline_min));
        m.add("rotation", json!(cell.rotation));
        m.add("clipText", json!(cell.clip_text));
        m.add("clipGraphic", json!(cell.clip_graphic));
        m.add("fill", json!(cell.fill));
        m.add("fillTint", json!(cell.fill_tint));
        m.add("fillOverprint", json!(cell.fill_overprint));
    }
    for row in t.rows.iter().take(rg.r1.saturating_add(1)).skip(rg.r0) {
        m.add("rowHeight", json!(row.height));
        m.add("rowMode", json!(row.mode));
        m.add("maxHeight", json!(row.max_height));
        m.add("keepWithNext", json!(row.keep_with_next));
        m.add("start", json!(row.start));
    }
    for col in t.columns.iter().take(rg.c1.saturating_add(1)).skip(rg.c0) {
        m.add("columnWidth", json!(col.width));
    }
    let cs = s.cache.get(&st.doc, g.story, None);
    let overset = super::options::overset_owners(&cs, t).iter().filter(|cell| owners.contains(cell)).count();
    let insets: Vec<Value> = sides.iter().map(|side| m.take(&format!("inset.{side}"))).collect();
    let graphic_insets: Vec<Value> = sides.iter().map(|side| m.take(&format!("graphicInset.{side}"))).collect();
    let mut out = m.0;
    out.insert("insets".into(), json!(insets));
    out.insert("graphicInsets".into(), json!(graphic_insets));
    // Every cell key is named, also where no target cell was read.
    let cell_keys = [
        "vj",
        "paragraphSpacingLimit",
        "firstBaseline",
        "firstBaselineMin",
        "rotation",
        "clipText",
        "clipGraphic",
        "fill",
        "fillTint",
        "fillOverprint",
    ];
    for k in cell_keys {
        out.entry(k).or_insert(Value::Null);
    }
    out.insert("graphicCells".into(), json!(graphic_cells));
    out.insert("overset".into(), json!(overset));
    out.insert("story".into(), json!(g.story.0));
    out.insert("table".into(), json!(g.table));
    out.insert("rows".into(), json!([rg.r0, rg.r1]));
    out.insert("cols".into(), json!([rg.c0, rg.c1]));
    Ok(Value::Object(out))
}

/// Only saturation needs rebasing. Preserve every distinct priority's order and keep
/// zero/negative priorities untouched; the work is bounded by the table's edges.
fn next_cell_stroke_priority(t: &mut Table) -> i32 {
    let highest = t.cells.iter().flat_map(|cell| cell.stroke_priorities).max().unwrap_or(0).max(0);
    if highest < i32::MAX {
        return highest + 1;
    }
    let values: std::collections::BTreeSet<_> = t.cells.iter().flat_map(|cell| cell.stroke_priorities).filter(|p| *p > 0).collect();
    let mut ranks = std::collections::BTreeMap::new();
    let mut highest = 0i32;
    for value in values {
        highest = highest.saturating_add(1);
        ranks.insert(value, highest);
    }
    for cell in &mut t.cells {
        for priority in &mut cell.stroke_priorities {
            if let Some(rank) = ranks.get(priority) {
                *priority = *rank;
            }
        }
    }
    highest.saturating_add(1)
}

fn mirror_cell_edge(t: &mut Table, owners: &[(usize, usize)], from: (usize, usize), edge: usize, to: (usize, usize), opposite: usize) {
    let owner = |pos: (usize, usize)| owners.get(pos.0.checked_mul(t.ncols())?.checked_add(pos.1)?).copied();
    if owner(from) != Some(from) || owner(to) != Some(to) {
        return;
    }
    // A merged cell's edge may border several separately editable cells. Mirroring
    // a segment onto that whole edge would change unselected neighbors; priorities
    // instead resolve each segment without altering the merged cell's formatting.
    let merged = |cell: &designcraft_doc::Cell| cell.row_span > 1 || cell.col_span > 1;
    if t.cell(from.0, from.1).is_some_and(merged) || t.cell(to.0, to.1).is_some_and(merged) {
        return;
    }
    let source = t
        .cell(from.0, from.1)
        .map(|cell| (cell.strokes[edge].clone(), cell.stroke_defined[edge], cell.stroke_priorities[edge], cell.border_overrides[edge]));
    if let (Some((stroke, defined, priority, border_override)), Some(neighbor)) = (source, t.cell_mut(to.0, to.1)) {
        neighbor.strokes[opposite] = stroke;
        neighbor.stroke_defined[opposite] = defined;
        neighbor.stroke_priorities[opposite] = priority;
        neighbor.border_overrides[opposite] = border_override;
    }
}

#[cfg(test)]
mod arabic_tests {
    use super::*;
    #[test]
    fn arabic_table_direction_and_physical_left_insertion_support_undo() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 400, 300], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
        s.execute("table.setCell", &json!({"rows": [0, 0], "cols": [0, 0], "text": "Right"})).unwrap();
        s.execute("table.options", &json!({"direction": "rightToLeft"})).unwrap();
        s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
        s.execute("table.insertColumnLeft", &json!({})).unwrap();
        let t = s.doc().unwrap().doc.stories.values().flat_map(|st| st.tables.values()).next().unwrap();
        assert_eq!(t.ncols(), 3);
        assert_eq!(t.cell(0, 0).unwrap().text.text, "Right");
        assert!(t.cell(0, 1).unwrap().text.text.is_empty());
        s.execute("edit.undo", &json!({})).unwrap();
        let t = s.doc().unwrap().doc.stories.values().flat_map(|st| st.tables.values()).next().unwrap();
        assert_eq!(t.ncols(), 2);
        assert_eq!(t.options.direction, designcraft_doc::TextDirection::RightToLeft);
    }

    /// A text frame whose paragraphs have a paragraph style with `direction`, with the story's
    /// text selected. Returns the session and the story id.
    fn styled_frame(direction: &str, text: &str) -> (Session, u64) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"preset": "A4", "pages": 1})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Dir", "para": {"direction": direction}})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [40, 330, 555, 420], "content": "text", "text": text, "caret": true})).unwrap();
        s.execute("edit.selectAll", &json!({})).unwrap();
        s.execute("style.paragraph.apply", &json!({"name": "Dir"})).unwrap();
        s.execute("edit.selectAll", &json!({})).unwrap();
        (s, r["story"].as_u64().unwrap())
    }

    fn only_table(s: &Session) -> std::sync::Arc<designcraft_doc::Table> {
        s.doc().unwrap().doc.stories.values().flat_map(|st| st.tables.values()).next().unwrap().clone()
    }

    /// Text converted to a table in a right-to-left paragraph laid its columns out left to right
    /// (#100): the first column belongs on the right.
    #[test]
    fn tables_take_the_direction_of_their_paragraph() {
        use designcraft_doc::TextDirection::{LeftToRight, RightToLeft};
        let (mut s, sid) = styled_frame("rightToLeft", "١\t٢\t٣\nأ\tب\tج");
        s.execute("table.convertFromText", &json!({"columnSeparator": "tab"})).unwrap();
        assert_eq!(only_table(&s).options.direction, RightToLeft);
        let st = s.doc().unwrap();
        let cs = s.cache.get(&st.doc, designcraft_doc::StoryId(sid), None);
        let placed = &cs.frames[0].tables[0];
        let (first, last) = (placed.cell(0, 0).unwrap().rect, placed.cell(0, 2).unwrap().rect);
        assert!(first.x0 > last.x0, "cell ١ is the rightmost: {first:?} {last:?}");

        let (mut s, _) = styled_frame("leftToRight", "1\t2\t3\na\tb\tc");
        s.execute("table.convertFromText", &json!({"columnSeparator": "tab"})).unwrap();
        assert_eq!(only_table(&s).options.direction, LeftToRight);

        for (direction, expected) in [("rightToLeft", RightToLeft), ("leftToRight", LeftToRight)] {
            let (mut s, _) = styled_frame(direction, "x");
            s.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
            assert_eq!(only_table(&s).options.direction, expected, "table.insert in a {direction} paragraph");
        }
    }

    /// A direction that is not a string is refused like an unknown one, not ignored.
    #[test]
    fn table_insert_refuses_a_direction_that_is_not_a_string() {
        let (mut s, _) = styled_frame("leftToRight", "x");
        for direction in [json!(1), json!(true), json!("up")] {
            assert!(s.execute("table.insert", &json!({"rows": 1, "cols": 2, "direction": direction})).is_err(), "{direction}");
        }
        s.execute("table.insert", &json!({"rows": 1, "cols": 2, "direction": null})).unwrap();
    }
}

#[cfg(test)]
mod set_cell_tests {
    use super::*;

    #[test]
    fn set_cell_with_the_values_the_cells_already_have_records_no_undo_step() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 400, 300], "content": "text", "text": ""})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        let edit = json!({"rows": [0, 1], "cols": [0, 0], "fill": "[Black]", "tint": 0.5, "insets": [1, 2, 3, 4], "vj": "center", "rotation": 90, "text": "Same"});
        s.execute("table.setCell", &edit).unwrap();
        let state = |s: &Session| {
            let st = s.doc().unwrap();
            (st.history.undo.len(), st.revision)
        };
        let before = state(&s);
        s.execute("table.setCell", &edit).unwrap();
        assert_eq!(state(&s), before, "no undo step and no new revision when nothing changes");
        s.execute("table.setCell", &json!({"rows": [0, 1], "cols": [0, 0], "tint": 0.25})).unwrap();
        assert_eq!(state(&s).0, before.0 + 1, "a changed value is still one undo step");

        let stroke = json!({"rows": [0, 0], "cols": [1, 1], "stroke": {"weight": 2, "edges": ["all"]}});
        s.execute("table.setCell", &stroke).unwrap();
        let before = state(&s);
        s.execute("table.setCell", &stroke).unwrap();
        assert_eq!(state(&s), before, "the same stroke again is not a new undo step");
        s.execute("table.setCell", &json!({"rows": [1, 1], "cols": [0, 0], "stroke": {"weight": 3, "edges": ["all"]}})).unwrap();
        let before = state(&s);
        s.execute("table.setCell", &stroke).unwrap();
        assert_eq!(state(&s), before, "an edit to other edges does not make the same stroke a new undo step");
        s.execute("table.setCell", &json!({"rows": [1, 1], "cols": [1, 1], "stroke": {"weight": 4, "edges": ["all"]}})).unwrap();
        s.execute("table.setCell", &stroke).unwrap();
        assert_eq!(state(&s).0, before.0 + 2, "an edge a later edit changed takes the stroke again");
    }

    #[test]
    fn set_cell_with_the_same_text_keeps_mixed_character_formatting() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 400, 300], "content": "text", "text": ""})).unwrap();
        let story = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 1, "cols": 1})).unwrap();
        let edit = json!({"rows": [0, 0], "cols": [0, 0], "text": "Mixed"});
        s.execute("table.setCell", &edit).unwrap();
        s.edit(|d, _| {
            let st = d.story_mut(story).ok_or_else(|| bad("test", "no story"))?;
            for t in st.tables.values_mut() {
                let cell = std::sync::Arc::make_mut(t).cell_mut(0, 0).ok_or_else(|| bad("test", "no cell"))?;
                cell.text.format_chars(0..2, |f| f.over.font_family = Some("Source Serif 4".into()));
            }
            Ok(())
        })
        .unwrap();
        let cell_text = |s: &Session| {
            let st = s.doc().unwrap();
            let t = st.doc.story(story).and_then(|x| x.tables.values().next().cloned()).unwrap();
            t.cell(0, 0).unwrap().text.clone()
        };
        let formatted = cell_text(&s);
        assert!(formatted.chars.len() > 1, "the cell text has two character formats");
        let before = (s.doc().unwrap().history.undo.len(), s.doc().unwrap().revision);
        s.execute("table.setCell", &edit).unwrap();
        assert_eq!(cell_text(&s), formatted, "the same text keeps its character formats");
        assert_eq!((s.doc().unwrap().history.undo.len(), s.doc().unwrap().revision), before, "the same text is not an undo step");
        s.execute("table.setCell", &json!({"rows": [0, 0], "cols": [0, 0], "text": "Other"})).unwrap();
        assert_eq!(cell_text(&s).text, "Other", "different text still replaces the cell's text");
    }

    #[test]
    fn set_cell_stroke_applies_when_the_neighbor_draws_a_different_edge() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 400, 300], "content": "text", "text": ""})).unwrap();
        let story = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 1})).unwrap();
        let stroke = json!({"rows": [0, 0], "cols": [0, 0], "stroke": {"weight": 2, "edges": ["bottom"]}});
        s.execute("table.setCell", &stroke).unwrap();
        // The cell below keeps the same priority on the shared edge but a heavier stroke, so it
        // wins the tie and draws the edge.
        s.edit(|d, _| {
            let st = d.story_mut(story).ok_or_else(|| bad("test", "no story"))?;
            for t in st.tables.values_mut() {
                let cell = std::sync::Arc::make_mut(t).cell_mut(1, 0).ok_or_else(|| bad("test", "no cell"))?;
                cell.strokes[0].weight = 5.0;
            }
            Ok(())
        })
        .unwrap();
        let drawn = |s: &Session| {
            let st = s.doc().unwrap();
            let t = st.doc.story(story).and_then(|x| x.tables.values().next().cloned()).unwrap();
            drawn_side(&t, &t.owners(), (0, 0), 2).map(|x| x.weight)
        };
        assert_eq!(drawn(&s), Some(5.0), "the cell below draws the shared edge");
        let undo = s.doc().unwrap().history.undo.len();
        s.execute("table.setCell", &stroke).unwrap();
        assert_eq!(drawn(&s), Some(2.0), "the edit takes the drawn edge");
        assert_eq!(s.doc().unwrap().history.undo.len(), undo + 1, "the edit is one undo step");
    }

    #[test]
    fn set_cell_stroke_applies_when_part_of_a_merged_side_draws_a_different_edge() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [0, 0, 400, 300], "content": "text", "text": ""})).unwrap();
        let story = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        s.execute("table.merge", &json!({"rows": [0, 1], "cols": [0, 0]})).unwrap();
        let stroke = json!({"rows": [0, 1], "cols": [0, 0], "stroke": {"weight": 2, "edges": ["right"]}});
        s.execute("table.setCell", &stroke).unwrap();
        s.execute("table.setCell", &json!({"rows": [1, 1], "cols": [1, 1], "stroke": {"weight": 4, "edges": ["left"]}})).unwrap();
        let drawn = |s: &Session| {
            let st = s.doc().unwrap();
            let t = st.doc.story(story).and_then(|x| x.tables.values().next().cloned()).unwrap();
            compose::table::cell_side_strokes(&t, &t.owners(), (0, 0), 3).iter().map(|x| x.stroke.weight).collect::<Vec<_>>()
        };
        assert_eq!(drawn(&s), [2.0, 4.0], "the lower neighbor draws its part of the merged side");
        s.execute("table.setCell", &stroke).unwrap();
        assert_eq!(drawn(&s), [2.0, 2.0], "the edit takes every part of the merged side");
    }
}
