use std::sync::Arc;

use designcraft_doc::{Story, Table};

use super::cell::{StrokeEdit, first_baseline_params};
use super::target::{edit_table_styles, target};
use super::{CellStroke, Document, Result, Session, Value, bad, json, ok, str_param};

// ---------- cell and table styles ----------

/// A style's uniform edge stroke from `stroke`/`border`: the given values over the default
/// edge, validated like `table.setCell`'s stroke.
fn stroke_param(s: &Session, v: Option<&Value>, cmd: &str) -> Result<Option<CellStroke>> {
    match v.filter(|v| !v.is_null()) {
        Some(v) => Ok(Some(StrokeEdit::parse(&s.doc()?.doc, v, cmd)?.apply(CellStroke::default()))),
        None => Ok(None),
    }
}

/// The edges of a style, in the order of `CellStyle::strokes` and `TableStyle::borders`.
const EDGES: [&str; 4] = ["top", "left", "bottom", "right"];

/// One style edge from `strokes`/`borders`: `None` when absent, `Some(None)` for `null` (the style drops the
/// edge), else the stroke as `stroke_param` reads it.
type EdgeParam = Option<Option<CellStroke>>;

/// The per-edge strokes `p[key]` (`strokes` or `borders`): `{top?, left?, bottom?, right?}`, each a stroke
/// object or `null`.
fn edge_strokes_param(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<[EdgeParam; 4]> {
    let mut out: [EdgeParam; 4] = Default::default();
    let o = match p.get(key) {
        None => return Ok(out),
        Some(Value::Object(o)) => o,
        Some(_) => return Err(bad(cmd, format!("{key}: {{top?, left?, bottom?, right?}}, each a stroke or null"))),
    };
    if let Some(edge) = o.keys().find(|k| !EDGES.contains(&k.as_str())) {
        return Err(bad(cmd, format!("{key}: unknown edge `{edge}` (top, left, bottom, right)")));
    }
    for (slot, edge) in out.iter_mut().zip(EDGES) {
        *slot = match o.get(edge) {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(stroke_param(s, Some(v), cmd).map_err(|e| match e {
                crate::EngineError::BadParams { cmd, msg } => crate::EngineError::BadParams { cmd, msg: format!("{key}.{edge}: {msg}") },
                e => e,
            })?),
        };
    }
    Ok(out)
}

/// Set or drop the style edges given in `edges`. Dropping an edge of a uniform stroke keeps the uniform
/// values on the other edges as their own.
fn set_edges(uniform: &mut Option<CellStroke>, attrs: &mut [designcraft_doc::CellStrokeAttrs; 4], edges: [EdgeParam; 4]) {
    if edges.iter().any(|e| matches!(e, Some(None)))
        && let Some(all) = uniform.take()
    {
        for slot in attrs.iter_mut() {
            let own = std::mem::replace(slot, stroke_attrs(&all));
            overlay(slot, own);
        }
    }
    for (slot, edge) in attrs.iter_mut().zip(edges) {
        match edge {
            None => {}
            Some(None) => *slot = Default::default(),
            Some(Some(st)) => *slot = stroke_attrs(&st),
        }
    }
}

/// Lay the attributes `o` sets over `slot`.
fn overlay(slot: &mut designcraft_doc::CellStrokeAttrs, o: designcraft_doc::CellStrokeAttrs) {
    slot.weight = o.weight.or(slot.weight);
    slot.color = o.color.or(slot.color.take());
    slot.tint = o.tint.or(slot.tint);
    slot.kind = o.kind.or(slot.kind.take());
    slot.gap_color = o.gap_color.or(slot.gap_color.take());
    slot.gap_tint = o.gap_tint.or(slot.gap_tint);
    slot.overprint = o.overprint.or(slot.overprint);
    slot.gap_overprint = o.gap_overprint.or(slot.gap_overprint);
}

/// The largest cell inset and table space before or after a style takes, in points.
const MAX_STYLE_POINTS: f64 = 1000.0;

/// `p[key]` as a number clamped to `lo..=hi`: `None` when absent, `Some(None)` for `null` (the style drops the
/// attribute).
fn number_attr(p: &Value, key: &str, lo: f64, hi: f64, cmd: &str) -> Result<Option<Option<f64>>> {
    match p.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() => Ok(Some(Some(n.clamp(lo, hi)))),
            _ => Err(bad(cmd, format!("{key}: a number, or null to remove it"))),
        },
    }
}

/// `p[key]` as a name (a style or swatch): `None` when absent, `Some(None)` for `null`.
fn name_attr(p: &Value, key: &str, cmd: &str) -> Result<Option<Option<String>>> {
    match p.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => Ok(Some(Some(s.clone()))),
        Some(_) => Err(bad(cmd, format!("{key}: a name, or null to remove it"))),
    }
}

/// One cell inset of a style, in points, clamped to 0..=`MAX_STYLE_POINTS`.
fn inset(v: &Value, what: &str, cmd: &str) -> Result<f64> {
    v.as_f64().filter(|n| n.is_finite()).map(|n| n.clamp(0.0, MAX_STYLE_POINTS)).ok_or_else(|| bad(cmd, format!("insets: {what} must be a number")))
}

/// Fill in the cell style fields given in `p`; `null` removes an attribute from the style.
fn cell_style_fields(cs: &mut designcraft_doc::CellStyle, p: &Value, stroke: Option<CellStroke>, edges: [EdgeParam; 4], cmd: &str) -> Result<()> {
    const SIDES: [&str; 4] = ["top", "left", "bottom", "right"];
    if let Some(v) = name_attr(p, "basedOn", cmd)? {
        cs.based_on = v;
    }
    if let Some(v) = name_attr(p, "fill", cmd)? {
        cs.fill = v;
    }
    if let Some(v) = number_attr(p, "tint", 0.0, 1.0, cmd)? {
        cs.fill_tint = v.map(|t| t as f32);
    }
    match p.get("insets") {
        None => {}
        Some(Value::Null) => {
            cs.insets = None;
            cs.inset_overrides = Default::default();
        }
        Some(v @ Value::Number(_)) => {
            cs.insets = Some([inset(v, "the value", cmd)?; 4]);
            cs.inset_overrides = Default::default();
        }
        Some(Value::Array(a)) if a.len() == 4 => {
            let mut all = [0.0; 4];
            for ((slot, v), side) in all.iter_mut().zip(a).zip(SIDES) {
                *slot = inset(v, &format!("`{side}`"), cmd)?;
            }
            cs.insets = Some(all);
            cs.inset_overrides = Default::default();
        }
        // Only the sides named change; the others keep their value and what they inherit.
        Some(Value::Object(o)) => {
            if let Some(key) = o.keys().find(|k| !SIDES.contains(&k.as_str())) {
                return Err(bad(cmd, format!("insets: unknown side `{key}` (top, left, bottom, right)")));
            }
            for (i, side) in SIDES.into_iter().enumerate() {
                match o.get(side) {
                    None => {}
                    Some(Value::Null) => {
                        // `insets` sets all four sides at once: the other three keep their value as their own.
                        if let Some(all) = cs.insets.take() {
                            for (slot, v) in cs.inset_overrides.iter_mut().zip(all) {
                                slot.get_or_insert(v);
                            }
                        }
                        cs.inset_overrides[i] = None;
                    }
                    Some(v) => cs.inset_overrides[i] = Some(inset(v, &format!("`{side}`"), cmd)?),
                }
            }
        }
        Some(_) => return Err(bad(cmd, "insets: a number, [top, left, bottom, right], {top?, left?, bottom?, right?} or null")),
    }
    match p.get("vj") {
        None => {}
        Some(Value::Null) => cs.vj = None,
        Some(v) => cs.vj = Some(serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("vj: {e}")))?),
    }
    let (first_baseline, first_baseline_min) = first_baseline_params(p, cmd)?;
    if p.get("firstBaseline").is_some_and(Value::is_null) {
        cs.first_baseline = None;
    } else if first_baseline.is_some() {
        cs.first_baseline = first_baseline;
    }
    if p.get("firstBaselineMin").is_some_and(Value::is_null) {
        cs.first_baseline_min = None;
    } else if first_baseline_min.is_some() {
        cs.first_baseline_min = first_baseline_min;
    }
    if p.get("stroke").is_some_and(Value::is_null) {
        cs.stroke = None;
        cs.strokes = Default::default();
    } else if let Some(st) = stroke {
        cs.stroke = Some(st);
        cs.strokes = Default::default();
    }
    set_edges(&mut cs.stroke, &mut cs.strokes, edges);
    if let Some(v) = name_attr(p, "paragraphStyle", cmd)? {
        cs.paragraph_style = v;
    }
    Ok(())
}

/// Every attribute of `stroke`, as a style edge sets it.
fn stroke_attrs(stroke: &CellStroke) -> designcraft_doc::CellStrokeAttrs {
    designcraft_doc::CellStrokeAttrs {
        weight: Some(stroke.weight),
        color: Some(stroke.color.clone()),
        tint: Some(stroke.tint),
        kind: Some(stroke.kind.clone()),
        gap_color: Some(stroke.gap_color.clone()),
        gap_tint: Some(stroke.gap_tint),
        overprint: Some(stroke.overprint),
        gap_overprint: Some(stroke.gap_overprint),
    }
}

/// The `name` of a new style, trimmed (`fallback` when absent): as for a rename, it can't be
/// empty or in brackets, which built-in style names take.
fn create_name(p: &Value, cmd: &str, fallback: &str) -> Result<String> {
    let Some(name) = str_param(p, "name").map(str::trim) else { return Ok(fallback.to_string()) };
    if name.is_empty() || name.starts_with('[') {
        return Err(bad(cmd, format!("can't name a style `{name}`")));
    }
    Ok(name.to_string())
}

pub(super) fn cell_style_create(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.cell.create";
    let base = create_name(p, ID, "Cell Style 1")?;
    let shortcut = crate::cmd::style::shortcut::param(ID, p)?.unwrap_or_default();
    let mut cs = designcraft_doc::CellStyle::default();
    if p.get("fromSelection").and_then(Value::as_bool).unwrap_or(false) {
        let g = target(s, p, ID)?;
        let d = &s.doc()?.doc;
        let cell = d
            .story(g.story)
            .and_then(|st| st.find_table(g.table))
            .and_then(|t| {
                let (r, c) = t.owner(g.range.r0, g.range.c0);
                t.cell(r, c)
            })
            .ok_or_else(|| bad(ID, "no cell"))?;
        cs.fill = Some(cell.fill.clone());
        cs.fill_tint = Some(cell.fill_tint);
        cs.insets = Some(cell.insets);
        cs.vj = Some(cell.vj);
        cs.first_baseline = Some(cell.first_baseline);
        cs.first_baseline_min = Some(cell.first_baseline_min);
        cs.strokes = std::array::from_fn(|i| stroke_attrs(&cell.strokes[i]));
        cs.paragraph_style = cell.text.paras.first().map(|p| p.style.clone());
    }
    let stroke = stroke_param(s, p.get("stroke"), ID)?;
    let edges = edge_strokes_param(s, p, "strokes", ID)?;
    cell_style_fields(&mut cs, p, stroke, edges, ID)?;
    s.edit(|d, _| {
        let name = designcraft_doc::Styles::unique_name(|n| d.styles.cell.iter().any(|c| c.name == n), &base);
        crate::cmd::style::shortcut::check_free(ID, &d.styles, &shortcut, (crate::cmd::style::shortcut::StyleKind::Cell, &name))?;
        // The final name can be the base the call names, or the missing base of a style that the new one is based on.
        let mut chain: Vec<(String, Option<String>)> = d.styles.cell.iter().map(|c| (c.name.clone(), c.based_on.clone())).collect();
        chain.push((name.clone(), cs.based_on.clone()));
        check_no_loop(ID, &name, &chain)?;
        cs.name = name.clone();
        cs.shortcut = shortcut;
        d.styles_mut().cell.push(cs);
        Ok(json!({"name": name}))
    })
}

/// A true/false param of an apply command: absent or null is false; anything else but a bool is refused.
fn apply_flag(p: &Value, key: &str, cmd: &str) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    }
}

