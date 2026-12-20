use super::Table;
use super::cell::{Cell, Column, HeaderSide, Row, RowKind};
use crate::StartParagraph;

const STRADDLED: &str = "unmerge the cells that span header, body and footer rows first";

impl Table {
    /// Insert `n` rows before row `at` (formatted like the neighbouring row).
    pub fn insert_rows(&mut self, at: usize, n: usize) {
        let at = at.min(self.nrows());
        if n == 0 {
            return;
        }
        let nc = self.ncols();
        let src = if at < self.nrows() { at } else { at.saturating_sub(1) };
        let mut row = self.rows.get(src).cloned().unwrap_or_default();
        // Inserted rows don't repeat the neighbour's Start Row option.
        row.start = StartParagraph::Anywhere;
        // A row inserted between body rows (or after the last header / before the first footer) is a body row.
        if at > 0 && at < self.nrows() && self.rows[at - 1].kind != self.rows[at].kind {
            row.kind = RowKind::Body;
        }
        if at == self.nrows() && row.kind == RowKind::Header {
            row.kind = RowKind::Body;
        }
        if at == 0 && row.kind == RowKind::Footer {
            row.kind = RowKind::Body;
        }
        let template: Vec<Cell> = (0..nc).map(|c| self.cell(src, c).map(Cell::blank_like).unwrap_or_default()).collect();
        let regions: Vec<_> = self
            .regions()
            .into_iter()
            .map(|(r, c, rs, cs)| {
                if r >= at {
                    (r + n, c, rs, cs)
                } else if r + rs > at {
                    (r, c, rs + n, cs)
                } else {
                    (r, c, rs, cs)
                }
            })
            .collect();
        // All the new rows and cells in one move each (one at a time moved every later cell
        // again for each one).
        self.rows.splice(at..at, std::iter::repeat_n(row, n));
        let i = at * nc;
        self.cells.splice(i..i, (0..n).flat_map(|_| template.iter().cloned()));
        self.set_regions(&regions);
    }

    /// Delete rows `at..at+n` (at least one row always remains).
    pub fn delete_rows(&mut self, at: usize, n: usize) {
        let nr = self.nrows();
        let at = at.min(nr);
        let n = n.min(nr - at).min(nr.saturating_sub(1));
        if n == 0 {
            return;
        }
        let nc = self.ncols();
        let end = at + n;
        let mut regions = Vec::new();
        for (r, c, rs, cs) in self.regions() {
            let r1 = r + rs;
            if r >= at && r1 <= end {
                continue; // removed entirely
            }
            let new_rs = rs - (r1.min(end).saturating_sub(r.max(at)));
            if r >= at && r < end {
                // The owner row goes away: move its content to the first surviving row.
                let content = self.cells[r * nc + c].clone();
                self.cells[end * nc + c] = content;
                regions.push((at, c, new_rs, cs));
            } else if r < at {
                regions.push((r, c, new_rs, cs));
            } else {
                regions.push((r - n, c, rs, cs));
            }
        }
        self.rows.drain(at..end);
        self.cells.drain(at * nc..end * nc);
        self.set_regions(&regions);
    }

    /// Insert `n` columns of `width` before column `at`, as if inserted beside column `at - 1`
    /// (see [`Table::insert_cols_beside`]).
    pub fn insert_cols(&mut self, at: usize, n: usize, width: f64) {
        self.insert_cols_beside(at, n, width, at.saturating_sub(1));
    }

    /// Insert `n` columns of `width` before column `at`, next to column `beside` (the column the
    /// user inserted from). The header columns grow when the new columns land inside their block,
    /// at its outer edge, or at its inner edge when inserted from a header column.
    pub fn insert_cols_beside(&mut self, at: usize, n: usize, width: f64, beside: usize) {
        let at = at.min(self.ncols());
        if n == 0 {
            return;
        }
        let (b0, b1) = self.header_col_block();
        if b0 < b1 && ((b0 < at && at < b1) || ((at == b0 || at == b1) && (b0..b1).contains(&beside))) {
            self.options.header_cols = self.options.header_cols.saturating_add(u32::try_from(n).unwrap_or(u32::MAX));
        }
        let nc = self.ncols();
        let src = if at < nc { at } else { at.saturating_sub(1) };
        let regions: Vec<_> = self
            .regions()
            .into_iter()
            .map(|(r, c, rs, cs)| {
                if c >= at {
                    (r, c + n, rs, cs)
                } else if c + cs > at {
                    (r, c, rs, cs + n)
                } else {
                    (r, c, rs, cs)
                }
            })
            .collect();
        let mut cells = Vec::with_capacity(self.nrows() * (nc + n));
        for r in 0..self.nrows() {
            for c in 0..nc {
                if c == at {
                    let t = self.cells[r * nc + src].blank_like();
                    cells.extend(std::iter::repeat_n(t, n));
                }
                cells.push(self.cells[r * nc + c].clone());
            }
            if at == nc {
                let t = self.cells[r * nc + src].blank_like();
                cells.extend(std::iter::repeat_n(t, n));
            }
        }
        self.cells = cells;
        for k in 0..n {
            self.columns.insert(at + k, Column { width });
        }
        self.set_regions(&regions);
        self.clamp_header_cols();
    }

