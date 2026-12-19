//! Paste over table cells: tab-separated text fills a cell range from its top-left cell
//! (TBL-P06 rules P2–P5). Copied cells (P1) reuse [`paste_over`] with their own cell writer.

use designcraft_doc::{Cell, CellAddr, CellRange, Selection, StoryId, Table, TableSel, TextSel};
use serde_json::{Value, json};

use crate::{Result, Session};

const ID: &str = "edit.paste";

fn bad(msg: impl Into<String>) -> crate::EngineError {
    super::super::bad(ID, msg)
}

/// The cells a paste fills.
#[derive(Clone, Copy, Debug)]
pub(super) struct CellTarget {
    pub(super) story: StoryId,
    pub(super) table: u64,
    /// The owner cell at the range's top-left position: grid position (0, 0) lands here, whichever
    /// corner a keyboard selection started from.
    pub(super) r0: usize,
    pub(super) c0: usize,
    /// The selected range; under the caret rule, the caret's cell alone.
    pub(super) range: CellRange,
}

/// The cell range a paste targets: the selected cells or, with `caret_rule`, the cell holding an
/// insertion point (an empty text selection) when no cells are selected. Footnote text is
/// addressed as a cell too, but isn't in a table.
pub(super) fn cell_target(s: &Session, caret_rule: bool) -> Option<CellTarget> {
    let st = s.active()?;
    let sel = &st.selection;
    let (story, table, range) = match sel.cells {
        Some(c) => (c.story, c.table, c.range),
        None => {
            let t = sel.text.filter(|t| caret_rule && t.is_caret())?;
            let c = t.cell.filter(|c| c.footnote_id().is_none())?;
            (t.story, c.table, CellRange::cell(c.row, c.col))
        }
    };
    let tb = st.doc.story(story)?.tables.get(&table)?;
    if range.r0 >= tb.nrows() || range.c0 >= tb.ncols() {
        return None;
    }
    let (r0, c0) = tb.owner(range.r0, range.c0);
    Some(CellTarget { story, table, r0, c0, range })
}

/// Rows of fields from clipboard text: line ends made LF and story markers dropped
/// ([`super::outside_text`]), rows split on LF and fields on TAB, a field in double quotes
/// (`""` inside for one) holding TABs and LFs as spreadsheet applications write it. One final LF
/// ends the last row. Short rows are padded with empty fields. Text with no TAB and no LF is one
/// field as it is.
///
/// At most `max_rows` rows of `max_cols` fields are read; the rest is skipped as it is scanned,
/// so oversized text is refused by [`check_fit`] without being built whole.
pub(super) fn grid_from_text(text: &str, max_rows: usize, max_cols: usize) -> Result<Vec<Vec<String>>> {
    let text = super::outside_text(text)?;
    let mut grid = if text.contains(['\t', '\n']) { craft_csv::records(&text, '\t', '"', max_rows, max_cols) } else { vec![vec![text]] };
    let cols = grid.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return Err(bad("the clipboard holds no text"));
    }
    for row in &mut grid {
        row.resize(cols, String::new());
    }
    Ok(grid)
}

/// P4-1: a `rows` × `cols` grid pasted from cell `(r0, c0)` must fit in the table. Merged cells
/// don't change the fit.
pub(super) fn check_fit(table: &Table, r0: usize, c0: usize, rows: usize, cols: usize) -> Result<()> {
    let (a, b) = (table.nrows().saturating_sub(r0), table.ncols().saturating_sub(c0));
    if rows <= a && cols <= b {
        return Ok(());
    }
    Err(fit_refusal(&rows.to_string(), &cols.to_string(), a, b))
}

fn fit_refusal(rows: &str, cols: &str, a: usize, b: usize) -> crate::EngineError {
    bad(format!(
        "the copied data needs {rows} rows and {cols} columns from the selected cell; the table has {a} rows and {b} columns there. Insert rows or columns first."
    ))
}

fn target_table<'a>(s: &'a Session, target: &CellTarget) -> Result<&'a Table> {
    s.doc()?.doc.story(target.story).and_then(|x| x.tables.get(&target.table)).map(|t| &**t).ok_or_else(|| bad("no table"))
}

