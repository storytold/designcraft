use super::cell::{Cell, Column, Row, RowKind, TableOptions};
use super::{CharFormat, Deserialize, ParaFormat, Serialize, Story, StoryId, Table};
use crate::story::CharRun;

/// A rectangular range of cells (inclusive).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CellRange {
    pub r0: usize,
    pub c0: usize,
    pub r1: usize,
    pub c1: usize,
}

impl CellRange {
    pub fn cell(r: usize, c: usize) -> Self {
        CellRange { r0: r, c0: c, r1: r, c1: c }
    }
    pub fn new(ra: usize, ca: usize, rb: usize, cb: usize) -> Self {
        CellRange { r0: ra.min(rb), c0: ca.min(cb), r1: ra.max(rb), c1: ca.max(cb) }
    }
    pub fn contains(&self, r: usize, c: usize) -> bool {
        r >= self.r0 && r <= self.r1 && c >= self.c0 && c <= self.c1
    }
}

impl Table {
    /// A `rows × cols` table (`header` + body + `footer` rows) whose columns share `width`.
    ///
    /// The shape is clamped to [`clamped_size`](super::clamped_size): the counts reach this from
    /// IDML and DOCX files, where they are whatever the file says (#1583).
    pub fn new(id: u64, body_rows: usize, cols: usize, header: usize, footer: usize, width: f64) -> Table {
        // Header, body and footer rows share one budget: the total is clamped first, then the
        // header and footer take what they can of it, and the body keeps at least one row.
        let (total, cols) = super::clamped_size(body_rows.max(1).saturating_add(header).saturating_add(footer), cols);
        let header = header.min(total.saturating_sub(1));
        let footer = footer.min(total.saturating_sub(header).saturating_sub(1));
        let body_rows = total.saturating_sub(header).saturating_sub(footer).max(1);
        let mut rows = Vec::new();
        rows.extend((0..header).map(|_| Row { kind: RowKind::Header, ..Default::default() }));
        rows.extend((0..body_rows.max(1)).map(|_| Row::default()));
        rows.extend((0..footer).map(|_| Row { kind: RowKind::Footer, ..Default::default() }));
        let w = (width / cols as f64).max(3.0);
        let n = rows.len() * cols;
        Table {
            id,
            rows,
            columns: vec![Column { width: w }; cols],
            cells: vec![Cell::default(); n],
            options: TableOptions::default(),
            style: String::new(),
        }
    }

    /// A table from rows of cell strings (Convert Text to Table). Short rows are padded.
    pub fn from_strings(id: u64, data: &[Vec<String>], width: f64, para: &ParaFormat, fmt: &CharFormat) -> Table {
        let cols = data.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let mut t = Table::new(id, data.len().max(1), cols, 0, 0, width);
        // Every cell takes the text's format, the padding of a short row too.
        for r in 0..t.nrows() {
            for c in 0..t.ncols() {
                let Some(cell) = t.cell_mut(r, c) else { continue };
                cell.text = Story::with_text(StoryId(0), "", ParaFormat { table: None, caption_of: None, ..para.clone() });
                cell.text.chars[0].format = fmt.clone();
                if let Some(s) = data.get(r).and_then(|row| row.get(c)) {
                    cell.text.insert(0, s);
                }
            }
        }
        t
    }

    /// Gives each cell's text the character runs of the slice of `src` it was cut from: `slices`
    /// holds the byte ranges of the strings [`Table::from_strings`] got, row by row. An empty cell
    /// takes the format of the character its slice stands before (the separator or return that ended
    /// it); the padding of a short row has no slice and keeps the format it has. A cell whose text is
    /// not as long as its slice keeps the format it has. No cell takes a tracked-change mark.
    pub fn adopt_runs(&mut self, src: &Story, slices: &[Vec<std::ops::Range<usize>>]) {
        let runs: Vec<_> = src.runs().collect();
        for (r, c) in self.positions() {
            let Some(cell) = self.cell_mut(r, c) else { continue };
            if let Some(slice) = slices.get(r).and_then(|row| row.get(c)).filter(|s| s.len() == cell.text.len() && s.end <= src.len()) {
                let first = runs.partition_point(|(run, _)| run.end <= slice.start);
                if slice.is_empty() {
                    if let Some((_, format)) = runs.get(first).or(runs.last()) {
                        cell.text.chars = vec![CharRun { len: 0, format: (*format).clone() }];
                    }
                } else {
                    cell.text.chars = runs
                        .iter()
                        .skip(first)
                        .take_while(|(run, _)| run.start < slice.end)
                        .map(|(run, format)| CharRun { len: run.end.min(slice.end) - run.start.max(slice.start), format: (*format).clone() })
                        .collect();
                }
            }
            // No command lists or resolves a tracked change in a cell, so a deletion would be hidden
            // text there with no way to bring it back.
            for run in &mut cell.text.chars {
                run.format.over.change = None;
            }
            cell.text.chars.dedup_by(|run, kept| {
                let same = run.format == kept.format;
                if same {
                    kept.len += run.len;
                }
                same
            });
        }
    }

