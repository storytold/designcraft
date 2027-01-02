//! Excel workbooks (`.xlsx`, and `.xlsm`, whose macro part is never opened) → a story: the
//! worksheet and cells the Spreadsheet Import Options choose, values as the spreadsheet shows them,
//! with the cells' looks and pictures when asked. Data merge uses [`records`], which keeps the empty
//! cells of its rows and can name a sheet.

use std::collections::{BTreeMap, HashMap};

use craft_drawingml::color::Rgba;
use craft_drawingml::theme::Theme;
use craft_xlsx::CellRef;

use crate::sheet::{self, CellLook, ColSpan, GridCell, Kind, NameRef, Picture, SheetData, SheetRef};
use crate::{ImportError, Imported, RangeName, SheetImport, SheetInfo, SheetTable, SheetsInfo};

pub(crate) fn display(value: craft_xlsx::Value) -> String {
    match value {
        craft_xlsx::Value::Empty => String::new(),
        craft_xlsx::Value::Number(n) => general(n),
        craft_xlsx::Value::Text(s) => s.to_string(),
        craft_xlsx::Value::Bool(b) => if b { "TRUE" } else { "FALSE" }.into(),
        craft_xlsx::Value::Error(e) => e.to_string(),
    }
}

/// The cells of a worksheet with their shown text, for [`records`]: the one named `wanted`, or the
/// first. A blank cell is kept, and counted against `max_cells`, only while its row can still be the
/// header row (no cell of an earlier row read yet): formulas filled down a whole column leave a
/// million blank cells that say nothing about a record.
fn sheet_cells(
    bytes: &[u8],
    wanted: Option<&str>,
    max_cells: usize,
    max_text_bytes: usize,
) -> Result<(Vec<(usize, usize, String)>, bool, Vec<String>), ImportError> {
    let mut package = craft_xlsx::Package::open(bytes, &craft_xlsx::Limits::default()).map_err(|e| ImportError::Corrupt(e.to_string()))?;
    let workbook = package.workbook().map_err(|e| ImportError::Corrupt(e.to_string()))?;
    let mut worksheets = workbook.sheets.iter().filter(|sheet| is_worksheet(sheet));
    let entry = match wanted {
        Some(name) => worksheets.find(|sheet| sheet.name == name),
        None => worksheets.next(),
    }
    .ok_or_else(|| ImportError::Corrupt(wanted.map_or("the workbook has no sheets".into(), |name| format!("no worksheet \"{name}\""))))?;
    let date_1904 = workbook.date_1904;
    let strings = package.shared_strings().map_err(|e| ImportError::Corrupt(e.to_string()))?;
    let mut cells = Vec::new();
    let mut text_bytes = 0usize;
    let mut cut = false;
    let mut first_row = usize::MAX;
    let result = package.sheet(entry, |row| {
        for cell in row.cells {
            let (r, c) = (cell.at.row as usize, cell.at.col as usize);
            first_row = first_row.min(r);
            let value = match cell.value {
                // A value that doesn't read as its type says (`inf`, `n/a` in a number cell) is
                // shown as written, as the importer did before the shared reader.
                craft_xlsx::CellValue::Invalid(raw) => raw,
                value => display(value.resolve(&strings, date_1904)),
            };
            if value.is_empty() && r > first_row {
                continue;
            }
            text_bytes = text_bytes.saturating_add(value.len());
            if cells.len() >= max_cells || text_bytes > max_text_bytes {
                cut = true;
                return Err(craft_xlsx::Error::TooLarge("worksheet text or cell limit reached".into()));
            }
            cells.push((r, c, value));
        }
        Ok(())
    });
    if let Err(error) = result
        && !cut
    {
        return Err(ImportError::Corrupt(error.to_string()));
    }
    let warnings = package.warnings().to_vec();
    Ok((cells, cut, warnings))
}

pub(crate) fn general(f: f64) -> String {
    let r = format!("{f:.14e}").parse::<f64>().unwrap_or(f);
    let a = r.abs();
    if r == 0.0 {
        "0".into()
    } else if (1e-9..1e15).contains(&a) {
        r.to_string()
    } else {
        let s = format!("{r:E}");
        match s.split_once('E') {
            Some((m, e)) if !e.starts_with('-') => format!("{m}E+{e}"),
            _ => s,
        }
    }
}

#[cfg(test)]
fn cell_ref(reference: &str) -> Option<(usize, usize)> {
    craft_xlsx::CellRef::parse(reference).map(|cell| (cell.row as usize, cell.col as usize))
}

fn header_span(cells: &[(usize, usize, String)], header_row: usize) -> Option<(usize, usize)> {
    cells.iter().filter(|(r, _, _)| *r == header_row).fold(None, |span, (_, c, _)| match span {
        None => Some((*c, *c)),
        Some((lo, hi)) => Some((lo.min(*c), hi.max(*c))),
    })
}

fn place_row(cols: &[(usize, String)], min_c: usize, width: usize) -> (Vec<String>, Vec<String>) {
    let mut row = vec![String::new(); width];
    let mut extra = Vec::new();
    for (c, value) in cols {
        match c.checked_sub(min_c).filter(|at| *at < width) {
            Some(at) => row[at] = value.clone(),
            None if !value.is_empty() => extra.push(value.clone()),
            None => {}
        }
    }
    (row, extra)
}

/// One worksheet as a grid of cached cell text, empty cells kept, for data merge.
/// The first used row is the header. Later rows that are entirely empty are left out.
/// Cells past the header are kept so the caller can warn. Over 200 columns or 100,000
/// data rows is an error and the grid is not built.
/// What [`records`] reads of a sheet at most: the text of its cells and their number (the data
/// merge limits, rows × columns, with room for cells outside the table).
const MAX_RECORD_TEXT_BYTES: usize = 256 << 20;
const MAX_RECORD_CELLS: usize = 2 * crate::DATA_MERGE_MAX_ROWS * crate::DATA_MERGE_MAX_COLS;

pub fn records(bytes: &[u8], sheet: Option<&str>) -> Result<Vec<Vec<String>>, ImportError> {
    records_within(bytes, sheet, MAX_RECORD_CELLS)
}

