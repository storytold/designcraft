//! Paste over table cells: tab-separated text fills a cell range from its top-left cell
//! (TBL-P06 rules P2–P5), and copied cells or a copied table replace the cells they land on (P1).

use std::borrow::Cow;
use std::sync::Arc;

use designcraft_doc::{Cell, CellAddr, CellChain, CellRange, Document, Selection, Story, StoryId, Table, TableSel, TextSel, restyle_cell};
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
    let tb = st.doc.story(story)?.find_table(table)?;
    if range.r0 >= tb.nrows() || range.c0 >= tb.ncols() {
        return None;
    }
    let (r0, c0) = tb.owner(range.r0, range.c0);
    Some(CellTarget { story, table, r0, c0 })
}

/// Rows of fields from clipboard text: line ends made LF and story markers dropped
/// ([`super::outside_text`]), rows split on LF and fields on TAB, a field in double quotes
/// (`""` inside for one) holding TABs and LFs as spreadsheet applications write it; a `"` that
/// opens no such field is text ([`quote_literal_fields`]). One final LF ends the last row. Short
/// rows are padded with empty fields. Text with no TAB and no LF is one field as it is.
///
/// At most `max_rows` rows of `max_cols` fields are read; the rest is skipped as it is scanned,
/// so oversized text is refused by [`check_fit`] without being built whole.
pub(super) fn grid_from_text(text: &str, max_rows: usize, max_cols: usize) -> Result<Vec<Vec<String>>> {
    let text = super::outside_text(text)?;
    let mut grid = if text.contains(['\t', '\n']) {
        craft_csv::records(&quote_literal_fields(&text, max_rows), '\t', '"', max_rows, max_cols)
    } else {
        vec![vec![text]]
    };
    let cols = grid.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return Err(bad("the clipboard holds no text"));
    }
    for row in &mut grid {
        row.resize(cols, String::new());
    }
    Ok(grid)
}

/// The first `max_rows` rows of tab-separated `text` with each literal field that starts with `"`
/// written as a quoted one. A field is a quoted one when its closing quote stands directly before
/// a TAB, an LF or the end of the text; any other is literal up to the next TAB or LF, its quotes
/// included. `craft_csv` takes every `"` at the start of a field for an opening one.
fn quote_literal_fields(text: &str, max_rows: usize) -> Cow<'_, str> {
    if !text.contains('"') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let (mut rest, mut rows) = (text, 0usize);
    while rows < max_rows && !rest.is_empty() {
        let quoted = quoted_field_len(rest);
        let (field, tail) = rest.split_at(quoted.or_else(|| rest.find(['\t', '\n'])).unwrap_or(rest.len()));
        if quoted.is_none() && field.starts_with('"') {
            craft_csv::push_field(&mut out, field, '\t');
        } else {
            out.push_str(field);
        }
        let mut after = tail.chars();
        if let Some(sep) = after.next() {
            out.push(sep);
            rows += usize::from(sep == '\n');
        }
        rest = after.as_str();
    }
    Cow::Owned(out)
}

/// The length of the quoted field `text` starts with, its quotes included; `None` when it starts
/// with a literal field. The scan stops at the first `"` that is not doubled, so the unclosed
/// quotes of a text are all found in one pass over it: a field after this one that starts with an
/// unclosed quote is where this scan stopped, or past it.
fn quoted_field_len(text: &str) -> Option<usize> {
    let mut rest = text.strip_prefix('"')?;
    loop {
        rest = &rest[rest.find('"')? + 1..];
        match rest.chars().next() {
            Some('"') => rest = &rest[1..],
            None | Some('\t' | '\n') => return Some(text.len() - rest.len()),
            Some(_) => return None,
        }
    }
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
    refuse(format!(
        "the copied data needs {rows} rows and {cols} columns from the selected cell; the table has {a} rows and {b} columns there. Insert rows or columns first."
    ))
}

/// A paste the user asked for that can't be done: the message is for the user, not a parameter error.
fn refuse(msg: impl Into<String>) -> crate::EngineError {
    crate::EngineError::Other(msg.into())
}

