//! Spreadsheet Import Options on the engine side: the `sheet` param of `file.place`, and what a
//! placed workbook brings into the document besides its story (swatches, pictures, table style).

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_doc::{Asset, AssetId, Document, ParaFormat, RowHeightMode, SheetAlign, SheetImport, SheetTable, Story, Table};
use designcraft_textimport::{Imported, ImportedPicture};
use serde_json::Value;

use super::bad;
use crate::Result;
use crate::cmd::paste_swatches::PasteSwatches;

/// `file.place`'s `sheet` param; absent or null gives the defaults.
pub(crate) fn param(p: &Value, cmd: &str) -> Result<SheetImport> {
    let mut out = SheetImport::default();
    let Some(o) = p.get("sheet").filter(|v| !v.is_null()) else { return Ok(out) };
    let o = o.as_object().ok_or_else(|| bad(cmd, "sheet must be an object"))?;
    // Names stay as given (a worksheet name may start or end with a space); all spaces is none.
    let text = |key: &str| -> Result<Option<String>> {
        match o.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(bad(cmd, format!("sheet.{key} must be a string"))),
        }
    };
    let flag = |key: &str, default: bool| -> Result<bool> {
        match o.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(bad(cmd, format!("sheet.{key} must be true or false"))),
        }
    };
    out.sheet = text("sheet")?;
    out.range = text("range")?.map(|r| r.trim().to_string());
    out.table_style = text("tableStyle")?.filter(|n| n != designcraft_doc::BASIC_TABLE);
    out.hidden = flag("hidden", out.hidden)?;
    out.pictures = flag("pictures", out.pictures)?;
    out.quotes = flag("quotes", out.quotes)?;
    if let Some(t) = o.get("table").filter(|v| !v.is_null()) {
        out.table = t
            .as_str()
            .and_then(SheetTable::parse)
            .ok_or_else(|| bad(cmd, "sheet.table must be formatted, unformatted, tabbedText or formattedOnce"))?;
    }
    if let Some(a) = o.get("align").filter(|v| !v.is_null()) {
        out.align = a.as_str().and_then(SheetAlign::parse).ok_or_else(|| bad(cmd, "sheet.align must be current, left, center or right"))?;
    }
    if let Some(d) = o.get("decimals").filter(|v| !v.is_null()) {
        let n = d.as_u64().filter(|n| *n <= u64::from(SheetImport::MAX_DECIMALS)).ok_or_else(|| bad(cmd, "sheet.decimals must be 0 to 15"))?;
        out.decimals = u8::try_from(n).ok();
    }
    Ok(out)
}

/// What [`adopt`] does when the table style the options name is not in the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MissingStyle {
    /// Refuse (File › Place, before anything changes).
    Fail,
    /// Use [Basic Table] and say so in the warnings (Update Link).
    Warn,
}

/// Refuses options the document can't honour, before anything changes.
pub(crate) fn check(d: &Document, sheet: &SheetImport, cmd: &str) -> Result<()> {
    if let Some(name) = unknown_style(d, sheet) {
        return Err(bad(cmd, format!("no table style \"{name}\"")));
    }
    Ok(())
}

/// The table style an unformatted table should get that the document doesn't have.
fn unknown_style<'a>(d: &Document, sheet: &'a SheetImport) -> Option<&'a str> {
    let name = sheet.table_style.as_deref().filter(|_| sheet.table == SheetTable::Unformatted)?;
    (!d.styles.table.iter().any(|t| t.name == name)).then_some(name)
}

/// Inside the place or update step: turns the import's colours into swatches and its pictures
/// into assets, renaming their uses in `imp.story`, and gives an unformatted table its table
/// style, [Basic Table] when the options name none ([`quotes`] curls the quotes). Returns the
/// warnings it adds.
pub(crate) fn adopt(d: &mut Document, imp: &mut Imported, sheet: &SheetImport, missing: MissingStyle) -> Result<Vec<String>> {
    let mut warnings = Vec::new();
    let mut style = sheet.table_style.as_deref().unwrap_or(designcraft_doc::BASIC_TABLE);
    if let Some(name) = unknown_style(d, sheet) {
        match missing {
            MissingStyle::Fail => return Err(bad("file.place", format!("no table style \"{name}\""))),
            MissingStyle::Warn => warnings.push(format!("table style \"{name}\" no longer exists")),
        }
        style = designcraft_doc::BASIC_TABLE;
    }
    if sheet.table == SheetTable::Unformatted {
        super::style_tables(d, &mut imp.story, style);
    }
    if !imp.colors.is_empty() {
        let mut swatches = PasteSwatches::new(d);
        let names: HashMap<String, String> = imp.colors.drain(..).map(|(name, color)| (name, swatches.color(d, color))).collect();
        let rename = |s: &mut String| {
            if let Some(n) = names.get(s.as_str()) {
                s.clone_from(n);
            }
        };
        for table in imp.story.tables.values_mut() {
            for cell in &mut Arc::make_mut(table).cells {
                rename(&mut cell.fill);
                for stroke in &mut cell.strokes {
                    rename(&mut stroke.color);
                }
                for run in &mut cell.text.chars {
                    if let Some(fill) = &mut run.format.over.fill {
                        rename(fill);
                    }
                }
            }
        }
    }
    let pictures = std::mem::take(&mut imp.pictures);
    if let Some(table) = imp.story.tables.values_mut().next().filter(|_| !pictures.is_empty()) {
        let table = Arc::make_mut(table);
        let unread = pictures.into_iter().filter(|p| !graphic_cell(d, table, p)).count();
        if unread > 0 {
            warnings.push(format!("{unread} pictures were not placed: the image could not be read"));
        }
    }
    Ok(warnings)
}