    /// Delete columns `at..at+n` (at least one column always remains).
    pub fn delete_cols(&mut self, at: usize, n: usize) {
        let nc = self.ncols();
        let at = at.min(nc);
        let n = n.min(nc - at).min(nc.saturating_sub(1));
        if n == 0 {
            return;
        }
        let end = at + n;
        let (b0, b1) = self.header_col_block();
        let deleted_headers = end.min(b1).saturating_sub(at.max(b0));
        self.options.header_cols = self.options.header_cols.saturating_sub(u32::try_from(deleted_headers).unwrap_or(u32::MAX));
        let mut regions = Vec::new();
        for (r, c, rs, cs) in self.regions() {
            let c1 = c + cs;
            if c >= at && c1 <= end {
                continue;
            }
            let new_cs = cs - (c1.min(end).saturating_sub(c.max(at)));
            if c >= at && c < end {
                let content = self.cells[r * nc + c].clone();
                self.cells[r * nc + end] = content;
                regions.push((r, at, rs, new_cs));
            } else if c < at {
                regions.push((r, c, rs, new_cs));
            } else {
                regions.push((r, c - n, rs, cs));
            }
        }
        let mut cells = Vec::with_capacity(self.nrows() * (nc - n));
        for r in 0..self.nrows() {
            for c in 0..nc {
                if c < at || c >= end {
                    cells.push(self.cells[r * nc + c].clone());
                }
            }
        }
        self.cells = cells;
        self.columns.drain(at..end);
        self.set_regions(&regions);
        self.clamp_header_cols();
    }

    /// The header columns as a logical column range `b0..b1` (empty when there are none). They sit
    /// at the physical left or right edge, which in a right-to-left table is the logical end or
    /// start.
    fn header_col_block(&self) -> (usize, usize) {
        let nc = self.ncols();
        let h = usize::try_from(self.options.header_cols).unwrap_or(usize::MAX).min(nc.saturating_sub(1));
        let rtl = self.options.direction == crate::TextDirection::RightToLeft;
        if (self.options.header_cols_side == HeaderSide::Left) != rtl { (0, h) } else { (nc - h, nc) }
    }

    /// At least one column stays a body column.
    fn clamp_header_cols(&mut self) {
        let max = u32::try_from(self.ncols().saturating_sub(1)).unwrap_or(u32::MAX);
        self.options.header_cols = self.options.header_cols.min(max);
    }

    /// Make the body `n` rows long. New rows go after the last body row and are formatted like
    /// it; removed rows come off the bottom of the body. Header and footer rows stay.
    pub fn set_body_row_count(&mut self, n: usize) {
        let body = self.body_rows();
        let have = body.len();
        if n < have {
            self.delete_rows(body.start + n, have - n);
            return;
        }
        let add = n - have;
        if add == 0 {
            return;
        }
        let Some(last) = body.end.checked_sub(1).filter(|&r| r >= body.start) else {
            // No body row to copy: `insert_rows` makes rows between headers and footers body rows.
            self.insert_rows(body.start, add);
            self.clear_graphics(body.start..body.start + add, 0..self.ncols());
            return;
        };
        self.insert_rows(body.end, add);
        // Rows inserted before a footer row copy the footer row; body rows copy the last body row.
        let nc = self.ncols();
        // The added rows don't repeat its Start Row option.
        let row = Row { start: StartParagraph::Anywhere, ..self.rows[last].clone() };
        for r in body.end..body.end + add {
            self.rows[r] = row.clone();
            for c in 0..nc {
                self.cells[r * nc + c] = self.cells[last * nc + c].blank_like();
            }
        }
        self.clear_graphics(body.end..body.end + add, 0..nc);
    }

