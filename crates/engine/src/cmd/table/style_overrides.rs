//! Overrides of table and cell styles: reading which values of the target cells or table differ
//! from their styles, clearing them, resetting cell attributes no style defines, and breaking the
//! link between cells or a table and their styles.
//!
//! Each command changes a copy of the target table and puts it in place only when a value
//! changed, so a command with nothing to do leaves no undo step.

use designcraft_doc::{
    BASIC_TABLE, Cell, CellAttr, CellChain, NO_CELL_STYLE, NO_TABLE_STYLE, TableAttr, clear_edge_copies, restyle_cell, restyle_table, table_overrides,
};

use super::target::{Tgt, edit_table_styles, target};
use super::{Document, Result, Session, Table, Value, bad, json};

const CELL_CLEAR: &str = "style.cell.clearOverrides";
const TABLE_CLEAR: &str = "style.table.clearOverrides";
const CELL_UNDEFINED: &str = "style.cell.clearUndefined";
const CELL_BREAK: &str = "style.cell.breakLink";
const TABLE_BREAK: &str = "style.table.breakLink";
const QUERY: &str = "table.styleOverrides";

fn table<'a>(d: &'a Document, g: &Tgt, cmd: &str) -> Result<&'a Table> {
    d.story(g.story).and_then(|st| st.find_table(g.table)).ok_or_else(|| bad(cmd, "no table"))
}

/// A table's style name; tables on [Basic Table] store none.
fn table_style_name(t: &Table) -> &str {
    if t.style.is_empty() { BASIC_TABLE } else { &t.style }
}

/// [`change_cells`] for a clear, which takes the copies of cleared edges in the facing cells with it.
fn clear_cells(s: &Session, g: &Tgt, cmd: &str, f: impl FnMut(&mut Cell, &CellChain) -> bool) -> Result<(Table, usize)> {
    let (mut t, n) = change_cells(s, g, cmd, f)?;
    if n > 0 {
        let d = &s.doc()?.doc;
        let before = table(d, g, cmd)?;
        let ts = d.styles.table_style_of(before);
        let styles = (d.styles.cell.as_slice(), &ts);
        clear_edge_copies(styles, styles, before, &mut t, before.selected_areas(g.range).into_iter().flatten());
    }
    Ok((t, n))
}

/// A copy of the target table with `f` run on each target owner cell, and on the cells its merged
/// area covers, with the chain that cell has now; and the number of owner cells whose area `f`
/// changed.
fn change_cells(s: &Session, g: &Tgt, cmd: &str, mut f: impl FnMut(&mut Cell, &CellChain) -> bool) -> Result<(Table, usize)> {
    let d = &s.doc()?.doc;
    let before = table(d, g, cmd)?;
    let mut t = before.clone();
    let mut n = 0;
    for area in before.selected_areas(g.range) {
        let mut changed = false;
        for (r, c) in area {
            let chain = CellChain::of_cell(&d.styles, before, r, c);
            if let Some(cell) = t.cell_mut(r, c) {
                changed |= f(cell, &chain);
            }
        }
        n += usize::from(changed);
    }
    Ok((t, n))
}

/// Puts `t` in place of the target table when `n` cells changed (one undo step), and reports `n`.
fn commit_cells(s: &mut Session, g: &Tgt, cmd: &str, t: Table, n: usize) -> Result<Value> {
    if n > 0 {
        edit_table_styles(s, g, cmd, |slot| {
            *slot = t;
            Ok(())
        })?;
    }
    Ok(json!({"cells": n}))
}

/// `style.cell.clearOverrides`: each target owner cell, and the cells it covers, takes its styles' values for every
/// attribute they define.
pub(super) fn cell_clear_overrides(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, CELL_CLEAR)?;
    let (t, n) = clear_cells(s, &g, CELL_CLEAR, |cell, chain| restyle_cell(cell, chain, chain, false))?;
    commit_cells(s, &g, CELL_CLEAR, t, n)
}

/// `style.table.clearOverrides`: the target table takes its style's values for every option the
/// style defines; its cells are not touched.
pub(super) fn table_clear_overrides(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, TABLE_CLEAR)?;
    let d = &s.doc()?.doc;
    let mut t = table(d, &g, TABLE_CLEAR)?.clone();
    let ts = d.styles.table_style_of(&t);
    let changed = restyle_table(&mut t, &ts, &ts, false);
    if changed {
        edit_table_styles(s, &g, TABLE_CLEAR, |slot| {
            *slot = t;
            Ok(())
        })?;
    }
    Ok(json!({"changed": changed}))
}

/// The side (top, left, bottom, right) of an inset or stroke attribute.
fn side(a: CellAttr) -> usize {
    match a {
        CellAttr::InsetLeft | CellAttr::StrokeLeft => 1,
        CellAttr::InsetBottom | CellAttr::StrokeBottom => 2,
        CellAttr::InsetRight | CellAttr::StrokeRight => 3,
        _ => 0,
    }
}

fn set<T: PartialEq + Clone>(slot: &mut T, value: &T) -> bool {
    if slot == value {
        return false;
    }
    *slot = value.clone();
    true
}

