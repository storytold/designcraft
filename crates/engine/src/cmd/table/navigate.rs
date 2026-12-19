//! Keyboard moves in a table: arrows across cells, jumps to a row's, column's or frame's ends,
//! Shift+arrows growing a cell range, and Select Cell.

use super::{Result, Session, Value};

/// An arrow key's direction as drawn on screen. In a right-to-left table, `Right` is logically
/// backward (toward column 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

impl Arrow {
    /// `left`, `right`, `up` or `down`.
    pub(crate) fn parse(dir: &str) -> Option<Self> {
        // Body: feature task TBL-140.
        let _ = dir;
        None
    }
}

/// `table.selectCell` (spec section 5).
pub(super) fn select_cell(s: &mut Session) -> Result<Value> {
    // Body: feature task TBL-140.
    let _ = s;
    unimplemented_cmd("table.selectCell")
}

/// `table.moveToCell {to}` (spec section 3).
pub(super) fn move_to_cell(s: &mut Session, p: &Value) -> Result<Value> {
    // Body: feature task TBL-140.
    let _ = (s, p);
    unimplemented_cmd("table.moveToCell")
}

/// `table.extendSelection {dir}`: parses `dir`, then [`extend_cells`].
pub(super) fn extend_selection(s: &mut Session, p: &Value) -> Result<Value> {
    // Body: feature task TBL-140.
    let _ = (s, p);
    unimplemented_cmd("table.extendSelection")
}

/// Spec section 2 rule 2: grow or shrink the selected cell range by one grid step from its anchor
/// cell; with no cell range, first select the current cell. Sets the selection and bumps the
/// revision. Returns `{"range": CellRange}`. `text.move` with `extend` calls this.
pub(crate) fn extend_cells(s: &mut Session, arrow: Arrow) -> Result<Value> {
    // Body: feature task TBL-140.
    let _ = (s, arrow);
    unimplemented_cmd("table.extendSelection")
}

/// Spec section 1 rule 3 (and section 8's graphic-cell entry): the caret in the current cell could
/// not move further toward `arrow`; move it to the neighbouring cell (wrapping in its row or
/// column) or, logically backward from the cell that owns (0, 0), before the table. Sets the
/// selection (cells cleared, except a graphic cell entered as a cell selection) and bumps the
/// revision. Returns `{"pos", "cell": {"row", "col"}}` or `{"pos", "left": "before"}`.
pub(crate) fn leave_cell(s: &mut Session, arrow: Arrow) -> Result<Value> {
    // Body: feature task TBL-140.
    let _ = (s, arrow);
    unimplemented_cmd("text.move")
}

fn unimplemented_cmd(id: &str) -> Result<Value> {
    Err(super::bad(id, "not built yet"))
}
