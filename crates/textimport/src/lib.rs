//! Text import (File › Place of text files): plain text, Word documents (`.docx`) and RTF become
//! a frameless [`Story`] with paragraph and character styles, local bold/italic/underline/size,
//! footnotes, tables and bullets/numbering (Word), ready to flow into text frames.
//!
//! Word styles are imported by name (their font, size, bold/italic and space before/after become
//! the style definition, like InDesign's "Use Word styles" import option). RTF keeps bold,
//! italic, underline, size and paragraph breaks.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod docx;
pub mod export;
mod html;
pub use html::MAX_HTML_CELLS;
mod markdown;
mod numfmt;
mod ods;
mod rtf;
mod sheet;
pub mod tagged;
mod xls;
mod xlsx;

/// Data-merge row cap (header not included). More than this is an error.
pub const DATA_MERGE_MAX_ROWS: usize = 100_000;
/// Data-merge column cap. More than this is an error.
pub const DATA_MERGE_MAX_COLS: usize = 200;

/// Worksheet rows for data merge. Empty cells inside the header width are kept.
/// `sheet` names a worksheet; `None` is the first sheet in workbook order.
/// Place uses [`import_with`], which drops empty cells.
pub fn xlsx_records(bytes: &[u8], sheet: Option<&str>) -> Result<Vec<Vec<String>>, ImportError> {
    xlsx::records(bytes, sheet)
}

use designcraft_doc::{CharAttrs, ParaAttrs, Story};

/// A paragraph or character style found in the source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportedStyle {
    pub name: String,
    pub based_on: Option<String>,
    pub para: ParaAttrs,
    pub chars: CharAttrs,
}

/// The imported text.
#[derive(Clone, Debug)]
pub struct Imported {
    pub story: Story,
    pub para_styles: Vec<ImportedStyle>,
    pub char_styles: Vec<ImportedStyle>,
    /// The paragraph style the file gives a paragraph that names none, when it has one of its own.
    pub default_para: Option<String>,
    /// Anything the import couldn't keep (images, fields, …).
    pub warnings: Vec<String>,
    /// Spreadsheet pictures for graphic cells of the story's table.
    pub pictures: Vec<ImportedPicture>,
    /// The colours the story's cell fills, strokes and text name, by the name it uses: the
    /// importer turns each into a document swatch and renames the uses.
    pub colors: Vec<(String, designcraft_doc::color::Color)>,
}

/// A spreadsheet picture for the graphic cell at `row`, `col` of the imported table.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedPicture {
    pub row: usize,
    pub col: usize,
    pub mime: String,
    pub bytes: Vec<u8>,
}

pub use designcraft_doc::{SheetAlign, SheetImport, SheetTable};

/// What a workbook offers the Spreadsheet Import Options (`place.sheets`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetsInfo {
    /// `xlsx`, `xls` or `ods`.
    pub format: &'static str,
    /// The worksheets in workbook order (chart and dialog sheets left out).
    pub sheets: Vec<SheetInfo>,
    /// Range names that are one rectangular range, hidden names left out.
    pub names: Vec<RangeName>,
    /// Whether the format gives cell formatting, pictures and hidden rows and columns.
    pub formatting: bool,
    pub pictures: bool,
    pub hidden_cells: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetInfo {
    pub name: String,
    pub hidden: bool,
    /// `A1:G15`; `None` for an empty sheet.
    pub used_range: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RangeName {
    pub name: String,
    /// The sheet the name is scoped to; `None`: workbook-wide.
    pub sheet: Option<String>,
    /// `Sheet1!A1:G15`.
    pub range: String,
}

#[derive(Debug, PartialEq)]
pub enum ImportError {
    Unsupported(String),
    TooLarge(String),
    Corrupt(String),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportError::Unsupported(s) => write!(f, "unsupported text file: {s}"),
            ImportError::TooLarge(s) => write!(f, "file is too large: {s}"),
            ImportError::Corrupt(s) => write!(f, "can't read the file: {s}"),
        }
    }
}

fn is_ods_name(name: &str) -> bool {
    std::path::Path::new(name).extension().and_then(std::ffi::OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("ods"))
}

/// A BIFF8 workbook by name (`.xls`). `craft_file_formats::Format::LegacyExcel` covers both `.xls`
/// and `.xlsm`, but only `.xls` is the legacy binary format; a `.xlsm` is a modern OOXML package,
/// the same as a `.xlsx` with a macro project beside the sheets (#5203).
fn is_xls_extension(name: &str) -> bool {
    name.rsplit(['/', '\\']).next().and_then(|file| file.rsplit_once('.')).is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("xls"))
}

