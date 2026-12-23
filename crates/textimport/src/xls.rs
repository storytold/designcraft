//! Legacy Excel 97-2003 workbooks (`.xls`, BIFF8) → a story: the worksheet and cells the
//! Spreadsheet Import Options choose, values as the spreadsheet shows them, with the cells' looks
//! and pictures when asked.

use std::collections::HashMap;

use craft_xlsx::CellRef;

use crate::sheet::{self, CellLook, ColSpan, GridCell, Kind, NameRef, Picture, SheetData, SheetRef};
use crate::xlsx::{MAX_PLACE_CELLS, MAX_PLACE_TEXT_BYTES};
use crate::{ImportError, Imported, RangeName, SheetImport, SheetInfo, SheetTable, SheetsInfo};

fn map_error(error: craft_xls::Error) -> ImportError {
    match error {
        craft_xls::Error::Biff5 | craft_xls::Error::Encrypted | craft_xls::Error::UnsupportedEncryption(_) => {
            ImportError::Unsupported(error.to_string())
        }
        _ => ImportError::Corrupt(error.to_string()),
    }
}

#[cfg(test)]
pub fn import(bytes: &[u8]) -> Result<Imported, ImportError> {
    import_with(bytes, &SheetImport::default())
}

/// File › Place of a workbook: the worksheet and cells `opts` choose.
pub(crate) fn import_with(bytes: &[u8], opts: &SheetImport) -> Result<Imported, ImportError> {
    read(bytes, opts, craft_xls::Limits::default(), MAX_PLACE_CELLS, MAX_PLACE_TEXT_BYTES)
}

/// Reads with craft-xls's limits `limits`, which count every sheet of the workbook; the placement
/// caps apply to the chosen sheet alone, which is cut with a warning. Materialized cell text is
/// bounded there too, so one shared string referenced many times cannot multiply memory.
fn read(bytes: &[u8], opts: &SheetImport, limits: craft_xls::Limits, max_cells: usize, max_text_bytes: usize) -> Result<Imported, ImportError> {
    let parsed = craft_xls::read_with(bytes, limits).map_err(map_error)?;
    let book = &parsed.workbook;
    let sheets: Vec<SheetRef> = book.sheets.iter().map(|s| SheetRef { name: &s.name, worksheet: true }).collect();
    // Hidden names are not listed for picking, so none stands in for a listed one.
    let names: Vec<NameRef> =
        book.names.iter().filter(|n| !n.hidden).map(|n| NameRef { name: &n.name, scope: n.scope, formula: &n.formula }).collect();
    let (at, window) = sheet::resolve(opts, &sheets, &names)?;
    let ws = book.sheets.get(at).ok_or_else(|| ImportError::Corrupt("the workbook has no sheets".into()))?;
    let formatted = opts.table.formatted();
    let default_font = book.normal_font.as_ref().and_then(|f| f.name.as_deref());
    let mut data = SheetData { formatting: true, warnings: parsed.warnings.iter().map(ToString::to_string).collect(), ..SheetData::default() };
    let mut look_of: HashMap<u16, Option<usize>> = HashMap::new();
    let mut other_family = false;
    let mut text_bytes = 0usize;
    // Only the chosen range's cells count toward the caps.
    let origins = sheet::outside_origins(window, &ws.merges);
    let keep = |at: CellRef| window.is_none_or(|w| w.contains(at)) || origins.contains(&at);
    for (&pos, cell) in ws.cells.iter().filter(|(at, _)| keep(**at)) {
        let format = cell.format.and_then(|i| book.formats.get(usize::from(i)));
        let (text, kind) = match &cell.value {
            craft_xls::Value::Empty => (String::new(), Kind::Empty),
            craft_xls::Value::Number(n) => {
                (crate::numfmt::shown(format.map(|f| f.number_format.as_str()), *n, book.date_1904, opts.decimals), Kind::Number)
            }
            craft_xls::Value::Text(t) => (t.to_string(), Kind::Text),
            craft_xls::Value::Bool(b) => (if *b { "TRUE" } else { "FALSE" }.to_string(), Kind::Bool),
            craft_xls::Value::Error(e) => (e.to_string(), Kind::Error),
        };
        let kind = if text.is_empty() { Kind::Empty } else { kind };
        let look = match (cell.format, format, formatted) {
            (Some(i), Some(f), true) => *look_of.entry(i).or_insert_with(|| {
                other_family |= f.font.name.is_some() && f.font.name.as_deref() != default_font;
                data.add_look(look_from(f))
            }),
            _ => None,
        };
        if kind == Kind::Empty && !look.and_then(|l| data.looks.get(l)).is_some_and(CellLook::paints) {
            continue;
        }
        text_bytes = text_bytes.saturating_add(text.len());
        if data.cells.len() >= max_cells || text_bytes > max_text_bytes {
            data.cut = true;
            break;
        }
        data.cells.push((pos, GridCell { text, kind, look }));
    }
    data.merges.clone_from(&ws.merges);
    data.rows = ws.rows.iter().map(|(&r, row)| (r, (row.hidden, Some(f64::from(row.height) / 20.0)))).collect();
    data.cols = ws
        .columns
        .iter()
        .map(|(&c, col)| ColSpan { first: u32::from(c), last: u32::from(c), hidden: col.hidden, width: Some(f64::from(col.width) / 256.0) })
        .collect();
    if opts.pictures && opts.table != SheetTable::TabbedText {
        let mut total = 0usize;
        let mut too_big = 0usize;
        for p in &ws.pictures {
            if p.data.len() > craft_xlsx::MAX_PICTURE || total.saturating_add(p.data.len()) > craft_xlsx::MAX_PICTURES_TOTAL {
                too_big += 1;
                continue;
            }
            total += p.data.len();
            let at = CellRef::new(u32::from(p.anchor.row1), u32::from(p.anchor.col1));
            data.pictures.push(Picture { at, mime: p.mime.into(), bytes: p.data.to_vec() });
        }
        if too_big > 0 {
            data.warnings.push(format!("{too_big} pictures were not placed: too large or in an unsupported format"));
        }
    }
    if other_family {
        data.warnings.push("font families from the spreadsheet were not applied".into());
    }
    Ok(sheet::build(data, opts, window))
}

