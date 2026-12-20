use super::cell::{Cell, Column, Row, RowKind};
use super::grid::CellRange;
use super::{MAX_TABLE_CELLS, MAX_TABLE_COLS, MAX_TABLE_ROWS, Table};

impl Table {
    /// Insert `n` rows before row `at`, formatted like row `at` (the last row when `at` is past
    /// the end).
    pub fn insert_rows(&mut self, at: usize, n: usize) {
        let src = if at < self.nrows() { at } else { self.nrows().saturating_sub(1) };
        self.insert_rows_from(at, n, src);
    }

    /// Insert `n` rows before row `at`, each a copy of row `src`'s `Row` value (its kind fixed to
    /// fit the insertion point) with cells formatted like `src`'s and no text.
    pub fn insert_rows_from(&mut self, at: usize, n: usize, src: usize) {
        let at = at.min(self.nrows());
        if n == 0 {
            return;
        }
        let nc = self.ncols();
        let src = src.min(self.nrows().saturating_sub(1));
        let mut row = self.rows.get(src).cloned().unwrap_or_default();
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
        let template: Vec<Cell> = (0..nc).map(|c| self.cell(src, c).map(new_track_cell).unwrap_or_default()).collect();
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

    /// Refuses growth by `add_rows` rows and `add_cols` columns that would take the table past
    /// [`MAX_TABLE_ROWS`], [`MAX_TABLE_COLS`] or [`MAX_TABLE_CELLS`].
    pub fn check_growth(&self, add_rows: usize, add_cols: usize) -> Result<(), String> {
        let rows = self.nrows().saturating_add(add_rows);
        let cols = self.ncols().saturating_add(add_cols);
        if rows > MAX_TABLE_ROWS {
            return Err(format!("a table holds at most {MAX_TABLE_ROWS} rows"));
        }
        if cols > MAX_TABLE_COLS {
            return Err(format!("a table holds at most {MAX_TABLE_COLS} columns"));
        }
        if rows.saturating_mul(cols) > MAX_TABLE_CELLS {
            return Err(format!("a table holds at most {MAX_TABLE_CELLS} cells"));
        }
        Ok(())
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

    /// Insert `n` columns of `width` before column `at`, formatted like column `at` (the last
    /// column when `at` is past the end).
    pub fn insert_cols(&mut self, at: usize, n: usize, width: f64) {
        let src = if at < self.ncols() { at } else { self.ncols().saturating_sub(1) };
        self.insert_cols_from(at, n, width, src);
    }

    /// Insert `n` columns of `width` before column `at`, their cells formatted like column `src`'s
    /// and without text.
    pub fn insert_cols_from(&mut self, at: usize, n: usize, width: f64, src: usize) {
        let at = at.min(self.ncols());
        if n == 0 {
            return;
        }
        let nc = self.ncols();
        let src = src.min(nc.saturating_sub(1));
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
                    let t = new_track_cell(&self.cells[r * nc + src]);
                    cells.extend(std::iter::repeat_n(t, n));
                }
                cells.push(self.cells[r * nc + c].clone());
            }
            if at == nc {
                let t = new_track_cell(&self.cells[r * nc + src]);
                cells.extend(std::iter::repeat_n(t, n));
            }
        }
        self.cells = cells;
        for k in 0..n {
            self.columns.insert(at + k, Column { width });
        }
        self.set_regions(&regions);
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