/// [`records`] of at most `max_cells` cells.
fn records_within(bytes: &[u8], sheet: Option<&str>, max_cells: usize) -> Result<Vec<Vec<String>>, ImportError> {
    let (cells, cut, _) = sheet_cells(bytes, sheet, max_cells, MAX_RECORD_TEXT_BYTES)?;
    if cut {
        return Err(ImportError::Corrupt(format!(
            "the sheet holds more than {} MB of text or {max_cells} cells; the limit for a data source",
            MAX_RECORD_TEXT_BYTES >> 20
        )));
    }
    if cells.is_empty() {
        return Err(ImportError::Corrupt("the worksheet is empty".into()));
    }
    let header_row = cells.iter().map(|cell| cell.0).min().unwrap_or(0);
    let Some((min_c, max_c)) = header_span(&cells, header_row) else {
        return Err(ImportError::Corrupt("the worksheet has no header".into()));
    };
    let width = max_c.saturating_sub(min_c).saturating_add(1);
    if width > crate::DATA_MERGE_MAX_COLS {
        return Err(ImportError::Corrupt(format!("the sheet has {width} columns; the limit is {}", crate::DATA_MERGE_MAX_COLS)));
    }
    let mut by_row: BTreeMap<usize, Vec<(usize, String)>> = BTreeMap::new();
    for (r, c, v) in cells {
        by_row.entry(r).or_default().push((c, v));
    }
    let data_rows = by_row.iter().filter(|(r, cols)| **r != header_row && cols.iter().any(|(_, v)| !v.is_empty())).count();
    if data_rows > crate::DATA_MERGE_MAX_ROWS {
        return Err(ImportError::Corrupt(format!("the sheet has {data_rows} data rows; the limit is {}", crate::DATA_MERGE_MAX_ROWS)));
    }
    let mut out = Vec::with_capacity(data_rows.saturating_add(1));
    for (r, cols) in &by_row {
        let (mut row, extra) = place_row(cols, min_c, width);
        if *r != header_row && row.iter().all(String::is_empty) && extra.is_empty() {
            continue;
        }
        row.extend(extra);
        out.push(row);
    }
    Ok(out)
}

pub(crate) const MAX_PLACE_TEXT_BYTES: usize = 64 << 20;
pub(crate) const MAX_PLACE_CELLS: usize = 400_000;

fn corrupt(e: impl std::fmt::Display) -> ImportError {
    ImportError::Corrupt(e.to_string())
}

fn open(bytes: &[u8]) -> Result<craft_xlsx::Package<'_>, ImportError> {
    craft_xlsx::Package::open(bytes, &craft_xlsx::Limits::default()).map_err(corrupt)
}

/// Chart, dialog and macro sheets are not worksheets; a relationship type a lax writer got wrong
/// still reads as one.
fn is_worksheet(entry: &craft_xlsx::SheetEntry) -> bool {
    !matches!(entry.kind, craft_xlsx::SheetKind::Chartsheet | craft_xlsx::SheetKind::Dialogsheet | craft_xlsx::SheetKind::Macrosheet)
}

/// File › Place of a workbook: the worksheet and cells `opts` choose.
pub(crate) fn import_with(bytes: &[u8], opts: &SheetImport) -> Result<Imported, ImportError> {
    import_within(bytes, opts, Caps::PLACE)
}

/// The cell caps of a place read.
#[derive(Clone, Copy)]
struct Caps {
    /// Cells placed.
    cells: usize,
    /// Cells kept outside the range while the read waits for the merges.
    outside: usize,
}

impl Caps {
    const PLACE: Caps = Caps { cells: MAX_PLACE_CELLS, outside: MAX_PLACE_CELLS };
}

/// [`import_with`] under `caps`.
fn import_within(bytes: &[u8], opts: &SheetImport, caps: Caps) -> Result<Imported, ImportError> {
    let mut package = open(bytes)?;
    let workbook = package.workbook().map_err(corrupt)?;
    let sheets: Vec<SheetRef> = workbook.sheets.iter().map(|s| SheetRef { name: &s.name, worksheet: is_worksheet(s) }).collect();
    // Hidden names are not listed for picking, so none stands in for a listed one.
    let names: Vec<NameRef> = workbook
        .defined_names
        .iter()
        .filter(|n| !n.hidden)
        .map(|n| NameRef { name: &n.name, scope: n.local_sheet_id.map(|i| i as usize), formula: &n.formula })
        .collect();
    let (at, window) = sheet::resolve(opts, &sheets, &names)?;
    let entry = workbook.sheets.get(at).ok_or_else(|| ImportError::Corrupt("the workbook has no sheets".into()))?;
    let data = read_sheet(&mut package, entry, workbook.date_1904, opts, window, caps)?;
    Ok(sheet::build(data, opts, window))
}

#[cfg(test)]
pub fn import(bytes: &[u8]) -> Result<Imported, ImportError> {
    import_with(bytes, &SheetImport::default())
}

/// Adds `len` bytes of pictures to `total` when they fit the reader's picture limits.
fn fits(total: &mut usize, len: usize) -> bool {
    let ok = len <= craft_xlsx::MAX_PICTURE && total.saturating_add(len) <= craft_xlsx::MAX_PICTURES_TOTAL;
    if ok {
        *total += len;
    }
    ok
}

fn sniff_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else {
        "application/octet-stream"
    }
}