    pub fn nrows(&self) -> usize {
        self.rows.len()
    }

    pub fn ncols(&self) -> usize {
        self.columns.len()
    }

    pub fn width(&self) -> f64 {
        self.columns.iter().map(|c| c.width).sum()
    }

    fn idx(&self, r: usize, c: usize) -> Option<usize> {
        (r < self.nrows() && c < self.ncols()).then(|| r * self.ncols() + c)
    }

    pub fn cell(&self, r: usize, c: usize) -> Option<&Cell> {
        self.cells.get(self.idx(r, c)?)
    }

    pub fn cell_mut(&mut self, r: usize, c: usize) -> Option<&mut Cell> {
        let i = self.idx(r, c)?;
        self.cells.get_mut(i)
    }

    /// The swatch and tint the cell at (r, c) is filled with: its own fill, else, in a body row,
    /// the table's alternating row fill, else, in any row (header and footer rows included), its
    /// alternating column fill. A merged cell is asked for at its owner's (r, c).
    pub fn drawn_fill(&self, r: usize, c: usize) -> Option<(&str, f32)> {
        let cell = self.cell(r, c)?;
        if cell.has_fill() {
            return Some((&cell.fill, cell.fill_tint));
        }
        let body = self.body_rows();
        let o = &self.options;
        o.alt_rows
            .as_ref()
            .filter(|_| body.contains(&r))
            .and_then(|a| a.fill_for(r - body.start, body.len()))
            .or_else(|| o.alt_cols.as_ref().and_then(|a| a.fill_for(c, self.ncols())))
    }

    pub fn header_rows(&self) -> usize {
        self.rows.iter().take_while(|r| r.kind == RowKind::Header).count()
    }

    pub fn footer_rows(&self) -> usize {
        self.rows.iter().rev().take_while(|r| r.kind == RowKind::Footer).count()
    }

    pub fn body_rows(&self) -> std::ops::Range<usize> {
        self.header_rows()..self.nrows() - self.footer_rows()
    }

    /// Every grid position, covered cells of merged regions included, in row-major order.
    pub fn positions(&self) -> impl Iterator<Item = (usize, usize)> + use<> {
        let nc = self.ncols();
        (0..self.nrows()).flat_map(move |r| (0..nc).map(move |c| (r, c)))
    }

    /// For every grid position, the (row, col) of the cell that owns it.
    pub fn owners(&self) -> Vec<(usize, usize)> {
        let (nr, nc) = (self.nrows(), self.ncols());
        let mut v: Vec<(usize, usize)> = (0..nr * nc).map(|i| (i / nc.max(1), i % nc.max(1))).collect();
        for r in 0..nr {
            for c in 0..nc {
                let cell = &self.cells[r * nc + c];
                if v[r * nc + c] != (r, c) {
                    continue;
                }
                for rr in r..(r + cell.row_span.max(1) as usize).min(nr) {
                    for cc in c..(c + cell.col_span.max(1) as usize).min(nc) {
                        v[rr * nc + cc] = (r, c);
                    }
                }
            }
        }
        v
    }

    /// Owning cells touched by the range, once each in row-major order. Bounds are clipped
    /// to the grid; resolving covered positions does not expand the selection rectangle.
    pub fn selected_owners(&self, range: CellRange) -> Vec<(usize, usize)> {
        let (nr, nc) = (self.nrows(), self.ncols());
        if range.r0 >= nr || range.c0 >= nc || range.r0 > range.r1 || range.c0 > range.c1 {
            return Vec::new();
        }
        let owners = self.owners();
        let mut selected = std::collections::BTreeSet::new();
        for r in range.r0..=range.r1.min(nr - 1) {
            for c in range.c0..=range.c1.min(nc - 1) {
                if let Some(&owner) = owners.get(r * nc + c) {
                    selected.insert(owner);
                }
            }
        }
        selected.into_iter().collect()
    }

    /// [`Self::selected_owners`], each with the positions its merged area covers, owner first:
    /// a command that formats the owner formats them too, so an unmerge shows the same look.
    pub fn selected_areas(&self, range: CellRange) -> Vec<Vec<(usize, usize)>> {
        let (nr, nc) = (self.nrows(), self.ncols());
        self.selected_owners(range)
            .into_iter()
            .map(|(r, c)| {
                let (rs, cs) = self.cell(r, c).map_or((1, 1), |x| (x.row_span.max(1) as usize, x.col_span.max(1) as usize));
                (r..(r + rs).min(nr)).flat_map(|rr| (c..(c + cs).min(nc)).map(move |cc| (rr, cc))).collect()
            })
            .collect()
    }