/// `style.cell.apply {name, clearOverrides?}`: each target owner cell, and the cells it covers,
/// moves from its chain to the region styles plus `name` ([None]: the region styles alone). The
/// previous direct style's attributes stop applying; the cell's overrides stay unless
/// `clearOverrides`. An apply that changes nothing makes no undo step.
pub(super) fn cell_style_apply(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.cell.apply";
    let name = str_param(p, "name").ok_or_else(|| bad(ID, "missing name"))?.to_string();
    let keep = !apply_flag(p, "clearOverrides", ID)?;
    let styles = Arc::clone(&s.doc()?.doc.styles);
    if !styles.cell.iter().any(|c| c.name == name) {
        return Err(bad(ID, format!("no cell style `{name}`")));
    }
    let direct = (name != designcraft_doc::NO_CELL_STYLE).then_some(name.as_str());
    let g = target(s, p, ID)?;
    let before = s.doc()?.doc.story(g.story).and_then(|st| st.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
    let mut t = before.clone();
    let ts = styles.table_style_of(&t);
    let areas = t.selected_areas(g.range);
    for &(r, c) in areas.iter().flatten() {
        let old = designcraft_doc::CellChain::of_cell(&styles, &t, r, c);
        let new = designcraft_doc::CellChain::build(&styles.cell, &ts, &t, r, c, direct, false);
        if let Some(cell) = t.cell_mut(r, c) {
            designcraft_doc::restyle_cell(cell, &old, &new, keep);
            new.set_style_of(cell);
            cell.unlinked = false;
        }
    }
    if !keep {
        let from = (styles.cell.as_slice(), &ts);
        designcraft_doc::clear_edge_copies(from, from, before, &mut t, areas.iter().flatten().copied());
    }
    if t != *before {
        edit_table_styles(s, &g, ID, |slot| {
            *slot = t;
            Ok(())
        })?;
    }
    Ok(json!({"cells": areas.len()}))
}

/// Whether a table of `story`, or of a story nested in its table cells, footnotes or endnotes at
/// any depth, satisfies `pred`. The walk keeps its own stack, so a deeply nested document can't
/// exhaust the call stack.
fn story_has_table(story: &Story, pred: &impl Fn(&Table) -> bool) -> bool {
    let mut pending = vec![story];
    while let Some(story) = pending.pop() {
        for t in story.tables.values() {
            if pred(t) {
                return true;
            }
            pending.extend(t.cells.iter().map(|c| &c.text));
        }
        pending.extend(story.notes.iter().chain(&story.endnotes).map(|n| &n.text));
    }
    false
}

/// Runs `change` on every table of `story` and of the stories nested in its table cells,
/// footnotes and endnotes that satisfies `pred`; true when any changed. Only tables that satisfy
/// `pred`, or hold one that does, are made unique, so the others stay shared with the undo history.
fn change_tables(story: &mut Story, pred: &impl Fn(&Table) -> bool, change: &mut impl FnMut(&mut Table)) -> bool {
    let mut changed = false;
    for t in story.tables.values_mut() {
        let own = pred(t);
        if !own && !t.cells.iter().any(|c| story_has_table(&c.text, pred)) {
            continue;
        }
        let t = Arc::make_mut(t);
        if own {
            change(t);
            changed = true;
        }
        for cell in &mut t.cells {
            changed |= change_tables(&mut cell.text, pred, change);
        }
    }
    for n in story.notes.iter_mut().chain(story.endnotes.iter_mut()) {
        if story_has_table(&n.text, pred) {
            changed |= change_tables(&mut Arc::make_mut(n).text, pred, change);
        }
    }
    changed
}

/// [`change_tables`] over every story of the document, bumping the `rev` of each story with a change.
pub(crate) fn change_document_tables(d: &mut Document, pred: impl Fn(&Table) -> bool, mut change: impl FnMut(&mut Table)) {
    for sid in d.stories.keys().copied().collect::<Vec<_>>() {
        // Checked before `story_mut`, which copies a story still shared with the undo history.
        if !d.story(sid).is_some_and(|st| story_has_table(st, &pred)) {
            continue;
        }
        let Some(st) = d.story_mut(sid) else { continue };
        if change_tables(st, &pred, &mut change) {
            st.rev = st.rev.wrapping_add(1);
        }
    }
}

/// What a change of the style catalogs does to the uses of a deleted style: `Some(replacement)`
/// moves them to it, `None` leaves them to the command, but for the cells that lose the deleted
/// style's look and have a region style left: those move to it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Follow<'a> {
    /// A deleted cell style and what happens to the cells holding it as their `style`.
    pub cell: Option<(&'a str, Option<&'a str>)>,
    /// A deleted table style and what happens to its tables (`Some` holds the name they store).
    pub table: Option<(&'a str, Option<&'a str>)>,
    /// With `cell` leaving the deleted style's cells to the command: every cell whose styles
    /// include the deleted one keeps its values, as a delete that preserves formatting keeps the
    /// look. Only its `style` follows.
    pub keep_cell_look: bool,
    /// The catalogs with the definitions a delete pinned ([`with_pinned`]): the old look of a
    /// table comes from them, and so does every layer of a cell's chain when the deleted cell
    /// style isn't in it. When it is, the layers at or above its top layer come from them and the
    /// layers below keep their definitions before the change.
    pub pinned: Option<&'a designcraft_doc::Styles>,
}

impl Follow<'_> {
    /// The style name a table stored as `name` holds after the change; `None`: left to the command.
    fn table_after(&self, name: &str) -> Option<String> {
        match self.table {
            Some((gone, to)) if gone == name => to.map(str::to_string),
            _ => Some(name.to_string()),
        }
    }

    /// Whether `style` is a deleted cell style that nothing replaces.
    fn drops(&self, style: &str) -> bool {
        matches!(self.cell, Some((gone, None)) if gone == style)
    }

    /// Whether a cell with the chain `old` loses the deleted style's formatting but keeps its
    /// paragraph styles: a delete that strips formatting, as [`strip_cell_styles`] does.
    fn keeps_paragraphs(&self, old: &designcraft_doc::CellChain) -> bool {
        match self.cell {
            Some((gone, None)) if !self.keep_cell_look => old.styles.iter().any(|s| s.name == gone),
            _ => false,
        }
    }

    /// Whether a cell with the chain `old` keeps its values ([`Self::keep_cell_look`]).
    fn keeps_look(&self, old: &designcraft_doc::CellChain) -> bool {
        match self.cell {
            Some((gone, None)) if self.keep_cell_look => old.styles.iter().any(|s| s.name == gone),
            _ => false,
        }
    }

    /// The direct style a cell's direct style `name` becomes.
    fn cell_after(&self, name: &str) -> String {
        match self.cell {
            Some((gone, Some(to))) if gone == name => to.to_string(),
            _ => name.to_string(),
        }
    }
}

/// How one table follows a catalog change: its style name after, its resolved table style before
/// and after, and the cells whose chain changes.
struct TableMove {
    name: String,
    old_ts: designcraft_doc::TableStyle,
    new_ts: designcraft_doc::TableStyle,
    cells: Vec<CellMove>,
}

/// How one cell follows: its chains before and after (the one after gives its `style`), and
/// whether its values move to the new chain (false: they stay, [`Follow::keep_cell_look`]).
struct CellMove {
    at: (usize, usize),
    old: designcraft_doc::CellChain,
    new: designcraft_doc::CellChain,
    restyle: bool,
    /// Whether its paragraphs keep their paragraph styles through the move ([`Follow::keeps_paragraphs`]).
    keep_paragraphs: bool,
}

/// The move of `t` from the catalogs `before` to `after`, or `None` when nothing of it resolves
/// differently. Unlinked cells and the uses `f` leaves to the command stay out.
fn table_move(before: &designcraft_doc::Styles, after: &designcraft_doc::Styles, cells_changed: bool, f: Follow<'_>, t: &Table) -> Option<TableMove> {
    use designcraft_doc::CellChain;
    let name = f.table_after(&t.style)?;
    let pinned = f.pinned.unwrap_or(before);
    let old_ts = pinned.table_style_of(t);
    let new_ts = after.table_style_named(&name);
    let mut cells = Vec::new();
    if cells_changed || old_ts != new_ts {
        // Covered cells too: merging keeps their formatting for an unmerge to show.
        for (r, c) in t.positions() {
            let Some(cell) = t.cell(r, c).filter(|cell| !cell.unlinked) else { continue };
            // A cell on a style nothing replaces is left to the command when it keeps its look or
            // no region style takes over.
            if f.drops(&cell.style) && (f.keep_cell_look || new_ts.region_styles(t, r, c).is_empty()) {
                continue;
            }
            let mut old = CellChain::build(&pinned.cell, &old_ts, t, r, c, cell.direct_style(), false);
            // A pinned style below the deleted style shows its real old look there, so what the
            // replacement sets reaches the cell as it would without the pinning.
            if let (Some(_), Some((gone, _))) = (f.pinned, f.cell)
                && let Some(top) = old.styles.iter().rposition(|s| s.name == gone)
            {
                let real = CellChain::build(&before.cell, &old_ts, t, r, c, cell.direct_style(), false);
                for (layer, real) in old.styles[..top].iter_mut().zip(real.styles) {
                    *layer = real;
                }
            }
            let direct = old.direct.as_deref().filter(|d| !f.drops(d)).map(|d| f.cell_after(d));
            let new = CellChain::build(&after.cell, &new_ts, t, r, c, direct.as_deref(), false);
            if old != new {
                let (restyle, keep_paragraphs) = (!f.keeps_look(&old), f.keeps_paragraphs(&old));
                cells.push(CellMove { at: (r, c), old, new, restyle, keep_paragraphs });
            }
        }
    }
    (name != t.style || old_ts != new_ts || !cells.is_empty()).then_some(TableMove { name, old_ts, new_ts, cells })
}

/// After the style catalogs changed from `before` to the document's, every table and cell whose
/// styles resolve differently moves to them keeping its overrides (`restyle_table` and
/// `restyle_cell` with keep), and `f` moves the uses of a deleted style to its replacement.
pub(crate) fn follow_styles(d: &mut Document, before: &designcraft_doc::Styles, f: Follow<'_>) {
    let after = Arc::clone(&d.styles);
    let cells_changed = before.cell != after.cell;
    change_document_tables(
        d,
        |t| table_move(before, &after, cells_changed, f, t).is_some(),
        |t| {
            let Some(m) = table_move(before, &after, cells_changed, f, t) else { return };
            if m.old_ts != m.new_ts {
                designcraft_doc::restyle_table(t, &m.old_ts, &m.new_ts, true);
            }
            t.style = m.name;
            for cm in m.cells {
                if let Some(cell) = t.cell_mut(cm.at.0, cm.at.1) {
                    if cm.restyle {
                        let paragraphs: Vec<String> = cell.text.paras.iter().map(|p| p.style.clone()).collect();
                        if f.drops(&cell.style) {
                            restyle_stripped_cell(cell, &cm.old, &cm.new);
                        } else {
                            designcraft_doc::restyle_cell(cell, &cm.old, &cm.new, true);
                        }
                        if cm.keep_paragraphs {
                            for (p, style) in cell.text.paras.iter_mut().zip(paragraphs) {
                                p.style = style;
                            }
                        }
                    }
                    cm.new.set_style_of(cell);
                }
            }
        },
    );
}

/// [`designcraft_doc::restyle_cell`] for a cell that loses its deleted style's formatting to a
/// region style. As in [`strip_cell_styles`], a fill set by hand keeps both its colour and tint, and
/// an edge that goes back to a new cell's stroke loses its drawing priority.
fn restyle_stripped_cell(cell: &mut designcraft_doc::Cell, old: &designcraft_doc::CellChain, new: &designcraft_doc::CellChain) {
    // The same test as `reset_chain`'s: a tint within the tolerance of the style's is not a hand-set one.
    let overridden = old.overrides(cell);
    let fill = [designcraft_doc::CellAttr::Fill, designcraft_doc::CellAttr::FillTint]
        .iter()
        .any(|a| overridden.contains(a))
        .then(|| (cell.fill.clone(), cell.fill_tint));
    let (strokes, defined, overrides) = (cell.strokes.clone(), cell.stroke_defined, cell.border_overrides);
    designcraft_doc::restyle_cell(cell, old, new, true);
    if let Some((color, tint)) = fill {
        (cell.fill, cell.fill_tint) = (color, tint);
    }
    let blank = designcraft_doc::Cell::default();
    for (i, stroke) in strokes.iter().enumerate() {
        let moved = *stroke != cell.strokes[i] || defined[i] != cell.stroke_defined[i] || overrides[i] != cell.border_overrides[i];
        if moved && cell.strokes[i] == blank.strokes[i] && !cell.stroke_defined[i] && !cell.border_overrides[i] {
            cell.stroke_priorities[i] = blank.stroke_priorities[i];
        }
    }
}

/// The `rename` of a style edit: the new name when it differs, checked. Built-in styles
/// (`built_in`) keep their name, and no style takes a name in brackets.
fn rename_param(p: &Value, name: &str, cmd: &str, kind: &str, built_in: &str, taken: impl Fn(&str) -> bool) -> Result<Option<String>> {
    let Some(new) = str_param(p, "rename").map(str::trim).filter(|n| *n != name) else { return Ok(None) };
    if name == built_in {
        return Err(bad(cmd, "built-in styles can't be renamed"));
    }
    if new.is_empty() || new.starts_with('[') {
        return Err(bad(cmd, format!("can't rename to `{new}`")));
    }
    if taken(new) {
        return Err(bad(cmd, format!("a {kind} style named `{new}` already exists")));
    }
    Ok(Some(new.to_string()))
}

/// Whether `descendant` is `ancestor`, or is based on it through any number of styles. A loop
/// in the chain ends the walk.
fn descends_from(descendant: &str, ancestor: &str, styles: &[(&str, Option<&str>)]) -> bool {
    let mut seen = Vec::new();
    let mut current = Some(descendant);
    while let Some(n) = current {
        if n == ancestor {
            return true;
        }
        if seen.contains(&n) {
            return false;
        }
        seen.push(n);
        current = styles.iter().find(|(s, _)| *s == n).and_then(|(_, b)| *b);
    }
    false
}

/// A new `basedOn` for the style `name`: an existing style that isn't `name` or based on it.
fn check_based_on<'a>(p: &Value, name: &str, cmd: &str, kind: &str, styles: impl Iterator<Item = (&'a str, Option<&'a str>)>) -> Result<()> {
    let Some(base) = p.get("basedOn").and_then(Value::as_str) else { return Ok(()) };
    let styles: Vec<_> = styles.collect();
    if !styles.iter().any(|(n, _)| *n == base) {
        return Err(bad(cmd, format!("no {kind} style `{base}`")));
    }
    // A base the style already has creates no loop: edits that leave it alone must not be refused for a loop it is in.
    let unchanged = styles.iter().any(|(n, b)| *n == name && *b == Some(base));
    if !unchanged && descends_from(base, name, &styles) {
        return Err(bad(cmd, "based-on would create a cycle"));
    }
    Ok(())
}