fn target_table<'a>(s: &'a Session, target: &CellTarget) -> Result<&'a Table> {
    s.doc()?.doc.story(target.story).and_then(|x| x.find_table(target.table)).ok_or_else(|| bad("no table"))
}

/// P4: fill a `rows` × `cols` grid into the target table from `(target.r0, target.c0)`, as one
/// undo step. `write(cell, i, j)` writes grid position `(i, j)` into its owner cell and returns
/// false when it leaves the cell alone (a graphic cell under a text paste); it must keep the
/// cell's spans. Positions on covered cells are skipped. Afterwards the pasted area, grown over
/// the merges it touches, is the cell selection. Returns
/// `{"cells", "rows", "cols", "skipped", "warnings"?}`.
pub(super) fn paste_over(
    s: &mut Session,
    target: &CellTarget,
    rows: usize,
    cols: usize,
    mut write: impl FnMut(&mut Cell, usize, usize) -> bool,
) -> Result<Value> {
    paste_over_with(s, target, rows, cols, |_| Ok(()), |_: &(), cell, i, j, _: &Landing| write(cell, i, j))
}

/// Where a pasted cell lands: the document's cell styles and the region style names its table
/// style gives the cell's place.
struct Landing<'a> {
    cells: &'a [designcraft_doc::CellStyle],
    regions: &'a [String],
}

