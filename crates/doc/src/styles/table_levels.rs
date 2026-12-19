//! Formatting levels of a table: which values of a cell or table come from its styles and which
//! are local overrides, and moving a cell or table from one set of styles to another.
//!
//! A cell resolves, highest first: its own values (overrides), its direct cell style, the region
//! cell styles of its table style (header/footer rows, then left/right column, then body rows).
//! A table resolves: its own options (overrides), then its table style.

use super::{CellAttr, CellStyle, Styles, TableAttr, TableStyle};
use crate::table::{Cell, Table};

/// The resolved cell styles that format one cell, lowest precedence first: the region styles its
/// table style gives it, then its direct style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellChain {
    /// Resolved through their based-on chains; a region naming a missing style is left out.
    pub styles: Vec<CellStyle>,
    /// The name of the direct style, when the cell has one (`styles` ends with it).
    pub direct: Option<String>,
}

impl CellChain {
    /// The chain of the cell at row `r`, column `c` of `t` under the resolved table style `ts`
    /// (from [`Styles::table_style_of`]) and the cell style catalog `cells`, with `direct` as the
    /// cell's style name. `direct` counts as a direct style when non-empty and not the name of the
    /// winning (last) region style. An `unlinked` cell has an empty chain.
    pub fn build(cells: &[CellStyle], ts: &TableStyle, t: &Table, r: usize, c: usize, direct: &str, unlinked: bool) -> Self {
        let _ = (cells, ts, t, r, c, direct, unlinked);
        unimplemented!("TBL-125 doc unit")
    }

    /// The chain the cell at `r`, `c` of `t` has now: its table's style, its `style` and `unlinked`.
    pub fn of_cell(styles: &Styles, t: &Table, r: usize, c: usize) -> Self {
        let _ = (styles, t, r, c);
        unimplemented!("TBL-125 doc unit")
    }

    /// The name of the winning region style (the last region style), if any.
    pub fn region(&self) -> Option<&str> {
        unimplemented!("TBL-125 doc unit")
    }

    /// The attributes any style of the chain defines, in vocabulary order.
    pub fn defined(&self) -> Vec<CellAttr> {
        unimplemented!("TBL-125 doc unit")
    }

    /// `Cell::default()` attribute values with each style's defined attributes applied in order.
    /// Text, spans, graphic, rotation and diagonal are those of a new cell.
    pub fn expected(&self) -> Cell {
        unimplemented!("TBL-125 doc unit")
    }

    /// The attributes the chain defines where `cell` holds another value than [`Self::expected`],
    /// in vocabulary order. `paragraphStyle` is an override when any paragraph has another style
    /// than the chain's paragraph style.
    pub fn overrides(&self, cell: &Cell) -> Vec<CellAttr> {
        let _ = cell;
        unimplemented!("TBL-125 doc unit")
    }
}

/// Moves `cell` from `old` to `new`. Overrides are the cell's overrides under `old` when `keep`,
/// else none. Every attribute `old` or `new` defines that is not an override takes its expected
/// value under `new` (a new cell's value when `new` leaves it open); overrides keep the cell's
/// value. Paragraph styles are set per paragraph; character and paragraph overrides inside the
/// text stay. `cell.style` and `cell.unlinked` are left to the caller. True when a value changed.
pub fn restyle_cell(cell: &mut Cell, old: &CellChain, new: &CellChain, keep: bool) -> bool {
    let _ = (cell, old, new, keep);
    unimplemented!("TBL-125 doc unit")
}

/// The table options the resolved table style `ts` defines where `t` holds another value than
/// `TableOptions::default()` with `ts` applied, in vocabulary order.
pub fn table_overrides(ts: &TableStyle, t: &Table) -> Vec<TableAttr> {
    let _ = (ts, t);
    unimplemented!("TBL-125 doc unit")
}

/// [`restyle_cell`] for table options: moves `t` from the resolved table style `old` to `new`.
/// Cells and `t.style` are left as they are. True when a value changed.
pub fn restyle_table(t: &mut Table, old: &TableStyle, new: &TableStyle, keep: bool) -> bool {
    let _ = (t, old, new, keep);
    unimplemented!("TBL-125 doc unit")
}

/// Moves every owner cell of `t` from the chains under (`old_cells`, `old_ts`) to the chains under
/// (`new_cells`, `new_ts`) with [`restyle_cell`], each cell keeping its direct style, or dropping
/// it when `clear_cell_styles`. A cell's `style` ends as its direct style, else the new winning
/// region style ("" when none). `clear_cell_styles` also clears `unlinked`; otherwise unlinked
/// cells are not touched. Table options are not touched (see [`restyle_table`]). True when a cell
/// changed.
pub fn restyle_table_cells(
    t: &mut Table,
    old_cells: &[CellStyle],
    old_ts: &TableStyle,
    new_cells: &[CellStyle],
    new_ts: &TableStyle,
    keep: bool,
    clear_cell_styles: bool,
) -> bool {
    let _ = (t, old_cells, old_ts, new_cells, new_ts, keep, clear_cell_styles);
    unimplemented!("TBL-125 doc unit")
}

impl Styles {
    /// The resolved table style `t` uses: "" is [Basic Table]; [No table style] (a broken link)
    /// is a style that sets nothing and gives no region styles.
    pub fn table_style_of(&self, t: &Table) -> TableStyle {
        let _ = t;
        unimplemented!("TBL-125 doc unit")
    }
}