/// Whether the style `name` is based on itself in `styles`, the catalog as it will be after the edit.
/// A new loop always passes through the style that changed (its name or its base), so the walk starts there.
fn loops_back(name: &str, styles: &[(String, Option<String>)]) -> bool {
    let pairs: Vec<(&str, Option<&str>)> = styles.iter().map(|(n, b)| (n.as_str(), b.as_deref())).collect();
    let base = pairs.iter().find(|(n, _)| *n == name).and_then(|(_, b)| *b);
    base.is_some_and(|b| descends_from(b, name, &pairs))
}

/// Refuse a style edit whose final catalog has `name` based on itself: a rename to the name another
/// style's missing base has, or a base that now loops. `styles` is the catalog after the edit.
fn check_no_loop(cmd: &str, name: &str, styles: &[(String, Option<String>)]) -> Result<()> {
    if loops_back(name, styles) { Err(bad(cmd, "based-on would create a cycle")) } else { Ok(()) }
}

/// Refuse renames (`from`, `to`) of several styles whose final catalog has one of them based on itself.
/// `before` and `after` are the catalog before and after the renames. As with an edit, a style already in
/// a loop doesn't refuse its rename: a rename keeps a loop, it creates none through that style.
pub(crate) fn check_renames_no_loop(
    cmd: &str,
    renames: &[(String, String)],
    before: &[(String, Option<String>)],
    after: &[(String, Option<String>)],
) -> Result<()> {
    for (from, to) in renames {
        if !loops_back(from, before) {
            check_no_loop(cmd, to, after)?;
        }
    }
    Ok(())
}

/// Refuse an edit of the style `name` only for a loop the edit creates: a style already in a loop can still
/// have its other settings edited.
fn check_edit_no_loop<'a>(
    cmd: &str,
    name: &str,
    rename: Option<&str>,
    p: &Value,
    styles: impl Iterator<Item = (&'a str, Option<&'a str>)> + Clone,
) -> Result<()> {
    let before: Vec<(String, Option<String>)> = styles.clone().map(|(n, b)| (n.to_string(), b.map(str::to_string))).collect();
    if loops_back(name, &before) {
        return Ok(());
    }
    check_no_loop(cmd, rename.unwrap_or(name), &catalog_after_edit(styles, name, rename, p))
}

/// The catalog `styles` as an edit of `name` leaves it: `rename` and the `basedOn` of `p` applied, and every
/// base that named the old name following the rename.
fn catalog_after_edit<'a>(
    styles: impl Iterator<Item = (&'a str, Option<&'a str>)>,
    name: &str,
    rename: Option<&str>,
    p: &Value,
) -> Vec<(String, Option<String>)> {
    let new_name = rename.unwrap_or(name);
    styles
        .map(|(n, base)| {
            let base = if n == name
                && let Some(v) = p.get("basedOn")
            {
                v.as_str()
            } else {
                base
            };
            let base = base.map(|b| if b == name { new_name } else { b }.to_string());
            ((if n == name { new_name } else { n }).to_string(), base)
        })
        .collect()
}

/// Whether an edit sets anything of the style besides its name and shortcut: only then do the cells and
/// tables using it take the style again (a rename alone must keep their own overrides).
fn sets_attributes(p: &Value) -> bool {
    p.as_object().is_some_and(|o| o.keys().any(|k| !matches!(k.as_str(), "name" | "rename" | "shortcut")))
}

/// `style.cell.edit`: change a cell style's attributes, based-on or name; a rename follows the
/// style into every use.
pub(super) fn cell_style_edit(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.cell.edit";
    let name = str_param(p, "name").ok_or_else(|| bad(ID, "missing name"))?.to_string();
    // [None] stands for "no cell style": it has no settings to edit, only to duplicate.
    if name == designcraft_doc::NO_CELL_STYLE {
        return Err(bad(ID, "[None] can't be edited; duplicate it to make a style of your own"));
    }
    let stroke = stroke_param(s, p.get("stroke"), ID)?;
    let edges = edge_strokes_param(s, p, "strokes", ID)?;
    let shortcut = crate::cmd::style::shortcut::param(ID, p)?;
    let p = p.clone();
    s.edit(|d, _| {
        let rename = rename_param(&p, &name, ID, "cell", designcraft_doc::NO_CELL_STYLE, |n| d.styles.cell.iter().any(|c| c.name == n))?;
        check_based_on(&p, &name, ID, "cell", d.styles.cell.iter().map(|c| (c.name.as_str(), c.based_on.as_deref())))?;
        check_edit_no_loop(ID, &name, rename.as_deref(), &p, d.styles.cell.iter().map(|c| (c.name.as_str(), c.based_on.as_deref())))?;
        if let Some(sc) = &shortcut {
            crate::cmd::style::shortcut::check_free(ID, &d.styles, sc, (crate::cmd::style::shortcut::StyleKind::Cell, &name))?;
        }
        let before = Arc::clone(&d.styles);
        let cs = d.styles_mut().cell.iter_mut().find(|c| c.name == name).ok_or_else(|| bad(ID, format!("no cell style `{name}`")))?;
        cell_style_fields(cs, &p, stroke, edges, ID)?;
        if let Some(sc) = shortcut {
            cs.shortcut = sc;
        }
        if sets_attributes(&p) {
            follow_styles(d, &before, Follow::default());
        }
        // Last: the cells just restyled carry the old name.
        if let Some(new) = &rename {
            rename_cell_style(d, &name, new);
        }
        Ok(json!({"name": rename.unwrap_or(name)}))
    })
}

/// Every use of the cell style `from` takes the name `to`: the style itself, the styles based
/// on it, the table styles naming it in a region and the cells using it.
pub(crate) fn rename_cell_style(d: &mut Document, from: &str, to: &str) {
    let st = d.styles_mut();
    for c in &mut st.cell {
        if c.name == from {
            c.name = to.to_string();
        }
        if c.based_on.as_deref() == Some(from) {
            c.based_on = Some(to.to_string());
        }
    }
    for t in &mut st.table {
        for region in [&mut t.header, &mut t.body, &mut t.footer, &mut t.left_column, &mut t.right_column] {
            if region.as_deref() == Some(from) {
                *region = Some(to.to_string());
            }
        }
    }
    change_document_tables(
        d,
        |t| t.cells.iter().any(|c| c.style == from),
        |t| {
            for cell in t.cells.iter_mut().filter(|c| c.style == from) {
                cell.style = to.to_string();
            }
        },
    );
}

/// `style.cell.duplicate`: a copy of a cell style, under `to` or "<name> copy" (made unique).
pub(super) fn cell_style_duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.cell.duplicate";
    let name = str_param(p, "name").filter(|n| !n.is_empty()).ok_or_else(|| bad(ID, "missing name"))?.to_string();
    let to = str_param(p, "to").map(str::trim).filter(|n| !n.is_empty());
    if to.is_some_and(|n| n.starts_with('[')) {
        return Err(bad(ID, "can't copy to a built-in name"));
    }
    let base = to.map_or_else(|| format!("{} copy", name.trim_matches(['[', ']'])), str::to_string);
    s.edit(|d, _| {
        let mut copy = d.styles.cell.iter().find(|c| c.name == name).cloned().ok_or_else(|| bad(ID, format!("no cell style `{name}`")))?;
        copy.name = designcraft_doc::Styles::unique_name(|n| d.styles.cell.iter().any(|c| c.name == n), &base);
        // A chord belongs to one style; the copy starts without one.
        copy.shortcut = Default::default();
        let made = copy.name.clone();
        let mut after: Vec<_> = d.styles.cell.iter().map(|c| (c.name.clone(), c.based_on.clone())).collect();
        after.push((made.clone(), copy.based_on.clone()));
        check_no_loop(ID, &made, &after)?;
        d.styles_mut().cell.push(copy);
        Ok(json!({"name": made}))
    })
}

/// Fill in the table style fields given in `p`; `null` removes an attribute from the style.
fn table_style_fields(ts: &mut designcraft_doc::TableStyle, p: &Value, strokes: TableStyleStrokes, cmd: &str) -> Result<()> {
    if let Some(v) = name_attr(p, "basedOn", cmd)? {
        ts.based_on = v;
    }
    for (k, f) in [
        ("header", &mut ts.header),
        ("body", &mut ts.body),
        ("footer", &mut ts.footer),
        ("leftColumn", &mut ts.left_column),
        ("rightColumn", &mut ts.right_column),
    ] {
        if let Some(v) = name_attr(p, k, cmd)? {
            *f = v;
        }
    }
    // Naming a cell style for a region takes the region off Same as Body, and taking the region out (`null`) takes its
    // flag out too; regions not named keep their flag. A `<region>SameAsBody` flag sent with it wins.
    for (k, same, flag) in [
        ("header", "headerSameAsBody", &mut ts.header_same_as_body),
        ("footer", "footerSameAsBody", &mut ts.footer_same_as_body),
        ("leftColumn", "leftColumnSameAsBody", &mut ts.left_column_same_as_body),
        ("rightColumn", "rightColumnSameAsBody", &mut ts.right_column_same_as_body),
    ] {
        match p.get(k) {
            Some(Value::String(_)) => *flag = Some(false),
            Some(Value::Null) if p.get(same).is_none() => *flag = None,
            _ => {}
        }
        if let Some(b) = p.get(same).and_then(Value::as_bool) {
            *flag = Some(b);
        }
    }
    if p.get("border").is_some_and(Value::is_null) {
        ts.border = None;
        ts.borders = Default::default();
    } else if let Some(b) = strokes.border {
        ts.border = Some(b);
        ts.borders = Default::default();
    }
    set_edges(&mut ts.border, &mut ts.borders, strokes.borders);
    // `altRows` and `altCols` are whole fill patterns: each replaces what the style had, partial settings
    // included.
    match p.get("altRows") {
        None => {}
        Some(Value::Null) => {
            ts.alt_rows = None;
            ts.row_fills = Default::default();
        }
        Some(a @ Value::Object(_)) => {
            ts.alt_rows = Some(alt_fills(a));
            ts.row_fills = Default::default();
        }
        Some(_) => return Err(bad(cmd, "altRows: {first, firstColor, next, nextColor, …}, or null to remove it")),
    }
    match p.get("altCols") {
        None => {}
        Some(Value::Null) => ts.column_fills = Default::default(),
        Some(a @ Value::Object(_)) => ts.column_fills = designcraft_doc::AltFillsAttrs::from_fills(&alt_fills(a)),
        Some(_) => return Err(bad(cmd, "altCols: {first, firstColor, next, nextColor, …}, or null to remove it")),
    }
    for (pattern, attrs) in [(strokes.rows, &mut ts.row_strokes), (strokes.columns, &mut ts.column_strokes)] {
        if let Some(pattern) = pattern {
            *attrs = pattern.as_ref().map(alt_strokes_attrs).unwrap_or_default();
        }
    }
    if let Some(v) = number_attr(p, "spaceBefore", -MAX_STYLE_POINTS, MAX_STYLE_POINTS, cmd)? {
        ts.space_before = v;
    }
    if let Some(v) = number_attr(p, "spaceAfter", -MAX_STYLE_POINTS, MAX_STYLE_POINTS, cmd)? {
        ts.space_after = v;
    }
    Ok(())
}

/// A count of an alternating pattern; a count past `u32::MAX` saturates.
fn pattern_count(a: &Value, key: &str, default: u32) -> u32 {
    a.get(key).and_then(Value::as_u64).map_or(default, |v| u32::try_from(v).unwrap_or(u32::MAX))
}

/// The fill pattern of `altRows` or `altCols`; tints are clamped to 0..1.
fn alt_fills(a: &Value) -> designcraft_doc::AltFills {
    let c = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or(designcraft_color::swatch::NONE).to_string();
    let t = |k: &str| a.get(k).and_then(Value::as_f64).map_or(1.0, |v| v.clamp(0.0, 1.0) as f32);
    designcraft_doc::AltFills {
        first: pattern_count(a, "first", 1),
        first_color: c("firstColor"),
        first_tint: t("firstTint"),
        next: pattern_count(a, "next", 1),
        next_color: c("nextColor"),
        next_tint: t("nextTint"),
        skip_first: pattern_count(a, "skipFirst", 0),
        skip_last: pattern_count(a, "skipLast", 0),
    }
}

/// Every attribute of a stroke pattern, as a style that sets the whole pattern holds it.
fn alt_strokes_attrs(s: &designcraft_doc::AltStrokes) -> designcraft_doc::AltStrokesAttrs {
    designcraft_doc::AltStrokesAttrs {
        first: Some(s.first),
        next: Some(s.next),
        first_stroke: stroke_attrs(&s.first_stroke),
        next_stroke: stroke_attrs(&s.next_stroke),
        skip_first: Some(s.skip_first),
        skip_last: Some(s.skip_last),
    }
}

/// The table style params that need the document to parse (a stroke type can name a stroke style): `None`
/// when absent, and for the patterns `Some(None)` for `null`.
#[derive(Default)]
struct TableStyleStrokes {
    border: Option<CellStroke>,
    borders: [EdgeParam; 4],
    rows: Option<Option<designcraft_doc::AltStrokes>>,
    columns: Option<Option<designcraft_doc::AltStrokes>>,
}

impl TableStyleStrokes {
    fn parse(s: &Session, p: &Value, cmd: &str) -> Result<Self> {
        Ok(Self {
            border: stroke_param(s, p.get("border"), cmd)?,
            borders: edge_strokes_param(s, p, "borders", cmd)?,
            rows: alt_strokes_param(s, p, "rowStrokes", cmd)?,
            columns: alt_strokes_param(s, p, "columnStrokes", cmd)?,
        })
    }
}

