//! Spreadsheet Import Options, shared by the three workbook readers: each reads the chosen
//! worksheet into a [`SheetData`], and [`build`] turns it into the story File › Place brings in
//! (a table, formatted or plain, or tabbed text).

use std::collections::{HashMap, HashSet};

use craft_xlsx::{BorderStyle, CellRef, HAlign, Range, VAlign};
use designcraft_doc::attrs::Align;
use designcraft_doc::color::Color;
use designcraft_doc::{CellStroke, CharFormat, MAX_TABLE_ROWS, ParaFormat, RowHeightMode, Story, StoryId, StrokeType, Table, VerticalJustification};

use crate::{ImportError, Imported, ImportedPicture, SheetAlign, SheetImport, SheetTable};

/// Cells and columns a placed table holds at most.
const MAX_CELLS: usize = 100_000;
const MAX_COLS: usize = 1_000;
/// Excel's default column width, in characters.
const DEFAULT_COL_CHARS: f64 = 8.43;
/// The widest column and tallest row a sheet can give, in points (a damaged file can say more).
const MAX_SIZE: f64 = 5_000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    #[default]
    Empty,
    Text,
    Number,
    Bool,
    Error,
}

/// One cell of a worksheet: its text as shown, and its look (an index into [`SheetData::looks`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GridCell {
    pub text: String,
    pub kind: Kind,
    pub look: Option<usize>,
}

/// A cell's formatting, as far as a placed table can show it. Colours are RGB.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CellLook {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Points.
    pub size: Option<f64>,
    pub color: Option<[u8; 3]>,
    pub fill: Option<[u8; 3]>,
    pub h: HAlign,
    pub v: VAlign,
    /// Top, left, bottom, right; a border without a colour is black.
    pub borders: [Option<(BorderStyle, Option<[u8; 3]>)>; 4],
}

impl CellLook {
    /// Does the look show on a cell without text?
    pub(crate) fn paints(&self) -> bool {
        self.fill.is_some() || self.borders.iter().any(Option::is_some)
    }
}

/// A picture over or in the worksheet cell `at`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picture {
    pub at: CellRef,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// A column range's width (characters) and hidden state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ColSpan {
    pub first: u32,
    pub last: u32,
    pub hidden: bool,
    pub width: Option<f64>,
}

/// What a reader takes from one worksheet.
#[derive(Clone, Debug, Default)]
pub(crate) struct SheetData {
    /// Cells that hold a value, and (formatted) empty cells whose look paints.
    pub cells: Vec<(CellRef, GridCell)>,
    pub looks: Vec<CellLook>,
    pub merges: Vec<Range>,
    /// The rows the sheet describes: hidden, and height in points.
    pub rows: HashMap<u32, (bool, Option<f64>)>,
    pub cols: Vec<ColSpan>,
    /// The sheet's default column width, in characters.
    pub default_width: Option<f64>,
    pub pictures: Vec<Picture>,
    /// Pictures that sit on no cell (absolute anchors).
    pub loose_pictures: usize,
    pub warnings: Vec<String>,
    /// The cell or text budget stopped the read.
    pub cut: bool,
    /// The format carries cell formatting and hidden rows and columns.
    pub formatting: bool,
}

impl SheetData {
    fn row_hidden(&self, r: u32) -> bool {
        self.rows.get(&r).is_some_and(|(hidden, _)| *hidden)
    }

    fn col(&self, c: u32) -> Option<&ColSpan> {
        self.cols.iter().find(|s| (s.first..=s.last).contains(&c))
    }

    /// Adds `look` (unless it shows nothing) and gives its index.
    pub(crate) fn add_look(&mut self, look: CellLook) -> Option<usize> {
        if look == CellLook::default() {
            return None;
        }
        self.looks.push(look);
        Some(self.looks.len() - 1)
    }
}

/// A sheet of the workbook as [`resolve`] sees it.
pub(crate) struct SheetRef<'a> {
    pub name: &'a str,
    /// Chart, dialog and macro sheets are not worksheets.
    pub worksheet: bool,
}

/// A defined name: `scope` indexes the sheets given to [`resolve`]; `None` is workbook-wide.
pub(crate) struct NameRef<'a> {
    pub name: &'a str,
    pub scope: Option<usize>,
    pub formula: &'a str,
}

/// The worksheet (an index into `sheets`) and cell range `opts` choose; `None` is the used range.
pub(crate) fn resolve(opts: &SheetImport, sheets: &[SheetRef], names: &[NameRef]) -> Result<(usize, Option<Range>), ImportError> {
    let worksheet = |name: &str| sheets.iter().position(|s| s.worksheet && s.name == name);
    let mut at = match &opts.sheet {
        Some(name) => worksheet(name).ok_or_else(|| ImportError::Corrupt(format!("no worksheet \"{name}\"")))?,
        None => sheets.iter().position(|s| s.worksheet).ok_or_else(|| ImportError::Corrupt("the workbook has no sheets".into()))?,
    };
    let Some(text) = opts.range.as_deref().map(str::trim).filter(|t| !t.is_empty()) else { return Ok((at, None)) };
    if let Some(range) = Range::parse(&text.replace('$', "")) {
        return Ok((at, Some(range)));
    }
    let named = |scope: Option<usize>| names.iter().find(|n| n.scope == scope && n.name.eq_ignore_ascii_case(text));
    // The chosen sheet's own name first, then a workbook-wide one, then one another sheet keeps
    // (the options list every sheet's names).
    let other = || names.iter().find(|n| n.scope.is_some_and(|s| s != at) && n.name.eq_ignore_ascii_case(text));
    let Some(name) = named(Some(at)).or_else(|| named(None)).or_else(other) else {
        return Err(ImportError::Corrupt(format!("\"{text}\" is not a cell range or range name")));
    };
    let not_range = || ImportError::Corrupt(format!("the range name \"{}\" is not a cell range", name.name));
    let (sheet, range) = parse_ref(name.formula).ok_or_else(not_range)?;
    match (sheet, name.scope) {
        (Some(sheet), _) => at = worksheet(&sheet).ok_or_else(not_range)?,
        // A range without a sheet is on the sheet the name belongs to.
        (None, Some(scope)) => at = scope,
        (None, None) => {}
    }
    Ok((at, Some(range)))
}