    /// Make the table `n` columns wide, adding or removing columns at the logical end. New
    /// columns take the last column's width. Returns the logical column where columns were added
    /// or from which they were removed.
    pub fn set_column_count(&mut self, n: usize) -> usize {
        let have = self.ncols();
        // Header columns at the logical end stay there: columns come and go on their body side.
        let (b0, b1) = self.header_col_block();
        let end = if b0 < b1 && b1 == have { b0 } else { have };
        let Some(width) = end.checked_sub(1).and_then(|c| self.columns.get(c)).map(|c| c.width) else { return end };
        if n > have {
            self.insert_cols_beside(end, n - have, width, end - 1);
            self.clear_graphics(0..self.nrows(), end..end + (n - have));
            end
        } else {
            let at = end.saturating_sub(have - n);
            if n < have {
                self.delete_cols(at, have - n);
            }
            at
        }
    }

    /// Move row `from` to position `to` (indices before the move). Refused when merged cells span
    /// rows (the move would cut them) or when the move would take a row across a header/footer
    /// boundary (`from` and `to` must be the same kind of row).
    pub fn move_row(&mut self, from: usize, to: usize) -> Result<(), String> {
        let (nr, nc) = (self.nrows(), self.ncols());
        if from >= nr || to >= nr {
            return Err("no such row".into());
        }
        if self.regions().iter().any(|r| r.2 > 1) {
            return Err("unmerge cells that span rows first".into());
        }
        if self.rows[from].kind != self.rows[to].kind {
            return Err("header and footer rows must stay first and last".into());
        }
        let row = self.rows.remove(from);
        self.rows.insert(to, row);
        let cells: Vec<Cell> = self.cells.drain(from * nc..(from + 1) * nc).collect();
        let at = to * nc;
        for (k, c) in cells.into_iter().enumerate() {
            self.cells.insert(at + k, c);
        }
        Ok(())
    }

    /// Move column `from` to position `to`. Refused when merged cells span columns. The header
    /// column count stays: the header block is the edge columns, whichever columns those are.
    pub fn move_col(&mut self, from: usize, to: usize) -> Result<(), String> {
        let (nr, nc) = (self.nrows(), self.ncols());
        if from >= nc || to >= nc {
            return Err("no such column".into());
        }
        if self.regions().iter().any(|r| r.3 > 1) {
            return Err("unmerge cells that span columns first".into());
        }
        let col = self.columns.remove(from);
        self.columns.insert(to, col);
        for r in 0..nr {
            let c = self.cells.remove(r * nc + from);
            self.cells.insert(r * nc + to, c);
        }
        Ok(())
    }

    /// Mark the first `header` rows as header rows and the last `footer` rows as footer rows.
    pub fn set_header_footer(&mut self, header: usize, footer: usize) {
        let n = self.nrows();
        let header = header.min(n.saturating_sub(1));
        let footer = footer.min(n - header - 1);
        for (i, r) in self.rows.iter_mut().enumerate() {
            r.kind = if i < header {
                RowKind::Header
            } else if i >= n - footer {
                RowKind::Footer
            } else {
                RowKind::Body
            };
        }
    }

    /// Set the header and footer row counts (Table Options). Raising a count adds blank rows at
    /// the top (formatted like the first row) or the bottom (like the last row); lowering one
    /// turns the rows next to the body into body rows, with their content. One body row stays.
    /// Refused when a merged cell spans a boundary that lowering a count moves.
    pub fn set_header_footer_counts(&mut self, header: usize, footer: usize) -> Result<(), String> {
        let n = self.nrows();
        if n == 0 {
            return Ok(());
        }
        let (h, f) = (self.header_rows(), self.footer_rows());
        if (header < h && self.straddles_row(header)) || (footer < f && self.straddles_row(n - footer)) {
            return Err(STRADDLED.into());
        }
        if header > h {
            self.insert_rows(0, header - h);
            self.clear_graphics(0..header - h, 0..self.ncols());
        }
        if footer > f {
            let at = self.nrows();
            self.insert_rows(at, footer - f);
            self.clear_graphics(at..self.nrows(), 0..self.ncols());
        }
        self.set_header_footer(header, footer);
        Ok(())
    }

    /// Empty the graphic cells among rows `rows` and columns `cols`: rows and columns that Table
    /// Options adds copy their neighbours' formatting, not their pictures.
    fn clear_graphics(&mut self, rows: std::ops::Range<usize>, cols: std::ops::Range<usize>) {
        let nc = self.ncols();
        for r in rows {
            for c in cols.clone() {
                if let Some(cell) = self.cells.get_mut(r * nc + c) {
                    cell.graphic = None;
                }
            }
        }
    }