/// [`paste_over`] with a first step in the same undo step, after the fit check: `prep` readies the
/// document (brings in what the pasted cells name) and its result goes to every `write`, with
/// where the cell lands.
fn paste_over_with<T>(
    s: &mut Session,
    target: &CellTarget,
    rows: usize,
    cols: usize,
    prep: impl FnOnce(&mut Document) -> Result<T>,
    mut write: impl FnMut(&T, &mut Cell, usize, usize, &Landing) -> bool,
) -> Result<Value> {
    if rows == 0 || cols == 0 {
        return Err(bad("the clipboard holds no text"));
    }
    check_fit(target_table(s, target)?, target.r0, target.c0, rows, cols)?;
    let CellTarget { story, table, r0, c0 } = *target;
    s.edit(|d, sel| {
        let ready = prep(d)?;
        let styles = Arc::clone(&d.styles);
        let st = d.story_mut(story).ok_or_else(|| bad("no story"))?;
        let t = st.find_table_mut(table).ok_or_else(|| bad("no table"))?;
        let ts = styles.table_style_of(t);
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
                let regions = ts.region_styles(t, r, c);
                let landing = Landing { cells: &styles.cell, regions: &regions };
                if t.cell_mut(r, c).is_some_and(|cell| write(&ready, cell, i, j, &landing)) {
                    cells += 1;
                } else {
                    skipped += 1;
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

/// `edit.paste` and `edit.pasteWithoutFormatting` over table cells. `None`: not a cell paste, so
/// the paste goes on as at any caret.
///
/// - P2: with cells selected, the clipboard's text (`text`, else the text copied here) fills
///   them from the top-left selected cell. Text whose fields are all empty is refused.
/// - P3: with an insertion point in a cell and no cells selected, text holding a TAB does the
///   same from that cell; other text inserts at the caret.
/// - P1: with cells selected, cells or a whole table copied here replace the cells from the
///   top-left selected cell; with text selected in a cell instead, the copy pastes at the caret
///   as a table nested in that cell.
/// - With `formatted` false (`plainText` with its own text, or Paste without Formatting) cells
///   or a table copied here paste as plain text, by P2 and P3.
pub(super) fn paste_cells(s: &mut Session, text: Option<&str>, formatted: bool) -> Result<Option<Value>> {
    if s.active().is_none() {
        return Ok(None);
    }
    // The text copied here, while the system clipboard still holds it (the rule of `paste_text`).
    let own = s.text_clipboard.clone().filter(|(_, p, _)| text.is_none_or(|x| x.replace("\r\n", "\n") == *p));
    // P1: cells or a whole table copied here.
    if let Some((slice, _, source)) = own.as_ref().filter(|(slice, _, _)| formatted && super::lone_table(slice).is_some()) {
        return paste_copied_cells(s, slice, source);
    }
    // A copy with no plain text (a note reference alone) has only its stand-in, U+FFFC, to give:
    // it pastes at the caret, never into cells.
    let text = match (text, own) {
        (Some("\u{FFFC}"), Some((slice, _, _))) if super::plain(&slice).is_empty() => return Ok(None),
        (Some(x), _) => x.to_string(),
        // A table copied through its anchor has no plain text of its own, but `p` holds its cells.
        (None, Some((slice, p, _))) if !super::plain(&slice).is_empty() || (p != "\u{FFFC}" && super::lone_table(&slice).is_some()) => p,
        _ => return Ok(None),
    };
    let Some(target) = cell_target(s, text.contains('\t')) else { return Ok(None) };
    let (free_rows, free_cols, anchor_graphic) = {
        let t = target_table(s, &target)?;
        let graphic = t.cell(target.r0, target.c0).is_some_and(|c| c.graphic.is_some());
        (t.nrows().saturating_sub(target.r0), t.ncols().saturating_sub(target.c0), graphic)
    };
    // Two past the room left: a grid one too big is read whole, and its size is told exactly.
    let grid = grid_from_text(&text, free_rows.saturating_add(2), free_cols.saturating_add(2))?;
    let (rows, cols) = (grid.len(), grid.first().map_or(0, Vec::len));
    // The grid was read only to two past the room left, so at that size its true size may be larger.
    if rows > free_rows || cols > free_cols {
        let shown = |n: usize, room: usize| if n > room + 1 { format!("more than {}", room + 1) } else { n.to_string() };
        return Err(fit_refusal(&shown(rows, free_rows), &shown(cols, free_cols), free_rows, free_cols));
    }
    // Line breaks and TABs alone are blank cells, which empty the cells they land on, as a
    // spreadsheet's blank cells do ("\r\n" is one blank cell). Only a byte-order mark is nothing.
    let body = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    if body.is_empty() {
        return Err(bad("the clipboard holds no text"));
    }
    if rows == 1 && cols == 1 && anchor_graphic {
        return Err(bad(super::super::table::GRAPHIC_CELL_HOLDS_NO_TEXT));
    }
    let field = |i: usize, j: usize| grid.get(i).and_then(|row| row.get(j)).map_or("", String::as_str);
    paste_over(s, &target, rows, cols, |cell, i, j| write_text(cell, field(i, j))).map(Some)
}

const TOO_DEEP: &str = "tables nest at most 8 deep";

/// P1: the table in `slice` (copied from `source`) pasted over the selected cells, each copied
/// cell replacing the owner cell it lands on (P4-4). A copied cell range's slice holds its cut-out
/// table (see `cells_copy`), a whole-table copy's slice that table. With no cells selected, `None`
/// (P7: the copy pastes as a table at the caret, nested when the caret is in a cell).
fn paste_copied_cells(s: &mut Session, slice: &Arc<Story>, source: &Arc<Document>) -> Result<Option<Value>> {
    let Some(target) = cell_target(s, false) else {
        let sel = &s.doc()?.selection;
        // Selected cells that no longer name a table cell: refused, not pasted at the caret.
        if sel.cells.is_some() {
            return Err(refuse("the selected cells are gone; select them again"));
        }
        return Ok(None);
    };
    let Some(copy) = super::lone_table(slice) else { return Ok(None) };
    if !s.doc()?.doc.story(target.story).is_none_or(|st| st.cells_nest_within_limit(target.table, &copy)) {
        return Err(refuse(TOO_DEEP));
    }
    let (rows, cols) = (copy.nrows(), copy.ncols());
    // The copied cells' regions where they were copied from: a cut-out range's cells had those of their place in the table it was cut from; a whole table's cells have its own.
    let own = s.copied_table.as_ref().filter(|c| Arc::ptr_eq(&c.slice, slice) && c.regions.len() == copy.cells.len());
    let regions = own.map_or_else(|| source.styles.region_names(&copy, copy.track_range(false, 0, rows)), |c| (*c.regions).clone());
    let source = source.clone();
    let CellTarget { story, table, r0, c0 } = target;
    paste_over_with(
        s,
        &target,
        rows,
        cols,
        // The swatches, styles, conditions and graphics the landing cells name, and fresh ids for
        // the objects anchored in their text and the tables nested in them, as a text paste brings
        // them; the copy may come from another document.
        move |d| {
            let into = d.story(story).and_then(|st| st.find_table(table)).ok_or_else(|| bad("no table"))?;
            let landing = landing_cells(&copy, into, r0, c0);
            let (mut pasted, from) = super::adopt_tracks(d, landing, &source)?;
            d.fresh_cell_table_ids(story, &mut pasted);
            let chains = from.copied_chains(&regions, &pasted.cells);
            Ok((pasted, chains))
        },
        |(pasted, chains): &(Table, Vec<CellChain>), cell, i, j, landing: &Landing| write_copied(cell, pasted, chains, i, j, landing),
    )
    .map(Some)
}

/// `copy` holding only what [`write_copied`] puts into `into` from `(r0, c0)`, so that nothing
/// comes from the other document for what is left out: a copied cell landing on a position a merge
/// of `into` covers, and the text of a cell that a merge of `copy` covers. A copied merge's owner
/// that is left out while cells it covers land keeps its formatting, which those take. Spans stay,
/// and the table style and options go: only the cells land, and `into` keeps its own.
fn landing_cells(copy: &Table, into: &Table, r0: usize, c0: usize) -> Table {
    /// What of a copied cell lands.
    #[derive(Clone, Copy, PartialEq)]
    enum Lands {
        Nothing,
        Format,
        Whole,
    }
    let (owners, nc) = (into.owners(), into.ncols());
    let cols = copy.ncols();
    let mut lands = vec![Lands::Nothing; copy.cells.len()];
    for (k, (r, c)) in copy.owners().into_iter().enumerate() {
        let (i, j) = (k / cols.max(1), k % cols.max(1));
        let at = (r0 + i, c0 + j);
        if owners.get(at.0 * nc + at.1) != Some(&at) {
            continue;
        }
        let owner = r * cols + c;
        if let Some(l) = lands.get_mut(owner) {
            if owner == k {
                *l = Lands::Whole;
            } else if *l == Lands::Nothing {
                *l = Lands::Format;
            }
        }
    }
    let mut out = copy.clone();
    out.style.clear();
    out.options = Default::default();
    for (cell, lands) in out.cells.iter_mut().zip(lands) {
        let left = match lands {
            Lands::Whole => continue,
            Lands::Format => Cell { graphic: None, ..cell.blank_like() },
            Lands::Nothing => Cell::default(),
        };
        *cell = Cell { row_span: cell.row_span, col_span: cell.col_span, ..left };
    }
    out
}

/// P4-4: copied cell `(i, j)` of `copy` replaces `cell` whole (text, fill, strokes, insets, style,
/// graphic), keeping `cell`'s spans: merges stay where they are in the target, and none come
/// across. A copied cell that a merge covers holds nothing of its own to give: it lands as a blank
/// cell formatted like the merge's owner (no text, no graphic). A linked copied cell moves from its
/// chain where it was copied from (`chains`, row by row) to the region styles of where it lands,
/// as a cell moved into another region does: its direct style stays, and without one it takes the
/// winning region style there.
fn write_copied(cell: &mut Cell, copy: &Table, chains: &[CellChain], i: usize, j: usize, landing: &Landing) -> bool {
    let owner = copy.owner(i, j);
    let Some(from) = copy.cell(owner.0, owner.1) else { return false };
    let copied = if owner == (i, j) { from.clone() } else { Cell { graphic: None, ..from.blank_like() } };
    *cell = Cell { row_span: cell.row_span, col_span: cell.col_span, ..copied };
    if let Some(old) = chains.get(owner.0 * copy.ncols() + owner.1).filter(|_| !cell.unlinked) {
        let new = CellChain::of_names(landing.cells, landing.regions, cell.direct_style());
        restyle_cell(cell, old, &new, true);
        new.set_style_of(cell);
    }
    true
}