/// `cell`'s value of `a` becomes `blank`'s; true when it changed. A stroke edge also gives up its
/// precedence over the table border, as on a new cell. `paragraphStyle` is not reset.
fn reset(cell: &mut Cell, a: CellAttr, blank: &Cell) -> bool {
    let i = side(a);
    match a {
        CellAttr::Fill => set(&mut cell.fill, &blank.fill),
        CellAttr::FillTint => set(&mut cell.fill_tint, &blank.fill_tint),
        CellAttr::InsetTop | CellAttr::InsetLeft | CellAttr::InsetBottom | CellAttr::InsetRight => set(&mut cell.insets[i], &blank.insets[i]),
        CellAttr::Vj => set(&mut cell.vj, &blank.vj),
        CellAttr::FirstBaseline => set(&mut cell.first_baseline, &blank.first_baseline),
        CellAttr::FirstBaselineMin => set(&mut cell.first_baseline_min, &blank.first_baseline_min),
        CellAttr::StrokeTop | CellAttr::StrokeLeft | CellAttr::StrokeBottom | CellAttr::StrokeRight => {
            // `|`, not `||`: every part of the edge is reset.
            set(&mut cell.strokes[i], &blank.strokes[i])
                | set(&mut cell.border_overrides[i], &blank.border_overrides[i])
                | set(&mut cell.stroke_defined[i], &blank.stroke_defined[i])
                | set(&mut cell.stroke_priorities[i], &blank.stroke_priorities[i])
        }
        CellAttr::ParagraphStyle => false,
    }
}

/// `style.cell.clearUndefined`: in each target owner cell, and the cells it covers, every attribute but `paragraphStyle`
/// that none of its styles defines takes a new cell's value. A cell with no style resets them all.
pub(super) fn cell_clear_undefined(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, CELL_UNDEFINED)?;
    let blank = Cell::default();
    let (t, n) = clear_cells(s, &g, CELL_UNDEFINED, |cell, chain| {
        let defined = chain.defined();
        CellAttr::ALL.into_iter().filter(|a| !defined.contains(a)).fold(false, |changed, a| reset(cell, a, &blank) | changed)
    })?;
    commit_cells(s, &g, CELL_UNDEFINED, t, n)
}

/// `style.cell.breakLink`: each target owner cell, and each cell it covers, with a cell style, direct or from its table's
/// regions, keeps its values, loses its style name and is unlinked from the region styles, so
/// later edits of those styles leave it alone.
pub(super) fn cell_break_link(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, CELL_BREAK)?;
    let (t, n) = change_cells(s, &g, CELL_BREAK, |cell, chain| {
        let styled = !chain.styles.is_empty() || !(cell.style.is_empty() || cell.style == NO_CELL_STYLE);
        if styled {
            cell.set_style("", false);
            cell.unlinked = true;
        }
        styled
    })?;
    if n == 0 {
        return Err(bad(CELL_BREAK, "the cells have no cell style"));
    }
    commit_cells(s, &g, CELL_BREAK, t, n)
}

/// `style.table.breakLink`: the target table keeps its options and cells and takes
/// [No table style], so edits of its old style, [Basic Table] included, no longer reach it. Its
/// cells' style names stay and become direct styles, since no region styles are left to give them.
pub(super) fn table_break_link(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, TABLE_BREAK)?;
    if table(&s.doc()?.doc, &g, TABLE_BREAK)?.style == NO_TABLE_STYLE {
        return Err(bad(TABLE_BREAK, "the table has no table style"));
    }
    edit_table_styles(s, &g, TABLE_BREAK, |t| {
        t.style = NO_TABLE_STYLE.into();
        for cell in t.cells.iter_mut().filter(|cell| !cell.unlinked) {
            let style = std::mem::take(&mut cell.style);
            cell.set_style(&style, true);
        }
        Ok(json!({}))
    })
}

/// `table.styleOverrides`: the target table's style and the options in which it differs from it,
/// and for the target owner cells their style ("(Mixed)" when they differ), whether it is direct
/// (true, false, or "(Mixed)"), their winning region style (null when none or when they differ) and the union of their overrides, both lists in
/// vocabulary order.
pub(super) fn style_overrides(s: &mut Session, p: &Value) -> Result<Value> {
    let g = target(s, p, QUERY)?;
    let d = &s.doc()?.doc;
    let t = table(d, &g, QUERY)?;
    let ts = d.styles.table_style_of(t);
    let table_attrs: Vec<&str> = table_overrides(&ts, t).into_iter().map(TableAttr::name).collect();

    let mut names = Vec::new();
    let mut directs = Vec::new();
    let mut regions = Vec::new();
    let mut overridden = Vec::new();
    for (r, c) in t.selected_owners(g.range) {
        let Some(cell) = t.cell(r, c) else { continue };
        let chain = CellChain::of_cell(&d.styles, t, r, c);
        names.push(if cell.style.is_empty() { NO_CELL_STYLE } else { cell.style.as_str() });
        directs.push(chain.direct.is_some());
        regions.push(chain.region().map(str::to_string));
        overridden.extend(chain.overrides(cell));
    }
    let cell_style = match names.first() {
        Some(first) if names.iter().all(|n| n == first) => *first,
        Some(_) => "(Mixed)",
        None => NO_CELL_STYLE,
    };
    let direct = match directs.first() {
        Some(first) if directs.iter().all(|d| d == first) => json!(first),
        Some(_) => json!("(Mixed)"),
        None => json!(false),
    };
    let region = regions.first().filter(|first| regions.iter().all(|r| r == *first)).cloned().flatten();
    let cell_attrs: Vec<&str> = CellAttr::ALL.into_iter().filter(|a| overridden.contains(a)).map(CellAttr::name).collect();
    Ok(json!({
        "table": {"style": table_style_name(t), "overrides": table_attrs},
        "cells": {"style": cell_style, "direct": direct, "region": region, "overrides": cell_attrs},
    }))
}