/// The stroke pattern `p[key]` (`rowStrokes` or `columnStrokes`), each stroke validated like `border` and
/// laid over the default pattern's stroke.
fn alt_strokes_param(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<Option<Option<designcraft_doc::AltStrokes>>> {
    let a = match p.get(key) {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(None)),
        Some(a @ Value::Object(_)) => a,
        Some(_) => return Err(bad(cmd, format!("{key}: {{first, next, firstStroke, nextStroke, …}}, or null to remove it"))),
    };
    let doc = &s.doc()?.doc;
    let d = designcraft_doc::AltStrokes::default();
    let stroke = |k: &str, base: CellStroke| -> Result<CellStroke> {
        match a.get(k).filter(|v| !v.is_null()) {
            Some(v) => Ok(StrokeEdit::parse(doc, v, cmd)?.apply(base)),
            None => Ok(base),
        }
    };
    Ok(Some(Some(designcraft_doc::AltStrokes {
        first: pattern_count(a, "first", 1),
        next: pattern_count(a, "next", 1),
        first_stroke: stroke("firstStroke", d.first_stroke)?,
        next_stroke: stroke("nextStroke", d.next_stroke)?,
        skip_first: pattern_count(a, "skipFirst", 0),
        skip_last: pattern_count(a, "skipLast", 0),
    })))
}

pub(super) fn table_style_create(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.table.create";
    let base = create_name(p, ID, "Table Style 1")?;
    let shortcut = crate::cmd::style::shortcut::param(ID, p)?.unwrap_or_default();
    let mut ts = designcraft_doc::TableStyle::default();
    if p.get("fromSelection").and_then(Value::as_bool).unwrap_or(false) {
        let g = target(s, p, ID)?;
        let t = s.doc()?.doc.story(g.story).and_then(|st| st.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
        ts = designcraft_doc::TableStyle::from_table(&t.options);
    }
    let strokes = TableStyleStrokes::parse(s, p, ID)?;
    table_style_fields(&mut ts, p, strokes, ID)?;
    s.edit(|d, _| {
        let name = designcraft_doc::Styles::unique_name(|n| d.styles.table.iter().any(|c| c.name == n), &base);
        crate::cmd::style::shortcut::check_free(ID, &d.styles, &shortcut, (crate::cmd::style::shortcut::StyleKind::Table, &name))?;
        // As for a cell style: the new style can't close a based-on loop.
        let mut chain: Vec<(String, Option<String>)> = d.styles.table.iter().map(|t| (t.name.clone(), t.based_on.clone())).collect();
        chain.push((name.clone(), ts.based_on.clone()));
        check_no_loop(ID, &name, &chain)?;
        ts.name = name.clone();
        ts.shortcut = shortcut;
        d.styles_mut().table.push(ts);
        Ok(json!({"name": name}))
    })
}

/// `style.table.apply {name, clearOverrides?, clearCellStyles?}`: the target table and its cells
/// move from the old table style to `name`. Table and cell overrides stay unless `clearOverrides`;
/// directly applied cell styles stay unless `clearCellStyles`. An apply that changes nothing makes
/// no undo step.
pub(super) fn table_style_apply(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.table.apply";
    let name = str_param(p, "name").ok_or_else(|| bad(ID, "missing name"))?.to_string();
    let keep = !apply_flag(p, "clearOverrides", ID)?;
    let clear_cell_styles = apply_flag(p, "clearCellStyles", ID)?;
    let styles = Arc::clone(&s.doc()?.doc.styles);
    // [No table style] marks a broken link; IDML import lists it, but it is not a style to apply.
    if name == designcraft_doc::NO_TABLE_STYLE || !styles.table.iter().any(|c| c.name == name) {
        return Err(bad(ID, format!("no table style `{name}`")));
    }
    let new = styles.resolve_table_style(&name);
    let g = target(s, p, ID)?;
    let before = s.doc()?.doc.story(g.story).and_then(|st| st.find_table(g.table)).ok_or_else(|| bad(ID, "no table"))?;
    let mut t = before.clone();
    let old = styles.table_style_of(&t);
    designcraft_doc::restyle_table(&mut t, &old, &new, keep);
    designcraft_doc::restyle_table_cells(&mut t, &styles.cell, &old, &styles.cell, &new, keep, clear_cell_styles);
    t.style = if name == designcraft_doc::BASIC_TABLE { String::new() } else { name.clone() };
    // A repeat that changes nothing makes no undo step.
    if t != *before {
        edit_table_styles(s, &g, ID, |slot| {
            *slot = t;
            Ok(())
        })?;
    }
    ok()
}

/// `style.table.edit`: change a table style's attributes, based-on or name; a rename follows
/// the style into every use.
pub(super) fn table_style_edit(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.table.edit";
    let name = str_param(p, "name").ok_or_else(|| bad(ID, "missing name"))?.to_string();
    let strokes = TableStyleStrokes::parse(s, p, ID)?;
    let shortcut = crate::cmd::style::shortcut::param(ID, p)?;
    let p = p.clone();
    s.edit(|d, _| {
        let rename = rename_param(&p, &name, ID, "table", designcraft_doc::BASIC_TABLE, |n| d.styles.table.iter().any(|t| t.name == n))?;
        check_based_on(&p, &name, ID, "table", d.styles.table.iter().map(|t| (t.name.as_str(), t.based_on.as_deref())))?;
        check_edit_no_loop(ID, &name, rename.as_deref(), &p, d.styles.table.iter().map(|t| (t.name.as_str(), t.based_on.as_deref())))?;
        if let Some(sc) = &shortcut {
            crate::cmd::style::shortcut::check_free(ID, &d.styles, sc, (crate::cmd::style::shortcut::StyleKind::Table, &name))?;
        }
        let before = Arc::clone(&d.styles);
        let ts = d.styles_mut().table.iter_mut().find(|c| c.name == name).ok_or_else(|| bad(ID, format!("no table style `{name}`")))?;
        table_style_fields(ts, &p, strokes, ID)?;
        if let Some(sc) = shortcut {
            ts.shortcut = sc;
        }
        if sets_attributes(&p) {
            // Tables keep their overrides and the cell styles applied to their cells directly;
            // cells holding a region style follow a region that names another style.
            follow_styles(d, &before, Follow::default());
        }
        // Last: the tables just restyled carry the old name.
        if let Some(new) = &rename {
            rename_table_style(d, &name, new);
        }
        Ok(json!({"name": rename.unwrap_or(name)}))
    })
}

/// Every use of the table style `from` takes the name `to`: the style itself, the styles based
/// on it and the tables using it.
pub(crate) fn rename_table_style(d: &mut Document, from: &str, to: &str) {
    for t in &mut d.styles_mut().table {
        if t.name == from {
            t.name = to.to_string();
        }
        if t.based_on.as_deref() == Some(from) {
            t.based_on = Some(to.to_string());
        }
    }
    if d.styles.default_table == from {
        d.styles_mut().default_table = to.to_string();
    }
    change_document_tables(d, |t| t.style == from, |t| t.style = to.to_string());
}

/// `style.table.duplicate`: a copy of a table style, under `to` or "<name> copy" (made unique).
pub(super) fn table_style_duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.table.duplicate";
    let name = str_param(p, "name").filter(|n| !n.is_empty()).ok_or_else(|| bad(ID, "missing name"))?.to_string();
    let to = str_param(p, "to").map(str::trim).filter(|n| !n.is_empty());
    if to.is_some_and(|n| n.starts_with('[')) {
        return Err(bad(ID, "can't copy to a built-in name"));
    }
    let base = to.map_or_else(|| format!("{} copy", name.trim_matches(['[', ']'])), str::to_string);
    s.edit(|d, _| {
        let mut copy = d.styles.table.iter().find(|t| t.name == name).cloned().ok_or_else(|| bad(ID, format!("no table style `{name}`")))?;
        copy.name = designcraft_doc::Styles::unique_name(|n| d.styles.table.iter().any(|t| t.name == n), &base);
        // A chord belongs to one style; the copy starts without one.
        copy.shortcut = Default::default();
        let made = copy.name.clone();
        let mut after: Vec<_> = d.styles.table.iter().map(|t| (t.name.clone(), t.based_on.clone())).collect();
        after.push((made.clone(), copy.based_on.clone()));
        check_no_loop(ID, &made, &after)?;
        d.styles_mut().table.push(copy);
        Ok(json!({"name": made}))
    })
}

/// `name` and `replaceWith` (default `default`) of a style deletion, checked, and whether the
/// uses lose the deleted style's formatting: `preserveFormatting: false`, read only when the
/// replacement is the built-in `default`.
fn delete_params(p: &Value, cmd: &str, default: &str) -> Result<(String, String, bool)> {
    let name = str_param(p, "name").filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "missing name"))?.to_string();
    let repl = str_param(p, "replaceWith").unwrap_or(default).to_string();
    if name == default {
        return Err(bad(cmd, "built-in styles can't be deleted"));
    }
    if repl == name {
        return Err(bad(cmd, "`replaceWith` can't be the deleted style"));
    }
    let preserve = match p.get("preserveFormatting") {
        None => true,
        Some(Value::Bool(keep)) => *keep,
        Some(_) => return Err(bad(cmd, "`preserveFormatting` must be true or false")),
    };
    let strip = repl == default && !preserve;
    Ok((name, repl, strip))
}

/// Deleting with Preserve Formatting off: the attributes the styles of `chain` (resolved, in the
/// order they were applied) set go back to a new cell's values, except those where `cell`
/// overrides the value the chain gave it, and the cell loses the style name. Paragraphs keep their
/// paragraph style.
fn strip_cell_styles(chain: &[designcraft_doc::CellStyle], cell: &mut designcraft_doc::Cell) {
    designcraft_doc::CellStyle::reset_chain(chain, cell);
    cell.set_style("", false);
}

/// Deleting with Preserve Formatting off: the table options `style` (resolved) sets and `t` does
/// not override go back to a new table's values, cells that got their style from its regions lose
/// it and the region styles their place gives them, as in [`strip_cell_styles`], and the table
/// loses the style name. Cells with a direct style and unlinked cells keep theirs.
fn strip_table_style(style: &designcraft_doc::TableStyle, cells: &[designcraft_doc::CellStyle], t: &mut Table) {
    let overridden = style.differs(t);
    let attrs: Vec<_> = style.defined().into_iter().filter(|a| !overridden.contains(a)).collect();
    style.reset_only(t, &attrs);
    for (r, c) in t.positions() {
        if t.cell(r, c).is_none_or(|cell| cell.unlinked || cell.style_direct) {
            continue;
        }
        let chain: Vec<_> = style.region_styles(t, r, c).iter().map(|region| designcraft_doc::resolve_cell_style(cells, region)).collect();
        if let Some(cell) = t.cell_mut(r, c) {
            strip_cell_styles(&chain, cell);
        }
    }
    t.style.clear();
}

/// Bases the cell style `name` on `based_on` keeping the look it had in `before`: it holds every
/// attribute its old chain set, and the ones only its new chain sets at a new cell's values.
fn pin_cell_style(before: &[designcraft_doc::CellStyle], cells: &mut [designcraft_doc::CellStyle], name: &str, based_on: Option<String>) {
    let parent = based_on.as_deref().map(|p| designcraft_doc::resolve_cell_style(cells, p)).unwrap_or_default();
    let Some(style) = cells.iter_mut().find(|c| c.name == name) else { return };
    let mut own = designcraft_doc::resolve_cell_style(before, name).pinned_over(&parent);
    (own.name, own.based_on, own.shortcut) = (name.to_string(), based_on, std::mem::take(&mut style.shortcut));
    *style = own;
}

/// [`pin_cell_style`] for the table style `name` in `styles`.
fn pin_table_style(before: &designcraft_doc::Styles, styles: &mut designcraft_doc::Styles, name: &str, based_on: Option<String>) {
    let parent = based_on.as_deref().map(|p| styles.resolve_table_style(p)).unwrap_or_default();
    let Some(style) = styles.table.iter_mut().find(|t| t.name == name) else { return };
    let mut own = before.resolve_table_style(name).pinned_over(&parent);
    (own.name, own.based_on, own.shortcut) = (name.to_string(), based_on, std::mem::take(&mut style.shortcut));
    *style = own;
}

/// The catalogs `before` with the cell styles `cells` and table styles `tables` as `after` pins
/// them, for [`Follow::pinned`]. Where a pinned style gives a table or a cell layer its old look,
/// it resolves the same before and after, so those cells and tables stay as they are: a new
/// cell's values that pinning gives the attributes only the new parent sets must not replace a
/// cell's own values, its paragraph styles or a table border.
fn with_pinned(before: &designcraft_doc::Styles, after: &designcraft_doc::Styles, cells: &[String], tables: &[String]) -> designcraft_doc::Styles {
    let mut from = before.clone();
    for c in from.cell.iter_mut().filter(|c| cells.contains(&c.name)) {
        if let Some(pinned) = after.cell.iter().find(|p| p.name == c.name) {
            *c = pinned.clone();
        }
    }
    for t in from.table.iter_mut().filter(|t| tables.contains(&t.name)) {
        if let Some(pinned) = after.table.iter().find(|p| p.name == t.name) {
            *t = pinned.clone();
        }
    }
    from
}