    /// The owning (top-left) cell address of grid position (r, c).
    pub fn owner(&self, r: usize, c: usize) -> (usize, usize) {
        self.owners().get(r * self.ncols() + c).copied().unwrap_or((r, c))
    }

    /// For each row, whether it begins a row group: the rows that cells merged across rows hold
    /// together move between frames as one, so only a group's first row can start a new one.
    pub fn row_group_starts(&self) -> Vec<bool> {
        let (nr, nc) = (self.nrows(), self.ncols());
        let owners = self.owners();
        let mut starts = vec![false; nr];
        let mut r = 0;
        while r < nr {
            starts[r] = true;
            let (mut e, mut i) = (r + 1, r);
            while i < e {
                for c in 0..nc {
                    if owners[i * nc + c] == (i, c) {
                        e = e.max((i + self.cells[i * nc + c].row_span.max(1) as usize).min(nr));
                    }
                }
                i += 1;
            }
            r = e;
        }
        starts
    }

    /// Merged regions `(r, c, row_span, col_span)` (span > 1 in some direction).
    pub fn regions(&self) -> Vec<(usize, usize, usize, usize)> {
        let owners = self.owners();
        let mut v = Vec::new();
        for r in 0..self.nrows() {
            for c in 0..self.ncols() {
                let cell = &self.cells[r * self.ncols() + c];
                if owners[r * self.ncols() + c] == (r, c) && (cell.row_span > 1 || cell.col_span > 1) {
                    v.push((r, c, cell.row_span as usize, cell.col_span as usize));
                }
            }
        }
        v
    }

    pub(super) fn set_regions(&mut self, regions: &[(usize, usize, usize, usize)]) {
        for c in &mut self.cells {
            c.row_span = 1;
            c.col_span = 1;
        }
        for &(r, c, rs, cs) in regions {
            if rs == 0 || cs == 0 {
                continue;
            }
            if let Some(cell) = self.cell_mut(r, c) {
                cell.row_span = rs as u32;
                cell.col_span = cs as u32;
            }
        }
    }

    /// Cell texts, rows separated by `\n`, cells by `\t` (Convert Table to Text, search, agents).
    pub fn plain_text(&self) -> String {
        self.text_with("\t", "\n")
    }

    /// The cells' text, columns separated by `col` and rows by `row` (Convert Table to Text).
    pub fn text_with(&self, col: &str, row: &str) -> String {
        let mut out = String::new();
        for r in 0..self.nrows() {
            if r > 0 {
                out.push_str(row);
            }
            for c in 0..self.ncols() {
                if c > 0 {
                    out.push_str(col);
                }
                if let Some(cell) = self.cell(r, c) {
                    out.push_str(&cell.text.text.replace('\n', " "));
                }
            }
        }
        out
    }

    pub fn check(&self) -> Result<(), String> {
        if self.rows.is_empty() || self.columns.is_empty() {
            return Err(format!("table {}: no rows or columns", self.id));
        }
        if self.cells.len() != self.nrows() * self.ncols() {
            return Err(format!("table {}: {} cells for {}×{}", self.id, self.cells.len(), self.nrows(), self.ncols()));
        }
        // Header rows first, footer rows last.
        let (h, f) = (self.header_rows(), self.footer_rows());
        if self.rows[h..self.nrows() - f].iter().any(|r| r.kind != RowKind::Body) {
            return Err(format!("table {}: header/footer rows out of order", self.id));
        }
        self.check_spans()?;
        for cell in &self.cells {
            cell.text.check()?;
        }
        Ok(())
    }

    /// Every merged cell stays inside the grid and no two merged cells overlap.
    fn check_spans(&self) -> Result<(), String> {
        let mut seen = vec![false; self.cells.len()];
        for r in 0..self.nrows() {
            for c in 0..self.ncols() {
                let cell = &self.cells[r * self.ncols() + c];
                if cell.row_span == 0 || cell.col_span == 0 {
                    return Err(format!("table {}: zero span at {r},{c}", self.id));
                }
                if cell.row_span == 1 && cell.col_span == 1 {
                    continue;
                }
                if r + cell.row_span as usize > self.nrows() || c + cell.col_span as usize > self.ncols() {
                    return Err(format!("table {}: span out of bounds at {r},{c}", self.id));
                }
                for rr in r..r + cell.row_span as usize {
                    for cc in c..c + cell.col_span as usize {
                        let i = rr * self.ncols() + cc;
                        if seen[i] {
                            return Err(format!("table {}: overlapping merged cells at {rr},{cc}", self.id));
                        }
                        seen[i] = true;
                    }
                }
            }
        }
        Ok(())
    }
}
