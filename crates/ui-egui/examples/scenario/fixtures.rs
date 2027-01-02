//! Generated input files for scenarios (`fixture = "<name>"`): spreadsheets and a Word document
//! written here as raw OOXML / ODF XML from this module's own data, so no third-party file is
//! checked in (AGENTS.md rule 24). The readers the app uses (craft-xlsx, craft-ods, craft-docx)
//! must accept them.
//!
//! The `Prices` sheet of `prices.xlsx` and `prices.ods`:
//!
//! ```text
//!      A               B           C (€)    D         E (Text format)
//!  1   Prices 2026     (A1:B1 merged)
//!  2   Item            Date        Price    Ratio     ID
//!  3   Apple           2026-01-15  1.50     3.14159   00123 (text)
//!  4   Pear            2026-02-01  2.25     2.71828   42 (number)
//!  5   Plum            2026-03-10  0.99     1.41421   00456   (row hidden; xlsx only)
//!  6   Fig (bold, yellow fill)
//!                      2026-04-20  3.10     1.73205   00789
//! ```
//!
//! `Table1` names `Prices!A2:D4`. In the xlsx an 8 × 8 blue PNG is anchored at G3, an empty cell.
//! `prices-v2.xlsx` is the same with Pear's price 2.50 and a row `Kiwi` added under Fig.
//! `Sheet1` (both formats) holds three rows of text: `Name, Note` / `Alpha, first` / `Beta, second`.
//! `table2x2.docx`: the paragraph "Before the table." and a 2 × 2 table A1, B1 / A2, B2.

use std::io::Write;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

/// The fixtures this module writes.
pub const NAMES: &[&str] = &["prices.xlsx", "prices-v2.xlsx", "prices.ods", "table2x2.docx"];

/// Writes fixture `name` into `dir` (as file `as_name` if given, overwriting) and returns its path.
pub fn write(name: &str, as_name: Option<&str>, dir: &Path) -> Result<PathBuf, String> {
    let parts = match name {
        "prices.xlsx" => xlsx(false),
        "prices-v2.xlsx" => xlsx(true),
        "prices.ods" => ods(),
        "table2x2.docx" => docx(),
        other => return Err(format!("no fixture named {other} (known: {})", NAMES.join(", "))),
    };
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(as_name.unwrap_or(name));
    let bytes = zip_parts(&parts).map_err(|e| format!("{name}: {e}"))?;
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// One part of a package: its name, its bytes and whether it is stored uncompressed (an ODF
/// `mimetype` must be the first entry, stored).
struct Part {
    name: &'static str,
    bytes: Vec<u8>,
    stored: bool,
}

fn part(name: &'static str, text: impl Into<String>) -> Part {
    Part { name, bytes: text.into().into_bytes(), stored: false }
}

fn zip_parts(parts: &[Part]) -> zip::result::ZipResult<Vec<u8>> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for p in parts {
        let method = if p.stored { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
        z.start_file(p.name, SimpleFileOptions::default().compression_method(method))?;
        z.write_all(&p.bytes)?;
    }
    Ok(z.finish()?.into_inner())
}

/// An 8 × 8 solid blue PNG made for these fixtures.
const BLUE_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08,
    0x08, 0x02, 0x00, 0x00, 0x00, 0x4b, 0x6d, 0x29, 0xdc, 0x00, 0x00, 0x00, 0x11, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xd0, 0xa8, 0x38, 0x81,
    0x15, 0x31, 0x0c, 0x2d, 0x09, 0x00, 0x02, 0xd5, 0x5a, 0x01, 0xc4, 0x91, 0x7b, 0xad, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42,
    0x60, 0x82,
];

/// A data row of the Prices sheet: item, ISO date, its spreadsheet serial (days since 1899-12-30),
/// price, ratio, and the ID (text, or a number).
struct Row {
    item: &'static str,
    date: &'static str,
    serial: u32,
    price: f64,
    /// As written in the file: long decimals kept digit for digit.
    ratio: &'static str,
    id: Id,
    hidden: bool,
    marked: bool,
}