    /// Whether a merged cell spans the boundary above row `b`.
    fn straddles_row(&self, b: usize) -> bool {
        let owners = self.owners();
        let nc = self.ncols();
        (0..nc).any(|c| owners.get(b * nc + c).is_some_and(|o| o.0 < b))
    }

    /// Header and footer row counts after Table ▸ Convert Rows turns rows `r0..=r1` into `kind`
    /// rows. Header rows grow from the top and footer rows from the bottom, so the rows must
    /// touch the table's edge or the rows already converted; back to body, they must touch the
    /// body. One body row stays, and no merged cell may straddle a moved boundary.
    pub fn convert_rows_counts(&self, r0: usize, r1: usize, kind: RowKind) -> Result<(usize, usize), String> {
        let (r0, r1) = (r0.min(r1), r0.max(r1));
        let n = self.nrows();
        if r1 >= n {
            return Err("row out of range".into());
        }
        let (h, f) = (self.header_rows(), self.footer_rows());
        let body_end = n - f;
        let (nh, nf) = match kind {
            RowKind::Header if r0 > h => return Err("select rows at the top of the table or right after its header rows".into()),
            RowKind::Header if r1 >= body_end => return Err("footer rows can't become header rows".into()),
            RowKind::Header => (h.max(r1 + 1), f),
            RowKind::Footer if r1 + 1 < body_end => return Err("select rows at the bottom of the table or right before its footer rows".into()),
            RowKind::Footer if r0 < h => return Err("header rows can't become footer rows".into()),
            RowKind::Footer => (h, f.max(n - r0)),
            RowKind::Body => {
                if (r0 < h && r1 + 1 < h) || (r1 >= body_end && r0 > body_end) {
                    return Err("select the header or footer rows next to the body".into());
                }
                (if r0 < h { r0 } else { h }, if r1 >= body_end { n - 1 - r1 } else { f })
            }
        };
        if (nh, nf) == (h, f) {
            return Err("the rows already are of that kind".into());
        }
        if nh + nf >= n {
            return Err("a table keeps at least one body row".into());
        }
        if (nh != h && self.straddles_row(nh)) || (nf != f && self.straddles_row(n - nf)) {
            return Err(STRADDLED.into());
        }
        Ok((nh, nf))
    }

    /// The header column count and side after Table ▸ Convert Rows ▸ To Header Columns turns
    /// logical columns `c0..=c1` into header columns. The columns must touch the existing header
    /// columns (which then grow), or else the left or right edge (which then holds the header
    /// columns). Sides are physical: in a right-to-left table, logical column 0 is the rightmost.
    /// One body column stays. Merged cells may straddle the new boundary.
    pub fn convert_cols_counts(&self, c0: usize, c1: usize) -> Result<(usize, HeaderSide), String> {
        let (c0, c1) = (c0.min(c1), c0.max(c1));
        let nc = self.ncols();
        if c1 >= nc {
            return Err("column out of range".into());
        }
        let rtl = self.options.direction == crate::TextDirection::RightToLeft;
        // Physical columns, counted from the left.
        let (p0, p1) = if rtl { (nc - 1 - c1, nc - 1 - c0) } else { (c0, c1) };
        let h = usize::try_from(self.options.header_cols).unwrap_or(usize::MAX).min(nc.saturating_sub(1));
        let side = self.options.header_cols_side;
        let left = |n: usize| (n, HeaderSide::Left);
        let right = |n: usize| (n, HeaderSide::Right);
        let (n, new_side) = match side {
            HeaderSide::Left if h > 0 && p0 <= h => left(h.max(p1 + 1)),
            HeaderSide::Right if h > 0 && p1 + 1 >= nc - h => right(h.max(nc - p0)),
            _ if p0 == 0 && p1 + 1 == nc => return Err("at least one column must stay a body column".into()),
            _ if p0 == 0 => left(p1 + 1),
            _ if p1 + 1 == nc => right(nc - p0),
            _ => return Err("select columns at the left or right edge of the table, or next to its header columns".into()),
        };
        if n >= nc {
            return Err("at least one column must stay a body column".into());
        }
        if (n, new_side) == (h, side) {
            return Err("the columns already are header columns".into());
        }
        Ok((n, new_side))
    }
}