fn rgb(c: craft_xls::Color) -> Option<[u8; 3]> {
    match c {
        craft_xls::Color::Auto => None,
        craft_xls::Color::Rgb(v) => {
            let [_, r, g, b] = v.to_be_bytes();
            Some([r, g, b])
        }
    }
}

fn look_from(f: &craft_xls::CellFormat) -> CellLook {
    let edge = |l: &craft_xls::BorderLine| (l.style != craft_xls::BorderStyle::None).then(|| (l.style, rgb(l.color)));
    CellLook {
        bold: f.font.bold,
        italic: f.font.italic,
        underline: f.font.underline != craft_xls::Underline::None,
        strike: f.font.strike,
        size: f.font.size.map(f64::from),
        color: rgb(f.font.color),
        fill: if f.fill.pattern == craft_xls::Pattern::None { None } else { rgb(f.fill.fg) },
        h: f.align.h,
        v: f.align.v,
        borders: [edge(&f.borders.top), edge(&f.borders.left), edge(&f.borders.bottom), edge(&f.borders.right)],
    }
}

/// The worksheets and range names of a workbook, for the Spreadsheet Import Options.
pub(crate) fn sheets(bytes: &[u8]) -> Result<SheetsInfo, ImportError> {
    let read = craft_xls::read_with(bytes, craft_xls::Limits::default()).map_err(map_error)?;
    let book = &read.workbook;
    let mut out = SheetsInfo { format: "xls", formatting: true, pictures: true, hidden_cells: true, ..SheetsInfo::default() };
    for s in &book.sheets {
        let filled = s
            .cells
            .iter()
            .filter(|(_, c)| !matches!(&c.value, craft_xls::Value::Empty) && !matches!(&c.value, craft_xls::Value::Text(t) if t.is_empty()));
        out.sheets.push(SheetInfo {
            name: s.name.clone(),
            hidden: !matches!(s.visibility, craft_xls::Visibility::Visible),
            used_range: sheet::used_range(filled.map(|(at, _)| *at).take(MAX_PLACE_CELLS), &s.merges).map(|r| r.a1()),
        });
    }
    for n in book.names.iter().filter(|n| !n.hidden) {
        let Some((named, range)) = sheet::parse_ref(&n.formula) else { continue };
        let scope = n.scope.and_then(|i| book.sheets.get(i)).map(|s| s.name.clone());
        let Some(target) = named.or_else(|| scope.clone()) else { continue };
        if book.sheets.iter().any(|s| s.name == target) {
            out.names.push(RangeName { name: n.name.clone(), sheet: scope, range: sheet::sheet_range(&target, range) });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(out: &mut Vec<u8>, kind: u16, data: &[u8]) {
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(data);
    }

    fn bof(dt: u16) -> Vec<u8> {
        let mut d = vec![0x00, 0x06];
        d.extend_from_slice(&dt.to_le_bytes());
        d.extend_from_slice(&[0; 12]);
        d
    }

    fn raw_single_sheet(extra_globals: &[(u16, Vec<u8>)], sheet_records: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        rec(&mut out, 0x0809, &bof(0x0005));
        // One plain XF and one formatted XF (custom alignment) so BLANK records are retained by craft-xls.
        rec(&mut out, 0x00E0, &[0u8; 20]);
        let mut styled_xf = [0u8; 20];
        styled_xf[6] = 0x02;
        rec(&mut out, 0x00E0, &styled_xf);
        for (kind, data) in extra_globals {
            rec(&mut out, *kind, data);
        }
        let patch_at = out.len() + 4;
        // BoundSheet8: offset placeholder, visible worksheet, name "S1".
        rec(&mut out, 0x0085, &[0, 0, 0, 0, 0, 0, 2, 0, b'S', b'1']);
        rec(&mut out, 0x000A, &[]);
        let sheet_off = (out.len() as u32).to_le_bytes();
        out[patch_at..patch_at + 4].copy_from_slice(&sheet_off);
        rec(&mut out, 0x0809, &bof(0x0010));
        for (kind, data) in sheet_records {
            rec(&mut out, *kind, data);
        }
        rec(&mut out, 0x000A, &[]);
        craft_xls::testing::compound("Workbook", &out).unwrap()
    }

    #[test]
    fn first_sheet_used_range_becomes_a_table() {
        let book = craft_xls::testing::workbook(&[
            (
                "Prices",
                vec![
                    vec![],
                    vec!["".into(), "Item".into(), "Price".into()],
                    vec!["".into(), "お茶".into(), "3.5".into()],
                    vec!["".into(), "".into(), "12.0".into()],
                ],
            ),
            ("Ignored", vec![vec!["Other".into()]]),
        ])
        .unwrap();
        let imp = import(&book).unwrap();
        assert!(imp.warnings.is_empty(), "unexpected warnings: {:?}", imp.warnings);
        let t = imp.story.tables.values().next().expect("a table");
        assert_eq!((t.nrows(), t.ncols()), (3, 2), "the used range B2:C4");
        let cell = |r, c| t.cell(r, c).unwrap().text.text.clone();
        assert_eq!([cell(0, 0), cell(0, 1), cell(1, 0), cell(1, 1), cell(2, 0), cell(2, 1)], ["Item", "Price", "お茶", "3.5", "", "12"]);
    }

    #[test]
    fn bool_error_and_formatted_blank_cells_are_handled() {
        // BOOLERR: row, col, xf, value, is_err; BLANK: row, col, xf (formatted cell outside data).
        let book = raw_single_sheet(
            &[],
            &[
                (0x0205, vec![0, 0, 0, 0, 0, 0, 1, 0]), // A1 = TRUE
                (0x0205, vec![0, 0, 1, 0, 0, 0, 0, 0]), // B1 = FALSE
                (0x0205, vec![1, 0, 0, 0, 0, 0, 7, 1]), // A2 = #DIV/0!
                (0x0201, vec![20, 0, 25, 0, 1, 0]),     // Z21 = formatted BLANK
            ],
        );
        let imp = import(&book).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        assert_eq!((t.nrows(), t.ncols()), (2, 2), "formatted blank cell outside data must not expand the table");
        assert_eq!(t.cell(0, 0).unwrap().text.text, "TRUE");
        assert_eq!(t.cell(0, 1).unwrap().text.text, "FALSE");
        assert_eq!(t.cell(1, 0).unwrap().text.text, "#DIV/0!");
        assert_eq!(t.cell(1, 1).unwrap().text.text, "");
    }

    /// A range of one cell of a merge whose top left cell lies outside it shows the merge's text.
    #[test]
    fn one_cell_of_a_merge_shows_the_merged_text() {
        let book = raw_single_sheet(
            &[],
            &[
                (0x0205, vec![0, 0, 0, 0, 0, 0, 1, 0]),       // A1 = TRUE
                (0x00E5, vec![1, 0, 0, 0, 0, 0, 0, 0, 1, 0]), // MergeCells: A1:B1
            ],
        );
        let opts = SheetImport { range: Some("B1".into()), ..SheetImport::default() };
        let imp = import_with(&book, &opts).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        assert_eq!(t.cell(0, 0).unwrap().text.text, "TRUE", "{:?}", imp.warnings);
    }

    #[test]
    fn malformed_and_unsupported_workbooks_return_errors() {
        for bad in [b"".as_slice(), b"not a workbook", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"] {
            assert!(matches!(import(bad), Err(ImportError::Corrupt(_))));
        }
        let no_wb = craft_xls::testing::compound("OtherStream", b"hello").unwrap();
        assert!(matches!(import(&no_wb), Err(ImportError::Corrupt(_))));

        let biff5 = craft_xls::testing::compound("Book", &[]).unwrap();
        assert!(matches!(import(&biff5), Err(ImportError::Unsupported(_))));

        let mut plain_stream = Vec::new();
        rec(&mut plain_stream, 0x0809, &bof(0x0005));
        rec(&mut plain_stream, 0x000A, &[]);
        let enc_stream = craft_xls::testing::encrypt_rc4(&plain_stream, "secret").unwrap();
        let encrypted = craft_xls::testing::compound("Workbook", &enc_stream).unwrap();
        assert!(matches!(import(&encrypted), Err(ImportError::Unsupported(_))));
    }

    #[test]
    fn sheets_over_the_placement_cap_are_placed_in_part() {
        let grid: Vec<Vec<String>> = (0..MAX_PLACE_CELLS / 256 + 1).map(|_| vec!["1".to_string(); 256]).collect();
        // One sheet over the cell cap: a table plus a warning, not a "too large" error.
        let big = craft_xls::testing::workbook(&[("S", grid.clone())]).unwrap();
        let imp = import(&big).unwrap();
        assert!(imp.story.tables.values().next().is_some(), "a table was placed");
        assert!(imp.warnings.iter().any(|w| w.contains("was not read")), "expected cut warning: {:?}", imp.warnings);
        // A small first sheet beside a big second one is placed whole.
        let two = craft_xls::testing::workbook(&[("Small", vec![vec!["a".into(), "b".into()]]), ("Big", grid)]).unwrap();
        let imp = import(&two).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        assert_eq!((t.nrows(), t.ncols()), (1, 2));
        assert!(imp.warnings.is_empty(), "unexpected warnings: {:?}", imp.warnings);
    }

    #[test]
    fn oversized_workbooks_and_shared_string_amplification_are_bounded() {
        // SST declaring 5,000,000 unique strings triggers craft-xls's TooLarge error cleanly.
        let mut sst = Vec::new();
        sst.extend_from_slice(&5_000_000u32.to_le_bytes());
        sst.extend_from_slice(&5_000_000u32.to_le_bytes());
        let huge_sst = raw_single_sheet(&[(0x00FC, sst)], &[]);
        assert!(matches!(import(&huge_sst), Err(ImportError::Corrupt(msg)) if msg.contains("too large")));

        // Workbook exceeding read Limits returns Corrupt cleanly.
        let book = craft_xls::testing::workbook(&[("S", vec![vec!["a".into(), "b".into(), "c".into()]])]).unwrap();
        let tight = craft_xls::Limits { max_records: 1000, max_cells: 2, max_text: 1024 };
        assert!(matches!(read(&book, &SheetImport::default(), tight, 10, 1024), Err(ImportError::Corrupt(msg)) if msg.contains("too large")));

        // One shared string referenced by many cells stops at the materialized text budget.
        let repeated = "x".repeat(200);
        let rows: Vec<Vec<String>> = (0..10).map(|_| vec![repeated.clone()]).collect();
        let amp = craft_xls::testing::workbook(&[("S", rows)]).unwrap();
        let imp = read(&amp, &SheetImport::default(), craft_xls::Limits::default(), 100, 500).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        assert!(t.nrows() < 10, "collection stopped at the text budget: {} rows", t.nrows());
        assert!(imp.warnings.iter().any(|w| w.contains("was not read")), "expected cut warning: {:?}", imp.warnings);
    }
}
