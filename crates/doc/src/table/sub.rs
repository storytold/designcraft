//! A cell range cut out as a table of its own (Copy and Cut of selected cells).

use super::{CellRange, Table};

impl Table {
    /// The cells of `range`, grown to whole merged cells, as a table of their own: those rows and
    /// columns with their sizes and kinds, the cells cloned, the merges inside the range, the
    /// table's options and style. It keeps this table's id. `None` when `range` starts outside the
    /// grid or is inverted; an end past the grid is clipped.
    ///
    /// Header rows lead and footer rows close this table, so the range's header and footer rows
    /// lead and close the cut-out too. Every merge overlapping the grown range lies inside it, so
    /// the cloned spans stay inside the cut-out's grid.
    pub fn sub_table(&self, range: CellRange) -> Option<Table> {
        let (nr, nc) = (self.nrows(), self.ncols());
        if range.r0 > range.r1 || range.c0 > range.c1 || range.r0 >= nr || range.c0 >= nc {
            return None;
        }
        let r = self.expand_range(CellRange { r1: range.r1.min(nr - 1), c1: range.c1.min(nc - 1), ..range });
        let rows = self.rows.get(r.r0..=r.r1)?.to_vec();
        let columns = self.columns.get(r.c0..=r.c1)?.to_vec();
        let mut cells = Vec::with_capacity(rows.len() * columns.len());
        for row in r.r0..=r.r1 {
            for col in r.c0..=r.c1 {
                cells.push(self.cell(row, col)?.clone());
            }
        }
        Some(Table { id: self.id, rows, columns, cells, options: self.options.clone(), style: self.style.clone() })
    }
}