/// The cells, looks, sizes, hidden rows and columns, merges and pictures of one worksheet, under
/// the place caps; with a `window`, only its cells, so the caps count the range alone, and the
/// top left cells outside it of the merges that reach into it. At most `caps.outside` cells
/// outside the window wait for the merges; the origins a full list missed are read again.
fn read_sheet(
    package: &mut craft_xlsx::Package,
    entry: &craft_xlsx::SheetEntry,
    date_1904: bool,
    opts: &SheetImport,
    window: Option<craft_xlsx::Range>,
    caps: Caps,
) -> Result<SheetData, ImportError> {
    let strings = package.shared_strings().map_err(corrupt)?;
    let styles = package.styles().map_err(corrupt)?;
    let formatted = opts.table.formatted();
    let theme = if formatted { package.theme().ok().flatten() } else { None };
    let want_pictures = opts.pictures && opts.table != SheetTable::TabbedText;
    let cell_pictures = if want_pictures { package.cell_pictures().map_err(corrupt)? } else { Vec::new() };
    let default_font = styles.as_ref().and_then(|s| s.fonts.first()).and_then(|f| f.name.clone());
    let mut data = SheetData { formatting: true, ..SheetData::default() };
    let mut look_of: HashMap<u32, Option<usize>> = HashMap::new();
    let mut other_family = false;
    let mut text_bytes = 0usize;
    let mut picture_bytes = 0usize;
    let mut unusable = 0usize;
    let mut cut = false;
    // The merges come after the cells: cells above and left of the window that could be a merge's
    // top left cell wait here (text, kind, style), under caps of their own, until they are known.
    let mut outside: Vec<(CellRef, String, Kind, u32)> = Vec::new();
    let mut outside_bytes = 0usize;
    let mut outside_full = false;
    let picture_at =
        |cell: &craft_xlsx::Cell| cell.value_metadata.and_then(|vm| cell_pictures.get((vm as usize).checked_sub(1)?)).and_then(Option::as_ref);
    // What a cell shows: its value in the General form. A picture in a cell keeps an error value
    // for older readers; the picture is the content.
    let shown = |value: craft_xlsx::CellValue, style: u32, has_picture: bool| -> (String, Kind) {
        let value = match value {
            // A value that doesn't read as its type says (`inf`, `n/a` in a number cell) is
            // shown as written.
            craft_xlsx::CellValue::Invalid(raw) => craft_xlsx::Value::Text(raw.into()),
            value => value.resolve(&strings, date_1904),
        };
        let (text, kind) = match value {
            _ if has_picture => (String::new(), Kind::Empty),
            craft_xlsx::Value::Empty => (String::new(), Kind::Empty),
            craft_xlsx::Value::Number(n) => {
                let code = styles.as_ref().and_then(|s| s.cell_number_format(style));
                (crate::numfmt::shown(code, n, date_1904, opts.decimals), Kind::Number)
            }
            craft_xlsx::Value::Text(t) => (t.to_string(), Kind::Text),
            craft_xlsx::Value::Bool(b) => (if b { "TRUE" } else { "FALSE" }.to_string(), Kind::Bool),
            craft_xlsx::Value::Error(e) => (e.to_string(), Kind::Error),
        };
        let kind = if text.is_empty() { Kind::Empty } else { kind };
        (text, kind)
    };
    let result = package.sheet(entry, |row| {
        if row.hidden || row.height.is_some() {
            data.rows.insert(row.index, (row.hidden, row.height));
        }
        for cell in row.cells {
            let inside = window.is_none_or(|w| w.contains(cell.at));
            if !inside && !window.is_some_and(|w| cell.at.row <= w.last.row && cell.at.col <= w.last.col) {
                continue;
            }
            let in_cell = picture_at(&cell);
            let has_picture = in_cell.is_some();
            if let Some(p) = in_cell.filter(|_| inside) {
                match p.image_type() {
                    Some((mime, _)) if fits(&mut picture_bytes, p.image.len()) => {
                        data.pictures.push(Picture { at: cell.at, mime: mime.into(), bytes: p.image.clone() });
                    }
                    _ => unusable += 1,
                }
            }
            let (text, kind) = shown(cell.value, cell.style, has_picture);
            if !inside {
                if kind != Kind::Empty || formatted {
                    let fits = outside.len() < caps.outside && outside_bytes.saturating_add(text.len()) <= MAX_PLACE_TEXT_BYTES;
                    if fits {
                        outside_bytes += text.len();
                        outside.push((cell.at, text, kind, cell.style));
                    }
                    outside_full |= !fits;
                }
                continue;
            }
            let look = match (&styles, formatted) {
                (Some(st), true) => *look_of.entry(cell.style).or_insert_with(|| {
                    let (look, family) = look_from(st, cell.style, theme.as_ref(), default_font.as_deref());
                    other_family |= family;
                    data.add_look(look)
                }),
                _ => None,
            };
            if kind == Kind::Empty && !look.and_then(|l| data.looks.get(l)).is_some_and(CellLook::paints) {
                continue;
            }
            text_bytes = text_bytes.saturating_add(text.len());
            if data.cells.len() >= caps.cells || text_bytes > MAX_PLACE_TEXT_BYTES {
                cut = true;
                return Err(craft_xlsx::Error::TooLarge("worksheet text or cell limit reached".into()));
            }
            data.cells.push((cell.at, GridCell { text, kind, look }));
        }
        Ok(())
    });
    let part = match result {
        Ok(part) => Some(part),
        // Hidden columns are known from a finished read only.
        Err(_) if cut && !opts.hidden => {
            return Err(ImportError::TooLarge(
                "the worksheet is too large to leave out hidden columns: include them or choose a smaller range".into(),
            ));
        }
        Err(_) if cut => None,
        Err(error) => return Err(corrupt(error)),
    };
    data.cut = cut;
    if let Some(part) = part {
        if want_pictures {
            unusable += floating_pictures(package, &part, &mut data, &mut picture_bytes)?;
        }
        data.merges = part.merges;
        let mut origins = sheet::outside_origins(window, &data.merges);
        let mut kept: Vec<_> = outside.into_iter().filter(|(at, ..)| origins.contains(at)).collect();
        if outside_full {
            // The list was full before the merges were known: the origins it missed are read
            // again, so a merged cell never loses its text to the cap.
            for (at, ..) in &kept {
                origins.remove(at);
            }
            if !origins.is_empty() {
                // The second read keeps to the place caps too: the cells it adds are cut below
                // anyway, and a file can repeat one long string in every origin.
                let mut bytes = kept.iter().fold(text_bytes, |n, (_, text, ..)| n.saturating_add(text.len()));
                let mut full = false;
                let reread = package.sheet(entry, |row| {
                    for cell in row.cells.into_iter().filter(|c| origins.contains(&c.at)) {
                        let has_picture = picture_at(&cell).is_some();
                        let (text, kind) = shown(cell.value, cell.style, has_picture);
                        if kind != Kind::Empty || formatted {
                            bytes = bytes.saturating_add(text.len());
                            if data.cells.len() + kept.len() >= caps.cells || bytes > MAX_PLACE_TEXT_BYTES {
                                full = true;
                                return Err(craft_xlsx::Error::TooLarge("worksheet text or cell limit reached".into()));
                            }
                            kept.push((cell.at, text, kind, cell.style));
                        }
                    }
                    Ok(())
                });
                match reread {
                    Err(_) if full => data.cut = true,
                    other => {
                        other.map_err(corrupt)?;
                    }
                }
            }
        }
        for (at, text, kind, style) in kept {
            let look = match (&styles, formatted) {
                (Some(st), true) => *look_of.entry(style).or_insert_with(|| {
                    let (look, family) = look_from(st, style, theme.as_ref(), default_font.as_deref());
                    other_family |= family;
                    data.add_look(look)
                }),
                _ => None,
            };
            if kind != Kind::Empty || look.and_then(|l| data.looks.get(l)).is_some_and(CellLook::paints) {
                // The origins count against the place caps like the cells inside the range.
                text_bytes = text_bytes.saturating_add(text.len());
                if data.cells.len() >= caps.cells || text_bytes > MAX_PLACE_TEXT_BYTES {
                    data.cut = true;
                    break;
                }
                data.cells.push((at, GridCell { text, kind, look }));
            }
        }
        data.cols = part.columns.iter().map(|c| ColSpan { first: c.first, last: c.last, hidden: c.hidden, width: c.width }).collect();
        data.default_width = part.features.format.and_then(|f| f.default_col_width);
    }
    data.warnings = sheet_warnings(package, cut, want_pictures, unusable, other_family);
    Ok(data)
}