/// A macro-enabled workbook (`.xlsm`), which reads exactly like a `.xlsx` (#5203).
fn is_xlsm_name(name: &str) -> bool {
    name.rsplit(['/', '\\']).next().and_then(|file| file.rsplit_once('.')).is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("xlsm"))
}

/// Text files this crate reads, by extension.
pub fn is_text_file(name: &str) -> bool {
    is_ods_name(name)
        || markdown::is_markdown(name)
        || is_xls_extension(name)
        || matches!(
            craft_file_formats::detect(name, &[]),
            Some(
                craft_file_formats::Format::PlainText
                    | craft_file_formats::Format::Docx
                    | craft_file_formats::Format::Rtf
                    | craft_file_formats::Format::Xlsx
            )
        )
}

/// The workbook formats this crate reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Workbook {
    Xlsx,
    Xls,
    Ods,
}

/// The workbook format of `bytes`, by name or, as [`import`] does, by content.
fn workbook_format(name: &str, bytes: &[u8]) -> Option<Workbook> {
    if is_ods_name(name) || (bytes.starts_with(b"PK") && craft_ods::is_ods(bytes)) {
        return Some(Workbook::Ods);
    }
    if markdown::is_markdown(name) {
        return None;
    }
    match craft_file_formats::detect(name, bytes) {
        Some(craft_file_formats::Format::Xlsx) => Some(Workbook::Xlsx),
        // #5203: the shared classifier reports a `.xlsm` as `LegacyExcel`, but it is a modern
        // OOXML package (a `.xlsx` plus a macro project we never run) — route it to the modern
        // reader, not the BIFF `.xls` it is lumped with.
        Some(craft_file_formats::Format::LegacyExcel) if is_xlsm_name(name) => Some(Workbook::Xlsx),
        Some(craft_file_formats::Format::LegacyExcel) if is_xls_extension(name) => Some(Workbook::Xls),
        None if craft_xls::is_xls(bytes) => Some(Workbook::Xls),
        _ => None,
    }
}

/// Is `bytes` a workbook (`.xlsx`, `.xls`, `.ods`), by name or, as [`import`] does, by content?
pub fn is_spreadsheet(name: &str, bytes: &[u8]) -> bool {
    workbook_format(name, bytes).is_some()
}

/// [`import`] with Spreadsheet Import Options; other formats ignore `sheet`.
pub fn import_with(name: &str, bytes: &[u8], sheet: &SheetImport) -> Result<Imported, ImportError> {
    match workbook_format(name, bytes) {
        Some(Workbook::Ods) => return ods::import_with(bytes, sheet),
        Some(Workbook::Xlsx) => return xlsx::import_with(bytes, sheet),
        Some(Workbook::Xls) => return xls::import_with(bytes, sheet),
        None => {}
    }
    if markdown::is_markdown(name) {
        return markdown::import(bytes);
    }
    match craft_file_formats::detect(name, bytes) {
        Some(craft_file_formats::Format::Docx) => return docx::import(bytes),
        Some(craft_file_formats::Format::Rtf) => return rtf::import(bytes),
        Some(craft_file_formats::Format::TaggedText) => return tagged::import(bytes),
        Some(craft_file_formats::Format::LegacyDoc) => {
            return Err(ImportError::Unsupported("legacy Word .doc (save it as .docx)".into()));
        }
        _ => {}
    }
    Ok(plain(&tagged::decode(bytes)))
}

/// HTML from the system clipboard, already decoded (the markup's own charset is not applied
/// again): tables with their merged cells, and text with its emphasis. [`ImportError::TooLarge`]
/// when its tables hold more than [`MAX_HTML_CELLS`] cells together.
pub fn import_html(text: &str) -> Result<Imported, ImportError> {
    html::import(text)
}

/// The worksheets and range names of a workbook, for the Spreadsheet Import Options.
pub fn sheets(name: &str, bytes: &[u8]) -> Result<SheetsInfo, ImportError> {
    match workbook_format(name, bytes) {
        Some(Workbook::Xlsx) => xlsx::sheets(bytes),
        Some(Workbook::Xls) => xls::sheets(bytes),
        Some(Workbook::Ods) => ods::sheets(bytes),
        None => Err(ImportError::Unsupported("not a spreadsheet".into())),
    }
}

