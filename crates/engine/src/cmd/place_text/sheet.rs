//! Spreadsheet Import Options on the engine side: the `sheet` param of `file.place`, and what a
//! placed workbook brings into the document besides its story (swatches, pictures, table style).

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_doc::{Asset, AssetId, Document, Fitting, Graphic, ParaFormat, RowHeightMode, SheetAlign, SheetImport, SheetTable, Story, Table};
use designcraft_geom::{Affine, Rect};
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
    let text = |key: &str| -> Result<Option<String>> {
        match o.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.trim().to_string())),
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
    out.range = text("range")?;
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
/// into assets, renaming their uses in `imp.story`, applies the table style, and curls quotes.
/// Returns the warnings it adds.
pub(crate) fn adopt(d: &mut Document, imp: &mut Imported, sheet: &SheetImport, missing: MissingStyle) -> Result<Vec<String>> {
    let mut warnings = Vec::new();
    if let Some(name) = unknown_style(d, sheet) {
        match missing {
            MissingStyle::Fail => return Err(bad("file.place", format!("no table style \"{name}\""))),
            MissingStyle::Warn => warnings.push(format!("table style \"{name}\" no longer exists")),
        }
    } else if let Some(name) = sheet.table_style.as_deref().filter(|_| sheet.table == SheetTable::Unformatted) {
        let style = d.styles.resolve_table_style(name);
        for table in imp.story.tables.values_mut() {
            style.apply_to(Arc::make_mut(table), &d.styles.cell);
        }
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
    if sheet.quotes {
        let marks = crate::cmd::text::quote_marks(&d.styles.resolve_para(&ParaFormat::default()).1.language);
        requote(&mut imp.story, marks);
        for table in imp.story.tables.values_mut() {
            for cell in &mut Arc::make_mut(table).cells {
                requote(&mut cell.text, marks);
            }
        }
    }
    Ok(warnings)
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
    let Some(cell) = table.cell(p.row, p.col) else { return false };
    let (rs, cs) = (cell.row_span.max(1) as usize, cell.col_span.max(1) as usize);
    let ins = cell.insets;
    let rows = p.row..p.row.saturating_add(rs).min(table.nrows());
    let w: f64 = table.columns.get(p.col..p.col.saturating_add(cs).min(table.ncols())).map_or(0.0, |c| c.iter().map(|x| x.width).sum());
    let bw = (w - ins[1] - ins[3]).max(1.0);
    let want = bw * nh / nw + ins[0] + ins[2];
    let tall: f64 = table.rows.get(rows.clone()).map_or(0.0, |r| r.iter().map(|x| x.height).sum());
    if rs == 1
        && tall < want
        && let Some(row) = table.rows.get_mut(p.row).filter(|r| r.mode == RowHeightMode::AtLeast)
    {
        row.height = want;
    }
    let h: f64 = table.rows.get(rows).map_or(0.0, |r| r.iter().map(|x| x.height).sum());
    let bh = (h - ins[0] - ins[2]).max(1.0);
    let k = (bw / nw).min(bh / nh);
    let xf = Affine::translate(((bw - nw * k) / 2.0, (bh - nh * k) / 2.0)) * Affine::scale(k);
    if crate::cmd::file::validate_placement((nw, nh), Rect::new(0.0, 0.0, bw, bh), xf, "file.place").is_err() {
        return false;
    }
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
    cell.graphic = Some(Graphic {
        layer_options: None,
        asset: aid,
        size: (nw, nh),
        xf,
        clip: None,
        auto_fit: Fitting::FitProportionally,
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        fill: Default::default(),
    });
    true
}

/// Straight quotes in `story` as `marks`, each story starting as if after a space; the runs keep
/// their formatting.
fn requote(story: &mut Story, marks: [char; 4]) {
    if !story.text.contains(['"', '\'']) {
        return;
    }
    let curled = crate::cmd::text::curl_quotes(&story.text, ' ', marks);
    let changed: Vec<(usize, char, char)> =
        story.text.char_indices().zip(curled.chars()).filter(|((_, a), b)| a != b).map(|((i, a), b)| (i, a, b)).collect();
    // From the end, so the offsets before each change stay valid.
    for (at, was, now) in changed.into_iter().rev() {
        story.replace(at..at + was.len_utf8(), now.encode_utf8(&mut [0; 4]));
    }
}