/// P4: fill a `rows` × `cols` grid into the target table from `(target.r0, target.c0)`, as one
/// undo step. `write(cell, i, j)` writes grid position `(i, j)` into its owner cell and returns
/// false when it leaves the cell alone (a graphic cell under a text paste); it must keep the
/// cell's spans. Positions on covered cells are skipped. Afterwards the pasted area, grown over
/// the merges it touches, is the cell selection. Returns
/// `{"cells", "rows", "cols", "skipped", "warnings"?}`.
pub(super) fn paste_over(s: &mut Session, target: &CellTarget, rows: usize, cols: usize, mut write: impl FnMut(&mut Cell, usize, usize) -> bool) -> Result<Value> {
    if rows == 0 || cols == 0 {
        return Err(bad("the clipboard holds no text"));
    }
    check_fit(target_table(s, target)?, target.r0, target.c0, rows, cols)?;
    let CellTarget { story, table, r0, c0, .. } = *target;
    s.edit(|d, sel| {
        let st = d.story_mut(story).ok_or_else(|| bad("no story"))?;
        let t = st.table_mut(table).ok_or_else(|| bad("no table"))?;
        let owners = t.owners();
        let nc = t.ncols();
        let (mut cells, mut skipped) = (0usize, 0usize);
        for i in 0..rows {
            for j in 0..cols {
                let (r, c) = (r0 + i, c0 + j);
                if owners.get(r * nc + c) != Some(&(r, c)) {
                    skipped += 1;
                    continue;
                }
                match t.cell_mut(r, c) {
                    Some(cell) if write(cell, i, j) => cells += 1,
                    _ => skipped += 1,
                }
            }
        }
        let area = t.expand_range(CellRange::new(r0, c0, r0 + rows - 1, c0 + cols - 1));
        let (row, col) = t.owner(area.r0, area.c0);
        let frame = sel.text.filter(|x| x.story == story).and_then(|x| x.frame);
        *sel = Selection {
            cells: Some(TableSel { story, table, range: area }),
            text: Some(TextSel { story, anchor: 0, focus: 0, frame, cell: Some(CellAddr { table, row, col }) }),
            ..Default::default()
        };
        let mut out = json!({"cells": cells, "rows": rows, "cols": cols, "skipped": skipped});
        if skipped > 0 {
            out["warnings"] = json!([format!("{skipped} values fell on merged or graphic cells and were left out")]);
        }
        Ok(out)
    })
}

/// P4-3: `field` replaces the cell's text in the paragraph format of its first paragraph and the
/// character format at its start (the rule of [`Cell::blank_like`]); an LF starts a new
/// paragraph. Fill, strokes, insets and style stay. A graphic cell is left alone.
fn write_text(cell: &mut Cell, field: &str) -> bool {
    if cell.graphic.is_some() {
        return false;
    }
    let mut text = cell.blank_like().text;
    text.insert(0, field);
    cell.text = text;
    true
}

/// `edit.paste` over table cells. `None`: not a cell paste, so the paste goes on as at any caret.
///
/// - P2: with cells selected, the clipboard's text (`text`, else the text copied here) fills
///   them from the top-left selected cell.
/// - P3: with an insertion point in a cell and no cells selected, text holding a TAB does the
///   same from that cell; other text inserts at the caret.
/// - Paste without Formatting (`formatted` false) never fills cells.
pub(super) fn paste_cells(s: &mut Session, text: Option<&str>, formatted: bool) -> Result<Option<Value>> {
    if !formatted || s.active().is_none() {
        return Ok(None);
    }
    // The text copied here, while the system clipboard still holds it (the rule of `paste_text`).
    let own = s.text_clipboard.clone().filter(|(_, p, _)| text.is_none_or(|x| x.replace("\r\n", "\n") == *p));
    // P1 and P6, a copied table or cells: TBL-010.
    if own.as_ref().is_some_and(|(slice, _, _)| super::lone_table(slice).is_some()) {
        return Ok(None);
    }
    let text = match (text, own) {
        (Some(x), _) => x.to_string(),
        // A copy with no plain text (a note reference alone) has only its stand-in to give.
        (None, Some((slice, p, _))) if !super::plain(&slice).is_empty() => p,
        _ => return Ok(None),
    };
    let Some(target) = cell_target(s, text.contains('\t')) else { return Ok(None) };
    let (free_rows, free_cols, anchor_graphic) = {
        let t = target_table(s, &target)?;
        let graphic = t.cell(target.r0, target.c0).is_some_and(|c| c.graphic.is_some());
        (t.nrows().saturating_sub(target.r0), t.ncols().saturating_sub(target.c0), graphic)
    };
    // One past the room left, so a grid too big is still seen as too big.
    let grid = grid_from_text(&text, free_rows.saturating_add(1), free_cols.saturating_add(1))?;
    let (rows, cols) = (grid.len(), grid.first().map_or(0, Vec::len));
    // The grid was read only to one past the room left, so its true size may be larger.
    if rows > free_rows || cols > free_cols {
        let shown = |n: usize, room: usize| if n > room { format!("more than {room}") } else { n.to_string() };
        return Err(fit_refusal(&shown(rows, free_rows), &shown(cols, free_cols), free_rows, free_cols));
    }
    if rows == 1 && cols == 1 && anchor_graphic {
        return Err(bad(super::super::table::GRAPHIC_CELL_HOLDS_NO_TEXT));
    }
    let field = |i: usize, j: usize| grid.get(i).and_then(|row| row.get(j)).map_or("", String::as_str);
    paste_over(s, &target, rows, cols, |cell, i, j| write_text(cell, field(i, j))).map(Some)
}