/// What a sheet read says: the package's warnings, and what the read left out. `cut`: the place
/// caps stopped the read, so the sheet part's metadata (and with `pictures`, its drawing), which
/// come with a finished read only, were not read.
fn sheet_warnings(package: &craft_xlsx::Package, cut: bool, pictures: bool, unusable: usize, other_family: bool) -> Vec<String> {
    // A workbook without a styles part shows its cells in General form; nothing is lost.
    let mut warnings: Vec<String> = package.warnings().iter().filter(|w| *w != "no styles part").cloned().collect();
    if cut && pictures {
        warnings.push("hidden columns, merges, column widths and floating pictures past the read limit were not read".into());
    } else if cut {
        warnings.push("hidden columns, merges and column widths past the read limit were not read".into());
    }
    if unusable > 0 {
        warnings.push(format!("{unusable} pictures were not placed: too large or in an unsupported format"));
    }
    if other_family {
        warnings.push("font families from the spreadsheet were not applied".into());
    }
    warnings
}

/// The pictures of the sheet's drawing, each on the cell of its top left corner. Returns how many
/// were too large to read.
fn floating_pictures(
    package: &mut craft_xlsx::Package,
    part: &craft_xlsx::SheetPart,
    data: &mut SheetData,
    total: &mut usize,
) -> Result<usize, ImportError> {
    let Some((_, drawing, rels)) = package.drawing(part).map_err(corrupt)? else { return Ok(0) };
    let mut too_big = 0;
    for anchor in drawing.anchors() {
        if anchor.kind() != craft_xlsx::ObjectKind::Picture {
            continue;
        }
        let at = match &anchor.placement {
            craft_xlsx::Placement::TwoCell { from, .. } | craft_xlsx::Placement::OneCell { from, .. } => CellRef::new(from.row, from.col),
            craft_xlsx::Placement::Absolute { .. } => {
                data.loose_pictures += 1;
                continue;
            }
        };
        let Some(target) = anchor.picture_rel().and_then(|id| rels.by_id(id)).filter(|r| !r.external).map(|r| r.target.clone()) else {
            data.loose_pictures += 1;
            continue;
        };
        // Read no further than one picture may be: a larger one is counted, not inflated.
        let bytes = match package.opc().read_optional_limited(&target, craft_xlsx::MAX_PICTURE as u64) {
            Ok(Some(bytes)) => bytes,
            Err(craft_opc::Error::PartTooLarge { .. } | craft_opc::Error::PackageTooLarge { .. }) => {
                too_big += 1;
                continue;
            }
            Ok(None) | Err(_) => {
                data.loose_pictures += 1;
                continue;
            }
        };
        if !fits(total, bytes.len()) {
            too_big += 1;
            continue;
        }
        data.pictures.push(Picture { at, mime: sniff_mime(&bytes).into(), bytes });
    }
    Ok(too_big)
}

/// A cell format as a [`CellLook`], and whether its font names a family other than the
/// workbook's default.
fn look_from(styles: &craft_xlsx::Styles, xf: u32, theme: Option<&Theme>, default_font: Option<&str>) -> (CellLook, bool) {
    let mut look = CellLook::default();
    let Some(xf) = styles.cell_xfs.get(xf as usize) else { return (look, false) };
    let palette = styles.palette();
    let rgb = |c: &craft_xlsx::Color| color_rgb(c, palette, theme);
    let mut other_family = false;
    if let Some(f) = styles.fonts.get(xf.font_id as usize) {
        look.bold = f.bold.unwrap_or(false);
        look.italic = f.italic.unwrap_or(false);
        look.strike = f.strike.unwrap_or(false);
        look.underline = f.underline.is_some_and(|u| u != craft_xlsx::Underline::None);
        look.size = f.size;
        look.color = f.color.as_ref().and_then(rgb);
        other_family = f.name.is_some() && f.name.as_deref() != default_font;
    }
    look.fill = match styles.fills.get(xf.fill_id as usize) {
        Some(craft_xlsx::Fill::Pattern(p)) if !matches!(p.pattern, None | Some(craft_xlsx::Pattern::None)) => p.fg.as_ref().and_then(rgb),
        _ => None,
    };
    if let Some(a) = &xf.alignment {
        look.h = a.horizontal.unwrap_or_default();
        look.v = a.vertical.unwrap_or_default();
    }
    if let Some(b) = styles.borders.get(xf.border_id as usize) {
        let edge = |e: &Option<craft_xlsx::BorderEdge>| {
            e.as_ref().filter(|e| e.style != craft_xlsx::BorderStyle::None).map(|e| (e.style, e.color.as_ref().and_then(rgb)))
        };
        look.borders = [edge(&b.top), edge(&b.left), edge(&b.bottom), edge(&b.right)];
    }
    (look, other_family)
}

/// A colour's RGB: theme colours from the workbook theme, indexed ones from its palette, with
/// the tint applied.
fn color_rgb(c: &craft_xlsx::Color, palette: &[u32], theme: Option<&Theme>) -> Option<[u8; 3]> {
    let base = match c.source {
        craft_xlsx::ColorSource::Theme(i) => {
            // Theme indexes 0 to 3 are lt1, dk1, lt2, dk2; the scheme lists dk1, lt1, dk2, lt2.
            let slot = match i {
                0 => 1,
                1 => 0,
                2 => 3,
                3 => 2,
                n => n as usize,
            };
            let t = theme?.colors.colors.get(slot)?;
            (u32::from(t.r) << 16) | (u32::from(t.g) << 8) | u32::from(t.b)
        }
        _ => c.rgb(palette)?,
    };
    Some(tinted(base, c.tint))
}

/// Excel's tint: lightness scaled toward black (negative) or white (positive).
fn tinted(rgb: u32, tint: f64) -> [u8; 3] {
    let [_, r, g, b] = rgb.to_be_bytes();
    if tint == 0.0 || !tint.is_finite() {
        return [r, g, b];
    }
    let (h, s, l) = Rgba::rgb(r, g, b).to_hsl();
    let l = if tint < 0.0 { l * (1.0 + tint) } else { l * (1.0 - tint) + tint };
    let c = Rgba::from_hsl(h, s, l, 255);
    [c.r, c.g, c.b]
}

