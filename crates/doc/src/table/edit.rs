use super::cell::{Cell, Column, HeaderSide, Row, RowKind};
use super::grid::CellRange;
use super::{MAX_TABLE_CELLS, MAX_TABLE_COLS, MAX_TABLE_ROWS, Table};
use crate::StartParagraph;

const STRADDLED: &str = "unmerge the cells that span header, body and footer rows first";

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

    /// Insert `n` columns of `width` before column `at`, as if inserted beside column `at - 1`
    /// (see [`Table::insert_cols_beside`]).
    pub fn insert_cols(&mut self, at: usize, n: usize, width: f64) {
        self.insert_cols_beside(at, n, width, at.saturating_sub(1));
    }

    /// Insert `n` columns of `width` before column `at`, next to column `beside` (the column the
    /// user inserted from), formatted like column `at` (the last column when `at` is past the end).
    /// The header columns grow as [`Table::insert_cols_from`] says.
    pub fn insert_cols_beside(&mut self, at: usize, n: usize, width: f64, beside: usize) {
        let src = if at < self.ncols() { at } else { self.ncols().saturating_sub(1) };
        self.insert_cols_at(at, n, width, src, beside);
    }

    /// Insert `n` columns of `width` before column `at`, next to column `src` (the column the user
    /// inserted from), their cells formatted like column `src`'s and without text. The header
    /// columns grow when the new columns land inside their block, at its outer edge, or at its
    /// inner edge when inserted from a header column.
    pub fn insert_cols_from(&mut self, at: usize, n: usize, width: f64, src: usize) {
        self.insert_cols_at(at, n, width, src, src);
    }

    fn insert_cols_at(&mut self, at: usize, n: usize, width: f64, src: usize, beside: usize) {
        let at = at.min(self.ncols());
        if n == 0 {
            return;
        }
        let (b0, b1) = self.header_col_block();
        if b0 < b1 && ((b0 < at && at < b1) || ((at == b0 || at == b1) && (b0..b1).contains(&beside))) {
            self.options.header_cols = self.options.header_cols.saturating_add(u32::try_from(n).unwrap_or(u32::MAX));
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
        // The existing cells move into the new grid: a copy of each would double a large table.
        let templates: Vec<Cell> = (0..self.nrows()).map(|r| new_track_cell(&self.cells[r * nc + src])).collect();
        let mut cells = Vec::with_capacity(self.nrows() * (nc + n));
        let mut old = std::mem::take(&mut self.cells).into_iter();
        for t in templates {
            cells.extend(old.by_ref().take(at));
            cells.extend(std::iter::repeat_n(t, n));
            cells.extend(old.by_ref().take(nc - at));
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
        // The kept cells move: a copy of each would double a large table.
        let mut cells = Vec::with_capacity(self.nrows() * (nc - n));
        let old = std::mem::take(&mut self.cells).into_iter().take(self.nrows() * nc).enumerate();
        cells.extend(old.filter(|(i, _)| !(at..end).contains(&(i % nc))).map(|(_, cell)| cell));
        self.cells = cells;
        self.columns.drain(at..end);
        self.set_regions(&regions);
        self.clamp_header_cols();
    }

    /// The header columns as a logical column range `b0..b1` (empty when there are none). They sit
    /// at the physical left or right edge, which in a right-to-left table is the logical end or
    /// start.
    pub fn header_col_block(&self) -> (usize, usize) {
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
    /// Refused when the added rows would take the table past its size limits.
    pub fn set_body_row_count(&mut self, n: usize) -> Result<(), String> {
        let body = self.body_rows();
        let have = body.len();
        if n < have {
            self.delete_rows(body.start + n, have - n);
            return Ok(());
        }
        let add = n - have;
        if add == 0 {
            return Ok(());
        }
        self.check_growth(add, 0)?;
        let Some(last) = body.end.checked_sub(1).filter(|&r| r >= body.start) else {
            // No body row to copy: `insert_rows` makes rows between headers and footers body rows.
            self.insert_rows(body.start, add);
            self.clear_graphics(body.start..body.start + add, 0..self.ncols());
            return Ok(());
        };
        self.insert_rows(body.end, add);
        // Rows inserted before a footer row copy the footer row; body rows copy the last body row.
        let nc = self.ncols();
        // The added rows don't repeat its Start Row option and are linked to the region styles.
        let row = Row { start: StartParagraph::Anywhere, ..self.rows[last].clone() };
        for r in body.end..body.end + add {
            self.rows[r] = row.clone();
            for c in 0..nc {
                self.cells[r * nc + c] = self.cells[last * nc + c].new_like();
            }
        }
        self.clear_graphics(body.end..body.end + add, 0..nc);
        Ok(())
    }

    /// Make the table `n` columns wide, adding or removing columns at the logical end. New
    /// columns take the last column's width. Returns the logical column where columns were added
    /// or from which they were removed. Refused when the added columns would take the table past
    /// its size limits.
    pub fn set_column_count(&mut self, n: usize) -> Result<usize, String> {
        let have = self.ncols();
        // Header columns at the logical end stay there: columns come and go on their body side.
        let (b0, b1) = self.header_col_block();
        let end = if b0 < b1 && b1 == have { b0 } else { have };
        let Some(width) = end.checked_sub(1).and_then(|c| self.columns.get(c)).map(|c| c.width) else { return Ok(end) };
        if n > have {
            self.check_growth(0, n - have)?;
            self.insert_cols_from(end, n - have, width, end - 1);
            self.clear_graphics(0..self.nrows(), end..end + (n - have));
            Ok(end)
        } else {
            let at = end.saturating_sub(have - n);
            if n < have {
                self.delete_cols(at, have - n);
            }
            Ok(at)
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
        self.check_growth(header.saturating_sub(h) + footer.saturating_sub(f), 0)?;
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

/// A cell of an added row or column, formatted like `like` but empty: no text and no picture,
/// and linked to its table style's region styles.
fn new_track_cell(like: &Cell) -> Cell {
    Cell { graphic: None, ..like.new_like() }
}
