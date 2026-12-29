//! OpenDocument spreadsheets (`.ods`) → a story: the worksheet and cells the Spreadsheet Import
//! Options choose, values as shown text, repeated cells expanded, merged cells kept. Cell
//! formatting, hidden rows and columns and pictures are not read.

use crate::sheet::{self, GridCell, Kind, SheetData, SheetRef};
use crate::{ImportError, Imported, SheetImport, SheetInfo, SheetTable, SheetsInfo};

const MAX_TEXT_BYTES: u64 = 64 << 20;
const MAX_COLLECTED_CELLS: u64 = 400_000;
const MAX_MERGES: u64 = 100_000;

/// The cell's text as the spreadsheet shows it: its displayed paragraphs, else its value (numbers
/// in General form with at most `decimals` fraction digits).
fn cell_display(cell: &craft_ods::Cell, decimals: Option<u8>) -> (String, Kind) {
    let number = |text: String| (text, Kind::Number);
    let (text, kind) = if cell.paragraphs > 0 {
        let kind = match cell.value_type {
            Some(
                craft_ods::ValueType::Float
                | craft_ods::ValueType::Currency
                | craft_ods::ValueType::Percentage
                | craft_ods::ValueType::Date
                | craft_ods::ValueType::Time,
            ) => Kind::Number,
            Some(craft_ods::ValueType::Boolean) => Kind::Bool,
            Some(craft_ods::ValueType::Error) => Kind::Error,
            _ => Kind::Text,
        };
        (rounded_general(cell, decimals).unwrap_or_else(|| cell.text.clone()), kind)
    } else {
        match cell.value_type {
            Some(craft_ods::ValueType::Float | craft_ods::ValueType::Currency) => match cell.value() {
                Some(craft_ods::Value::Number(n)) => number(crate::numfmt::shown(None, n, false, decimals)),
                _ => (cell.raw.clone().unwrap_or_default(), Kind::Text),
            },
            Some(craft_ods::ValueType::Percentage) => match cell.value() {
                Some(craft_ods::Value::Number(n)) => number(format!("{}%", crate::xlsx::general(n * 100.0))),
                _ => (cell.raw.clone().unwrap_or_default(), Kind::Text),
            },
            Some(craft_ods::ValueType::Time) => match cell.value() {
                Some(craft_ods::Value::Number(days)) if (0.0..1e9).contains(&days) => {
                    let secs = (days * 86_400.0).round() as u64;
                    number(format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60))
                }
                _ => (cell.raw.clone().unwrap_or_default(), Kind::Text),
            },
            Some(craft_ods::ValueType::Boolean) => match cell.value() {
                Some(craft_ods::Value::Bool(true)) => ("TRUE".into(), Kind::Bool),
                Some(craft_ods::Value::Bool(false)) => ("FALSE".into(), Kind::Bool),
                _ => (cell.raw.clone().unwrap_or_default(), Kind::Text),
            },
            Some(craft_ods::ValueType::Date) => number(cell.raw.clone().unwrap_or_default()),
            Some(craft_ods::ValueType::String) => (cell.raw.clone().unwrap_or_default(), Kind::Text),
            Some(craft_ods::ValueType::Void | craft_ods::ValueType::Error) | None => (String::new(), Kind::Empty),
        }
    };
    let kind = if text.is_empty() { Kind::Empty } else { kind };
    (text, kind)
}

/// A number cell whose shown text is its stored value in General form (or as stored), with at
/// most `decimals` fraction digits; `None` for any other cell, and for a number its format shows
/// another way, which keeps its text.
fn rounded_general(cell: &craft_ods::Cell, decimals: Option<u8>) -> Option<String> {
    let d = decimals?;
    if cell.value_type != Some(craft_ods::ValueType::Float) {
        return None;
    }
    let Some(craft_ods::Value::Number(n)) = cell.value() else { return None };
    let general = cell.text == crate::xlsx::general(n) || cell.raw.as_deref() == Some(cell.text.as_str());
    general.then(|| crate::sheet::round_decimals(&cell.text, d))
}