/// With the options' quotes on, curls the straight quotes of `story` and its tables' cells in the
/// document's default language. Every placed or updated import goes through it, a refreshed
/// Formatted on First Import table too.
pub(crate) fn quotes(d: &Document, story: &mut Story, sheet: &SheetImport) {
    if !sheet.quotes {
        return;
    }
    let marks = crate::cmd::text::quote_marks(&d.styles.resolve_para(&ParaFormat::default()).1.language);
    requote(story, marks);
    for table in story.tables.values_mut() {
        for cell in &mut Arc::make_mut(table).cells {
            requote(&mut cell.text, marks);
        }
    }
}

/// Puts the picture `p` into its cell of `table` as an embedded graphic, fitted proportionally;
/// a row that grows with its content is raised so the picture shows at the column's width.
/// `false` when the picture can't be read.
fn graphic_cell(d: &mut Document, table: &mut Table, p: &ImportedPicture) -> bool {
    let (Some((pw, ph)), Some((nw, nh))) = (designcraft_render::image_size(&p.bytes), designcraft_render::natural_size(&p.bytes, 0)) else {
        return false;
    };
    if !(nw.is_finite() && nh.is_finite() && nw > 0.0 && nh > 0.0) {
        return false;
    }
    raise_row(table, p, nw, nh);
    let Ok(xf) = crate::cmd::table::fit_in_cell(table, (p.row, p.col), (nw, nh), designcraft_doc::Fitting::FitProportionally, "file.place") else {
        return false;
    };
    let mut asset = Asset {
        name: format!("Spreadsheet picture R{}C{}", p.row + 1, p.col + 1),
        mime: designcraft_render::image_mime(&p.bytes).to_string(),
        pixels: Some((pw, ph)),
        ..Default::default()
    };
    // Embedded, so there is no linked file to prepare.
    let _ = crate::cmd::links::give_placed(&mut asset, p.bytes.clone(), None, true, None);
    let fresh = AssetId(d.alloc());
    let aid = d.add_asset(Asset { id: fresh, ..asset });
    let Some(cell) = table.cell_mut(p.row, p.col) else { return false };
    // The colour policy applies as it does to a picture placed into a cell.
    let color = crate::cmd::file::policy_color(&p.bytes);
    cell.graphic =
        Some(designcraft_doc::Graphic { color, ..crate::cmd::table::cell_graphic(aid, (nw, nh), xf, designcraft_doc::Fitting::FitProportionally) });
    true
}

/// Raises the one row of `p`'s cell, when it grows with its content, so a picture of natural size
/// `nw` by `nh` shows at the cell's width.
fn raise_row(table: &mut Table, p: &ImportedPicture, nw: f64, nh: f64) {
    let Some(cell) = table.cell(p.row, p.col) else { return };
    if cell.row_span > 1 {
        return;
    }
    let cs = cell.col_span.max(1) as usize;
    let ins = cell.insets;
    let w: f64 = table.columns.get(p.col..p.col.saturating_add(cs).min(table.ncols())).map_or(0.0, |c| c.iter().map(|x| x.width).sum());
    let want = (w - ins[1] - ins[3]).max(1.0) * nh / nw + ins[0] + ins[2];
    if let Some(row) = table.rows.get_mut(p.row).filter(|r| r.mode == RowHeightMode::AtLeast && r.height < want) {
        row.height = want;
    }
}

/// Straight quotes in `story` as `marks`, the story starting as if after a space. Curling swaps
/// characters one for one, so each run keeps its characters and takes their new byte length.
fn requote(story: &mut Story, marks: [char; 4]) {
    if !story.text.contains(['"', '\'']) {
        return;
    }
    let curled = crate::cmd::text::curl_quotes(&story.text, ' ', marks);
    let (mut was, mut now) = (story.text.chars(), curled.chars());
    for run in &mut story.chars {
        let (mut left, mut len) = (run.len, 0);
        while left > 0 {
            let (Some(a), Some(b)) = (was.next(), now.next()) else { break };
            left = left.saturating_sub(a.len_utf8());
            len += b.len_utf8();
        }
        run.len = len;
    }
    story.text = curled;
    story.rev = story.rev.wrapping_add(1);
}

#[cfg(test)]
mod picture_tests {
    use designcraft_doc::build::NewDocument;
    use designcraft_doc::{ImageColor, ImageProfile, Table};
    use designcraft_textimport::ImportedPicture;

    /// A spreadsheet picture follows the colour policy as a picture placed into a cell does: with
    /// RGB set to convert, it is read with the document's profile.
    #[test]
    fn a_spreadsheet_picture_follows_the_colour_policy() {
        let _settings = crate::colormgmt::lock_settings();
        let mut s = crate::Session::new();
        s.execute("color.settings", &serde_json::json!({"enabled": true, "rgbPolicy": "convert"})).unwrap();
        let bytes = designcraft_render::Rendered { width: 4, height: 4, pixels: [200, 90, 30, 255].repeat(16) }.to_png();
        let mut d = designcraft_doc::Document::new(&NewDocument::default());
        let mut table = Table::new(1, 1, 1, 0, 0, 100.0);
        assert!(super::graphic_cell(&mut d, &mut table, &ImportedPicture { row: 0, col: 0, mime: "image/png".into(), bytes }));
        let color = table.cell(0, 0).and_then(|c| c.graphic.as_ref()).and_then(|g| g.color.clone());
        assert_eq!(color, Some(ImageColor { profile: ImageProfile::DocumentDefault, intent: None }));
    }
}