/// The worksheets and range names of a workbook, for the Spreadsheet Import Options.
pub(crate) fn sheets(bytes: &[u8]) -> Result<SheetsInfo, ImportError> {
    let mut package = open(bytes)?;
    let workbook = package.workbook().map_err(corrupt)?;
    let strings = package.shared_strings().map_err(corrupt)?;
    let mut out = SheetsInfo { format: "xlsx", formatting: true, pictures: true, hidden_cells: true, ..SheetsInfo::default() };
    for entry in workbook.sheets.iter().filter(|s| is_worksheet(s)) {
        out.sheets.push(SheetInfo {
            name: entry.name.clone(),
            hidden: !matches!(entry.visibility, craft_xlsx::Visibility::Visible),
            used_range: used_range_of(&mut package, entry, &strings, workbook.date_1904).map(|r| r.a1()),
        });
    }
    for n in workbook.defined_names.iter().filter(|n| !n.hidden && !n.name.starts_with("_xlnm.")) {
        let Some((named, range)) = sheet::parse_ref(&n.formula) else { continue };
        let scope = n.local_sheet_id.and_then(|i| workbook.sheets.get(i as usize)).map(|s| s.name.clone());
        let Some(target) = named.or_else(|| scope.clone()) else { continue };
        if workbook.sheets.iter().any(|s| s.name == target && is_worksheet(s)) {
            out.names.push(RangeName { name: n.name.clone(), sheet: scope, range: sheet::sheet_range(&target, range) });
        }
    }
    Ok(out)
}

