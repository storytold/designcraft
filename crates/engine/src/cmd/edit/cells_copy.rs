//! Copy and Cut of a selected cell range that is not every cell of its table (that case copies
//! the table's anchor, see [`super::clipboard_text`]). The range, grown to whole merged cells, is
//! cut out as a table of its own; the copy is a slice holding that table alone, so a paste at a
//! caret outside cells pastes it as a new table, and a paste over cells takes its cells.

use std::sync::Arc;

use designcraft_doc::{CellRange, TABLE_ANCHOR, Table, TableSel};
use serde_json::json;

use crate::clipboard::{CellsCopy, TableCopy};
use crate::{DocState, Result, Session};

/// The cell range Copy and Cut take: `selection.cells`, when no text range is selected and the
/// range is not every cell of its table.
pub(super) fn selected_range(st: &DocState) -> Option<TableSel> {
    let sel = &st.selection;
    if sel.text.is_some_and(|t| !t.is_caret()) {
        return None;
    }
    let cells = sel.cells?;
    let table = st.doc.story(cells.story)?.tables.get(&cells.table)?;
    let every_cell = CellRange::new(0, 0, table.nrows().checked_sub(1)?, table.ncols().checked_sub(1)?);
    (cells.range != every_cell).then_some(cells)
}

/// The cells the last copy took, while the clipboard still holds that copy: the cut-out table of
/// a cell-range copy. `None` for any other copy.
pub(super) fn copied_cells(s: &Session) -> Option<Arc<Table>> {
    let (slice, _, _) = s.text_clipboard.as_ref()?;
    s.copied_cells.as_ref().filter(|c| Arc::ptr_eq(&c.slice, slice)).map(|c| c.table.clone())
}

/// Copy the selected cell range. Returns its plain text, cells separated by TAB and rows by LF;
/// `None` when no such range is selected.
pub(super) fn copy_cells(s: &mut Session) -> Result<Option<String>> {
    let st = s.doc()?;
    let Some(sel) = selected_range(st) else { return Ok(None) };
    let Some(story) = st.doc.story(sel.story) else { return Ok(None) };
    let (Some(table), Some(anchor)) = (story.tables.get(&sel.table), story.table_anchor(sel.table)) else { return Ok(None) };
    let Some(cut) = table.sub_table(sel.range) else { return Ok(None) };
    // The table's own paragraph, with its separator, as a copy of the whole table takes it.
    let mut end = anchor + TABLE_ANCHOR.len_utf8();
    if story.lone_table(story.para_at(anchor)).is_some() && story.text.get(end..).is_some_and(|t| t.starts_with('\n')) {
        end += 1;
    }
    let mut slice = story.extract(anchor..end);
    let cut = Arc::new(cut);
    slice.tables.insert(sel.table, cut.clone());
    let text: String = cut.text_with("\t", "\n").chars().filter(|c| !('\u{E000}'..='\u{E1FF}').contains(c)).collect();
    // One empty cell has no plain text; the system clipboard still needs some, or Paste never comes
    // back to this copy (the stand-in `copy_text` uses).
    let text = if text.is_empty() { '\u{FFFC}'.to_string() } else { text };
    let source = super::text_source(&st.doc, &slice);
    let doc = st.doc.clone();
    let slice = Arc::new(slice);
    // Other apps get the cut-out as objects, through the copied table.
    s.copied_table = Some(TableCopy { slice: slice.clone(), doc, story: sel.story, table: cut.clone() });
    s.copied_cells = Some(CellsCopy { slice: slice.clone(), table: cut });
    s.text_clipboard = Some((slice, text.clone(), Arc::new(source)));
    Ok(Some(text))
}

/// Cut the selected cell range: copy it, then empty its cells (`table.clearCells`), keeping the
/// rows and columns. Part of `edit.cut`'s one undo step. `None` when no such range is selected.
pub(super) fn cut_cells(s: &mut Session) -> Result<Option<String>> {
    let Some(text) = copy_cells(s)? else { return Ok(None) };
    crate::cmd::table::clear_cells(s, &json!({}))?;
    Ok(Some(text))
}