/// `style.cell.delete`: the cells using the style, the table styles naming it and the styles
/// based on it take `replaceWith` (default [None], which keeps the cells' look unless
/// `preserveFormatting` is false: they then take the region styles their table style still gives
/// them). The styles based on it, and a replacement based on it, keep their look
/// ([`pin_cell_style`]), and the cells on them stay as they are ([`with_pinned`]).
pub(super) fn cell_style_delete(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.cell.delete";
    let (name, repl, strip) = delete_params(p, ID, designcraft_doc::NO_CELL_STYLE)?;
    s.edit(|d, _| {
        let parent = d.styles.cell.iter().find(|c| c.name == name).ok_or_else(|| bad(ID, format!("no cell style `{name}`")))?.based_on.clone();
        if !d.styles.cell.iter().any(|c| c.name == repl) {
            return Err(bad(ID, format!("no cell style `{repl}`")));
        }
        let chain: Vec<_> = d.styles.cell.iter().map(|c| (c.name.as_str(), c.based_on.as_deref())).collect();
        // A replacement based on the deleted style, directly or through others, takes the deleted
        // style's parent, keeping its look, so the styles based on the deleted one can be based
        // on it.
        let detach = descends_from(&repl, &name, &chain);
        let before = Arc::clone(&d.styles);
        let st = d.styles_mut();
        // The replacement first, as the styles based on the deleted one are then based on it.
        if detach {
            pin_cell_style(&before.cell, &mut st.cell, &repl, parent.clone().filter(|b| *b != repl));
        }
        let mut pinned: Vec<String> = st.cell.iter().filter(|c| c.based_on.as_deref() == Some(name.as_str())).map(|c| c.name.clone()).collect();
        for child in &pinned {
            pin_cell_style(&before.cell, &mut st.cell, child, Some(repl.clone()));
        }
        if detach {
            pinned.push(repl.clone());
        }
        for t in &mut st.table {
            for region in [&mut t.header, &mut t.body, &mut t.footer, &mut t.left_column, &mut t.right_column] {
                if region.as_deref() == Some(name.as_str()) {
                    *region = Some(repl.clone());
                }
            }
        }
        st.cell.retain(|c| c.name != name);
        // The built-in style is no style: the cells holding the deleted one keep their look, even
        // when the built-in was edited. Any other replacement applies to them, keeping overrides.
        let keep_look = repl == designcraft_doc::NO_CELL_STYLE;
        // The cells on the deleted style, directly or as a region style, take another replacement,
        // keeping their overrides. Cells that had the deleted style as a region style keep their
        // look under [None] too, unless formatting is stripped.
        let follow =
            Follow { cell: Some((name.as_str(), (!keep_look).then_some(repl.as_str()))), keep_cell_look: keep_look && !strip, ..Follow::default() };
        let from = with_pinned(&before, &d.styles, &pinned, &[]);
        follow_styles(d, &before, Follow { pinned: Some(&from), ..follow });
        if keep_look {
            let gone = designcraft_doc::resolve_cell_style(&before.cell, &name);
            change_document_tables(
                d,
                |t| t.cells.iter().any(|c| c.style == name),
                |t| {
                    for cell in t.cells.iter_mut().filter(|c| c.style == name) {
                        if strip {
                            strip_cell_styles(std::slice::from_ref(&gone), cell);
                        }
                        cell.set_style("", false);
                    }
                },
            );
        }
        ok()
    })
}

/// `style.table.delete`: the tables using the style and the styles based on it take
/// `replaceWith` (default [Basic Table], which keeps the tables' look unless `preserveFormatting`
/// is false). The styles based on it, and a replacement based on it, keep their look
/// ([`pin_table_style`]), and the tables on them stay as they are ([`with_pinned`]).
pub(super) fn table_style_delete(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.table.delete";
    let (name, repl, strip) = delete_params(p, ID, designcraft_doc::BASIC_TABLE)?;
    s.edit(|d, _| {
        let parent = d.styles.table.iter().find(|t| t.name == name).ok_or_else(|| bad(ID, format!("no table style `{name}`")))?.based_on.clone();
        if !d.styles.table.iter().any(|t| t.name == repl) {
            return Err(bad(ID, format!("no table style `{repl}`")));
        }
        let chain: Vec<_> = d.styles.table.iter().map(|t| (t.name.as_str(), t.based_on.as_deref())).collect();
        let detach = descends_from(&repl, &name, &chain);
        let before = Arc::clone(&d.styles);
        let st = d.styles_mut();
        if detach {
            pin_table_style(&before, st, &repl, parent.clone().filter(|b| *b != repl));
        }
        let mut pinned: Vec<String> = st.table.iter().filter(|t| t.based_on.as_deref() == Some(name.as_str())).map(|t| t.name.clone()).collect();
        for child in &pinned {
            pin_table_style(&before, st, child, Some(repl.clone()));
        }
        if detach {
            pinned.push(repl.clone());
        }
        st.table.retain(|t| t.name != name);
        if st.default_table == name {
            st.default_table = if repl == designcraft_doc::BASIC_TABLE { String::new() } else { repl.clone() };
        }
        // The built-in style is no style: the tables using the deleted one keep their look, even
        // when the built-in was edited. Any other replacement applies to them, keeping overrides
        // and directly applied cell styles.
        let keep_look = repl == designcraft_doc::BASIC_TABLE;
        // The tables on the deleted style take another replacement, keeping their overrides.
        let from = with_pinned(&before, &d.styles, &[], &pinned);
        follow_styles(
            d,
            &before,
            Follow { table: Some((name.as_str(), (!keep_look).then_some(repl.as_str()))), pinned: Some(&from), ..Follow::default() },
        );
        if keep_look {
            let gone = before.resolve_table_style(&name);
            change_document_tables(
                d,
                |t| t.style == name,
                |t| {
                    if strip {
                        strip_table_style(&gone, &before.cell, t);
                    } else {
                        clear_region_names(&before, t);
                    }
                    t.style.clear();
                },
            );
        }
        ok()
    })
}

/// Cells whose `style` is the name of their winning region style under `t`'s style in `styles`
/// lose that name, keeping their values: once the table has no style the name would read as a
/// direct cell style. Cells with a direct style, and unlinked cells, keep theirs.
fn clear_region_names(styles: &designcraft_doc::Styles, t: &mut Table) {
    let nc = t.columns.len();
    let region_only: Vec<usize> = (0..t.cells.len())
        .filter(|&i| {
            nc > 0 && t.cells.get(i).is_some_and(|c| !c.unlinked) && designcraft_doc::CellChain::of_cell(styles, t, i / nc, i % nc).direct.is_none()
        })
        .collect();
    for i in region_only {
        if let Some(cell) = t.cells.get_mut(i) {
            cell.style.clear();
        }
    }
}

/// `style.table.setDefault`: the table style `table.insert` and `table.convertFromText` apply when
/// they name none; [Basic Table] resets it to no style, and [No table style] is refused.
pub(super) fn set_default(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "style.table.setDefault";
    let name = str_param(p, "name").filter(|n| !n.is_empty()).ok_or_else(|| bad(ID, "missing name"))?.to_string();
    // [No table style] marks a broken link, not a style a new table can take.
    if name == designcraft_doc::NO_TABLE_STYLE {
        return Err(bad(ID, format!("`{name}` can't be the default table style")));
    }
    let styles = &s.doc()?.doc.styles;
    if name != designcraft_doc::BASIC_TABLE && !styles.table.iter().any(|t| t.name == name) {
        return Err(bad(ID, format!("no table style `{name}`")));
    }
    let stored = if name == designcraft_doc::BASIC_TABLE { String::new() } else { name.clone() };
    if styles.default_table == stored {
        return Ok(json!({"name": name}));
    }
    s.edit(|d, _| {
        d.styles_mut().default_table = stored;
        Ok(json!({"name": name}))
    })
}

