//! OpenDocument spreadsheets (`.ods`) → a story holding one table: the first worksheet's used
//! range, cell values as shown text, repeated cells expanded, and merged cells preserved.

use designcraft_doc::{CharFormat, MAX_TABLE_COLS, MAX_TABLE_ROWS, ParaFormat, Story, StoryId, Table};

use crate::{ImportError, Imported};

const MAX_TEXT_BYTES: u64 = 64 << 20;
const MAX_COLLECTED_CELLS: u64 = 400_000;
const MAX_CELLS: usize = 100_000;

fn cell_display(cell: &craft_ods::Cell) -> String {
    let text = if cell.paragraphs > 0 {
        cell.text.clone()
    } else {
        match cell.value_type {
            Some(craft_ods::ValueType::Float | craft_ods::ValueType::Currency) => match cell.value() {
                Some(craft_ods::Value::Number(n)) => crate::xlsx::general(n),
                _ => cell.raw.clone().unwrap_or_default(),
            },
            Some(craft_ods::ValueType::Percentage) => match cell.value() {
                Some(craft_ods::Value::Number(n)) => format!("{}%", crate::xlsx::general(n * 100.0)),
                _ => cell.raw.clone().unwrap_or_default(),
            },
            Some(craft_ods::ValueType::Time) => match cell.value() {
                Some(craft_ods::Value::Number(days)) if (0.0..1e9).contains(&days) => {
                    let secs = (days * 86_400.0).round() as u64;
                    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
                }
                _ => cell.raw.clone().unwrap_or_default(),
            },
            Some(craft_ods::ValueType::Boolean) => match cell.value() {
                Some(craft_ods::Value::Bool(true)) => "TRUE".into(),
                Some(craft_ods::Value::Bool(false)) => "FALSE".into(),
                _ => cell.raw.clone().unwrap_or_default(),
            },
            Some(craft_ods::ValueType::String | craft_ods::ValueType::Date) => cell.raw.clone().unwrap_or_default(),
            Some(craft_ods::ValueType::Void | craft_ods::ValueType::Error) | None => String::new(),
        }
    };
    // Drop private-use characters (U+E000–U+E1FF) reserved for story markers.
    if text.chars().any(|c| ('\u{E000}'..='\u{E1FF}').contains(&c)) {
        text.chars().filter(|c| !('\u{E000}'..='\u{E1FF}').contains(c)).collect()
    } else {
        text
    }
}

fn used_bounds(cells: &[(usize, usize, String)], merges: &[craft_ods::Range]) -> Option<(usize, usize, usize, usize)> {
    let mut bounds: Option<(usize, usize, usize, usize)> = None;
    let mut extend = |r: usize, c: usize| {
        bounds = Some(match bounds {
            None => (r, c, r, c),
            Some((r0, c0, r1, c1)) => (r0.min(r), c0.min(c), r1.max(r), c1.max(c)),
        });
    };
    for &(r, c, _) in cells {
        extend(r, c);
    }
    for m in merges {
        extend(m.first.row as usize, m.first.col as usize);
        extend(m.last.row as usize, m.last.col as usize);
    }
    bounds
}

/// Validates and clips merged ranges to the kept grid in `O(nrows * ncols)` for the merges it keeps
/// (a merge skipped for overlapping costs up to the size of its own rectangle), clearing any covered
/// positions in `rows` so covered cells stay empty as `Table` expects.
fn collect_merges(sheet_merges: &[craft_ods::Range], r0: usize, c0: usize, rows: &mut [Vec<String>]) -> (Vec<(usize, usize, u32, u32)>, bool) {
    let nrows = rows.len();
    let ncols = rows.first().map_or(0, Vec::len);
    let mut occupied = vec![false; nrows.saturating_mul(ncols)];
    let mut kept = Vec::new();
    let mut skipped_overlap = false;
    for m in sheet_merges {
        let Some(r) = (m.first.row as usize).checked_sub(r0) else { continue };
        let Some(c) = (m.first.col as usize).checked_sub(c0) else { continue };
        if r >= nrows || c >= ncols {
            continue;
        }
        let r_end = (m.last.row as usize).saturating_sub(r0).min(nrows - 1);
        let c_end = (m.last.col as usize).saturating_sub(c0).min(ncols - 1);
        let rs = r_end.saturating_sub(r).saturating_add(1);
        let cs = c_end.saturating_sub(c).saturating_add(1);
        if rs <= 1 && cs <= 1 {
            continue;
        }
        if (r..=r_end).any(|rr| (c..=c_end).any(|cc| occupied.get(rr * ncols + cc).copied().unwrap_or(true))) {
            skipped_overlap = true;
            continue;
        }
        for rr in r..=r_end {
            for cc in c..=c_end {
                if let Some(slot) = occupied.get_mut(rr * ncols + cc) {
                    *slot = true;
                }
                if (rr, cc) != (r, c)
                    && let Some(cell) = rows.get_mut(rr).and_then(|row| row.get_mut(cc))
                {
                    cell.clear();
                }
            }
        }
        kept.push((r, c, rs as u32, cs as u32));
    }
    (kept, skipped_overlap)
}