    /// Move column `from` to position `to`. Refused when merged cells span columns.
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
        let owners = self.owners();
        let nc = self.ncols();
        let straddled = |b: usize| (0..nc).any(|c| owners.get(b * nc + c).is_some_and(|o| o.0 < b));
        if (nh != h && straddled(nh)) || (nf != f && straddled(n - nf)) {
            return Err("unmerge the cells that span header, body and footer rows first".into());
        }
        Ok((nh, nf))
    }

    /// Whether a merged area reaches past track `lo` or `hi` of the tracks `lo..=hi` (columns when
    /// `cols`, else rows) while overlapping them.
    pub fn merged_cross_tracks(&self, cols: bool, lo: usize, hi: usize) -> bool {
        self.regions().into_iter().any(|(r, c, rs, cs)| {
            let (a, n) = if cols { (c, cs) } else { (r, rs) };
            let b = a + n - 1;
            a <= hi && b >= lo && (a < lo || b > hi)
        })
    }

    /// A table holding only tracks `lo..=hi` (columns when `cols`, else rows): their `Row` values
    /// or widths and their cells. A merged area reaching past the range is cut to it: the cut part
    /// keeps the spans that fit, and its owner's content only when the owner is inside.
    pub fn extract_tracks(&self, cols: bool, lo: usize, hi: usize) -> Table {
        let (nr, nc) = (self.nrows(), self.ncols());
        let end = if cols { nc } else { nr };
        let hi = hi.min(end.saturating_sub(1));
        let lo = lo.min(hi);
        let (r0, r1, c0, c1) = if cols { (0, nr - 1, lo, hi) } else { (lo, hi, 0, nc - 1) };
        let mut cells = Vec::with_capacity((r1 - r0 + 1) * (c1 - c0 + 1));
        for r in r0..=r1 {
            for c in c0..=c1 {
                cells.push(self.cells[r * nc + c].clone());
            }
        }
        let mut t = Table {
            id: self.id,
            rows: self.rows[r0..=r1].to_vec(),
            columns: self.columns[c0..=c1].to_vec(),
            cells,
            options: self.options.clone(),
            style: self.style.clone(),
        };
        let tnc = t.ncols();
        let mut regions = Vec::new();
        for (r, c, rs, cs) in self.regions() {
            let (a0, a1) = (r.max(r0), (r + rs - 1).min(r1));
            let (b0, b1) = (c.max(c0), (c + cs - 1).min(c1));
            if a0 > a1 || b0 > b1 {
                continue;
            }
            let at = (a0 - r0) * tnc + (b0 - c0);
            if (a0, b0) != (r, c) {
                // The owner stays behind: the cut part keeps its formatting, not its content.
                t.cells[at] = Cell { graphic: None, ..self.cells[r * nc + c].blank_like() };
            }
            regions.push((a0 - r0, b0 - c0, a1 - a0 + 1, b1 - b0 + 1));
        }
        t.set_regions(&regions);
        t
    }

    /// Insert the tracks of `src`, a table of copied tracks (see [`Table::extract_tracks`]),
    /// before track `at` (columns when `cols`, else rows), next to track `nb` of this table.
    /// `turned`: `src` holds rows to insert as columns, or columns to insert as rows; copied track
    /// `k` becomes new track `k` and its `j`-th cell the new track's `j`-th cell.
    ///
    /// Copied tracks shorter than this table's are padded with cells formatted like `nb`'s; longer
    /// ones are refused. New rows take `nb`'s kind, so sections stay contiguous. Rows keep their
    /// `Row` values and columns their widths; turned tracks take `nb`'s height or width. Merged
    /// areas inside `src` keep their spans. An insertion point inside a merged area of this table
    /// is refused. Returns the number of tracks inserted.
    pub fn insert_track_table(&mut self, cols: bool, at: usize, nb: usize, src: &Table, turned: bool) -> Result<usize, String> {
        let src_cols = cols != turned;
        let (n, m) = if src_cols { (src.ncols(), src.nrows()) } else { (src.nrows(), src.ncols()) };
        let room = if cols { self.nrows() } else { self.ncols() };
        let (what, along) = (if src_cols { "columns" } else { "rows" }, if cols { "rows" } else { "columns" });
        if m > room {
            return Err(format!("the copied {what} have {m} cells; the table has {room} {along}"));
        }
        if turned && !src.regions().is_empty() {
            return Err("unmerge the copied cells first".into());
        }
        if n == 0 {
            return Ok(0);
        }
        let at = at.min(if cols { self.ncols() } else { self.nrows() });
        let splits = |(r, c, rs, cs): (usize, usize, usize, usize)| {
            let (a, span) = if cols { (c, cs) } else { (r, rs) };
            a < at && a + span > at
        };
        if self.regions().into_iter().any(splits) {
            return Err("unmerge the cells at the insertion point first".into());
        }
        let growth = if cols { self.check_growth(0, n) } else { self.check_growth(n, 0) };
        growth?;
        if cols {
            let nb = nb.min(self.ncols().saturating_sub(1));
            let width = self.columns[nb].width;
            self.insert_cols_from(at, n, width, nb);
            if !turned {
                for k in 0..n {
                    self.columns[at + k].width = src.columns[k].width;
                }
            }
        } else {
            let nb = nb.min(self.nrows().saturating_sub(1));
            let neighbour = self.rows[nb].clone();
            self.insert_rows_from(at, n, nb);
            for k in 0..n {
                self.rows[at + k] = if turned { neighbour.clone() } else { Row { kind: neighbour.kind, ..src.rows[k].clone() } };
            }
        }
        let nc = self.ncols();
        // Where track `k`'s `j`-th cell goes, and the copied cell that goes there.
        let dest = |k: usize, j: usize| if cols { (j, at + k) } else { (at + k, j) };
        let from = |k: usize, j: usize| if src_cols { src.cell(j, k) } else { src.cell(k, j) };
        let mut regions = self.regions();
        let mut copied: Vec<((usize, usize), Cell)> = Vec::new();
        for k in 0..n {
            for j in 0..m {
                let d = dest(k, j);
                if let Some(cell) = from(k, j) {
                    let mut cell = cell.clone();
                    cell.row_span = 1;
                    cell.col_span = 1;
                    copied.push((d, cell));
                }
            }
        }
        for (r, c, rs, cs) in src.regions() {
            // Turned copies hold no merged areas (refused above).
            let (k0, j0, kn, jn) = if src_cols { (c, r, cs, rs) } else { (r, c, rs, cs) };
            let (dr, dc) = dest(k0, j0);
            let (drs, dcs) = if cols { (jn, kn) } else { (kn, jn) };
            if dr + drs <= self.nrows() && dc + dcs <= nc {
                regions.push((dr, dc, drs, dcs));
            }
        }
        for ((r, c), cell) in copied {
            self.cells[r * nc + c] = cell;
        }
        self.set_regions(&regions);
        Ok(n)
    }

    /// The cell range of `n` whole tracks from track `at` (columns when `cols`, else rows).
    pub fn track_range(&self, cols: bool, at: usize, n: usize) -> CellRange {
        let last = at + n.max(1) - 1;
        if cols { CellRange::new(0, at, self.nrows() - 1, last) } else { CellRange::new(at, 0, last, self.ncols() - 1) }
    }
}

/// A cell of an added row or column, formatted like `like` but empty: no text and no picture.
fn new_track_cell(like: &Cell) -> Cell {
    Cell { graphic: None, ..like.blank_like() }
}