#[cfg(test)]
mod style_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn cell_first_baseline_is_a_cell_option_and_a_cell_style_attribute() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        s.execute("table.setCell", &json!({"row": 0, "col": 0, "firstBaseline": "capHeight", "firstBaselineMin": 3})).unwrap();
        let got = s.execute("table.get", &json!({})).unwrap();
        let cell = got["cells"].as_array().unwrap().iter().find(|c| c["row"] == 0 && c["col"] == 0).unwrap().clone();
        assert_eq!((cell["firstBaseline"].as_str(), cell["firstBaselineMin"].as_f64()), (Some("capHeight"), Some(3.0)));
        assert!(s.execute("table.setCell", &json!({"row": 0, "col": 0, "firstBaseline": "middle"})).is_err());
        // Cell Options › Text › Rotation: quarter turns, any angle normalised into 0..360 (#1468).
        for (given, want) in [(90, 90.0), (270, 270.0), (0, 0.0), (-90, 270.0), (450, 90.0)] {
            s.execute("table.setCell", &json!({"row": 0, "col": 0, "rotation": given})).unwrap_or_else(|e| panic!("{given}: {e}"));
            let cell = s.execute("table.get", &json!({})).unwrap()["cells"][0].clone();
            assert_eq!(cell["rotation"].as_f64(), Some(want), "{given}");
        }
        for bad in [45, 1, 100] {
            assert!(s.execute("table.setCell", &json!({"row": 0, "col": 0, "rotation": bad})).is_err(), "{bad}");
        }
        assert!(s.execute("table.setCell", &json!({"row": 0, "col": 0, "firstBaselineMin": -1})).is_err());
        s.execute("style.cell.create", &json!({"name": "Leading", "firstBaseline": "leading"})).unwrap();
        s.execute("style.cell.apply", &json!({"name": "Leading", "row": 1, "col": 1})).unwrap();
        let d = &s.doc().unwrap().doc;
        let t = d.story(designcraft_doc::StoryId(sid)).unwrap().tables.values().next().unwrap();
        assert_eq!(t.cell(1, 1).unwrap().first_baseline, designcraft_doc::FirstBaseline::Leading);
        assert_eq!(t.cell(1, 0).unwrap().first_baseline, designcraft_doc::FirstBaseline::Ascent);
    }

    #[test]
    fn diagonal_lines_are_a_cell_option_of_the_target_cells() {
        use designcraft_doc::DiagonalLines;
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
        s.execute("text.select", &json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        let fresh = s.execute("table.getCellDiagonal", &json!({})).unwrap();
        assert_eq!((&fresh["lines"], &fresh["weight"], &fresh["inFront"]), (&json!("none"), &json!(1.0), &json!(true)));
        let p = json!({"rows": [0, 0], "cols": [0, 1], "diagonal": {"lines": "crossed", "weight": 2, "color": "[Paper]", "type": "dotted", "inFront": false}});
        s.execute("table.setCell", &p).unwrap();
        let cell = |s: &Session, r: usize, c: usize| {
            s.doc().unwrap().doc.story(sid).unwrap().tables.values().next().unwrap().cell(r, c).unwrap().diagonal.clone()
        };
        let d = cell(&s, 0, 1);
        assert_eq!(
            (d.lines, d.stroke.weight, d.stroke.color.as_str(), &d.stroke.kind, d.in_front),
            (DiagonalLines::Crossed, 2.0, "[Paper]", &designcraft_doc::StrokeType::Dotted, false)
        );
        assert!(cell(&s, 1, 0).is_default(), "other cells keep none");
        // Only the attributes given change.
        s.execute("table.setCell", &json!({"row": 0, "col": 0, "diagonal": {"lines": "topRight"}})).unwrap();
        let d = cell(&s, 0, 0);
        assert_eq!((d.lines, d.stroke.weight, d.in_front), (DiagonalLines::TopRight, 2.0, false));
        let got = s.execute("table.getCellDiagonal", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap();
        assert_eq!(
            (&got["lines"], &got["weight"], &got["color"], &got["inFront"]),
            (&serde_json::Value::Null, &json!(2.0), &json!("[Paper]"), &json!(false)),
            "{got}"
        );
        let tid = s.doc().unwrap().doc.story(sid).unwrap().tables.keys().next().copied().unwrap();
        assert_eq!(
            (&got["story"], &got["table"], &got["rows"], &got["cols"]),
            (&json!(sid.0), &json!(tid), &json!([0, 0]), &json!([0, 1])),
            "the result names the target cells"
        );
        let shown = s.execute("table.get", &json!({})).unwrap()["cells"][1]["diagonal"].clone();
        assert_eq!((&shown["lines"], &shown["inFront"]), (&json!("crossed"), &json!(false)));
        for bad in [json!({"lines": "x"}), json!({"lines": 1}), json!({"inFront": "yes"}), json!({"weight": -1}), json!("crossed")] {
            assert!(s.execute("table.setCell", &json!({"row": 0, "col": 0, "diagonal": bad})).is_err(), "{bad}");
        }
        assert_eq!(cell(&s, 0, 0).lines, DiagonalLines::TopRight, "a refused edit changes nothing");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(cell(&s, 0, 0).lines, DiagonalLines::Crossed, "one undo step per edit");
    }

    #[test]
    fn cell_and_table_styles_apply_and_follow_edits() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 3, "cols": 2, "headerRows": 1})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Cell Head"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Head", "fill": "[Black]", "paragraphStyle": "Cell Head", "insets": 6})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Body", "fill": "[Paper]"})).unwrap();
        s.execute("style.table.create", &json!({"name": "Data", "header": "Head", "body": "Body", "border": {"weight": 2, "color": "[Black]"}}))
            .unwrap();
        s.execute("style.table.apply", &json!({"name": "Data"})).unwrap();
        let t = |s: &Session| -> designcraft_doc::Table {
            let d = &s.doc().unwrap().doc;
            (**d.story(designcraft_doc::StoryId(sid)).unwrap().tables.values().next().unwrap()).clone()
        };
        let tb = t(&s);
        assert_eq!(tb.style, "Data");
        assert_eq!(tb.options.border.weight, 2.0);
        let head = tb.cell(0, 0).unwrap();
        assert_eq!((head.fill.as_str(), head.style.as_str(), head.insets), ("[Black]", "Head", [6.0; 4]));
        assert_eq!(head.text.paras[0].style, "Cell Head");
        assert_eq!(tb.cell(1, 1).unwrap().style, "Body");
        // Editing the cell style updates its cells.
        s.execute("style.cell.edit", &json!({"name": "Head", "fill": "C=100 M=0 Y=0 K=0"})).unwrap();
        assert_eq!(t(&s).cell(0, 1).unwrap().fill, "C=100 M=0 Y=0 K=0");
        // Editing the table style re-applies it.
        s.execute("style.table.edit", &json!({"name": "Data", "border": {"weight": 4}})).unwrap();
        assert_eq!(t(&s).options.border.weight, 4.0);
        assert!(s.execute("style.cell.apply", &json!({"name": "Nope"})).is_err());
    }

    /// A document with a 2 × 2 table, the cursor in it; returns the session and the story.
    fn with_table() -> (Session, u64) {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": ""})).unwrap();
        let sid = r["story"].as_u64().unwrap();
        s.execute("text.select", &json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
        s.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
        (s, sid)
    }

    fn table(s: &Session, sid: u64) -> designcraft_doc::Table {
        (**s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap().tables.values().next().unwrap()).clone()
    }

    #[test]
    fn renaming_a_cell_or_table_style_updates_every_use() {
        let (mut s, sid) = with_table();
        s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Shaded Note", "basedOn": "Shaded"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Plain"})).unwrap();
        s.execute("style.table.create", &json!({"name": "Data", "body": "Shaded"})).unwrap();
        s.execute("style.table.create", &json!({"name": "Data Wide", "basedOn": "Data"})).unwrap();
        s.execute("style.table.apply", &json!({"name": "Data Wide"})).unwrap();
        s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
        s.execute("style.cell.apply", &json!({"name": "Shaded"})).unwrap();

        let made = s.execute("style.cell.edit", &json!({"name": "Shaded", "rename": " Dark ", "fill": "[Paper]"})).unwrap();
        assert_eq!(made["name"], "Dark");
        let styles = s.doc().unwrap().doc.styles.clone();
        assert!(styles.cell.iter().all(|c| c.name != "Shaded"));
        assert_eq!(styles.cell.iter().find(|c| c.name == "Shaded Note").unwrap().based_on.as_deref(), Some("Dark"));
        assert_eq!(styles.table.iter().find(|t| t.name == "Data").unwrap().body.as_deref(), Some("Dark"));
        assert_eq!(table(&s, sid).cell(0, 0).unwrap().style, "Dark");
        assert_eq!(table(&s, sid).cell(0, 0).unwrap().fill, "[Paper]", "the edit that came with the rename applied");

        s.execute("style.table.edit", &json!({"name": "Data", "rename": "Report"})).unwrap();
        let styles = s.doc().unwrap().doc.styles.clone();
        assert!(styles.table.iter().all(|t| t.name != "Data"));
        assert_eq!(styles.table.iter().find(|t| t.name == "Data Wide").unwrap().based_on.as_deref(), Some("Report"));
        assert_eq!(table(&s, sid).style, "Data Wide");
        s.execute("style.table.edit", &json!({"name": "Data Wide", "rename": "Report Wide"})).unwrap();
        assert_eq!(table(&s, sid).style, "Report Wide");

        // One undo step per rename.
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(table(&s, sid).style, "Data Wide");

        for (id, bad) in [
            ("style.cell.edit", json!({"name": "Dark", "rename": "Plain"})),
            ("style.cell.edit", json!({"name": "Dark", "rename": ""})),
            ("style.cell.edit", json!({"name": "Dark", "rename": "[None]"})),
            ("style.cell.edit", json!({"name": "[None]", "rename": "Blank"})),
            ("style.table.edit", json!({"name": "Report", "rename": "Data Wide"})),
            ("style.table.edit", json!({"name": "[Basic Table]", "rename": "Blank"})),
        ] {
            assert!(s.execute(id, &bad).is_err(), "{bad}");
        }
    }

    /// Puts a copy of the story's table, its cell (0, 0) in cell style `cell` and the table in
    /// table style `table`, inside the cell (1, 1) of that table, and returns a reader of the copy.
    fn nest_table(s: &mut Session, sid: u64, cell: &str, table_style: &str) -> impl Fn(&Session) -> designcraft_doc::Table + use<> {
        s.edit(|d, _| {
            let styles = std::sync::Arc::clone(&d.styles);
            let st = d.story_mut(designcraft_doc::StoryId(sid)).unwrap();
            let outer = std::sync::Arc::make_mut(st.tables.values_mut().next().unwrap());
            let inner = designcraft_doc::Table::clone(&styled_copy(&styles, outer, cell, table_style));
            let idx = outer.cells.len() - 1;
            outer.cells[idx].text.tables.insert(1, std::sync::Arc::new(inner));
            Ok(())
        })
        .unwrap();
        move |s: &Session| {
            let outer = table(s, sid);
            (**outer.cells.last().unwrap().text.tables.get(&1).unwrap()).clone()
        }
    }

    #[test]
    fn style_renames_and_deletes_reach_tables_nested_in_cells() {
        let (mut s, sid) = with_table();
        s.execute("style.cell.create", &json!({"name": "A", "fill": "[Black]"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Plain", "fill": "[Paper]"})).unwrap();
        s.execute("style.table.create", &json!({"name": "T", "border": {"weight": 3}})).unwrap();
        s.execute("style.table.create", &json!({"name": "Other", "border": {"weight": 5}})).unwrap();
        let inner = nest_table(&mut s, sid, "A", "T");

        s.execute("style.cell.edit", &json!({"name": "A", "rename": "B"})).unwrap();
        s.execute("style.table.edit", &json!({"name": "T", "rename": "U"})).unwrap();
        assert_eq!((inner(&s).cells[0].style.as_str(), inner(&s).style.as_str()), ("B", "U"));

        s.execute("style.cell.edit", &json!({"name": "B", "fill": "[Paper]"})).unwrap();
        assert_eq!(inner(&s).cells[0].fill, "[Paper]", "an edit reaches the nested cell");

        s.execute("style.cell.delete", &json!({"name": "B", "replaceWith": "Plain"})).unwrap();
        s.execute("style.table.delete", &json!({"name": "U", "replaceWith": "Other"})).unwrap();
        assert_eq!((inner(&s).cells[0].style.as_str(), inner(&s).style.as_str()), ("Plain", "Other"));
        assert_eq!(inner(&s).options.border.weight, 5.0);
    }

    /// A copy of `t` with the table style `table_style` and then the cell style `cell` on its cell
    /// (0, 0) applied, with their values.
    fn styled_copy(
        styles: &designcraft_doc::Styles,
        t: &designcraft_doc::Table,
        cell: &str,
        table_style: &str,
    ) -> std::sync::Arc<designcraft_doc::Table> {
        let mut copy = t.clone();
        styles.resolve_table_style(table_style).apply_to(&mut copy, &styles.cell);
        copy.style = table_style.to_string();
        designcraft_doc::resolve_cell_style(&styles.cell, cell).apply_to(&mut copy.cells[0]);
        std::sync::Arc::new(copy)
    }

    #[test]
    fn style_renames_edits_and_deletes_reach_tables_in_footnotes_and_endnotes() {
        let (mut s, sid) = with_table();
        s.execute("style.cell.create", &json!({"name": "A", "fill": "[Black]"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Plain", "fill": "[Paper]"})).unwrap();
        s.execute("style.table.create", &json!({"name": "T", "border": {"weight": 3}})).unwrap();
        s.execute("style.table.create", &json!({"name": "Other", "border": {"weight": 5}})).unwrap();
        s.edit(|d, _| {
            let styles = std::sync::Arc::clone(&d.styles);
            let st = d.story_mut(designcraft_doc::StoryId(sid)).unwrap();
            let outer = (**st.tables.values().next().unwrap()).clone();
            let mut note = designcraft_doc::Story::new(st.id);
            note.tables.insert(1, styled_copy(&styles, &outer, "A", "T"));
            st.notes.push(std::sync::Arc::new(designcraft_doc::Footnote { id: 1, text: note.clone() }));
            st.endnotes.push(std::sync::Arc::new(designcraft_doc::Footnote { id: 2, text: note }));
            Ok(())
        })
        .unwrap();
        let in_notes = |s: &Session| -> [designcraft_doc::Table; 2] {
            let st = s.doc().unwrap().doc.story(designcraft_doc::StoryId(sid)).unwrap();
            [(*st.notes[0].text.tables[&1]).clone(), (*st.endnotes[0].text.tables[&1]).clone()]
        };
        let looks = |s: &Session| in_notes(s).map(|t| (t.cells[0].style.clone(), t.cells[0].fill.clone(), t.style.clone(), t.options.border.weight));
        let both = |style: &str, fill: &str, table: &str, weight: f64| {
            std::array::from_fn::<_, 2, _>(|_| (style.to_string(), fill.to_string(), table.to_string(), weight))
        };

        s.execute("style.cell.edit", &json!({"name": "A", "rename": "B"})).unwrap();
        s.execute("style.table.edit", &json!({"name": "T", "rename": "U"})).unwrap();
        assert!(looks(&s).iter().all(|l| (l.0.as_str(), l.2.as_str()) == ("B", "U")), "renames reach footnotes and endnotes");

        s.execute("style.cell.edit", &json!({"name": "B", "fill": "[Paper]"})).unwrap();
        assert!(looks(&s).iter().all(|l| l.1 == "[Paper]"), "an edit reaches the cells in notes");

        s.execute("style.cell.delete", &json!({"name": "B", "replaceWith": "Plain"})).unwrap();
        s.execute("style.table.delete", &json!({"name": "U", "replaceWith": "Other"})).unwrap();
        assert_eq!(looks(&s), both("Plain", "[Paper]", "Other", 5.0), "deletes reach footnotes and endnotes");
    }

    #[test]
    fn style_renames_edits_and_deletes_reach_tables_nested_two_levels_deep() {
        let (mut s, sid) = with_table();
        s.execute("style.cell.create", &json!({"name": "A", "fill": "[Black]"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Plain", "fill": "[Paper]"})).unwrap();
        s.execute("style.table.create", &json!({"name": "T", "border": {"weight": 3}})).unwrap();
        s.execute("style.table.create", &json!({"name": "Other", "border": {"weight": 5}})).unwrap();
        // The table in the cell uses neither style; only the one inside it does.
        let _middle = nest_table(&mut s, sid, "Plain", "");
        s.edit(|d, _| {
            let styles = std::sync::Arc::clone(&d.styles);
            let st = d.story_mut(designcraft_doc::StoryId(sid)).unwrap();
            let outer = std::sync::Arc::make_mut(st.tables.values_mut().next().unwrap());
            let middle = std::sync::Arc::make_mut(outer.cells.last_mut().unwrap().text.tables.get_mut(&1).unwrap());
            let deep = styled_copy(&styles, middle, "A", "T");
            middle.cells.last_mut().unwrap().text.tables.insert(1, deep);
            Ok(())
        })
        .unwrap();
        let deep = |s: &Session| -> designcraft_doc::Table {
            let middle = table(s, sid).cells.last().unwrap().text.tables[&1].clone();
            (*middle.cells.last().unwrap().text.tables[&1]).clone()
        };
        let look = |s: &Session| {
            let t = deep(s);
            (t.cells[0].style.clone(), t.cells[0].fill.clone(), t.style.clone(), t.options.border.weight)
        };

        s.execute("style.cell.edit", &json!({"name": "A", "rename": "B"})).unwrap();
        s.execute("style.table.edit", &json!({"name": "T", "rename": "U"})).unwrap();
        assert_eq!((look(&s).0.as_str(), look(&s).2.as_str()), ("B", "U"));

        s.execute("style.cell.edit", &json!({"name": "B", "fill": "[Paper]"})).unwrap();
        assert_eq!(look(&s).1, "[Paper]", "an edit reaches the cell two levels down");

        s.execute("style.cell.delete", &json!({"name": "B", "replaceWith": "Plain"})).unwrap();
        s.execute("style.table.delete", &json!({"name": "U", "replaceWith": "Other"})).unwrap();
        assert_eq!(look(&s), ("Plain".to_string(), "[Paper]".to_string(), "Other".to_string(), 5.0));
    }

    #[test]
    fn deleting_a_style_leaves_alone_a_second_style_of_a_name_based_on_it() {
        // Of two styles named `Other`, the first is the one cells resolve to; the second, based
        // on the deleted style, doesn't make the cells using `Other` take a new look.
        let (mut s, sid) = with_table();
        s.execute("style.cell.create", &json!({"name": "Gone"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Plain"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Other", "fill": "[Paper]"})).unwrap();
        s.edit(|d, _| {
            let styles = d.styles_mut();
            let mut second = styles.cell.iter().find(|c| c.name == "Other").unwrap().clone();
            second.based_on = Some("Gone".into());
            styles.cell.push(second);
            let st = d.story_mut(designcraft_doc::StoryId(sid)).unwrap();
            let t = std::sync::Arc::make_mut(st.tables.values_mut().next().unwrap());
            t.cells[0].style = "Other".into();
            t.cells[0].fill = "[Black]".into();
            Ok(())
        })
        .unwrap();
        s.execute("style.cell.delete", &json!({"name": "Gone", "replaceWith": "Plain"})).unwrap();
        assert_eq!(table(&s, sid).cells[0].fill, "[Black]", "the cell keeps its own fill");
    }

    #[test]
    fn deleting_a_style_leaves_a_cell_on_a_deep_descendant_as_it_was() {
        let (mut s, sid) = with_table();
        // Root (fill [Black]) <- Gone <- M1..M20 <- Keep <- T1..T20: after Gone is deleted and Keep
        // takes its parent, T20 resolves through Root, which was beyond the resolver's 32 levels before.
        // The cell on T20 doesn't use the deleted style, so it keeps its look.
        s.execute("style.cell.create", &json!({"name": "Root", "fill": "[Black]"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Gone", "basedOn": "Root"})).unwrap();
        let mut prev = "Gone".to_string();
        for (stem, n) in [("M", 20), ("Keep", 0), ("T", 20)] {
            for i in 1..=n.max(1) {
                let name = if n == 0 { stem.to_string() } else { format!("{stem}{i}") };
                s.execute("style.cell.create", &json!({"name": name, "basedOn": prev})).unwrap();
                prev = name;
            }
        }
        assert_eq!(prev, "T20");
        s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
        s.execute("style.cell.apply", &json!({"name": "T20"})).unwrap();
        assert_ne!(table(&s, sid).cell(0, 0).unwrap().fill, "[Black]");

        let before = table(&s, sid).cell(0, 0).unwrap().fill.clone();

        s.execute("style.cell.delete", &json!({"name": "Gone", "replaceWith": "Keep"})).unwrap();
        assert_eq!(table(&s, sid).cell(0, 0).unwrap().fill, before);
        let keep = s.doc().unwrap().doc.styles.cell.iter().find(|c| c.name == "Keep").cloned().unwrap();
        assert_eq!(keep.based_on.as_deref(), Some("Root"), "the replacement takes the deleted style's parent");
    }

    #[test]
    fn a_style_cannot_be_based_on_itself_or_a_descendant() {
        let (mut s, _) = with_table();
        s.execute("style.cell.create", &json!({"name": "A"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "B", "basedOn": "A"})).unwrap();
        s.execute("style.table.create", &json!({"name": "TA"})).unwrap();
        s.execute("style.table.create", &json!({"name": "TB", "basedOn": "TA"})).unwrap();
        for (id, bad) in [
            ("style.cell.edit", json!({"name": "A", "basedOn": "B"})),
            ("style.cell.edit", json!({"name": "A", "basedOn": "A"})),
            ("style.cell.edit", json!({"name": "A", "basedOn": "Nope"})),
            ("style.table.edit", json!({"name": "TA", "basedOn": "TB"})),
            ("style.table.edit", json!({"name": "TA", "basedOn": "Nope"})),
        ] {
            assert!(s.execute(id, &bad).is_err(), "{bad}");
        }
        assert!(s.execute("style.cell.edit", &json!({"name": "B", "basedOn": "[None]"})).is_ok());
    }

    #[test]
    fn a_new_style_cannot_close_a_based_on_loop() {
        let (mut s, _) = with_table();
        for kind in ["cell", "table"] {
            let create = format!("style.{kind}.create");
            // The trimmed name is the base it names.
            assert!(s.execute(&create, &json!({"name": " Self ", "basedOn": "Self"})).is_err(), "{kind}: based on itself");
            // `X` names a missing base `Y`; a new `Y` based on `X` would close the loop.
            s.execute(&create, &json!({"name": "X", "basedOn": "Y"})).unwrap();
            assert!(s.execute(&create, &json!({"name": "Y", "basedOn": "X"})).is_err(), "{kind}: loop through another style");
            let list = s.execute("style.list", &json!({})).unwrap();
            let names = list[kind].as_array().unwrap();
            assert!(!names.iter().any(|n| n == "Self" || n == "Y"), "{kind}: nothing was created: {names:?}");
        }
    }

    #[test]
    fn only_the_built_in_styles_are_protected_not_every_name_in_brackets() {
        let (mut s, _) = with_table();
        // New styles can't take a name in brackets, but a loaded document can hold such styles.
        assert!(s.execute("style.cell.create", &json!({"name": "[Custom]"})).is_err());
        let custom = |name: &str| {
            (
                designcraft_doc::CellStyle { name: name.into(), ..Default::default() },
                designcraft_doc::TableStyle { name: name.into(), ..Default::default() },
            )
        };
        s.edit(|d, _| {
            let (cell, table) = custom("[Custom]");
            let styles = d.styles_mut();
            styles.cell.push(cell);
            styles.table.push(table);
            styles.cell.push(custom("[Again]").0);
            Ok(())
        })
        .unwrap();
        s.execute("style.cell.edit", &json!({"name": "[Custom]", "rename": "Custom"})).unwrap();
        s.execute("style.table.edit", &json!({"name": "[Custom]", "rename": "Custom"})).unwrap();
        s.execute("style.cell.delete", &json!({"name": "Custom"})).unwrap();
        s.execute("style.table.delete", &json!({"name": "Custom"})).unwrap();
        s.execute("style.cell.delete", &json!({"name": "[Again]"})).unwrap();
        assert!(s.execute("style.cell.delete", &json!({"name": "[None]"})).is_err());
        assert!(s.execute("style.table.edit", &json!({"name": "[Basic Table]", "rename": "Plain"})).is_err());
    }

    #[test]
    fn the_none_cell_style_can_only_be_duplicated() {
        let (mut s, _) = with_table();
        let before = s.doc().unwrap().doc.styles.cell.clone();
        for p in [json!({"name": "[None]", "fill": "[Black]"}), json!({"name": "[None]", "insets": 9}), json!({"name": "[None]", "rename": "Blank"})]
        {
            assert!(s.execute("style.cell.edit", &p).is_err(), "{p}");
        }
        assert!(s.execute("style.cell.delete", &json!({"name": "[None]"})).is_err());
        assert_eq!(s.doc().unwrap().doc.styles.cell, before, "[None] and the style list are unchanged");
        let copy = s.execute("style.cell.duplicate", &json!({"name": "[None]"})).unwrap()["name"].as_str().unwrap().to_string();
        assert!(s.execute("style.cell.edit", &json!({"name": copy, "fill": "[Black]"})).is_ok(), "its copy is an ordinary style");
    }

    #[test]
    fn a_long_based_on_chain_is_still_checked_for_loops() {
        let (mut s, _) = with_table();
        s.execute("style.cell.create", &json!({"name": "A0"})).unwrap();
        for i in 1..=40 {
            s.execute("style.cell.create", &json!({"name": format!("A{i}"), "basedOn": format!("A{}", i - 1)})).unwrap();
        }
        assert!(s.execute("style.cell.edit", &json!({"name": "A0", "basedOn": "A40"})).is_err());
        assert!(s.execute("style.cell.edit", &json!({"name": "A40", "basedOn": "A0"})).is_ok());
    }

    #[test]
    fn renaming_alone_keeps_the_overrides_of_the_cells_using_the_style() {
        let (mut s, sid) = with_table();
        s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]"})).unwrap();
        s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
        s.execute("style.cell.apply", &json!({"name": "Shaded"})).unwrap();
        s.execute("table.setCell", &json!({"fill": "[Paper]"})).unwrap();
        s.execute("style.cell.edit", &json!({"name": "Shaded", "rename": "Dark"})).unwrap();
        let cell = table(&s, sid).cell(0, 0).unwrap().clone();
        assert_eq!((cell.style.as_str(), cell.fill.as_str()), ("Dark", "[Paper]"));
    }

    #[test]
    fn clearing_overrides_gives_back_what_the_style_sets_and_keeps_the_text() {
        let (mut s, sid) = with_table();
        s.execute("style.cell.create", &json!({"name": "Roomy", "insets": 9})).unwrap();
        s.execute("style.cell.apply", &json!({"name": "Roomy", "row": 0, "col": 0})).unwrap();
        let insets = |s: &Session| table(s, sid).cell(0, 0).unwrap().insets;
        let styled = insets(&s);
        // An override: the cell's own value where the style sets another.
        s.execute("table.setCell", &json!({"row": 0, "col": 0, "insets": 3, "text": "Kept"})).unwrap();
        let own = insets(&s);
        assert_ne!(own, styled);

        s.execute("style.cell.apply", &json!({"name": "Roomy", "row": 0, "col": 0})).unwrap();
        assert_eq!(insets(&s), own, "a plain apply keeps the cell's own insets");

        s.execute("style.cell.apply", &json!({"name": "Roomy", "row": 0, "col": 0, "clearOverrides": true})).unwrap();
        let cell = table(&s, sid).cell(0, 0).unwrap().clone();
        assert_eq!(cell.insets, styled, "the insets go back to the style's");
        assert_eq!((cell.style.as_str(), cell.text.text.as_str()), ("Roomy", "Kept"));
    }

    #[test]
    fn deleting_a_style_with_a_replacement_further_down_its_chain_leaves_no_loop() {
        let (mut s, _) = with_table();
        for (name, base) in [("A", None), ("B", Some("A")), ("C", Some("B"))] {
            s.execute("style.cell.create", &json!({"name": name, "basedOn": base})).unwrap();
            s.execute("style.table.create", &json!({"name": format!("T{name}"), "basedOn": base.map(|b| format!("T{b}"))})).unwrap();
        }
        s.execute("style.cell.delete", &json!({"name": "A", "replaceWith": "C"})).unwrap();
        s.execute("style.table.delete", &json!({"name": "TA", "replaceWith": "TC"})).unwrap();
        let styles = s.doc().unwrap().doc.styles.clone();
        let based = |n: &str| styles.cell.iter().find(|c| c.name == n).unwrap().based_on.clone();
        assert_eq!((based("B").as_deref(), based("C")), (Some("C"), None));
        let based = |n: &str| styles.table.iter().find(|t| t.name == n).unwrap().based_on.clone();
        assert_eq!((based("TB").as_deref(), based("TC")), (Some("TC"), None));
    }

    #[test]
    fn deleting_with_the_built_in_default_keeps_the_look_even_when_the_built_in_was_edited() {
        let (mut s, sid) = with_table();
        s.execute("style.table.edit", &json!({"name": "[Basic Table]", "border": {"weight": 9, "color": "[Black]"}})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Light", "fill": "[Paper]"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Head", "insets": 4})).unwrap();
        s.execute("style.table.create", &json!({"name": "Thin", "border": {"weight": 1, "color": "[Black]"}, "body": "Light", "header": "Head"}))
            .unwrap();
        s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
        s.execute("table.options", &json!({"headerRows": 1})).unwrap();
        s.execute("style.cell.apply", &json!({"name": "Light"})).unwrap();
        s.execute("style.table.apply", &json!({"name": "Thin"})).unwrap();
        // A header cell takes the body style as a region style below its header style.
        let head = table(&s, sid).cell(0, 1).unwrap().clone();
        assert_ne!(head.fill, designcraft_doc::Cell::default().fill);
        s.execute("style.cell.delete", &json!({"name": "Light"})).unwrap();
        s.execute("style.table.delete", &json!({"name": "Thin"})).unwrap();
        let t = table(&s, sid);
        assert_eq!((t.cell(0, 0).unwrap().style.as_str(), t.cell(0, 0).unwrap().fill.as_str()), ("", "[Paper]"));
        assert_eq!(t.cell(0, 1).unwrap().fill, head.fill, "the header cell keeps the fill the deleted body style gave it");
        assert_eq!((t.style.as_str(), t.options.border.weight), ("", 1.0));
    }

    #[test]
    fn duplicating_a_cell_or_table_style_copies_its_settings_under_a_new_name() {
        let (mut s, _) = with_table();
        s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]", "insets": 6})).unwrap();
        let first = s.execute("style.cell.duplicate", &json!({"name": "Shaded"})).unwrap()["name"].as_str().unwrap().to_string();
        let second = s.execute("style.cell.duplicate", &json!({"name": "Shaded"})).unwrap()["name"].as_str().unwrap().to_string();
        let named = s.execute("style.cell.duplicate", &json!({"name": "Shaded", "to": "Dark"})).unwrap()["name"].as_str().unwrap().to_string();
        assert!(first != second && first != "Shaded" && second != "Shaded", "{first} {second}");
        assert_eq!(named, "Dark");
        let cells = s.doc().unwrap().doc.styles.cell.clone();
        for n in [&first, &second, &named] {
            let c = cells.iter().find(|c| c.name == *n).unwrap();
            assert_eq!((c.fill.as_deref(), c.insets), (Some("[Black]"), Some([6.0; 4])), "{n}");
        }
        s.execute("style.table.create", &json!({"name": "Ruled", "border": {"weight": 2, "color": "[Black]"}})).unwrap();
        let copy = s.execute("style.table.duplicate", &json!({"name": "Ruled"})).unwrap()["name"].as_str().unwrap().to_string();
        let tables = s.doc().unwrap().doc.styles.table.clone();
        assert_eq!(tables.iter().find(|t| t.name == copy).unwrap().border, tables.iter().find(|t| t.name == "Ruled").unwrap().border);
        for (id, bad) in [
            ("style.cell.duplicate", json!({"name": "Nope"})),
            ("style.cell.duplicate", json!({})),
            ("style.cell.duplicate", json!({"name": "Shaded", "to": "[None]"})),
            ("style.table.duplicate", json!({"name": "Nope"})),
        ] {
            assert!(s.execute(id, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn deleting_a_cell_style_gives_its_cells_the_replacement_and_its_children_keep_their_look() {
        let (mut s, sid) = with_table();
        s.execute("style.cell.create", &json!({"name": "Shaded", "fill": "[Black]", "insets": 6})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Shaded Note", "basedOn": "Shaded", "tint": 0.5})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Plain", "fill": "[Paper]", "insets": 2})).unwrap();
        s.execute("style.table.create", &json!({"name": "Data", "body": "Shaded"})).unwrap();
        let apply = |s: &mut Session, (r, c): (usize, usize), name: &str| {
            s.execute("table.select", &json!({"rows": [r, r], "cols": [c, c]})).unwrap();
            s.execute("style.cell.apply", &json!({"name": name})).unwrap();
        };
        apply(&mut s, (0, 0), "Shaded");
        apply(&mut s, (0, 1), "Shaded Note");
        apply(&mut s, (1, 1), "Plain");
        s.execute("table.setCell", &json!({"fill": "[Black]"})).unwrap(); // a local override on (1, 1)

        s.execute("style.cell.delete", &json!({"name": "Shaded", "replaceWith": "Plain"})).unwrap();
        let styles = s.doc().unwrap().doc.styles.clone();
        assert!(styles.cell.iter().all(|c| c.name != "Shaded"));
        assert_eq!(styles.cell.iter().find(|c| c.name == "Shaded Note").unwrap().based_on.as_deref(), Some("Plain"));
        assert_eq!(styles.table.iter().find(|t| t.name == "Data").unwrap().body.as_deref(), Some("Plain"));
        let t = table(&s, sid);
        let cell = |r, c| t.cell(r, c).unwrap();
        assert_eq!((cell(0, 0).style.as_str(), cell(0, 0).fill.as_str(), cell(0, 0).insets), ("Plain", "[Paper]", [2.0; 4]));
        assert_eq!(
            (cell(0, 1).style.as_str(), cell(0, 1).fill.as_str(), cell(0, 1).insets),
            ("Shaded Note", "[Black]", [6.0; 4]),
            "a cell on a style based on the deleted one keeps its look"
        );
        assert_eq!(cell(1, 1).fill, "[Black]", "cells already using the replacement keep their overrides");

        // [None] by default: the style goes, its cells keep their look.
        s.execute("style.cell.delete", &json!({"name": "Plain"})).unwrap();
        let t = table(&s, sid);
        assert_eq!((t.cell(0, 0).unwrap().style.as_str(), t.cell(0, 0).unwrap().fill.as_str()), ("", "[Paper]"));
        s.execute("edit.undo", &json!({})).unwrap();
        let plain = s.doc().unwrap().doc.styles.cell.iter().find(|c| c.name == "Plain").cloned().expect("undo brings it back");
        // A replacement based on the deleted style takes that style's parent, never itself.
        s.execute("style.cell.delete", &json!({"name": "Plain", "replaceWith": "Shaded Note"})).unwrap();
        let note = s.doc().unwrap().doc.styles.cell.iter().find(|c| c.name == "Shaded Note").cloned().unwrap();
        assert_eq!(note.based_on, plain.based_on);

        for bad in [
            json!({"name": "[None]"}),
            json!({"name": "Shaded Note", "replaceWith": "Shaded Note"}),
            json!({"name": "Shaded Note", "replaceWith": "Nope"}),
            json!({"name": "Nope"}),
        ] {
            assert!(s.execute("style.cell.delete", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn deleting_a_table_style_gives_its_tables_the_replacement_and_its_children_keep_their_look() {
        let (mut s, sid) = with_table();
        s.execute("style.table.create", &json!({"name": "Ruled", "border": {"weight": 2, "color": "[Black]"}})).unwrap();
        s.execute("style.table.create", &json!({"name": "Ruled Wide", "basedOn": "Ruled", "spaceBefore": 6})).unwrap();
        s.execute("style.table.create", &json!({"name": "Boxed", "border": {"weight": 4, "color": "[Black]"}})).unwrap();
        s.execute("style.table.apply", &json!({"name": "Ruled Wide"})).unwrap();
        assert_eq!(table(&s, sid).options.border.weight, 2.0);

        // The table uses a style based on the deleted one: it keeps its look under the new parent.
        s.execute("style.table.delete", &json!({"name": "Ruled", "replaceWith": "Boxed"})).unwrap();
        let styles = s.doc().unwrap().doc.styles.clone();
        assert!(styles.table.iter().all(|t| t.name != "Ruled"));
        assert_eq!(styles.table.iter().find(|t| t.name == "Ruled Wide").unwrap().based_on.as_deref(), Some("Boxed"));
        assert_eq!((table(&s, sid).style.as_str(), table(&s, sid).options.border.weight), ("Ruled Wide", 2.0));

        // [Basic Table] by default: the style goes, its tables keep their look.
        s.execute("style.table.apply", &json!({"name": "Boxed"})).unwrap();
        s.execute("style.table.delete", &json!({"name": "Boxed"})).unwrap();
        assert_eq!((table(&s, sid).style.as_str(), table(&s, sid).options.border.weight), ("", 4.0));
        let styles = s.doc().unwrap().doc.styles.clone();
        assert_eq!(styles.table.iter().find(|t| t.name == "Ruled Wide").unwrap().based_on.as_deref(), Some("[Basic Table]"));

        for bad in [json!({"name": "[Basic Table]"}), json!({"name": "Ruled Wide", "replaceWith": "Ruled Wide"}), json!({"name": "Nope"})] {
            assert!(s.execute("style.table.delete", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_rename_or_copy_that_loops_the_based_on_chain_is_refused() {
        let (mut s, _) = with_table();
        for kind in ["cell", "table"] {
            let create = format!("style.{kind}.create");
            let edit = format!("style.{kind}.edit");
            let dup = format!("style.{kind}.duplicate");
            // `A` is based on a base `M` that does not exist (an imported file can do this).
            s.execute(&create, &json!({"name": "A", "basedOn": "M"})).unwrap();
            assert!(s.execute(&edit, &json!({"name": "A", "rename": "M"})).is_err(), "{kind}: A renamed to its own base");
            assert!(s.execute(&dup, &json!({"name": "A", "to": "M"})).is_err(), "{kind}: A copied under its own base");
            // `C` is based on missing `N`; renaming `B` (based on `C`) to `N` closes the loop through C.
            s.execute(&create, &json!({"name": "C", "basedOn": "N"})).unwrap();
            s.execute(&create, &json!({"name": "B", "basedOn": "C"})).unwrap();
            assert!(s.execute(&edit, &json!({"name": "B", "rename": "N"})).is_err(), "{kind}: loop through another style");
            // Ordinary renames and copies still work.
            s.execute(&edit, &json!({"name": "A", "rename": "A2"})).unwrap();
            s.execute(&dup, &json!({"name": "A2", "to": "A3"})).unwrap();
        }
    }

    #[test]
    fn naming_a_region_style_takes_the_region_off_same_as_body() {
        let (mut s, _) = with_table();
        s.execute("style.cell.create", &json!({"name": "Head"})).unwrap();
        s.execute("style.table.create", &json!({"name": "Data"})).unwrap();
        {
            let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            for t in &mut d.styles_mut().table {
                (t.header_same_as_body, t.footer_same_as_body) = (Some(true), Some(true));
            }
        }
        s.execute("style.table.edit", &json!({"name": "Data", "header": "Head"})).unwrap();
        let ts = s.doc().unwrap().doc.styles.table.iter().find(|t| t.name == "Data").cloned().unwrap();
        assert_eq!((ts.header_same_as_body, ts.footer_same_as_body), (Some(false), Some(true)), "only the region named");
    }

    #[test]
    fn editing_one_inset_side_keeps_the_others_and_what_they_inherit() {
        let (mut s, sid) = with_table();
        s.execute("style.cell.create", &json!({"name": "Base", "insets": [6, 7, 8, 9]})).unwrap();
        s.execute("style.cell.create", &json!({"name": "Roomy", "basedOn": "Base"})).unwrap();
        s.execute("style.cell.edit", &json!({"name": "Roomy", "insets": {"top": 4}})).unwrap();
        s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
        s.execute("style.cell.apply", &json!({"name": "Roomy"})).unwrap();
        assert_eq!(table(&s, sid).cell(0, 0).unwrap().insets, [4.0, 7.0, 8.0, 9.0]);
        // The base changing still reaches the sides Roomy does not set.
        s.execute("style.cell.edit", &json!({"name": "Base", "insets": [1, 2, 3, 4]})).unwrap();
        assert_eq!(table(&s, sid).cell(0, 0).unwrap().insets, [4.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn a_style_already_in_a_loop_can_still_have_its_other_settings_edited() {
        let (mut s, _) = with_table();
        s.execute("style.cell.create", &json!({"name": "A"})).unwrap();
        s.execute("style.cell.create", &json!({"name": "B", "basedOn": "A"})).unwrap();
        s.execute("style.table.create", &json!({"name": "TA"})).unwrap();
        s.execute("style.table.create", &json!({"name": "TB", "basedOn": "TA"})).unwrap();
        {
            // An imported file can hold a loop the commands would refuse.
            let d = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            d.styles_mut().cell.iter_mut().find(|c| c.name == "A").unwrap().based_on = Some("B".into());
            d.styles_mut().table.iter_mut().find(|t| t.name == "TA").unwrap().based_on = Some("TB".into());
        }
        s.execute("style.cell.edit", &json!({"name": "A", "fill": "[Black]"})).unwrap();
        s.execute("style.cell.edit", &json!({"name": "A", "basedOn": "B"})).unwrap();
        s.execute("style.cell.edit", &json!({"name": "A", "basedOn": null})).unwrap();
        s.execute("style.table.edit", &json!({"name": "TA", "spaceBefore": 3})).unwrap();
        s.execute("style.table.edit", &json!({"name": "TA", "basedOn": "TB"})).unwrap();
        // A loop the edit would make is still refused.
        assert!(s.execute("style.cell.edit", &json!({"name": "A", "basedOn": "B"})).is_err());
    }

    #[test]
    fn an_inset_side_that_is_not_one_or_not_a_number_is_refused() {
        let (mut s, _) = with_table();
        s.execute("style.cell.create", &json!({"name": "Roomy"})).unwrap();
        for bad in [json!({"tpo": 4}), json!({"top": "4"}), json!({"top": 4, "side": 1})] {
            assert!(s.execute("style.cell.edit", &json!({"name": "Roomy", "insets": bad.clone()})).is_err(), "{bad}");
        }
        let roomy = s.doc().unwrap().doc.styles.cell.iter().find(|c| c.name == "Roomy").cloned().unwrap();
        assert_eq!(roomy.inset_overrides, [None; 4], "nothing changed");
    }

    #[test]
    fn a_region_can_be_put_back_on_the_body_style() {
        let (mut s, _) = with_table();
        s.execute("style.cell.create", &json!({"name": "Head"})).unwrap();
        s.execute("style.table.create", &json!({"name": "Data", "header": "Head"})).unwrap();
        s.execute("style.table.edit", &json!({"name": "Data", "headerSameAsBody": true})).unwrap();
        let ts = s.doc().unwrap().doc.styles.table.iter().find(|t| t.name == "Data").cloned().unwrap();
        assert_eq!(ts.header_same_as_body, Some(true));
        s.execute("style.table.edit", &json!({"name": "Data", "header": "Head"})).unwrap();
        let ts = s.doc().unwrap().doc.styles.table.iter().find(|t| t.name == "Data").cloned().unwrap();
        assert_eq!(ts.header_same_as_body, Some(false), "naming a style takes it off again");
    }

    #[test]
    fn deleting_a_style_keeps_the_look_of_styles_beyond_the_resolver_depth() {
        let (mut s, sid) = with_table();
        for kind in ["cell", "table"] {
            let (create, edit, delete, apply) =
                (format!("style.{kind}.create"), format!("style.{kind}.edit"), format!("style.{kind}.delete"), format!("style.{kind}.apply"));
            let (low, high) = if kind == "cell" { ("fill", ["[Paper]", "[Black]"]) } else { ("spaceBefore", ["1", "2"]) };
            let value = |v: &str| if kind == "cell" { json!(v) } else { json!(v.parse::<f64>().unwrap()) };
            s.execute(&create, &json!({"name": "P", low: value(high[0])})).unwrap();
            s.execute(&create, &json!({"name": "L0", "basedOn": "P"})).unwrap();
            for i in 1..=36 {
                s.execute(&create, &json!({"name": format!("L{i}"), "basedOn": format!("L{}", i - 1)})).unwrap();
            }
            s.execute(&edit, &json!({"name": "L34", low: value(high[1])})).unwrap();
            s.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
            s.execute(&apply, &json!({"name": "L36"})).unwrap();
            let seen = |s: &Session| {
                let t = table(s, sid);
                if kind == "cell" { t.cell(0, 0).unwrap().fill.clone() } else { t.options.space_before.to_string() }
            };
            // The resolver reads 32 styles, so L36 sees L34's value, not P's.
            assert_eq!(seen(&s), high[1], "{kind}");
            // L35 takes L0's parent keeping its look, and L1 is based on L35 keeping its own.
            s.execute(&delete, &json!({"name": "L0", "replaceWith": "L35"})).unwrap();
            assert_eq!(seen(&s), high[1], "{kind}: the user of L36 keeps its look");
            let styles = s.doc().unwrap().doc.styles.clone();
            let l1 = if kind == "cell" {
                designcraft_doc::resolve_cell_style(&styles.cell, "L1").fill.unwrap_or_default()
            } else {
                styles.resolve_table_style("L1").space_before.unwrap_or_default().to_string()
            };
            assert_eq!(l1, high[0], "{kind}: L1 keeps the value it inherited from P under L35");
        }
    }
}

#[cfg(test)]
mod style_alt_rows_tests {
    use serde_json::json;

    use super::{TableStyleStrokes, table_style_fields};

    #[test]
    fn style_alt_rows_counts_saturate() {
        let mut ts = designcraft_doc::TableStyle::default();
        let p = json!({"altRows": {"first": 4294967297u64, "next": 4294967296u64, "skipFirst": 4294967295u64, "skipLast": 3}});
        table_style_fields(&mut ts, &p, TableStyleStrokes::default(), "style.table.create").unwrap();
        let a = ts.alt_rows.unwrap();
        assert_eq!(a.first, u32::MAX, "first");
        assert_eq!(a.next, u32::MAX, "next");
        assert_eq!(a.skip_first, u32::MAX, "skip_first");
        assert_eq!(a.skip_last, 3, "skip_last");
    }
}

#[cfg(test)]
mod overlay_tests {
    use super::overlay;

    #[test]
    fn overlay_keeps_overprint_flags() {
        let mut slot = designcraft_doc::CellStrokeAttrs::default();
        overlay(&mut slot, designcraft_doc::CellStrokeAttrs { overprint: Some(true), gap_overprint: Some(true), ..Default::default() });
        assert_eq!((slot.overprint, slot.gap_overprint), (Some(true), Some(true)));
    }
}