/// The workbook under the place caps: the cells of sheet `only_sheet` only, or of every sheet
/// (`None`, the caps counting over all of them).
fn read(bytes: &[u8], only_sheet: Option<usize>) -> Result<craft_ods::Workbook, ImportError> {
    let options = craft_ods::Options {
        max_cells: MAX_COLLECTED_CELLS,
        max_merges: MAX_MERGES,
        max_text: MAX_TEXT_BYTES,
        truncate_text: true,
        only_sheet,
        ..craft_ods::Options::default()
    };
    craft_ods::read(bytes, &options).map_err(|e| match e {
        craft_ods::Error::Encrypted => ImportError::Unsupported(e.to_string()),
        craft_ods::Error::TooLarge(detail) => ImportError::TooLarge(format!("{detail}; place a smaller sheet")),
        other => ImportError::Corrupt(other.to_string()),
    })
}

/// The sheet names, read without their cells.
fn sheet_names(bytes: &[u8]) -> Result<Vec<String>, ImportError> {
    Ok(read(bytes, Some(usize::MAX))?.sheets.into_iter().map(|s| s.name).collect())
}

/// Every sheet with its cells, in one read; `None` when together they pass the place caps or
/// their text is cut, so each sheet is read on its own instead.
fn read_all(bytes: &[u8]) -> Result<Option<craft_ods::Workbook>, ImportError> {
    match read(bytes, None) {
        Ok(book) if !book.text_truncated => Ok(Some(book)),
        Ok(_) | Err(ImportError::TooLarge(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The workbook read for placing the sheet `opts` names (the first when it names none), and that
/// sheet's position: one read when every sheet fits the caps together, else the names, then the
/// one sheet.
fn read_chosen(bytes: &[u8], opts: &SheetImport) -> Result<(craft_ods::Workbook, usize), ImportError> {
    if opts.sheet.is_none() {
        return Ok((read(bytes, Some(0))?, 0));
    }
    let all = read_all(bytes)?;
    let names = match &all {
        Some(book) => book.sheets.iter().map(|s| s.name.clone()).collect(),
        None => sheet_names(bytes)?,
    };
    let sheets: Vec<SheetRef> = names.iter().map(|n| SheetRef { name: n, worksheet: true }).collect();
    let at = sheet::resolve(&SheetImport { range: None, ..opts.clone() }, &sheets, &[])?.0;
    match all {
        Some(book) => Ok((book, at)),
        None => Ok((read(bytes, Some(at))?, at)),
    }
}

/// The used range of a sheet as read, in A1 form.
fn sheet_used_range(ws: &craft_ods::Sheet) -> Option<String> {
    let cells = ws.cells.iter().filter(|(_, c)| !c.covered && cell_display(c, None).1 != Kind::Empty).map(|(at, _)| *at);
    sheet::used_range(cells, &ws.merges).map(|r| r.a1())
}

#[cfg(test)]
pub fn import(bytes: &[u8]) -> Result<Imported, ImportError> {
    import_with(bytes, &SheetImport::default())
}

/// File › Place of a spreadsheet: the worksheet and cells `opts` choose.
pub(crate) fn import_with(bytes: &[u8], opts: &SheetImport) -> Result<Imported, ImportError> {
    let (workbook, at) = read_chosen(bytes, opts)?;
    let ws = workbook.sheets.get(at).ok_or_else(|| ImportError::Corrupt("the workbook has no sheets".into()))?;
    let names = [SheetRef { name: &ws.name, worksheet: true }];
    let (_, window) = sheet::resolve(&SheetImport { sheet: None, ..opts.clone() }, &names, &[])?;
    let mut data = SheetData::default();
    if workbook.text_truncated {
        data.warnings.push(format!("the worksheet holds more than {} MB of text: the rest was not read", MAX_TEXT_BYTES >> 20));
    }
    if !opts.hidden {
        data.warnings.push("hidden rows and columns of .ods files are not detected; all were placed".into());
    }
    if opts.pictures && opts.table != SheetTable::TabbedText {
        data.warnings.push("pictures in .ods files are not placed".into());
    }
    for (&at, cell) in &ws.cells {
        if cell.covered {
            continue;
        }
        let (text, kind) = cell_display(cell, opts.decimals);
        if kind != Kind::Empty {
            data.cells.push((at, GridCell { text, kind, look: None }));
        }
    }
    data.merges.clone_from(&ws.merges);
    Ok(sheet::build(data, opts, window))
}

/// The worksheets of a spreadsheet, for the Spreadsheet Import Options (`.ods` has no range names).
pub(crate) fn sheets(bytes: &[u8]) -> Result<SheetsInfo, ImportError> {
    let mut out = SheetsInfo { format: "ods", ..SheetsInfo::default() };
    if let Some(book) = read_all(bytes)? {
        out.sheets = book.sheets.iter().map(|ws| SheetInfo { name: ws.name.clone(), hidden: false, used_range: sheet_used_range(ws) }).collect();
        return Ok(out);
    }
    for (i, name) in sheet_names(bytes)?.into_iter().enumerate() {
        // A sheet over the read caps shows no used range; placing it reports why.
        let used_range = read(bytes, Some(i)).ok().and_then(|book| sheet_used_range(book.sheets.get(i)?));
        out.sheets.push(SheetInfo { name, hidden: false, used_range });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use designcraft_doc::MAX_TABLE_COLS;

    use super::*;

    const NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:calcext="urn:org:documentfoundation:names:experimental:calc:xmlns:calcext:1.0""#;

    fn ods_package(mimetype: &str, files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            z.start_file("mimetype", stored).unwrap();
            z.write_all(mimetype.as_bytes()).unwrap();
            let o = zip::write::SimpleFileOptions::default();
            for (name, body) in files {
                z.start_file(*name, o).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    fn ods_with_tables(tables: &str) -> Vec<u8> {
        let content = format!(
            r#"<office:document-content {NS}><office:body><office:spreadsheet>{tables}</office:spreadsheet></office:body></office:document-content>"#
        );
        ods_package("application/vnd.oasis.opendocument.spreadsheet", &[("content.xml", &content)])
    }

    #[test]
    fn first_sheet_used_range_preserves_values_repeats_and_merges() {
        let bytes = ods_with_tables(
            r#"
            <table:table table:name="Prices">
              <table:table-row/>
              <table:table-row>
                <table:table-cell/>
                <table:table-cell table:number-columns-spanned="2" office:value-type="string"><text:p>Menu</text:p></table:table-cell>
                <table:covered-table-cell office:value-type="float" office:value="999"/>
              </table:table-row>
              <table:table-row>
                <table:table-cell/>
                <table:table-cell table:number-rows-spanned="2" office:value-type="string"><text:p>Hot</text:p><text:p>Drinks</text:p></table:table-cell>
                <table:table-cell office:value-type="currency" office:currency="EUR" office:value="3.5"><text:p>€3.50</text:p></table:table-cell>
              </table:table-row>
              <table:table-row>
                <table:table-cell/>
                <table:covered-table-cell office:value-type="string"><text:p>hidden</text:p></table:covered-table-cell>
                <table:table-cell office:value-type="float" office:value="12.0"/>
              </table:table-row>
              <table:table-row table:number-rows-repeated="2">
                <table:table-cell/>
                <table:table-cell table:number-columns-repeated="2" office:value-type="boolean" office:boolean-value="true"/>
              </table:table-row>
              <table:table-row>
                <table:table-cell/>
                <table:table-cell office:value-type="date" office:date-value="2026-12-11"/>
                <table:table-cell calcext:value-type="error" table:formula="of:=1/0"><text:p>#DIV/0!</text:p></table:table-cell>
              </table:table-row>
              <table:table-row table:number-rows-repeated="1048570">
                <table:table-cell table:number-columns-repeated="16384"/>
              </table:table-row>
            </table:table>
            <table:table table:name="Second">
              <table:table-row>
                <table:table-cell office:value-type="string"><text:p>Ignored</text:p></table:table-cell>
              </table:table-row>
            </table:table>
            "#,
        );
        let imp = crate::import("Prices.ODS", &bytes).unwrap();
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
        let t = imp.story.tables.values().next().expect("a table");
        t.check().unwrap();
        assert_eq!((t.nrows(), t.ncols()), (6, 2), "used range B2:C7");
        let cell = |r, c| t.cell(r, c).unwrap();
        assert_eq!(cell(0, 0).text.text, "Menu");
        assert_eq!((cell(0, 0).row_span, cell(0, 0).col_span), (1, 2));
        assert_eq!(cell(0, 1).text.text, "", "covered cell hidden value stays hidden");
        assert_eq!(cell(1, 0).text.text, "Hot\nDrinks");
        assert_eq!((cell(1, 0).row_span, cell(1, 0).col_span), (2, 1));
        assert_eq!(cell(1, 1).text.text, "€3.50");
        assert_eq!(cell(2, 0).text.text, "");
        assert_eq!(cell(2, 1).text.text, "12");
        assert_eq!(cell(3, 0).text.text, "TRUE");
        assert_eq!(cell(3, 1).text.text, "TRUE");
        assert_eq!(cell(4, 0).text.text, "TRUE");
        assert_eq!(cell(4, 1).text.text, "TRUE");
        assert_eq!(cell(5, 0).text.text, "2026-12-11");
        assert_eq!(cell(5, 1).text.text, "#DIV/0!");

        // Mimetype sniffing also recognizes ODS bytes without an `.ods` extension.
        assert!(crate::is_text_file("Prices.ODS"));
        let sniffed = crate::import("renamed.bin", &bytes).unwrap();
        let st = sniffed.story.tables.values().next().expect("a table");
        assert_eq!((st.nrows(), st.ncols()), (6, 2));
        assert_eq!(st.cell(0, 0).unwrap().text.text, "Menu");
    }

    #[test]
    fn blank_merged_cell_sets_used_range_and_span() {
        let bytes = ods_with_tables(
            r#"
            <table:table table:name="Banner">
              <table:table-row/>
              <table:table-row>
                <table:table-cell/>
                <table:table-cell table:number-columns-spanned="3" table:number-rows-spanned="2"/>
                <table:covered-table-cell table:number-columns-repeated="2"/>
              </table:table-row>
              <table:table-row>
                <table:table-cell/>
                <table:covered-table-cell table:number-columns-repeated="3"/>
              </table:table-row>
            </table:table>
            "#,
        );
        let imp = import(&bytes).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        t.check().unwrap();
        assert_eq!((t.nrows(), t.ncols()), (2, 3));
        assert_eq!((t.cell(0, 0).unwrap().row_span, t.cell(0, 0).unwrap().col_span), (2, 3));
    }

    #[test]
    fn overlapping_and_capped_merges_warn_and_keep_table_valid() {
        let overlapping = ods_with_tables(
            r#"
            <table:table table:name="Overlap">
              <table:table-row>
                <table:table-cell table:number-columns-spanned="2" table:number-rows-spanned="2" office:value-type="string"><text:p>A</text:p></table:table-cell>
                <table:table-cell table:number-columns-spanned="2" table:number-rows-spanned="2" office:value-type="string"><text:p>B</text:p></table:table-cell>
              </table:table-row>
              <table:table-row>
                <table:table-cell office:value-type="string"><text:p>C</text:p></table:table-cell>
              </table:table-row>
            </table:table>
            "#,
        );
        let imp = import(&overlapping).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        t.check().unwrap();
        assert_eq!((t.cell(0, 0).unwrap().row_span, t.cell(0, 0).unwrap().col_span), (2, 2));
        assert_eq!((t.cell(0, 1).unwrap().row_span, t.cell(0, 1).unwrap().col_span), (1, 1));
        assert!(imp.warnings.iter().any(|w| w.contains("overlapping")), "{:?}", imp.warnings);

        let wide = ods_with_tables(
            r#"
            <table:table table:name="Wide">
              <table:table-row>
                <table:table-cell office:value-type="string"><text:p>Start</text:p></table:table-cell>
                <table:table-cell table:number-columns-repeated="998"/>
                <table:table-cell table:number-columns-spanned="5" office:value-type="string"><text:p>Edge</text:p></table:table-cell>
                <table:covered-table-cell table:number-columns-repeated="4"/>
              </table:table-row>
            </table:table>
            "#,
        );
        let imp = import(&wide).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        t.check().unwrap();
        assert_eq!(t.ncols(), MAX_TABLE_COLS);
        assert!(imp.warnings.iter().any(|w| w.contains("columns")), "{:?}", imp.warnings);
    }

    #[test]
    fn empty_sheet_warns_and_produces_one_by_one_table() {
        let bytes = ods_with_tables(r#"<table:table table:name="Empty"/>"#);
        let imp = import(&bytes).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        t.check().unwrap();
        assert_eq!((t.nrows(), t.ncols()), (1, 1));
        assert!(imp.warnings.iter().any(|w| w.contains("empty")), "{:?}", imp.warnings);
    }

    #[test]
    fn malformed_and_encrypted_ods_return_clear_errors() {
        // Non-ZIP bytes named `.ods` must fail rather than falling through to plain text.
        assert!(matches!(crate::import("broken.ods", b"not an ods file"), Err(ImportError::Corrupt(_))));

        let wrong_mime = ods_package("application/zip", &[("content.xml", "<root/>")]);
        assert!(matches!(crate::import("wrong.ods", &wrong_mime), Err(ImportError::Corrupt(_))));

        let missing_content = ods_package("application/vnd.oasis.opendocument.spreadsheet", &[]);
        assert!(matches!(crate::import("missing.ods", &missing_content), Err(ImportError::Corrupt(_))));

        let bad_xml = ods_package("application/vnd.oasis.opendocument.spreadsheet", &[("content.xml", "<office:document-content>")]);
        assert!(matches!(crate::import("badxml.ods", &bad_xml), Err(ImportError::Corrupt(_))));

        let manifest = r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">
          <manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>
          <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml">
            <manifest:encryption-data manifest:checksum-type="SHA1/1K" manifest:checksum="AAAA">
              <manifest:algorithm manifest:algorithm-name="http://www.w3.org/2001/04/xmlenc#aes256-cbc" manifest:initialisation-vector="AAAA"/>
              <manifest:key-derivation manifest:key-derivation-name="PBKDF2" manifest:iteration-count="100000" manifest:salt="AAAA"/>
            </manifest:encryption-data>
          </manifest:file-entry>
        </manifest:manifest>"#;
        let encrypted =
            ods_package("application/vnd.oasis.opendocument.spreadsheet", &[("META-INF/manifest.xml", manifest), ("content.xml", "ciphertext")]);
        match crate::import("secret.ods", &encrypted) {
            Err(ImportError::Unsupported(msg)) => assert!(msg.contains("password-protected"), "{msg}"),
            other => panic!("expected Unsupported error for encrypted ods, got {other:?}"),
        }
    }

    #[test]
    fn percentage_and_time_cells_without_a_paragraph_show_as_percent_and_time_of_day() {
        let bytes = ods_with_tables(
            r#"
            <table:table table:name="Typed">
              <table:table-row>
                <table:table-cell office:value-type="percentage" office:value="0.25"/>
                <table:table-cell office:value-type="time" office:time-value="PT01H30M05S"/>
              </table:table-row>
            </table:table>
            "#,
        );
        let imp = import(&bytes).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        assert_eq!(t.cell(0, 0).unwrap().text.text, "25%");
        assert_eq!(t.cell(0, 1).unwrap().text.text, "01:30:05");
    }

    #[test]
    fn story_markers_in_cell_text_are_dropped() {
        let bytes = ods_with_tables(
            "<table:table table:name=\"Markers\"><table:table-row><table:table-cell office:value-type=\"string\"><text:p>a\u{E009}b\u{E000}c</text:p></table:table-cell></table:table-row></table:table>",
        );
        let imp = import(&bytes).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        t.check().unwrap();
        assert_eq!(t.cell(0, 0).unwrap().text.text, "abc");
    }

    #[test]
    fn empty_displayed_paragraph_hides_stored_value() {
        let bytes = ods_with_tables(
            r#"
            <table:table table:name="Hidden">
              <table:table-row>
                <table:table-cell office:value-type="string"><text:p>Label</text:p></table:table-cell>
                <table:table-cell office:value-type="float" office:value="3.5"><text:p/></table:table-cell>
                <table:table-cell office:value-type="float" office:value="7"/>
              </table:table-row>
            </table:table>
            "#,
        );
        let imp = import(&bytes).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        t.check().unwrap();
        assert_eq!((t.nrows(), t.ncols()), (1, 3));
        assert_eq!(t.cell(0, 0).unwrap().text.text, "Label");
        assert_eq!(t.cell(0, 1).unwrap().text.text, "", "empty <text:p/> stays blank");
        assert_eq!(t.cell(0, 2).unwrap().text.text, "7", "cell without <text:p> keeps typed fallback");
    }

    #[test]
    fn oversized_sheet_returns_too_large_error_distinct_from_corrupt() {
        let oversized = ods_with_tables(
            r#"
            <table:table table:name="Large">
              <table:table-row table:number-rows-repeated="401">
                <table:table-cell table:number-columns-repeated="1000" office:value-type="float" office:value="1"/>
              </table:table-row>
            </table:table>
            "#,
        );
        match crate::import("large.ods", &oversized) {
            Err(err @ ImportError::TooLarge(_)) => {
                let msg = err.to_string();
                assert!(msg.contains("too large"), "{msg}");
                assert!(msg.contains("smaller sheet"), "{msg}");
                assert!(!msg.contains("can't read the file"), "{msg}");
            }
            other => panic!("expected TooLarge error for oversized ods, got {other:?}"),
        }
    }

    /// A whole-column or whole-row range ends with the content inside it, not with the rest of
    /// the sheet's.
    #[test]
    fn a_whole_column_or_row_range_ends_with_its_own_content() {
        let s = |t: &str| format!(r#"<table:table-cell office:value-type="string"><text:p>{t}</text:p></table:table-cell>"#);
        let row = |cells: &[&str]| {
            format!(
                "<table:table-row>{}</table:table-row>",
                cells.iter().map(|c| if c.is_empty() { "<table:table-cell/>".into() } else { s(c) }).collect::<String>()
            )
        };
        let mut rows = vec![row(&["a", "b", "c", "d"]), row(&["a", "b"])];
        rows.extend((0..20).map(|_| row(&["", "b"])));
        let bytes = ods_with_tables(&format!(r#"<table:table table:name="S">{}</table:table>"#, rows.concat()));
        let place = |range: &str| {
            let opts = SheetImport { range: Some(range.into()), ..SheetImport::default() };
            let imp = crate::import_with("s.ods", &bytes, &opts).unwrap();
            let t = imp.story.tables.values().next().expect("a table").clone();
            (t.nrows(), t.ncols())
        };
        assert!(place("A:A").0 < place("B:B").0, "column A ends above column B: {:?} {:?}", place("A:A"), place("B:B"));
        assert!(place("2:2").1 < place("1:1").1, "row 2 ends left of row 1: {:?} {:?}", place("2:2"), place("1:1"));
    }
}
