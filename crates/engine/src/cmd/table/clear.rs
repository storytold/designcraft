//! Clear Cells: empty the selected cells and keep the table's structure.

use super::{Result, Session, Value};

/// `table.clearCells {story?, table?, rows?|row?, cols?|col?}` (spec section 6; TBL-P06 builds on
/// it). Returns `{"cleared": n}`, the owner cells whose content changed. `text.delete` and
/// `edit.clear` call it when cells are selected.
pub(crate) fn clear_cells(s: &mut Session, p: &Value) -> Result<Value> {
    // Body: feature task TBL-034.
    let _ = (s, p);
    Err(super::bad("table.clearCells", "not built yet"))
}
