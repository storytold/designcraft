//! A cell range cut out as a table of its own (Copy and Cut of selected cells).

use super::{CellRange, RowKind, Table};

impl Table {
    /// The cells of `range`, grown to whole merged cells, as a table of their own: those rows and
    /// columns with their sizes and kinds, the cells cloned, the merges inside the range, the
    /// table's options and style. It keeps this table's id. `None` when `range` starts outside the
    /// grid or is inverted; an end past the grid is clipped.
    ///
    /// Header rows lead and footer rows close this table, so the range's header and footer rows
    /// lead and close the cut-out too; without a body row among them, all its rows are body rows.
    /// The range's header columns are its header columns, less one when it holds no other column.
    /// So the cut-out has a body row and a body column, as every table does. Every merge
    /// overlapping the grown range lies inside it, so the cloned spans stay inside the cut-out's
    /// grid.
    pub fn sub_table(&self, range: CellRange) -> Option<Table> {
        let (nr, nc) = (self.nrows(), self.ncols());
        if range.r0 > range.r1 || range.c0 > range.c1 || range.r0 >= nr || range.c0 >= nc {
            return None;
        }
        let r = self.expand_range(CellRange { r1: range.r1.min(nr - 1), c1: range.c1.min(nc - 1), ..range });
        let mut rows = self.rows.get(r.r0..=r.r1)?.to_vec();
        if rows.iter().all(|row| row.kind != RowKind::Body) {
            rows.iter_mut().for_each(|row| row.kind = RowKind::Body);
        }
        let columns = self.columns.get(r.c0..=r.c1)?.to_vec();
        let mut cells = Vec::with_capacity(rows.len() * columns.len());
        for row in r.r0..=r.r1 {
            for col in r.c0..=r.c1 {
                cells.push(self.cell(row, col)?.clone());
            }
        }
        // The header columns are at one edge of the table, so those in the range are at that edge of it.
        let (b0, b1) = self.header_col_block();
        let headers = b1.min(r.c1 + 1).saturating_sub(b0.max(r.c0)).min(columns.len() - 1);
        let mut options = self.options.clone();
        options.header_cols = u32::try_from(headers).unwrap_or(u32::MAX);
        Some(Table { id: self.id, rows, columns, cells, options, style: self.style.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::HeaderSide;

    /// Column `c` of the cut-out is a header column where it was one in the table, on either side
    /// and in both directions; a range of header columns alone keeps a body column.
    #[test]
    fn a_cut_out_has_the_header_columns_inside_its_range() {
        for rtl in [false, true] {
            for side in [HeaderSide::Left, HeaderSide::Right] {
                let mut t = Table::new(1, 2, 5, 0, 0, 500.0);
                t.options.header_cols = 2;
                t.options.header_cols_side = side;
                if rtl {
                    t.options.direction = crate::TextDirection::RightToLeft;
                }
                let headers = |t: &Table| -> Vec<bool> {
                    let (a, b) = t.header_col_block();
                    (0..t.ncols()).map(|c| (a..b).contains(&c)).collect()
                };
                let whole = headers(&t);
                for c0 in 0..5 {
                    for c1 in c0..5 {
                        let cut = t.sub_table(CellRange::new(0, c0, 1, c1)).unwrap();
                        cut.check().unwrap();
                        let (got, want) = (headers(&cut), &whole[c0..=c1]);
                        if want.iter().all(|h| *h) {
                            assert_eq!(cut.options.header_cols as usize, c1 - c0, "{side:?} rtl {rtl} {c0}..={c1}");
                        } else {
                            assert_eq!(got, want, "{side:?} rtl {rtl} {c0}..={c1}");
                            assert_eq!(cut.options.header_cols as usize, want.iter().filter(|h| **h).count());
                        }
                    }
                }
            }
        }
    }

    /// Header or footer rows alone are the body of the cut-out; beside a body row they stay.
    #[test]
    fn a_cut_out_has_a_body_row() {
        let t = Table::new(1, 2, 2, 2, 1, 200.0);
        let kinds = |r0, r1| t.sub_table(CellRange::new(r0, 0, r1, 1)).unwrap().rows.iter().map(|r| r.kind).collect::<Vec<_>>();
        use RowKind::{Body, Footer, Header};
        assert_eq!(t.rows.iter().map(|r| r.kind).collect::<Vec<_>>(), [Header, Header, Body, Body, Footer]);
        assert_eq!(kinds(0, 1), [Body, Body]);
        assert_eq!(kinds(1, 1), [Body]);
        assert_eq!(kinds(4, 4), [Body]);
        assert_eq!(kinds(1, 4), [Header, Body, Body, Footer]);
    }
}
