//! Legacy Excel 97-2003 workbooks (`.xls`, BIFF8) → a story holding one table: the first
//! worksheet's used range, cell values as shown text (strings, numbers, booleans, errors).

use crate::xlsx::{MAX_PLACE_CELLS, MAX_PLACE_TEXT_BYTES, display, table_from_cells};
use crate::{ImportError, Imported};

fn map_error(error: craft_xls::Error) -> ImportError {
    match error {
        craft_xls::Error::Biff5 | craft_xls::Error::Encrypted | craft_xls::Error::UnsupportedEncryption(_) => {
            ImportError::Unsupported(error.to_string())
        }
        _ => ImportError::Corrupt(error.to_string()),
    }
}

/// Reads with craft-xls's default limits, which count every sheet of the workbook; the placement
/// caps apply to the first sheet alone in `import_with`, which cuts it with a warning. Materialized
/// cell text is bounded there too, so one shared string referenced many times cannot multiply memory.
pub fn import(bytes: &[u8]) -> Result<Imported, ImportError> {
    import_with(bytes, craft_xls::Limits::default(), MAX_PLACE_CELLS, MAX_PLACE_TEXT_BYTES)
}

fn import_with(bytes: &[u8], limits: craft_xls::Limits, max_cells: usize, max_text_bytes: usize) -> Result<Imported, ImportError> {
    let read = craft_xls::read_with(bytes, limits).map_err(map_error)?;
    let sheet = read.workbook.sheets.first().ok_or_else(|| ImportError::Corrupt("the workbook has no sheets".into()))?;
    let mut cells = Vec::new();
    let mut text_bytes = 0usize;
    let mut cut = false;
    for (&pos, cell) in &sheet.cells {
        if cell.value.is_empty() {
            continue;
        }
        let value = display(cell.value.clone());
        text_bytes = text_bytes.saturating_add(value.len());
        if cells.len() >= max_cells || text_bytes > max_text_bytes {
            cut = true;
            break;
        }
        cells.push((pos.row as usize, pos.col as usize, value));
    }
    let warnings = read.warnings.into_iter().map(|w| w.to_string()).collect();
    Ok(table_from_cells(cells, cut, warnings))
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
        assert!(matches!(import_with(&book, tight, 10, 1024), Err(ImportError::Corrupt(msg)) if msg.contains("too large")));

        // One shared string referenced by many cells stops at the materialized text budget.
        let repeated = "x".repeat(200);
        let rows: Vec<Vec<String>> = (0..10).map(|_| vec![repeated.clone()]).collect();
        let amp = craft_xls::testing::workbook(&[("S", rows)]).unwrap();
        let imp = import_with(&amp, craft_xls::Limits::default(), 100, 500).unwrap();
        let t = imp.story.tables.values().next().expect("a table");
        assert!(t.nrows() < 10, "collection stopped at the text budget: {} rows", t.nrows());
        assert!(imp.warnings.iter().any(|w| w.contains("was not read")), "expected cut warning: {:?}", imp.warnings);
    }
}