/// A defined name's formula when it is one rectangular range: `Sheet1!$A$1:$B$2`,
/// `'My Sheet'!A1`, or a range without a sheet. Unions, functions, constants, references to other
/// workbooks and 3-D references give `None`.
pub(crate) fn parse_ref(formula: &str) -> Option<(Option<String>, Range)> {
    let f = formula.trim();
    let f = f.strip_prefix('=').unwrap_or(f);
    let (sheet, rest) = if let Some(quoted) = f.strip_prefix('\'') {
        let mut name = String::new();
        let mut chars = quoted.char_indices().peekable();
        let mut end = None;
        while let Some((i, c)) = chars.next() {
            if c == '\'' {
                if chars.peek().is_some_and(|(_, n)| *n == '\'') {
                    chars.next();
                    name.push('\'');
                    continue;
                }
                end = Some(i + 1);
                break;
            }
            name.push(c);
        }
        let rest = quoted.get(end?..)?.strip_prefix('!')?;
        (Some(name), rest)
    } else {
        match f.split_once('!') {
            Some((s, r)) => (Some(s.to_string()), r),
            None => (None, f),
        }
    };
    if sheet.as_deref().is_some_and(|s| s.is_empty() || s.contains(['[', ']', ':'])) {
        return None;
    }
    if rest.contains([',', ' ', '(', '!', '\'', '"']) {
        return None;
    }
    Some((sheet, Range::parse(&rest.replace('$', ""))?))
}

/// The bounding box of the cells that hold a value and of the merges.
pub(crate) fn used_range(cells: impl IntoIterator<Item = CellRef>, merges: &[Range]) -> Option<Range> {
    let mut out: Option<Range> = None;
    let mut add = |c: CellRef| {
        out = Some(match out {
            None => Range { first: c, last: c },
            Some(r) => Range {
                first: CellRef::new(r.first.row.min(c.row), r.first.col.min(c.col)),
                last: CellRef::new(r.last.row.max(c.row), r.last.col.max(c.col)),
            },
        });
    };
    for c in cells {
        add(c);
    }
    for m in merges {
        add(m.first);
        add(m.last);
    }
    out
}

/// A whole-column or whole-row range (`A:C`, `1:3`) runs to the sheet's last row or column: it
/// ends with the content in `used` instead. `None` when no content is left in it.
fn end_at_content(w: Range, used: Option<Range>) -> Option<Range> {
    let mut last = w.last;
    if last.row == craft_xlsx::MAX_ROWS - 1 {
        last.row = used?.last.row;
    }
    if last.col == craft_xlsx::MAX_COLS - 1 {
        last.col = used?.last.col;
    }
    (last.row >= w.first.row && last.col >= w.first.col).then_some(Range { first: w.first, last })
}

fn overlaps(a: &Range, b: &Range) -> bool {
    a.first.row <= b.last.row && a.last.row >= b.first.row && a.first.col <= b.last.col && a.last.col >= b.first.col
}

/// `Sheet1!A1:G15` for [`crate::RangeName`].
pub(crate) fn sheet_range(sheet: &str, range: Range) -> String {
    format!("{}!{}", craft_xlsx::quote_sheet(sheet), range.a1())
}

/// The top left cells outside `window` of the merges that reach into it. A reader that skips the
/// cells outside the window keeps these: the merged cells show their text.
pub(crate) fn outside_origins(window: Option<Range>, merges: &[Range]) -> HashSet<CellRef> {
    let Some(w) = window else { return HashSet::new() };
    merges.iter().filter(|m| !w.contains(m.first) && overlaps(m, &w)).map(|m| m.first).collect()
}

/// The warning for a read the cell or text budget stopped.
pub(crate) fn cut_warning() -> String {
    format!(
        "the worksheet holds more than {} cells or {} MB of text: the rest was not read",
        crate::xlsx::MAX_PLACE_CELLS,
        crate::xlsx::MAX_PLACE_TEXT_BYTES >> 20
    )
}

/// The colours a formatted table names, with the names its cells and runs use until the
/// importer swaps them for swatches.
#[derive(Default)]
struct Colors {
    names: HashMap<[u8; 3], String>,
    list: Vec<(String, Color)>,
}