/// The used range of a worksheet: its cells' coordinates only, under the place cell cap.
fn used_range_of(
    package: &mut craft_xlsx::Package,
    entry: &craft_xlsx::SheetEntry,
    strings: &[craft_xlsx::StringItem],
    date_1904: bool,
) -> Option<craft_xlsx::Range> {
    let mut cells = Vec::new();
    let result = package.sheet(entry, |row| {
        for cell in row.cells {
            let filled = match cell.value.resolve(strings, date_1904) {
                craft_xlsx::Value::Empty => matches!(cell.value, craft_xlsx::CellValue::Invalid(_)),
                craft_xlsx::Value::Text(t) => !t.is_empty(),
                _ => true,
            };
            if filled {
                if cells.len() >= MAX_PLACE_CELLS {
                    return Err(craft_xlsx::Error::TooLarge("worksheet cell limit reached".into()));
                }
                cells.push(cell.at);
            }
        }
        Ok(())
    });
    let merges = result.map(|part| part.merges).unwrap_or_default();
    sheet::used_range(cells, &merges)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn workbook() -> Vec<u8> {
        workbook_with(
            r#"<worksheet><sheetData><row r="2"><c r="B2" t="s"><v>0</v></c><c r="C2" t="s"><v>1</v></c></row><row r="3"><c r="B3" t="s"><v>2</v></c><c r="C3"><v>3.5</v></c></row><row r="4"><c r="B4" t="inlineStr"><is><t>Cake</t></is></c><c r="C4"><v>12.0</v></c></row></sheetData></worksheet>"#,
        )
    }

    fn workbook_with(sheet: &str) -> Vec<u8> {
        workbook_with_strings(sheet, r#"<sst><si><t>Item</t></si><si><t>Price</t></si><si><r><t>Te</t></r><r><t>a</t></r></si></sst>"#)
    }

    fn workbook_with_strings(sheet: &str, strings: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            for (name, body) in [
                (
                    "xl/workbook.xml",
                    r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Prices" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="x" Target="worksheets/sheet1.xml"/></Relationships>"#,
                ),
                ("xl/sharedStrings.xml", strings),
                ("xl/worksheets/sheet1.xml", sheet),
            ] {
                z.start_file(name, o).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn cell_ref_rejects_signed_or_malformed_rows() {
        assert_eq!(cell_ref("B12"), Some((11, 1)));
        assert_eq!(cell_ref("A+1"), None);
        assert_eq!(cell_ref("A-1"), None);
        assert_eq!(cell_ref("A"), None);
        assert_eq!(cell_ref("A1x"), None);
    }

    /// A `t="s"` cell materialises its own copy of the shared string, so one big string with many
    /// references multiplies: the audit's case is a 1 MB string and 3M cells, terabytes, built
    /// before the grid cap applies (#1584). Collection now carries its own byte budget.
    #[test]
    fn a_shared_string_referenced_many_times_does_not_multiply() {
        // A 64 KB shared string referenced 2,000 times would be 128 MB of cell text; the budget
        // is 64 MB, so collection stops and says so.
        let big = "y".repeat(64 * 1024);
        let cells: String = (1..=2_000).map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#)).collect();
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            for (name, body) in [
                (
                    "xl/workbook.xml",
                    r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Big" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_string(),
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="x" Target="worksheets/sheet1.xml"/></Relationships>"#.to_string(),
                ),
                ("xl/sharedStrings.xml", format!("<sst><si><t>{big}</t></si></sst>")),
                ("xl/worksheets/sheet1.xml", format!("<worksheet><sheetData>{cells}</sheetData></worksheet>")),
            ] {
                z.start_file(name, o).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        let imp = import(&buf.into_inner()).unwrap();
        let table = imp.story.tables.values().next().expect("a table");
        let text: usize = (0..table.nrows())
            .flat_map(|r| (0..table.ncols()).map(move |c| (r, c)))
            .filter_map(|(r, c)| table.cell(r, c).map(|cell| cell.text.text.len()))
            .sum();
        assert!(text <= 64 << 20, "the table holds at most the budget: {text} bytes");
        assert!(imp.warnings.iter().any(|w| w.contains("was not read")), "the report says the sheet was cut: {:?}", imp.warnings);

        // An ordinary workbook is unaffected and reports nothing of the sort.
        let plain = import(&workbook()).unwrap();
        assert!(!plain.warnings.iter().any(|w| w.contains("was not read")), "{:?}", plain.warnings);
    }

    #[test]
    fn first_sheet_used_range_becomes_a_table() {
        let imp = import(&workbook()).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        assert_eq!((t.nrows(), t.ncols()), (3, 2), "the used range B2:C4");
        let cell = |r, c| t.cell(r, c).unwrap().text.text.clone();
        assert_eq!([cell(0, 0), cell(0, 1), cell(1, 0), cell(1, 1), cell(2, 0), cell(2, 1)], ["Item", "Price", "Tea", "3.5", "Cake", "12"]);
        assert_eq!(cell_ref("AA10"), Some((9, 26)));
    }

    /// A cell far away from the others used to allocate the whole used range (billions of cells)
    /// before the cell cap applied; a long column name overflowed the column number.
    #[test]
    fn far_away_cell_references_are_capped() {
        let wb = workbook_with(
            r#"<worksheet><sheetData><row><c r="A1" t="inlineStr"><is><t>a</t></is></c><c r="A999999999" t="inlineStr"><is><t>z</t></is></c><c r="XFDXFDXFDXFDXFDXFD1" t="inlineStr"><is><t>far</t></is></c></row></sheetData></worksheet>"#,
        );
        let imp = import(&wb).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        assert!(t.nrows() * t.ncols() <= 100_000);
        assert!(!imp.warnings.is_empty());
        assert_eq!(cell_ref("XFDXFDXFDXFDXFDXFD1"), None);
    }

    /// A merge reaching into the range keeps its text when the cells above it filled the list of
    /// cells kept outside the range before the merges were known.
    #[test]
    fn a_merge_origin_past_a_full_outside_list_keeps_its_text() {
        let above: String = (1..=5).map(|r| format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#)).collect();
        let wb = workbook_with(&format!(
            r#"<worksheet><sheetData>{above}<row r="7"><c r="A7" t="inlineStr"><is><t>Heading</t></is></c></row></sheetData><mergeCells count="1"><mergeCell ref="A7:C7"/></mergeCells></worksheet>"#
        ));
        let opts = SheetImport { range: Some("B7:C7".into()), ..SheetImport::default() };
        let text = |imp: &Imported| imp.story.tables.values().next().expect("a table").plain_text();
        let roomy = import_within(&wb, &opts, Caps::PLACE).unwrap();
        assert!(text(&roomy).contains("Heading"), "the merged cell shows its text: {:?}", text(&roomy));
        let full = import_within(&wb, &opts, Caps { outside: 2, ..Caps::PLACE }).unwrap();
        assert_eq!(text(&full), text(&roomy), "a full list changes nothing");
    }

    /// The merge origins kept from outside the range count against the place caps like the
    /// cells inside it.
    #[test]
    fn merge_origins_outside_the_range_stay_within_the_place_caps() {
        let wb = workbook_with(
            r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Heading</t></is></c><c r="C1" t="inlineStr"><is><t>after</t></is></c></row></sheetData><mergeCells count="1"><mergeCell ref="A1:B1"/></mergeCells></worksheet>"#,
        );
        let opts = SheetImport { range: Some("B1:C1".into()), ..SheetImport::default() };
        let text = |imp: &Imported| imp.story.tables.values().next().expect("a table").plain_text();
        let roomy = import_within(&wb, &opts, Caps::PLACE).unwrap();
        assert!(text(&roomy).contains("Heading") && text(&roomy).contains("after"), "{:?}", text(&roomy));
        let tight = import_within(&wb, &opts, Caps { cells: 1, ..Caps::PLACE }).unwrap();
        assert!(!(text(&tight).contains("Heading") && text(&tight).contains("after")), "one cell fits: {:?}", text(&tight));
        assert!(tight.warnings.iter().any(|w| w.contains("not read")), "and the cut is reported: {:?}", tight.warnings);
    }

    /// Hostile input: tens of thousands of merges reach into the range from cells that all show
    /// one long shared string, past the outside list. The origins it missed are read again only
    /// up to the place caps: each copy of the string costs its full length.
    #[test]
    fn many_long_merge_origins_outside_the_range_are_read_within_the_caps() {
        const ORIGINS: u32 = 40_000;
        let long = "x".repeat(1_000);
        let rows: String = (1..=ORIGINS).map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#)).collect();
        let merges: String = (1..=ORIGINS).map(|r| format!(r#"<mergeCell ref="A{r}:B{r}"/>"#)).collect();
        let wb = workbook_with_strings(
            &format!(r#"<worksheet><sheetData>{rows}</sheetData><mergeCells count="{ORIGINS}">{merges}</mergeCells></worksheet>"#),
            &format!("<sst><si><t>{long}</t></si></sst>"),
        );
        let opts = SheetImport { range: Some("B:B".into()), ..SheetImport::default() };
        let imp = import_within(&wb, &opts, Caps { cells: 2_000, outside: 100 }).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        assert!(t.plain_text().matches(long.as_str()).count() <= 2_000, "the table keeps to the cell cap");
        assert!(imp.warnings.iter().any(|w| w.contains("not read")), "and the cut is reported: {:?}", imp.warnings);
    }

    /// The parts are stored uncompressed, so a test can find a part's bytes in the archive.
    fn sheets(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for (name, body) in parts {
                z.start_file(*name, o).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    const MACRO_PART: &str = "test bytes in the place of a macro project";

    /// A one-sheet workbook with `sheet` inside its `<worksheet>`: an `.xlsx`, or with `macros` the
    /// `.xlsm` of the same cells. [`MACRO_PART`] was written for these tests; it is not a macro project.
    fn one_sheet(sheet: &str, macros: bool) -> Vec<u8> {
        const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
        const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        const SHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
        let (kind, vba_type, vba_rel) = if macros {
            (
                "application/vnd.ms-excel.sheet.macroEnabled.main+xml".to_string(),
                r#"<Override PartName="/xl/vbaProject.bin" ContentType="application/vnd.ms-office.vbaProject"/>"#,
                r#"<Relationship Id="rId2" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/>"#,
            )
        } else {
            (format!("{SHEET}.sheet.main+xml"), "", "")
        };
        let types = format!(
            r#"<Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="{kind}"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{SHEET}.worksheet+xml"/>{vba_type}</Types>"#
        );
        let root = format!(
            r#"<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
        );
        let workbook =
            format!(r#"<workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets><sheet name="People" sheetId="1" r:id="rId1"/></sheets></workbook>"#);
        let rels = format!(
            r#"<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/>{vba_rel}</Relationships>"#
        );
        let sheet = format!(r#"<worksheet xmlns="{MAIN}">{sheet}</worksheet>"#);
        let mut parts = vec![
            ("[Content_Types].xml", types.as_str()),
            ("_rels/.rels", root.as_str()),
            ("xl/workbook.xml", workbook.as_str()),
            ("xl/_rels/workbook.xml.rels", rels.as_str()),
            ("xl/worksheets/sheet1.xml", sheet.as_str()),
        ];
        if macros {
            parts.push(("xl/vbaProject.bin", MACRO_PART));
        }
        sheets(&parts)
    }

    const PEOPLE: &str = r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c><c r="B1" t="inlineStr"><is><t>Qty</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Ada</t></is></c><c r="B2"><v>12.5</v></c></row><row r="3"><c r="A3" t="str"><f>A2</f><v>Ada</v></c><c r="B3" t="b"><v>1</v></c></row></sheetData>"#;

    /// An `.xlsm` is the `.xlsx` package with a macro project beside the sheets: the same cells
    /// give the same table, sheet list and data source grid.
    #[test]
    fn a_macro_enabled_workbook_reads_as_the_xlsx_of_its_cells() {
        let (plain, macros) = (one_sheet(PEOPLE, false), one_sheet(PEOPLE, true));
        let (want, got) = (crate::import("b.xlsx", &plain).unwrap(), crate::import("b.xlsm", &macros).unwrap());
        assert_eq!(want.story.tables.len(), 1, "the workbook is placed as a table");
        assert_eq!(got.story, want.story);
        assert_eq!(got.warnings, want.warnings);
        assert_eq!(crate::sheets("B.XLSM", &macros).unwrap(), crate::sheets("b.xlsx", &plain).unwrap());
        assert!(crate::is_spreadsheet("b.xlsm", &[]), "the name alone tells");
        assert_eq!(records(&macros, None).unwrap(), records(&plain, None).unwrap());
    }

    /// The macro part is never opened: a workbook whose macro part can't be read imports whole.
    #[test]
    fn the_macro_part_of_a_workbook_is_never_opened() {
        let whole = one_sheet(PEOPLE, true);
        let mut damaged = whole.clone();
        let at = damaged.windows(MACRO_PART.len()).position(|w| w == MACRO_PART.as_bytes()).expect("the part is stored as written");
        damaged[at] ^= 1;
        let macro_part = |bytes: &[u8]| open(bytes).unwrap().opc().read("xl/vbaProject.bin").map(|part| part.is_some());
        assert_eq!(macro_part(&whole).ok(), Some(true));
        assert!(macro_part(&damaged).is_err(), "reading the damaged part fails");

        assert_eq!(crate::import("b.xlsm", &damaged).unwrap().story, crate::import("b.xlsm", &whole).unwrap().story);
        assert_eq!(crate::sheets("b.xlsm", &damaged).unwrap(), crate::sheets("b.xlsm", &whole).unwrap());
        assert_eq!(records(&damaged, None).unwrap(), records(&whole, None).unwrap());
    }

    /// A workbook whose first sheet is the macro sheet "Steps", then, with `people`, the worksheet
    /// "People" holding [`PEOPLE`].
    fn macro_sheet_first(people: bool) -> Vec<u8> {
        const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
        const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        const WORKSHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
        let (sheet_type, sheet_entry, sheet_rel) = if people {
            (
                format!(r#"<Override PartName="/xl/worksheets/sheet1.xml" ContentType="{WORKSHEET}"/>"#),
                r#"<sheet name="People" sheetId="2" r:id="rId2"/>"#,
                format!(r#"<Relationship Id="rId2" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/>"#),
            )
        } else {
            (String::new(), "", String::new())
        };
        let types = format!(
            r#"<Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.ms-excel.sheet.macroEnabled.main+xml"/><Override PartName="/xl/macrosheets/sheet1.xml" ContentType="application/vnd.ms-excel.macrosheet+xml"/>{sheet_type}</Types>"#
        );
        let root = format!(
            r#"<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
        );
        let workbook = format!(
            r#"<workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets><sheet name="Steps" sheetId="1" r:id="rId1"/>{sheet_entry}</sheets></workbook>"#
        );
        let rels = format!(
            r#"<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="http://schemas.microsoft.com/office/2006/relationships/xlMacrosheet" Target="macrosheets/sheet1.xml"/>{sheet_rel}</Relationships>"#
        );
        let steps = format!(
            r#"<xm:macrosheet xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main" xmlns="{MAIN}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>macro step</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>macro stop</t></is></c></row></sheetData></xm:macrosheet>"#
        );
        let worksheet = format!(r#"<worksheet xmlns="{MAIN}">{PEOPLE}</worksheet>"#);
        let mut parts = vec![
            ("[Content_Types].xml", types.as_str()),
            ("_rels/.rels", root.as_str()),
            ("xl/workbook.xml", workbook.as_str()),
            ("xl/_rels/workbook.xml.rels", rels.as_str()),
            ("xl/macrosheets/sheet1.xml", steps.as_str()),
        ];
        if people {
            parts.push(("xl/worksheets/sheet1.xml", worksheet.as_str()));
        }
        sheets(&parts)
    }

    /// A macro sheet is never a data source, listed first, named or alone: records come from the
    /// worksheet that Place puts on the page, or the workbook is refused.
    #[test]
    fn a_macro_sheet_is_not_read_as_records() {
        let (plain, mixed) = (one_sheet(PEOPLE, false), macro_sheet_first(true));
        assert_eq!(crate::import("b.xlsm", &mixed).unwrap().story, crate::import("b.xlsx", &plain).unwrap().story);
        let want = records(&plain, None).unwrap();
        assert_eq!(records(&mixed, Some("People")).unwrap(), want);
        let first = records(&mixed, None).unwrap();
        assert!(!first.iter().flatten().any(|text| text.contains("macro")), "the macro sheet was read: {first:?}");
        assert_eq!(first, want);
        let named = records(&mixed, Some("Steps")).expect_err("a macro sheet is not a worksheet to name");
        assert!(named.to_string().contains("Steps"), "the error names the sheet: {named}");
        assert!(records(&macro_sheet_first(false), None).is_err(), "a workbook of macro sheets alone has no records");
    }

    /// Formulas filled down whole columns leave blank cells to the last row of the grid: the
    /// sheet still gives its filled rows alone, as records and as a placed table.
    #[test]
    fn blank_cells_to_the_bottom_of_the_grid_add_no_rows() {
        let blank = |r: u32| format!(r#"<row r="{r}"><c r="A{r}" t="str"><f>""</f><v></v></c><c r="DT{r}"/></row>"#);
        let filled = PEOPLE.trim_start_matches("<sheetData>").trim_end_matches("</sheetData>");
        let blanks: String = [4, 5, 900_000, 1_048_571].map(blank).concat();
        let whole_grid = format!(r#"<dimension ref="A1:DT1048571"/><sheetData>{filled}{blanks}</sheetData>"#);
        let (long, short) = (one_sheet(&whole_grid, true), one_sheet(PEOPLE, true));
        assert_eq!(records(&long, None).unwrap(), records(&short, None).unwrap());
        assert_eq!(crate::import("b.xlsm", &long).unwrap().story, crate::import("b.xlsm", &short).unwrap().story);
    }

    /// The data source cell cap counts the cells that say something, not the blank ones.
    #[test]
    fn blank_cells_do_not_count_against_the_record_cap() {
        let filled = PEOPLE.trim_start_matches("<sheetData>").trim_end_matches("</sheetData>");
        let want = records(&one_sheet(PEOPLE, false), None).unwrap();
        let cap = want.iter().flatten().filter(|text| !text.is_empty()).count();
        let blanks: String = (4..4 + 3 * cap).map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="str"><f>""</f><v></v></c></row>"#)).collect();
        let book = one_sheet(&format!("<sheetData>{filled}{blanks}</sheetData>"), false);
        assert_eq!(records_within(&book, None, cap).unwrap(), want, "{} blank cells under a cap of {cap}", 3 * cap);
        assert!(records_within(&book, None, cap - 1).is_err(), "filled cells past the cap are still refused");
    }

    /// Blank cells of the header row stay: they hold their column and give an empty field name,
    /// wherever the file lists the row.
    #[test]
    fn blank_header_cells_keep_their_columns() {
        let header = r#"<row r="2"><c r="A2"/><c r="B2" t="inlineStr"><is><t>Name</t></is></c><c r="C2" t="str"><f>""</f><v></v></c></row>"#;
        let data = r#"<row r="3"><c r="A3"><v>1</v></c><c r="B3"/><c r="C3"><v>3</v></c><c r="D3"/><c r="E3"><v>5</v></c></row><row r="4"><c r="A4"/></row>"#;
        let grid = |rows: &str| records(&one_sheet(&format!("<sheetData>{rows}</sheetData>"), false), None).unwrap();
        let want = vec![vec!["", "Name", ""], vec!["1", "", "3", "5"]];
        assert_eq!(grid(&format!("{header}{data}")), want);
        assert_eq!(grid(&format!("{data}{header}")), want, "the header row is the topmost one, not the first listed");
        let all_blank = grid(r#"<row r="1"><c r="A1"/><c r="B1"/></row><row r="2"><c r="A2"><v>1</v></c></row>"#);
        assert_eq!(all_blank, vec![vec!["", ""], vec!["1", ""]], "a blank topmost row is still the header");
    }

    #[test]
    fn records_keep_empty_cells_cached_values_and_a_named_sheet() {
        let first = workbook();
        let rows = records(&first, None).unwrap();
        assert_eq!(rows[0], vec!["Item".to_string(), "Price".to_string()]);
        assert_eq!(rows[1], vec!["Tea".to_string(), "3.5".to_string()]);
        assert_eq!(rows[2][1], "12");
        let book = sheets(&[
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Ignore" sheetId="1" r:id="rId1"/><sheet name="People" sheetId="2" r:id="rId2"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Type="x" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="x" Target="worksheets/sheet2.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Nope</t></is></c></row></sheetData></worksheet>"#,
            ),
            (
                "xl/worksheets/sheet2.xml",
                r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c><c r="B1" t="inlineStr"><is><t>Qty</t></is></c><c r="C1" t="inlineStr"><is><t>On</t></is></c><c r="D1" t="inlineStr"><is><t>When</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Ada</t></is></c><c r="B2"><v>12.0</v></c><c r="C2" t="b"><v>1</v></c><c r="D2"><v>44927</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>Grace</t></is></c><c r="C3"><f>1+1</f></c></row><row r="4"><c r="B4"><v>1</v></c></row></sheetData></worksheet>"#,
            ),
        ]);
        let rows = records(&book, Some("People")).unwrap();
        assert_eq!(rows[0], vec!["Name".to_string(), "Qty".to_string(), "On".to_string(), "When".to_string()]);
        assert_eq!(rows[1], vec!["Ada".to_string(), "12".to_string(), "TRUE".to_string(), "44927".to_string()]);
        // Formula with no cached value is empty. The short row is padded. The all-empty gap is skipped
        // only when every cell is empty; row 4 has a Qty, so it stays, and Name is empty.
        assert_eq!(rows[2], vec!["Grace".to_string(), String::new(), String::new(), String::new()]);
        assert_eq!(rows[3][0], "");
        assert_eq!(rows[3][1], "1");
        assert!(records(&book, Some("Missing")).is_err());
    }

    #[test]
    fn phonetic_guide_text_is_not_cell_text() {
        let book = sheets(&[
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Type="x" Target="worksheets/sheet1.xml"/></Relationships>"#),
            (
                "xl/sharedStrings.xml",
                r#"<sst><si><t>日本</t><rPh sb="0" eb="2"><t>ニホン</t></rPh><phoneticPr fontId="1"/></si><si><r><t>東</t></r><r><t>京</t></r><rPh sb="0" eb="2"><t>トウキョウ</t></rPh></si></sst>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="inlineStr"><is><t>大阪</t><rPh sb="0" eb="2"><t>オオサカ</t></rPh><phoneticPr/></is></c></row></sheetData></worksheet>"#,
            ),
        ]);
        let want = ["日本", "東京", "大阪"].map(String::from).to_vec();
        assert_eq!(records(&book, None).unwrap(), vec![want.clone()]);
        let imp = import(&book).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        let got: Vec<String> = (0..3).map(|c| t.cell(0, c).unwrap().text.text.clone()).collect();
        assert_eq!(got, want);
    }

    fn one_value(cell: &str) -> Vec<u8> {
        workbook_with(&format!(
            r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Value</t></is></c></row><row r="2">{cell}</row></sheetData></worksheet>"#
        ))
    }

    #[test]
    fn numeric_values_keep_their_precision_in_tables_and_records() {
        for text in ["1e-12", "-0.0000000000123", "1.23456789012345", "1e300", "12.0", "-2.5e-300"] {
            let book = one_value(&format!(r#"<c r="A2"><v>{text}</v></c>"#));
            let placed = crate::import("values.xlsx", &book).unwrap();
            let table = placed.story.tables.values().next().unwrap();
            let rows = crate::xlsx_records(&book, None).unwrap();
            for got in [&table.cell(1, 0).unwrap().text.text, &rows[1][0]] {
                assert_eq!(got.parse::<f64>().unwrap(), text.parse::<f64>().unwrap(), "cell {text} became {got}");
            }
        }
    }

    #[test]
    fn numeric_values_show_as_excel_general_format() {
        for (text, shown) in [
            ("0.30000000000000004", "0.3"),
            ("2.0000000000000004", "2"),
            ("12.0", "12"),
            ("-0.5", "-0.5"),
            ("0", "0"),
            ("123456789012345", "123456789012345"),
            ("1e15", "1E+15"),
            ("1e300", "1E+300"),
            ("1e-12", "1E-12"),
            ("-1.5e-10", "-1.5E-10"),
            ("inf", "inf"),
        ] {
            let book = one_value(&format!(r#"<c r="A2"><v>{text}</v></c>"#));
            let rows = crate::xlsx_records(&book, None).unwrap();
            assert_eq!(rows[1][0], shown, "cell {text}");
        }
    }

    #[test]
    fn number_cells_that_are_not_numbers_show_as_written() {
        for text in ["inf", "Infinity", "NaN", "n/a", "12 apples"] {
            let book = one_value(&format!(r#"<c r="A2"><v>{text}</v></c>"#));
            let rows = crate::xlsx_records(&book, None).unwrap();
            assert_eq!(rows[1][0], text, "cell {text}");
        }
    }

    #[test]
    fn cached_string_values_are_not_reformatted_as_numbers() {
        for text in ["00123", "1e3", "12.0", " 42 "] {
            let book = one_value(&format!(r#"<c r="A2" t="str"><f>"{text}"</f><v>{text}</v></c>"#));
            let placed = crate::import("values.xlsx", &book).unwrap();
            let table = placed.story.tables.values().next().unwrap();
            let rows = crate::xlsx_records(&book, None).unwrap();
            assert_eq!(table.cell(1, 0).unwrap().text.text, text);
            assert_eq!(rows[1][0], text);
        }
    }
}