/// Import `bytes` (format from the file name, else sniffed). A workbook gives one plain table of
/// its first worksheet's used range.
pub fn import(name: &str, bytes: &[u8]) -> Result<Imported, ImportError> {
    import_with(name, bytes, &SheetImport::default())
}

/// Plain text: line breaks become paragraphs (CRLF / CR normalised). The private-use characters
/// (U+E000–U+E1FF) that stories use as markers are dropped, since a stray one would be read as a
/// marker without its payload.
pub fn plain(text: &str) -> Imported {
    let t = text.trim_start_matches('\u{FEFF}').replace("\r\n", "\n").replace('\r', "\n");
    let t = drop_story_markers(&t);
    let story = Story::with_text(designcraft_doc::StoryId(0), &t, Default::default());
    Imported { story, para_styles: vec![], char_styles: vec![], default_para: None, warnings: vec![], pictures: vec![], colors: vec![] }
}

/// `text` without the private-use characters (U+E000–U+E1FF) that stories use as markers: a
/// stray one in a source file would be read as a marker without its payload.
pub(crate) fn drop_story_markers(text: &str) -> String {
    designcraft_doc::without_markers(text).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_paragraphs() {
        let i = import("a.txt", b"\xEF\xBB\xBFOne\r\nTwo\rThree").unwrap();
        assert_eq!(i.story.text, "One\nTwo\nThree");
        assert_eq!(i.story.paras.len(), 3);
        assert!(is_text_file("Report.DOCX") && !is_text_file("a.png"));
        assert!(is_text_file("Budget.XLS") && !is_text_file("Macros.xlsm"));
        assert!(matches!(import("x.doc", b"\xD0\xCF"), Err(ImportError::Unsupported(_))));
    }

    #[test]
    fn xlsm_is_read_as_a_modern_workbook_not_legacy() {
        // #5203: a macro-enabled workbook (.xlsm) is the same OOXML package as a .xlsx — the
        // shared classifier reports it as LegacyExcel, so it must still route to the modern
        // reader, not be treated as BIFF .xls (or refused).
        assert_eq!(workbook_format("cards.xlsm", &[]), Some(Workbook::Xlsx));
        assert_eq!(workbook_format("cards.XLSM", &[]), Some(Workbook::Xlsx));
        assert!(is_spreadsheet("cards.xlsm", &[]));
        assert!(is_spreadsheet("cards.XLSM", &[]));
        // a genuine BIFF .xls still routes to the legacy reader, not the modern one.
        assert_eq!(workbook_format("budget.xls", &[]), Some(Workbook::Xls));
        assert_ne!(workbook_format("cards.xls", &[]), Some(Workbook::Xlsx));
    }

    #[test]
    fn xls_dispatches_by_extension_and_sniffing() {
        let book = craft_xls::testing::workbook(&[("Sheet1", vec![vec!["Item".into(), "4.5".into()]])]).unwrap();
        for name in ["prices.xls", "PRICES.XLS", "prices"] {
            let imp = import(name, &book).unwrap();
            let table = imp.story.tables.values().next().expect("a table");
            assert_eq!(table.cell(0, 0).unwrap().text.text, "Item");
            assert_eq!(table.cell(0, 1).unwrap().text.text, "4.5");
        }
        assert!(matches!(import("broken.xls", b"not an xls"), Err(ImportError::Corrupt(_))));
    }

    #[test]
    fn plain_text_drops_story_markers() {
        let i = import("a.txt", "a\u{E009}b\u{E000}c\u{E002}d".as_bytes()).unwrap();
        assert_eq!(i.story.text, "abcd");
    }

    #[test]
    fn markdown_headings_emphasis_tables_and_quotes() {
        let md = "# Capítulo\n\nTexto com **negrito** e *itálico*.\n\n> Citação.\n\n| A | B |\n|---|---|\n| 1 | 2 |\n";
        let i = import("cap.md", md.as_bytes()).unwrap();
        assert!(!i.story.text.contains('#') && !i.story.text.contains("**") && !i.story.text.contains('|'), "{}", i.story.text);
        assert!(i.story.text.starts_with("Capítulo"));
        let names: Vec<&str> = i.para_styles.iter().map(|s| s.name.as_str()).collect();
        assert!(names.iter().any(|n| n.contains("Heading")), "{names:?}");
        let style_of = |word: &str| i.story.text.find(word).map(|at| i.story.paras[i.story.para_at(at)].style.clone());
        assert!(style_of("Capítulo").is_some_and(|s| s.contains("Heading")), "{:?}", style_of("Capítulo"));
        let at = i.story.text.find("negrito").unwrap();
        assert_eq!(i.story.format_after(at).over.font_style.as_deref(), Some("Bold"));
        assert_eq!(style_of("Citação").as_deref(), Some("Quote"), "{names:?}");
        assert_eq!(i.story.tables.len(), 1, "the pipe table is a table, not text");
        let table = i.story.tables.values().next().unwrap();
        assert_eq!(table.cell(0, 1).unwrap().text.text.trim(), "B");
        assert_eq!(table.cell(1, 0).unwrap().text.text.trim(), "1");
        assert_eq!(import("cap.MARKDOWN", b"# T").unwrap().story.text.trim(), "T");
    }

    #[test]
    fn markdown_extension_story_markers_and_cr_lines() {
        assert!(is_text_file("notes.markdown") && is_text_file("NOTES.MD"));
        let md = "a\u{E002}b\n\n| A | B\u{E000} |\n|---|---|\n| 1\u{E009} | 2 |\n";
        let i = import("m.md", md.as_bytes()).unwrap();
        let table = i.story.tables.values().next().unwrap();
        let cells = [table.cell(0, 1).unwrap(), table.cell(1, 0).unwrap()];
        assert!(i.story.text.starts_with("ab"), "{:?}", i.story.text);
        assert!(cells.iter().all(|c| !c.text.text.chars().any(|ch| ('\u{E000}'..='\u{E1FF}').contains(&ch))));
        let headings = import("m.md", b"# One\r\r# Two\r").unwrap();
        assert!(headings.story.paras.len() >= 2, "a CR ends a line: {:?}", headings.story.text);
    }

    #[test]
    fn markdown_character_references_cannot_make_story_markers() {
        let md = "a&#xE002;b\n\n| A | B |\n|---|---|\n| x&#xE000;y | 2 |\n";
        let i = import("m.md", md.as_bytes()).unwrap();
        let table = i.story.tables.values().next().unwrap();
        assert!(i.story.text.starts_with("ab"), "{:?}", i.story.text);
        assert_eq!(table.cell(1, 0).unwrap().text.text.trim(), "xy");
    }

    #[test]
    fn markdown_tells_what_it_leaves_out() {
        let wide = format!("|{}\n|{}\n|{}\n", " c |".repeat(70), "---|".repeat(70), " d |".repeat(70));
        let i = import("wide.md", wide.as_bytes()).unwrap();
        assert!(i.warnings.iter().any(|w| w.contains("Markdown tables")), "{:?}", i.warnings);
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        for md in [format!("Hi ![alt](data:image/png;base64,{png}) there"), format!("| A |\n|---|\n| ![alt](data:image/png;base64,{png}) |\n")] {
            let i = import("pic.md", md.as_bytes()).unwrap();
            assert!(i.warnings.iter().any(|w| w.contains("Markdown file") && !w.contains("Word")), "{md}: {:?}", i.warnings);
        }
        assert!(import("plain.md", b"Just text").unwrap().warnings.is_empty());
        let i = import("link.md", b"See [the site](https://example.com) now").unwrap();
        assert!(i.warnings.iter().any(|w| w.contains("Link targets")), "{:?}", i.warnings);
        let i = import("anchor.md", b"<a id=\"top\"></a>\n\nJust text\n\n| A |\n|---|\n| <a name=\"x\"></a>b |\n").unwrap();
        assert!(i.warnings.is_empty(), "an anchor loses nothing: {:?}", i.warnings);
    }

    #[test]
    fn html_links_into_the_copied_page_are_reported_as_lost() {
        let lost = |html: &str| import_html(html).unwrap().warnings.iter().any(|w| w.contains("addresses were not imported"));
        assert!(lost("<p>see <a href=\"#section\">below</a></p>"));
        assert!(lost("<table><tr><td><a href=\"#section\">below</a></td></tr></table>"));
        assert!(!lost("<p><a id=\"top\"></a>no link</p>"));
    }

    #[test]
    fn oversized_or_malformed_html_tables_import_without_panic() {
        let nested = format!("{}deep", "<table><tr><td>".repeat(500));
        let wide = format!("<table><tr>{}</tr></table>", "<td>x".repeat(5_000));
        let unclosed = "<table><tr><td>a<td>b<tr><td>c".to_string();
        for html in [nested, wide, unclosed] {
            let i = import_html(&html).unwrap();
            assert!(!i.story.tables.is_empty(), "{}", &html[..40.min(html.len())]);
            for t in i.story.tables.values() {
                assert!(t.ncols() <= craft_wordmodel::table::MAX_COLS && t.nrows() <= craft_wordmodel::table::MAX_ROWS);
            }
        }
        // Many tables, each within its caps, that hold more cells together than one import builds:
        // each a row widened to the widest colspan the reader keeps (63), then one cell a row.
        let table = format!("<table><tr><td colspan=63>x</td></tr>{}</table>", "<tr><td>y</td></tr>".repeat(9));
        let many = table.repeat(MAX_HTML_CELLS / (10 * 63) + 1);
        assert!(matches!(import_html(&many), Err(ImportError::TooLarge(_))));
    }

    /// The cell budget holds for the whole import, not per table: ten tables, each well within the
    /// table caps, are refused together once their cells pass it, however the cells are asked for.
    #[test]
    fn clipboard_html_has_one_cell_budget_across_tables() {
        // Each table is 3 × 4 cells: twelve cell tags, or one row widened by a colspan, or rowspans.
        let tags = "<table><tr><td>a<td>b<td>c<td>d<tr><td>e<td>f<td>g<td>h<tr><td>i<td>j<td>k<td>l</table>".repeat(10);
        let colspan = "<table><tr><td colspan=4>a</td></tr><tr><td>b</td></tr><tr><td>c</td></tr></table>".repeat(10);
        let rowspan = "<table><tr><td rowspan=3>a<td>b<td>c<td>d<tr><td>e<td>f<td>g<tr><td>h<td>i<td>j</table>".repeat(10);
        for html in [&tags, &colspan, &rowspan] {
            let all = html::import_within(html, 120).unwrap();
            assert_eq!(all.story.tables.len(), 10, "within the budget every table comes in: {html}");
            assert!(all.story.tables.values().all(|t| (t.nrows(), t.ncols()) == (3, 4)), "{html}");
            assert!(matches!(html::import_within(html, 119), Err(ImportError::TooLarge(_))), "one cell over the budget: {html}");
        }
        // The cells the reader makes count too, where the table then keeps fewer (rows past its cap).
        let long = format!("<table>{}</table>", "<tr><td>x</td></tr>".repeat(designcraft_doc::table::MAX_TABLE_ROWS + 1));
        let budget = designcraft_doc::table::MAX_TABLE_ROWS;
        assert!(matches!(html::import_within(&long, budget), Err(ImportError::TooLarge(_))));
    }

    #[test]
    fn clipboard_html_keeps_its_text_and_merged_cells() {
        // The clipboard read already decoded the text: the markup's charset must not apply again.
        let html = r#"<html><head><meta charset="windows-1252"></head><body><table>
            <tr><th colspan="2">Head</th><th>Next</th></tr>
            <tr><td rowspan="2">café</td><td>b</td></tr>
            <tr><td>d</td></tr>
            </table></body></html>"#;
        let i = import_html(html).unwrap();
        let t = i.story.tables.values().next().unwrap();
        let at = |s: &str| {
            let mut cells = (0..t.nrows()).flat_map(|r| (0..t.ncols()).map(move |c| (r, c)));
            cells.find(|&(r, c)| t.cell(r, c).is_some_and(|x| x.text.text.trim() == s)).unwrap()
        };
        let (head, next, cafe, b, d) = (at("Head"), at("Next"), at("café"), at("b"), at("d"));
        let head_span = t.cell(head.0, head.1).unwrap().col_span as usize;
        assert!(head_span > 1, "the colspan is kept");
        assert_eq!(next, (head.0, head.1 + head_span), "the cell after the colspan follows it");
        let cafe_cell = t.cell(cafe.0, cafe.1).unwrap();
        assert!(cafe_cell.row_span > 1, "the rowspan is kept");
        let after_cafe = cafe.1 + cafe_cell.col_span as usize;
        assert_eq!(b.1, after_cafe, "the cell beside the rowspan follows it");
        assert_eq!(d, (cafe.0 + 1, after_cafe), "the next row's cell sits beside the rowspan");
    }

    #[test]
    fn plain_text_utf16() {
        let mut le = vec![0xFF, 0xFE];
        le.extend("Hi there".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(import("a.txt", &le).unwrap().story.text, "Hi there");
        let mut be = vec![0xFE, 0xFF];
        be.extend("Hi there".encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(import("a.txt", &be).unwrap().story.text, "Hi there");
    }
}