impl Colors {
    fn name(&mut self, rgb: [u8; 3]) -> String {
        // Black stays the document's [Black], so black text and rules print in black ink.
        if rgb == [0, 0, 0] {
            return designcraft_doc::color::swatch::BLACK.into();
        }
        if let Some(n) = self.names.get(&rgb) {
            return n.clone();
        }
        let name = format!("spreadsheet {:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
        let c = |v: u8| f32::from(v) / 255.0;
        self.list.push((name.clone(), Color::Rgb { r: c(rgb[0]), g: c(rgb[1]), b: c(rgb[2]) }));
        self.names.insert(rgb, name.clone());
        name
    }
}

/// The story `data` gives with `opts`, its cells cut to the range `window` (`None`: the used
/// range).
pub(crate) fn build(mut data: SheetData, opts: &SheetImport, window: Option<Range>) -> Imported {
    let mut warnings = std::mem::take(&mut data.warnings);
    if data.cut {
        warnings.push(cut_warning());
    }
    // Pictures count toward the used range: a cell holding one is not empty.
    let filled = data.cells.iter().filter(|(_, c)| c.kind != Kind::Empty).map(|(at, _)| *at);
    let pictures = data.pictures.iter().filter(|_| opts.pictures).map(|p| p.at);
    let used = used_range(filled.chain(pictures), &data.merges);
    let window = match window {
        None => used,
        Some(w) => {
            // A formatted table also shows cells that hold only a fill or border. A reader may
            // pass cells from the whole sheet: only those inside the range end it.
            let shown = data
                .cells
                .iter()
                .filter(|(_, c)| {
                    c.kind != Kind::Empty || opts.table.formatted() && c.look.and_then(|l| data.looks.get(l)).is_some_and(CellLook::paints)
                })
                .map(|(at, _)| *at);
            let pictures = data.pictures.iter().filter(|_| opts.pictures).map(|p| p.at);
            let inside = shown.chain(pictures).filter(|at| w.contains(*at));
            let merges: Vec<Range> = data.merges.iter().filter(|m| overlaps(m, &w)).copied().collect();
            end_at_content(w, used_range(inside, &merges))
        }
    };
    let Some(window) = window else { return empty(opts, &data, warnings) };
    let skip_hidden = !opts.hidden && data.formatting;

    let mut cols = Vec::new();
    let mut more_cols = false;
    for c in window.first.col..=window.last.col {
        if skip_hidden && data.col(c).is_some_and(|s| s.hidden) {
            continue;
        }
        if cols.len() == MAX_COLS {
            more_cols = true;
            break;
        }
        cols.push(c);
    }
    if cols.is_empty() {
        return empty(opts, &data, warnings);
    }
    let row_limit = (MAX_CELLS / cols.len()).clamp(1, MAX_TABLE_ROWS);
    let mut rows = Vec::new();
    let mut more_rows = false;
    for r in window.first.row..=window.last.row {
        if skip_hidden && data.row_hidden(r) {
            continue;
        }
        if rows.len() == row_limit {
            more_rows = true;
            break;
        }
        rows.push(r);
    }
    if rows.is_empty() {
        return empty(opts, &data, warnings);
    }
    if more_cols {
        warnings.push(format!("only the first {} columns were placed", cols.len()));
    }
    if more_rows {
        warnings.push(format!("only the first {} rows were placed", rows.len()));
    }

    let (nr, nc) = (rows.len(), cols.len());
    let mut grid = vec![GridCell::default(); nr * nc];
    let place = |at: CellRef| Some((rows.binary_search(&at.row).ok()?, cols.binary_search(&at.col).ok()?));
    for (at, cell) in &data.cells {
        if let Some((r, c)) = place(*at) {
            grid[r * nc + c] = cell.clone();
        }
    }
    let mut moved = HashMap::new();
    let merges = clip_merges(&data.merges, (rows.as_slice(), cols.as_slice()), &mut grid, &mut moved, &mut warnings);
    move_merge_origins(&data, &moved, &mut grid);
    for cell in &mut grid {
        if cell.text.chars().any(|ch| ('\u{E000}'..='\u{E1FF}').contains(&ch)) {
            cell.text = crate::drop_story_markers(&cell.text);
        }
    }
    // A formatted table shows the fills and borders of cells without text.
    let painted = opts.table.formatted() && grid.iter().any(|c| c.look.and_then(|l| data.looks.get(l)).is_some_and(CellLook::paints));
    if merges.is_empty() && !painted && grid.iter().all(|c| c.text.is_empty()) && !data.pictures.iter().any(|p| place(p.at).is_some()) {
        return empty(opts, &data, warnings);
    }

    if opts.table == SheetTable::TabbedText {
        let text: Vec<String> =
            grid.chunks(nc).map(|row| row.iter().map(|c| c.text.replace(['\r', '\n', '\t'], " ")).collect::<Vec<_>>().join("\t")).collect();
        let story = Story::with_text(StoryId(0), &text.join("\n"), ParaFormat::default());
        return imported(story, warnings, vec![], vec![]);
    }

    let strings: Vec<Vec<String>> = grid.chunks(nc).map(|row| row.iter().map(|c| c.text.clone()).collect()).collect();
    let mut table = Table::from_strings(1, &strings, 72.0 * nc as f64, &ParaFormat::default(), &CharFormat::default());
    for &(r, c, rs, cs) in &merges {
        if let Some(cell) = table.cell_mut(r, c) {
            cell.row_span = rs;
            cell.col_span = cs;
        }
    }
    let mut colors = Colors::default();
    if opts.table.formatted() {
        if data.formatting {
            format_table(&mut table, &data, &grid, &rows, &cols, &mut colors);
        } else {
            warnings.push(".ods cell formatting is not read; the table was placed unformatted".into());
        }
    }
    let align = match opts.align {
        SheetAlign::Current => None,
        SheetAlign::Left => Some(Align::Left),
        SheetAlign::Center => Some(Align::Center),
        SheetAlign::Right => Some(Align::Right),
    };
    if let Some(align) = align {
        for cell in &mut table.cells {
            for p in &mut cell.text.paras {
                p.para.align = Some(align);
            }
        }
    }
    let pictures = if opts.pictures { place_pictures(&data, &table, &grid, place, &mut warnings) } else { vec![] };
    let mut story = Story::new(StoryId(0));
    story.insert_table(0, table);
    imported(story, warnings, pictures, colors.list)
}

fn imported(story: Story, warnings: Vec<String>, pictures: Vec<ImportedPicture>, colors: Vec<(String, Color)>) -> Imported {
    Imported { story, para_styles: vec![], char_styles: vec![], default_para: None, warnings, pictures, colors }
}

/// An empty sheet or range: a 1×1 empty table (an empty paragraph as tabbed text). None of the
/// sheet's pictures is placed.
fn empty(opts: &SheetImport, data: &SheetData, mut warnings: Vec<String>) -> Imported {
    warnings.push("the worksheet is empty".into());
    if opts.pictures {
        warnings.extend(unplaced_pictures(data.loose_pictures.saturating_add(data.pictures.len())));
    }
    let story = if opts.table == SheetTable::TabbedText {
        Story::with_text(StoryId(0), "", ParaFormat::default())
    } else {
        let mut story = Story::new(StoryId(0));
        story.insert_table(0, Table::from_strings(1, &[vec![String::new()]], 72.0, &ParaFormat::default(), &CharFormat::default()));
        story
    };
    imported(story, warnings, vec![], vec![])
}

/// The merges as table spans (row, column, row span, column span), shrunk to the rows and
/// columns placed; a merge left with one cell gets no span. Covered cells lose their text. A
/// merge whose own top left cell was not placed goes into `moved`, one left with a single cell
/// too: that cell, and the grid slot of the merge's new top left cell.
fn clip_merges(
    merges: &[Range],
    (rows, cols): (&[u32], &[u32]),
    grid: &mut [GridCell],
    moved: &mut HashMap<CellRef, usize>,
    warnings: &mut Vec<String>,
) -> Vec<(usize, usize, u32, u32)> {
    let nc = cols.len();
    let mut taken = vec![false; grid.len()];
    let mut out = Vec::new();
    let mut overlap = false;
    for m in merges {
        let (r0, r1) = (rows.partition_point(|&r| r < m.first.row), rows.partition_point(|&r| r <= m.last.row));
        let (c0, c1) = (cols.partition_point(|&c| c < m.first.col), cols.partition_point(|&c| c <= m.last.col));
        let (rs, cs) = (r1.saturating_sub(r0), c1.saturating_sub(c0));
        if rs == 0 || cs == 0 {
            continue;
        }
        let origin_placed = rows.get(r0) == Some(&m.first.row) && cols.get(c0) == Some(&m.first.col);
        if rs * cs == 1 {
            // The one cell left shows the merged cell's text and look.
            if !origin_placed && !taken[r0 * nc + c0] {
                taken[r0 * nc + c0] = true;
                moved.insert(m.first, r0 * nc + c0);
            }
            continue;
        }
        if (r0..r1).any(|r| (c0..c1).any(|c| taken[r * nc + c])) {
            overlap = true;
            continue;
        }
        for r in r0..r1 {
            for c in c0..c1 {
                taken[r * nc + c] = true;
                if (r, c) != (r0, c0) {
                    grid[r * nc + c].text.clear();
                }
            }
        }
        if !origin_placed {
            moved.insert(m.first, r0 * nc + c0);
        }
        let span = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        out.push((r0, c0, span(rs), span(cs)));
    }
    if overlap {
        warnings.push("some overlapping merged cells were skipped".into());
    }
    out
}

/// A kept merge whose top left cell was not placed (hidden, or outside the range) shows that
/// cell's text and look in the merge's new top left cell, as the merged cell showed it. `moved`
/// gives those cells' grid slots by their worksheet cell.
fn move_merge_origins(data: &SheetData, moved: &HashMap<CellRef, usize>, grid: &mut [GridCell]) {
    if moved.is_empty() {
        return;
    }
    for (at, cell) in &data.cells {
        if let Some(slot) = moved.get(at).and_then(|&i| grid.get_mut(i)) {
            slot.clone_from(cell);
        }
    }
}

/// Column widths, row heights and each cell's look.
fn format_table(table: &mut Table, data: &SheetData, grid: &[GridCell], rows: &[u32], cols: &[u32], colors: &mut Colors) {
    for (i, &c) in cols.iter().enumerate() {
        let chars = data.col(c).and_then(|s| s.width).or(data.default_width).filter(|w| w.is_finite() && *w > 0.0);
        // A file's width already holds the cell padding; the default's 8.43 characters do not.
        let px = chars.map_or(DEFAULT_COL_CHARS * 7.0 + 5.0, |chars| chars * 7.0);
        if let Some(col) = table.columns.get_mut(i) {
            col.width = (px * 0.75).min(MAX_SIZE);
        }
    }
    for (i, &r) in rows.iter().enumerate() {
        let height = data.rows.get(&r).and_then(|(_, h)| *h).filter(|h| h.is_finite() && *h > 0.0);
        if let (Some(h), Some(row)) = (height, table.rows.get_mut(i)) {
            row.height = h.min(MAX_SIZE);
            row.mode = RowHeightMode::AtLeast;
        }
    }
    let nc = cols.len();
    for (i, g) in grid.iter().enumerate() {
        let Some(cell) = table.cell_mut(i / nc, i % nc) else { continue };
        // The worksheet's borders are the table's only strokes: an edge without one has none,
        // on the table's perimeter too.
        cell.strokes = std::array::from_fn(|_| CellStroke::none());
        cell.border_overrides = [true; 4];
        cell.stroke_defined = [true; 4];
        let Some(look) = g.look.and_then(|l| data.looks.get(l)) else {
            align_paras(cell, general_align(g.kind));
            cell.vj = VerticalJustification::Bottom;
            continue;
        };
        if let Some(rgb) = look.fill {
            cell.fill = colors.name(rgb);
            cell.fill_tint = 1.0;
        }
        let font_style = match (look.bold, look.italic) {
            (true, true) => Some("Bold Italic"),
            (true, false) => Some("Bold"),
            (false, true) => Some("Italic"),
            (false, false) => None,
        };
        let color = look.color.map(|rgb| colors.name(rgb));
        for run in &mut cell.text.chars {
            let over = &mut run.format.over;
            over.font_style = font_style.map(str::to_string);
            over.size = look.size.and_then(designcraft_doc::attrs::imported_type_size);
            if look.underline {
                over.underline = Some(true);
            }
            if look.strike {
                over.strikethrough = Some(true);
            }
            if let Some(c) = &color {
                over.fill = Some(c.clone());
            }
        }
        let h = match look.h {
            HAlign::Left | HAlign::Fill => Align::Left,
            HAlign::Center | HAlign::CenterAcross => Align::Center,
            HAlign::Right => Align::Right,
            HAlign::Justify | HAlign::Distributed => Align::FullyJustified,
            HAlign::General => general_align(g.kind),
        };
        align_paras(cell, h);
        cell.vj = match look.v {
            VAlign::Top => VerticalJustification::Top,
            VAlign::Center => VerticalJustification::Center,
            VAlign::Bottom => VerticalJustification::Bottom,
            VAlign::Justify | VAlign::Distributed => VerticalJustification::Justify,
        };
        for (edge, border) in look.borders.iter().enumerate() {
            let Some((style, rgb)) = border else { continue };
            let Some((weight, kind)) = stroke_of(*style) else { continue };
            cell.strokes[edge] = CellStroke {
                weight,
                color: rgb.map_or_else(|| designcraft_doc::color::swatch::BLACK.into(), |c| colors.name(c)),
                tint: 1.0,
                kind,
                ..CellStroke::default()
            };
        }
    }
}

/// General alignment: numbers and dates right, booleans and errors centred, text left.
fn general_align(kind: Kind) -> Align {
    match kind {
        Kind::Number => Align::Right,
        Kind::Bool | Kind::Error => Align::Center,
        Kind::Text | Kind::Empty => Align::Left,
    }
}

fn align_paras(cell: &mut designcraft_doc::Cell, align: Align) {
    for p in &mut cell.text.paras {
        p.para.align = Some(align);
    }
}

/// A spreadsheet border as a cell stroke: weight in points and type.
fn stroke_of(style: BorderStyle) -> Option<(f64, StrokeType)> {
    let dashed = || StrokeType::Dashed { pattern: vec![3.0, 3.0] };
    Some(match style {
        BorderStyle::None => return None,
        BorderStyle::Hair => (0.25, StrokeType::Solid),
        BorderStyle::Thin => (0.5, StrokeType::Solid),
        BorderStyle::Medium => (1.0, StrokeType::Solid),
        BorderStyle::Thick => (1.5, StrokeType::Solid),
        BorderStyle::Double => (1.5, StrokeType::ThinThin),
        BorderStyle::Dotted => (0.5, StrokeType::Dotted),
        BorderStyle::Dashed | BorderStyle::DashDot | BorderStyle::DashDotDot => (0.5, dashed()),
        BorderStyle::MediumDashed | BorderStyle::MediumDashDot | BorderStyle::MediumDashDotDot | BorderStyle::SlantDashDot => (1.0, dashed()),
    })
}

/// The pictures that land in a cell of `table`: one per cell, on a cell without text. The rest
/// are counted in one warning.
fn place_pictures(
    data: &SheetData,
    table: &Table,
    grid: &[GridCell],
    place: impl Fn(CellRef) -> Option<(usize, usize)>,
    warnings: &mut Vec<String>,
) -> Vec<ImportedPicture> {
    let nc = table.ncols();
    let owners = table.owners();
    let mut taken = HashSet::new();
    let mut out = Vec::new();
    let mut left = data.loose_pictures;
    for p in &data.pictures {
        let fits = place(p.at).filter(|&(r, c)| {
            let owner = owners.get(r * nc + c) == Some(&(r, c));
            owner && grid.get(r * nc + c).is_some_and(|g| g.text.is_empty()) && taken.insert((r, c))
        });
        match fits {
            Some((row, col)) => out.push(ImportedPicture { row, col, mime: p.mime.clone(), bytes: p.bytes.clone() }),
            None => left += 1,
        }
    }
    warnings.extend(unplaced_pictures(left));
    out
}

/// The warning for `n` pictures left out, if any.
fn unplaced_pictures(n: usize) -> Option<String> {
    (n > 0).then(|| format!("{n} pictures were not placed: outside the range, on no cell, or on a cell that holds text or another picture"))
}

/// `text`, a number in General form, with at most `decimals` fraction digits: rounded half away
/// from zero, trailing zeros dropped. E notation is kept as it is.
pub(crate) fn round_decimals(text: &str, decimals: u8) -> String {
    let d = usize::from(decimals);
    if text.contains(['E', 'e']) {
        return text.to_string();
    }
    let (negative, body) = match text.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, text),
    };
    let Some((int, frac)) = body.split_once('.') else { return text.to_string() };
    if frac.len() <= d || !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
        return text.to_string();
    }
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes().take(d)).map(|b| b - b'0').collect();
    let mut int_len = int.len();
    if frac.as_bytes().get(d).is_some_and(|b| *b >= b'5') {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, 1);
                int_len += 1;
                break;
            }
            i -= 1;
            if digits[i] == 9 {
                digits[i] = 0;
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let show = |ds: &[u8]| ds.iter().map(|d| char::from(b'0' + d)).collect::<String>();
    let int_part = show(&digits[..int_len]);
    let frac_part = show(&digits[int_len..]);
    let frac_part = frac_part.trim_end_matches('0');
    let zero = digits.iter().all(|d| *d == 0);
    let sign = if negative && !zero { "-" } else { "" };
    if frac_part.is_empty() { format!("{sign}{int_part}") } else { format!("{sign}{int_part}.{frac_part}") }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    /// An `.xlsx` of `sheets` (name, worksheet body), with `names` (`<definedName>`s) and a
    /// styles part holding `styles`.
    fn xlsx(sheets: &[(&str, &str)], names: &str, styles: &str) -> Vec<u8> {
        let entries: String =
            sheets.iter().enumerate().map(|(i, (n, _))| format!(r#"<sheet name="{n}" sheetId="{}" r:id="rId{}"/>"#, i + 1, i + 1)).collect();
        let rels: String = sheets
            .iter()
            .enumerate()
            .map(|(i, _)| format!(r#"<Relationship Id="rId{}" Type="{REL}/worksheet" Target="worksheets/sheet{}.xml"/>"#, i + 1, i + 1))
            .collect();
        let mut parts = vec![
            ("xl/workbook.xml".to_string(), format!(r#"<workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets>{entries}</sheets>{names}</workbook>"#)),
            (
                "xl/_rels/workbook.xml.rels".to_string(),
                format!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdS" Type="{REL}/styles" Target="styles.xml"/>{rels}</Relationships>"#
                ),
            ),
            ("xl/styles.xml".to_string(), format!(r#"<styleSheet xmlns="{MAIN}">{styles}</styleSheet>"#)),
        ];
        for (i, (_, body)) in sheets.iter().enumerate() {
            parts.push((format!("xl/worksheets/sheet{}.xml", i + 1), format!(r#"<worksheet xmlns="{MAIN}">{body}</worksheet>"#)));
        }
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut buf);
        for (name, body) in parts {
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        buf.into_inner()
    }

    /// `<sheetData>` with inline-string cells: rows of (reference, text).
    fn data(rows: &[&[(&str, &str)]]) -> String {
        let rows: String = rows
            .iter()
            .map(|cells| {
                let cells: String = cells.iter().map(|(at, t)| format!(r#"<c r="{at}" t="inlineStr"><is><t>{t}</t></is></c>"#)).collect();
                format!("<row>{cells}</row>")
            })
            .collect();
        format!("<sheetData>{rows}</sheetData>")
    }

    fn table(imp: &Imported) -> &Table {
        imp.story.tables.values().next().expect("a table")
    }

    fn text(t: &Table, r: usize, c: usize) -> String {
        t.cell(r, c).unwrap().text.text.clone()
    }

    fn with(f: impl FnOnce(&mut SheetImport)) -> SheetImport {
        let mut o = SheetImport::default();
        f(&mut o);
        o
    }

    #[test]
    fn a_sheet_chosen_by_name_is_the_one_placed() {
        let (one, two) = (data(&[&[("A1", "one")]]), data(&[&[("A1", "two")]]));
        let book = xlsx(&[("First", one.as_str()), ("Second", two.as_str())], "", "");
        let first = crate::import_with("b.xlsx", &book, &SheetImport::default()).unwrap();
        let second = crate::import_with("b.xlsx", &book, &with(|o| o.sheet = Some("Second".into()))).unwrap();
        assert_eq!(text(table(&second), 0, 0), "two");
        assert_ne!(text(table(&first), 0, 0), text(table(&second), 0, 0));
    }

    #[test]
    fn a_range_name_scoped_to_another_sheet_places_that_sheet_s_range() {
        let rows: String = (1..=4)
            .map(|r| {
                let cells: String =
                    ["A", "B", "C", "D"].iter().map(|c| format!(r#"<c r="{c}{r}" t="inlineStr"><is><t>{c}{r}v</t></is></c>"#)).collect();
                format!("<row>{cells}</row>")
            })
            .collect();
        let (front, numbers) = (data(&[&[("A1", "front")]]), format!("<sheetData>{rows}</sheetData>"));
        let names = r#"<definedNames><definedName name="Prices" localSheetId="1">Data!$B$2:$C$3</definedName></definedNames>"#;
        let book = xlsx(&[("Front", front.as_str()), ("Data", numbers.as_str())], names, "");
        let whole = crate::import_with("b.xlsx", &book, &with(|o| o.sheet = Some("Data".into()))).unwrap();
        let named = crate::import_with("b.xlsx", &book, &with(|o| o.range = Some("Prices".into()))).unwrap();
        let (w, n) = (table(&whole), table(&named));
        assert_eq!(text(n, 0, 0), "B2v", "the named range's top left cell, on the sheet it names");
        assert!(n.nrows() < w.nrows() && n.ncols() < w.ncols(), "{}x{} inside {}x{}", n.nrows(), n.ncols(), w.nrows(), w.ncols());
    }

    /// A hidden range name isn't listed, so it never stands in for the listed name it shares: a
    /// workbook-wide name picked on a sheet that keeps a hidden one of the same name places its own
    /// cells.
    #[test]
    fn a_hidden_range_name_does_not_shadow_a_listed_one() {
        let body = data(&[&[("A1", "global"), ("B1", "hidden")]]);
        let names = r#"<definedNames><definedName name="Report">S!$A$1</definedName><definedName name="Report" localSheetId="0" hidden="1">S!$B$1</definedName></definedNames>"#;
        let book = xlsx(&[("S", body.as_str())], names, "");
        let listed = crate::sheets("b.xlsx", &book).unwrap().names;
        assert!(listed.iter().all(|n| n.sheet.is_none()), "only the workbook-wide name is listed");
        let placed = crate::import_with("b.xlsx", &book, &with(|o| o.range = Some("Report".into()))).unwrap();
        assert_eq!(text(table(&placed), 0, 0), "global", "the listed name's cell");
    }

    #[test]
    fn hidden_rows_left_out_shrink_merges_across_them() {
        let body = r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>merged</t></is></c><c r="B1" t="inlineStr"><is><t>1</t></is></c></row><row r="2" hidden="1"><c r="B2" t="inlineStr"><is><t>2</t></is></c></row><row r="3"><c r="B3" t="inlineStr"><is><t>3</t></is></c></row><row r="4"><c r="B4" t="inlineStr"><is><t>4</t></is></c></row></sheetData><mergeCells count="1"><mergeCell ref="A1:A3"/></mergeCells>"#;
        let book = xlsx(&[("S", body)], "", "");
        let all = crate::import_with("b.xlsx", &book, &with(|o| o.hidden = true)).unwrap();
        let shown = crate::import_with("b.xlsx", &book, &with(|o| o.hidden = false)).unwrap();
        let (a, s) = (table(&all), table(&shown));
        assert!(s.nrows() < a.nrows(), "the hidden row is left out: {} vs {}", s.nrows(), a.nrows());
        assert!(s.cell(0, 0).unwrap().row_span < a.cell(0, 0).unwrap().row_span, "the merge shrinks with it");
        assert!(s.cell(0, 0).unwrap().row_span > 1, "and is still a merge");
        s.check().unwrap();
        a.check().unwrap();
    }

    #[test]
    fn decimals_round_only_longer_fractions() {
        // D1 is a number in the Text format (built-in 49, `@`).
        let body = r#"<sheetData><row r="1"><c r="A1"><v>3.14159</v></c><c r="B1"><v>2.5</v></c><c r="C1" t="inlineStr"><is><t>1.23456</t></is></c><c r="D1" s="1"><v>42</v></c></row></sheetData>"#;
        let book = xlsx(&[("S", body)], "", r#"<cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="49" applyNumberFormat="1"/></cellXfs>"#);
        let imp = crate::import_with("b.xlsx", &book, &with(|o| o.decimals = Some(2))).unwrap();
        let t = table(&imp);
        assert!(text(t, 0, 0).len() < "3.14159".len(), "a long fraction is shortened: {}", text(t, 0, 0));
        assert_eq!(text(t, 0, 1), "2.5", "a short one is left alone");
        assert_eq!(text(t, 0, 2), "1.23456", "text is never rounded");
        assert_eq!(text(t, 0, 3), "42", "a number in the Text format keeps its value");
    }

    #[test]
    fn formatted_import_carries_fills_and_bold_and_unformatted_does_not() {
        let styles = r#"<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFF0000"/></patternFill></fill></fills><borders count="1"><border/></borders><cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/><xf numFmtId="0" fontId="0" fillId="2" borderId="0" applyFill="1"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" applyFont="1"/></cellXfs>"#;
        let body = r#"<sheetData><row r="1"><c r="A1" s="1" t="inlineStr"><is><t>filled</t></is></c><c r="B1" s="2" t="inlineStr"><is><t>bold</t></is></c></row></sheetData>"#;
        let book = xlsx(&[("S", body)], "", styles);
        let bold = |t: &Table| t.cell(0, 1).unwrap().text.chars.iter().any(|r| r.format.over.font_style.as_deref() == Some("Bold"));
        let formatted = crate::import_with("b.xlsx", &book, &with(|o| o.table = SheetTable::Formatted)).unwrap();
        let t = table(&formatted);
        assert!(t.cell(0, 0).unwrap().has_fill() && !formatted.colors.is_empty(), "the filled cell is filled");
        assert!(bold(t), "the bold cell has a bold run");
        let plain = crate::import_with("b.xlsx", &book, &with(|o| o.table = SheetTable::Unformatted)).unwrap();
        let t = table(&plain);
        assert!(!t.cell(0, 0).unwrap().has_fill() && plain.colors.is_empty());
        assert!(!bold(t));
    }

    /// A formatted table strokes only the edges the worksheet borders; an unformatted one keeps
    /// the table's default strokes.
    #[test]
    fn a_formatted_import_strokes_only_the_worksheet_s_borders() {
        let styles = r#"<borders count="2"><border/><border><left/><right/><top/><bottom style="thin"><color rgb="FF000000"/></bottom><diagonal/></border></borders><cellXfs count="2"><xf numFmtId="0" borderId="0"/><xf numFmtId="0" borderId="1" applyBorder="1"/></cellXfs>"#;
        let body = r#"<sheetData><row r="1"><c r="A1" s="1" t="inlineStr"><is><t>ruled</t></is></c><c r="B1" t="inlineStr"><is><t>plain</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>below</t></is></c></row></sheetData>"#;
        let book = xlsx(&[("S", body)], "", styles);
        let visible = |t: &Table, r: usize, c: usize, edge: usize| t.cell(r, c).unwrap().strokes[edge].is_visible();
        let formatted = crate::import_with("b.xlsx", &book, &with(|o| o.table = SheetTable::Formatted)).unwrap();
        let t = table(&formatted);
        assert!(visible(t, 0, 0, 2), "the bordered edge is stroked");
        assert!((0..4).all(|e| !visible(t, 0, 1, e)), "a cell without borders has no strokes");
        assert!((0..4).all(|e| t.cell(0, 1).unwrap().border_overrides[e]), "not even the table's perimeter border");
        assert!(!visible(t, 0, 0, 0), "nor does the bordered cell's unbordered edge");
        let plain = crate::import_with("b.xlsx", &book, &with(|o| o.table = SheetTable::Unformatted)).unwrap();
        assert!(visible(table(&plain), 0, 1, 0), "an unformatted table keeps its default strokes");
    }

    /// A range of cells that hold only a fill is a table when placed formatted, and empty when
    /// the fills aren't placed.
    #[test]
    fn a_range_of_filled_cells_without_text_is_placed_formatted() {
        let styles = r#"<fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFF0000"/></patternFill></fill></fills><cellXfs count="2"><xf numFmtId="0" fillId="0"/><xf numFmtId="0" fillId="2" applyFill="1"/></cellXfs>"#;
        let body = r#"<sheetData><row r="1"><c r="A1" s="1"/><c r="B1" s="1"/></row></sheetData>"#;
        let book = xlsx(&[("S", body)], "", styles);
        let empty = |imp: &Imported| imp.warnings.iter().any(|w| w.contains("empty"));
        let place = |table| {
            crate::import_with(
                "b.xlsx",
                &book,
                &with(|o| {
                    o.table = table;
                    o.range = Some("A1:B1".into());
                }),
            )
            .unwrap()
        };
        let formatted = place(SheetTable::Formatted);
        assert!(!empty(&formatted), "{:?}", formatted.warnings);
        let t = table(&formatted);
        assert!(t.ncols() > 1 && t.cell(0, 0).unwrap().has_fill(), "the filled range is a filled table");
        let plain = place(SheetTable::Unformatted);
        assert!(empty(&plain), "without its fills the range is empty: {:?}", plain.warnings);
    }

    /// A whole-column or whole-row range ends with the sheet's content, not at the sheet's last
    /// row or column.
    #[test]
    fn a_whole_column_or_row_range_ends_with_the_content() {
        let body = r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>a</t></is></c><c r="B1" t="inlineStr"><is><t>b</t></is></c></row><row r="3"><c r="B3" t="inlineStr"><is><t>c</t></is></c></row></sheetData>"#;
        let book = xlsx(&[("S", body)], "", "");
        let place = |range: &str| crate::import_with("b.xlsx", &book, &with(|o| o.range = Some(range.into()))).unwrap();
        for range in ["A:C", "B:B", "1:3", "1:1"] {
            let imp = place(range);
            assert!(!imp.warnings.iter().any(|w| w.contains("only the first")), "{range}: {:?}", imp.warnings);
            let t = table(&imp);
            assert!(t.nrows() <= 3 && t.ncols() <= 3, "{range} is cut to the content: {}x{}", t.nrows(), t.ncols());
        }
        assert!(table(&place("A:C")).nrows() > table(&place("1:1")).nrows(), "the columns keep every filled row");
    }

    /// A range that starts inside a merge shows the merged cell's text, whose top left cell lies
    /// outside the range: in the part of the merge it keeps, or in the one cell left of it.
    #[test]
    fn a_range_inside_a_merge_shows_the_merged_text() {
        let body = r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Heading</t></is></c><c r="D1" t="inlineStr"><is><t>after</t></is></c></row></sheetData><mergeCells count="1"><mergeCell ref="A1:C1"/></mergeCells>"#;
        let book = xlsx(&[("S", body)], "", "");
        let part = crate::import_with("b.xlsx", &book, &with(|o| o.range = Some("B1:D1".into()))).unwrap();
        let t = table(&part);
        assert_eq!(text(t, 0, 0), "Heading", "the merge's text, in what's left of it");
        assert!(t.cell(0, 0).unwrap().col_span > 1, "and still a merge");
        assert_eq!(text(t, 0, t.ncols() - 1), "after");
        let one = crate::import_with("b.xlsx", &book, &with(|o| o.range = Some("C1".into()))).unwrap();
        let t = table(&one);
        assert_eq!(text(t, 0, 0), "Heading", "the one cell left of the merge shows its text");
        assert_eq!(t.cell(0, 0).unwrap().col_span, 1);
    }

    /// Hostile ranges and range names: each fails with an error or stays within the cell cap.
    #[test]
    fn junk_ranges_fail_or_stay_within_the_cell_cap() {
        let names = r#"<definedNames><definedName name="Total">SUM(A1:A3)</definedName><definedName name="Two">S!$A$1,S!$B$2</definedName><definedName name="Away">[1]S!$A$1</definedName><definedName name="Gone">#REF!</definedName></definedNames>"#;
        let x = data(&[&[("A1", "x")]]);
        let book = xlsx(&[("S", x.as_str())], names, "");
        // The whole sheet ends with its content; one row and column short of it stays that size.
        for range in ["A1:XFD1048576", "A1:XFC1048575"] {
            let huge = crate::import_with("b.xlsx", &book, &with(|o| o.range = Some(range.into()))).unwrap();
            let t = table(&huge);
            assert!(t.nrows() * t.ncols() <= MAX_CELLS, "{range}: {}x{}", t.nrows(), t.ncols());
        }
        let huge = crate::import_with("b.xlsx", &book, &with(|o| o.range = Some("A1:XFC1048575".into()))).unwrap();
        assert!(huge.warnings.iter().any(|w| w.contains("only the first")), "{:?}", huge.warnings);
        for junk in ["Total", "A1:", "Two", "Away", "Gone", ":", "$$", "A0", "XFE1", "1:0", "Nowhere"] {
            let placed = crate::import_with("b.xlsx", &book, &with(|o| o.range = Some(junk.into())));
            assert!(placed.is_err(), "{junk} is not a cell range");
        }
    }
}
