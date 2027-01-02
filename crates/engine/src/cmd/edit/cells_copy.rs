//! Copy and Cut of a selected cell range that is not every cell of its table (that case copies
//! the table's anchor, see [`super::clipboard_text`]). The range, grown to whole merged cells, is
//! cut out as a table of its own; the copy is a slice holding that table alone, so a paste at a
//! caret outside cells pastes it as a new table, and a paste over cells takes its cells.

use std::sync::Arc;

use designcraft_doc::{CellRange, TABLE_ANCHOR, Table, TableSel};
use serde_json::json;

use crate::clipboard::TableCopy;
use crate::{DocState, Result, Session};

/// The cell range Copy and Cut take: `selection.cells`, when the range is not every cell of its
/// table. A text range beside it (a drag from one cell into another keeps the first cell's) does
/// not count: the cells are what is selected.
pub(super) fn selected_range(st: &DocState) -> Option<TableSel> {
    let cells = st.selection.cells?;
    let table = st.doc.story(cells.story)?.find_table(cells.table)?;
    let every_cell = CellRange::new(0, 0, table.nrows().checked_sub(1)?, table.ncols().checked_sub(1)?);
    (cells.range != every_cell).then_some(cells)
}

/// Copy the selected cell range. Returns its plain text ([`tabbed_text`]) and the range it took,
/// grown to whole merged cells; `None` when no such range is selected.
pub(super) fn copy_cells(s: &mut Session) -> Result<Option<(String, TableSel)>> {
    let st = s.doc()?;
    let Some(sel) = selected_range(st) else { return Ok(None) };
    // The story that anchors the table: the story's own text, or the parent cell's for a nested table.
    let Some(story) = st.doc.story(sel.story).and_then(|x| x.table_host(sel.table)) else { return Ok(None) };
    let (Some(table), Some(anchor)) = (story.tables.get(&sel.table), story.table_anchor(sel.table)) else { return Ok(None) };
    let Some(cut) = table.sub_table(sel.range) else { return Ok(None) };
    // The range `sub_table` cut out (it clips to the table, then grows over merged cells).
    let (nr, nc) = (table.nrows(), table.ncols());
    let range = table.expand_range(CellRange { r1: sel.range.r1.min(nr - 1), c1: sel.range.c1.min(nc - 1), ..sel.range });
    // The table's own paragraph, with its separator, as a copy of the whole table takes it.
    let mut end = anchor + TABLE_ANCHOR.len_utf8();
    if story.lone_table(story.para_at(anchor)).is_some() && story.text.get(end..).is_some_and(|t| t.starts_with('\n')) {
        end += 1;
    }
    let mut slice = story.extract(anchor..end);
    let cut = Arc::new(cut);
    slice.tables.insert(sel.table, cut.clone());
    let text = tabbed_text(&cut);
    // One empty cell has no plain text; the system clipboard still needs some, or Paste never comes
    // back to this copy (the stand-in `copy_text` uses).
    let text = if text.is_empty() { '\u{FFFC}'.to_string() } else { text };
    let source = super::text_source(&st.doc, &slice);
    let doc = st.doc.clone();
    let slice = Arc::new(slice);
    let origin = Some((Arc::downgrade(&slice), (st.uid, st.identity_epoch)));
    // Other apps get the cut-out as objects, through the copied table.
    let regions = Arc::new(doc.styles.region_names(table, range));
    s.copied_table = Some(TableCopy { slice: slice.clone(), doc, story: sel.story, table: cut, cut_out: true, regions });
    s.text_clipboard = Some((slice, text.clone(), Arc::new(source)));
    s.text_copy_origin = origin;
    Ok(Some((text, TableSel { range, ..sel })))
}

/// A table's text for other applications: TAB between cells and LF between rows. A cell's
/// paragraph and line breaks become LF and its markers (U+E000-U+E1FF) are dropped; a field that
/// holds a TAB, LF or `"` is put in double quotes with each inner `"` doubled, as spreadsheets
/// write it. A cell covered by a merged cell gives an empty field.
pub(super) fn tabbed_text(t: &Table) -> String {
    let owners = t.owners();
    // One cell with no TAB or line break pastes as it is, quotes included; quoting it would leave
    // the quotes in (a paste reads TSV only when the text has a TAB or a line break).
    let lone = t.nrows() == 1 && t.ncols() == 1;
    let mut out = String::new();
    for r in 0..t.nrows() {
        if r > 0 {
            out.push('\n');
        }
        for c in 0..t.ncols() {
            if c > 0 {
                out.push('\t');
            }
            if owners.get(r * t.ncols() + c) != Some(&(r, c)) {
                continue;
            }
            let Some(cell) = t.cell(r, c) else { continue };
            let field: String = cell
                .text
                .text
                .chars()
                .filter(|ch| !('\u{E000}'..='\u{E1FF}').contains(ch))
                .map(|ch| if ch == '\u{2028}' { '\n' } else { ch })
                .collect();
            if field.contains(['\t', '\n']) || (!lone && field.contains('"')) {
                out.push('"');
                out.push_str(&field.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(&field);
            }
        }
    }
    // One column whose last cell is empty would end on an LF, which readers take as the end of
    // the row before it: a quoted empty field keeps that row.
    if t.ncols() == 1 && t.nrows() > 1 && out.ends_with('\n') {
        out.push_str("\"\"");
    }
    out
}

/// Cut the selected cell range: copy it, then empty the cells it copied (`table.clearCells`),
/// keeping the rows and columns. Part of `edit.cut`'s one undo step. `None` when no such range is selected.
pub(super) fn cut_cells(s: &mut Session) -> Result<Option<String>> {
    let Some((text, cut)) = copy_cells(s)? else { return Ok(None) };
    // The cells the copy took, merged cells reaching past the selection included.
    let r = cut.range;
    let target = json!({"story": cut.story.0, "table": cut.table, "rows": [r.r0, r.r1], "cols": [r.c0, r.c1]});
    crate::cmd::table::clear_cells(s, &target)?;
    Ok(Some(text))
}