pub fn import(bytes: &[u8]) -> Result<Imported, ImportError> {
    let options = craft_ods::Options {
        max_cells: MAX_COLLECTED_CELLS,
        max_merges: MAX_CELLS as u64,
        max_text: MAX_TEXT_BYTES,
        truncate_text: true,
        only_sheet: Some(0),
        ..craft_ods::Options::default()
    };
    let workbook = craft_ods::read(bytes, &options).map_err(|e| match e {
        craft_ods::Error::Encrypted => ImportError::Unsupported(e.to_string()),
        craft_ods::Error::TooLarge(detail) => ImportError::TooLarge(format!("{detail}; place a smaller sheet")),
        other => ImportError::Corrupt(other.to_string()),
    })?;
    let mut warnings = Vec::new();
    if workbook.text_truncated {
        warnings.push(format!("the worksheet holds more than {} MB of text: the rest was not read", MAX_TEXT_BYTES >> 20));
    }
    let Some(sheet) = workbook.sheets.first() else {
        return Err(ImportError::Corrupt("the workbook has no sheets".into()));
    };
    let mut cells = Vec::new();
    for (&at, cell) in &sheet.cells {
        if cell.covered {
            continue;
        }
        let value = cell_display(cell);
        if !value.is_empty() {
            cells.push((at.row as usize, at.col as usize, value));
        }
    }
    let (r0, c0, nrows, ncols) = match used_bounds(&cells, &sheet.merges) {
        Some((r0, c0, r1, c1)) => (r0, c0, r1.saturating_sub(r0).saturating_add(1), c1.saturating_sub(c0).saturating_add(1)),
        None => {
            warnings.push("the worksheet is empty".into());
            (0, 0, 1, 1)
        }
    };
    let ncols_kept = ncols.min(MAX_TABLE_COLS);
    if ncols_kept < ncols {
        warnings.push(format!("only the first {ncols_kept} columns were placed"));
    }
    let nrows_kept = nrows.min(MAX_TABLE_ROWS).min((MAX_CELLS / ncols_kept).max(1));
    if nrows_kept < nrows {
        warnings.push(format!("only the first {nrows_kept} rows were placed"));
    }
    let mut rows: Vec<Vec<String>> = vec![vec![String::new(); ncols_kept]; nrows_kept];
    for (r, c, value) in cells {
        if let Some(cell) = r.checked_sub(r0).and_then(|rr| rows.get_mut(rr)).and_then(|row| c.checked_sub(c0).and_then(|cc| row.get_mut(cc))) {
            *cell = value;
        }
    }
    let (merges, skipped_overlap) = collect_merges(&sheet.merges, r0, c0, &mut rows);
    if skipped_overlap {
        warnings.push("some overlapping merged cells were skipped".into());
    }
    let mut story = Story::new(StoryId(0));
    let width = 72.0 * ncols_kept as f64;
    let mut table = Table::from_strings(1, &rows, width, &ParaFormat::default(), &CharFormat::default());
    for (r, c, rs, cs) in merges {
        if r.saturating_add(rs as usize) <= table.nrows()
            && c.saturating_add(cs as usize) <= table.ncols()
            && let Some(cell) = table.cell_mut(r, c)
        {
            cell.row_span = rs;
            cell.col_span = cs;
        }
    }
    story.insert_table(0, table);
    Ok(Imported { story, para_styles: vec![], char_styles: vec![], default_para: None, warnings, pictures: vec![], colors: vec![] })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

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
}