enum Id {
    Text(&'static str),
    Number(f64),
}

fn rows(v2: bool) -> Vec<Row> {
    let r = |item, date, serial, price, ratio, id| Row { item, date, serial, price, ratio, id, hidden: false, marked: false };
    let mut rows = vec![
        r("Apple", "2026-01-15", 46037, 1.5, "3.14159", Id::Text("00123")),
        r("Pear", "2026-02-01", 46054, if v2 { 2.5 } else { 2.25 }, "2.71828", Id::Number(42.0)),
        Row { hidden: true, ..r("Plum", "2026-03-10", 46091, 0.99, "1.41421", Id::Text("00456")) },
        Row { marked: true, ..r("Fig", "2026-04-20", 46132, 3.1, "1.73205", Id::Text("00789")) },
    ];
    if v2 {
        rows.push(r("Kiwi", "2026-05-05", 46147, 0.75, "1.61803", Id::Text("00999")));
    }
    rows
}

const HEADER: [&str; 5] = ["Item", "Date", "Price", "Ratio", "ID"];
const SHEET1: [[&str; 2]; 3] = [["Name", "Note"], ["Alpha", "first"], ["Beta", "second"]];
const TITLE: &str = "Prices 2026";

// ---- xlsx ----

const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_PKG_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const RT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Shared strings, in first-use order.
#[derive(Default)]
struct Sst(Vec<String>);

impl Sst {
    fn idx(&mut self, s: &str) -> usize {
        self.0.iter().position(|x| x == s).unwrap_or_else(|| {
            self.0.push(s.to_string());
            self.0.len() - 1
        })
    }
    fn cell(&mut self, r: &str, s: &str, style: u32) -> String {
        format!(r#"<c r="{r}" t="s"{}><v>{}</v></c>"#, style_attr(style), self.idx(s))
    }
}

fn style_attr(style: u32) -> String {
    if style == 0 { String::new() } else { format!(r#" s="{style}""#) }
}

fn num(r: &str, v: f64, style: u32) -> String {
    format!(r#"<c r="{r}"{}><v>{v}</v></c>"#, style_attr(style))
}

// Cell formats (cellXfs indices) of styles.xml.
const XF_DATE: u32 = 1;
const XF_EURO: u32 = 2;
const XF_TEXT: u32 = 3;
const XF_MARKED: u32 = 4;

fn xlsx(v2: bool) -> Vec<Part> {
    let mut sst = Sst::default();
    let sheet1_rows: String = SHEET1
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let n = i + 1;
            format!(r#"<row r="{n}">{}{}</row>"#, sst.cell(&format!("A{n}"), row[0], 0), sst.cell(&format!("B{n}"), row[1], 0))
        })
        .collect();
    let mut data = format!(r#"<row r="1">{}</row>"#, sst.cell("A1", TITLE, 0));
    let cols = ["A", "B", "C", "D", "E"];
    data.push_str(r#"<row r="2">"#);
    for (c, h) in cols.iter().zip(HEADER) {
        data.push_str(&sst.cell(&format!("{c}2"), h, 0));
    }
    data.push_str("</row>");
    let body = rows(v2);
    for (i, row) in body.iter().enumerate() {
        let n = i + 3;
        let hidden = if row.hidden { r#" hidden="1""# } else { "" };
        let item_style = if row.marked { XF_MARKED } else { 0 };
        let id = match row.id {
            Id::Text(t) => sst.cell(&format!("E{n}"), t, XF_TEXT),
            Id::Number(v) => num(&format!("E{n}"), v, XF_TEXT),
        };
        data.push_str(&format!(
            r#"<row r="{n}"{hidden}>{}{}{}<c r="D{n}"><v>{}</v></c>{id}</row>"#,
            sst.cell(&format!("A{n}"), row.item, item_style),
            num(&format!("B{n}"), row.serial.into(), XF_DATE),
            num(&format!("C{n}"), row.price, XF_EURO),
            row.ratio,
        ));
    }
    let last = body.len() + 2;
    let sheet1 = format!(
        r#"{XML_DECL}<worksheet xmlns="{NS_MAIN}" xmlns:r="{NS_R}"><dimension ref="A1:B3"/><sheetData>{sheet1_rows}</sheetData></worksheet>"#
    );
    let prices = format!(
        r#"{XML_DECL}<worksheet xmlns="{NS_MAIN}" xmlns:r="{NS_R}"><dimension ref="A1:E{last}"/><cols><col min="1" max="1" width="14" customWidth="1"/><col min="2" max="2" width="12" customWidth="1"/></cols><sheetData>{data}</sheetData><mergeCells count="1"><mergeCell ref="A1:B1"/></mergeCells><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/><drawing r:id="rId1"/></worksheet>"#
    );
    let strings: String = sst.0.iter().map(|s| format!("<si><t>{}</t></si>", xml_escape(s))).collect();
    let n = sst.0.len();
    let shared = format!(r#"{XML_DECL}<sst xmlns="{NS_MAIN}" count="{n}" uniqueCount="{n}">{strings}</sst>"#);
    let styles = format!(
        r#"{XML_DECL}<styleSheet xmlns="{NS_MAIN}"><numFmts count="2"><numFmt numFmtId="164" formatCode="&quot;€&quot;#,##0.00"/><numFmt numFmtId="165" formatCode="yyyy\-mm\-dd"/></numFmts><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/><bgColor indexed="64"/></patternFill></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="5"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="49" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#
    );
    let workbook = format!(
        r#"{XML_DECL}<workbook xmlns="{NS_MAIN}" xmlns:r="{NS_R}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/><sheet name="Prices" sheetId="2" r:id="rId2"/></sheets><definedNames><definedName name="Table1">Prices!$A$2:$D$4</definedName></definedNames></workbook>"#
    );
    let workbook_rels = format!(
        r#"{XML_DECL}<Relationships xmlns="{NS_PKG_RELS}"><Relationship Id="rId1" Type="{RT}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{RT}/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="{RT}/styles" Target="styles.xml"/><Relationship Id="rId4" Type="{RT}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#
    );
    let sheet2_rels = format!(
        r#"{XML_DECL}<Relationships xmlns="{NS_PKG_RELS}"><Relationship Id="rId1" Type="{RT}/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#
    );
    // The picture: one cell anchor at G3 (column 6, row 2, zero-based), 8 × 8 px = 76200 EMU.
    let drawing = format!(
        r#"{XML_DECL}<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{NS_R}"><xdr:oneCellAnchor><xdr:from><xdr:col>6</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>2</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:ext cx="76200" cy="76200"/><xdr:pic><xdr:nvPicPr><xdr:cNvPr id="2" name="Picture 1" descr="blue square"/><xdr:cNvPicPr><a:picLocks noChangeAspect="1"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="76200" cy="76200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic><xdr:clientData/></xdr:oneCellAnchor></xdr:wsDr>"#
    );
    let drawing_rels = format!(
        r#"{XML_DECL}<Relationships xmlns="{NS_PKG_RELS}"><Relationship Id="rId1" Type="{RT}/image" Target="../media/image1.png"/></Relationships>"#
    );
    let content_types = format!(
        r#"{XML_DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/><Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/></Types>"#
    );
    let root_rels = format!(
        r#"{XML_DECL}<Relationships xmlns="{NS_PKG_RELS}"><Relationship Id="rId1" Type="{RT}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    );
    vec![
        part("[Content_Types].xml", content_types),
        part("_rels/.rels", root_rels),
        part("xl/workbook.xml", workbook),
        part("xl/_rels/workbook.xml.rels", workbook_rels),
        part("xl/styles.xml", styles),
        part("xl/sharedStrings.xml", shared),
        part("xl/worksheets/sheet1.xml", sheet1),
        part("xl/worksheets/sheet2.xml", prices),
        part("xl/worksheets/_rels/sheet2.xml.rels", sheet2_rels),
        part("xl/drawings/drawing1.xml", drawing),
        part("xl/drawings/_rels/drawing1.xml.rels", drawing_rels),
        Part { name: "xl/media/image1.png", bytes: BLUE_PNG.to_vec(), stored: false },
    ]
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

// ---- ods ----

fn ods_text(s: &str, style: Option<&str>) -> String {
    let style = style.map(|s| format!(r#" table:style-name="{s}""#)).unwrap_or_default();
    format!(r#"<table:table-cell{style} office:value-type="string"><text:p>{}</text:p></table:table-cell>"#, xml_escape(s))
}

fn ods() -> Vec<Part> {
    let sheet1: String =
        SHEET1.iter().map(|row| format!("<table:table-row>{}{}</table:table-row>", ods_text(row[0], None), ods_text(row[1], None))).collect();
    let mut prices = format!(
        r#"<table:table-row><table:table-cell office:value-type="string" table:number-columns-spanned="2" table:number-rows-spanned="1"><text:p>{TITLE}</text:p></table:table-cell><table:covered-table-cell/></table:table-row>"#
    );
    prices.push_str("<table:table-row>");
    for h in HEADER {
        prices.push_str(&ods_text(h, None));
    }
    prices.push_str("</table:table-row>");
    for row in rows(false) {
        let id = match row.id {
            Id::Text(t) => ods_text(t, Some("ceText")),
            Id::Number(v) => format!(
                r#"<table:table-cell table:style-name="ceText" office:value-type="float" office:value="{v}"><text:p>{v}</text:p></table:table-cell>"#
            ),
        };
        prices.push_str(&format!(
            r#"<table:table-row>{}<table:table-cell table:style-name="ceDate" office:value-type="date" office:date-value="{d}"><text:p>{d}</text:p></table:table-cell><table:table-cell table:style-name="ceEuro" office:value-type="currency" office:currency="EUR" office:value="{p}"><text:p>€{p:.2}</text:p></table:table-cell><table:table-cell office:value-type="float" office:value="{r}"><text:p>{r}</text:p></table:table-cell>{id}</table:table-row>"#,
            ods_text(row.item, row.marked.then_some("ceMarked")),
            d = row.date,
            p = row.price,
            r = row.ratio,
        ));
    }
    let content = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:number="urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0" office:version="1.3"><office:automatic-styles><number:date-style style:name="N1"><number:year number:style="long"/><number:text>-</number:text><number:month number:style="long"/><number:text>-</number:text><number:day number:style="long"/></number:date-style><number:currency-style style:name="N2"><number:currency-symbol>€</number:currency-symbol><number:number number:decimal-places="2" number:min-integer-digits="1" number:grouping="true"/></number:currency-style><number:text-style style:name="N3"><number:text-content/></number:text-style><style:style style:name="ceDate" style:family="table-cell" style:data-style-name="N1"/><style:style style:name="ceEuro" style:family="table-cell" style:data-style-name="N2"/><style:style style:name="ceText" style:family="table-cell" style:data-style-name="N3"/><style:style style:name="ceMarked" style:family="table-cell"><style:table-cell-properties fo:background-color="#ffff00"/><style:text-properties fo:font-weight="bold"/></style:style></office:automatic-styles><office:body><office:spreadsheet><table:table table:name="Sheet1"><table:table-column table:number-columns-repeated="2"/>{sheet1}</table:table><table:table table:name="Prices"><table:table-column table:number-columns-repeated="5"/>{prices}</table:table><table:named-expressions><table:named-range table:name="Table1" table:base-cell-address="$Prices.$A$2" table:cell-range-address="$Prices.$A$2:.$D$4"/></table:named-expressions></office:spreadsheet></office:body></office:document-content>"##
    );
    let manifest = r#"<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>"#;
    vec![
        Part { name: "mimetype", bytes: b"application/vnd.oasis.opendocument.spreadsheet".to_vec(), stored: true },
        part("content.xml", content),
        part("META-INF/manifest.xml", manifest),
    ]
}

// ---- docx ----

fn docx() -> Vec<Part> {
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let cell = |t: &str| format!(r#"<w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>"#);
    let row = |a: &str, b: &str| format!("<w:tr>{}{}</w:tr>", cell(a), cell(b));
    let document = format!(
        r#"{XML_DECL}<w:document xmlns:w="{w}"><w:body><w:p><w:r><w:t>Before the table.</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblW w:w="4800" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="000000"/><w:left w:val="single" w:sz="4" w:space="0" w:color="000000"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="000000"/><w:right w:val="single" w:sz="4" w:space="0" w:color="000000"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="000000"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="000000"/></w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="2400"/><w:gridCol w:w="2400"/></w:tblGrid>{}{}</w:tbl><w:p/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#,
        row("A1", "B1"),
        row("A2", "B2"),
    );
    let content_types = format!(
        r#"{XML_DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#
    );
    let root_rels = format!(
        r#"{XML_DECL}<Relationships xmlns="{NS_PKG_RELS}"><Relationship Id="rId1" Type="{RT}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    vec![part("[Content_Types].xml", content_types), part("_rels/.rels", root_rels), part("word/document.xml", document)]
}
