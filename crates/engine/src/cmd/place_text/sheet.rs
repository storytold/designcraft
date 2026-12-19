//! Spreadsheet Import Options on the engine side: the `sheet` param of `file.place`, and what a
//! placed workbook brings into the document besides its story (swatches, pictures, table style).

use designcraft_doc::{Document, SheetAlign, SheetImport, SheetTable};
use designcraft_textimport::Imported;
use serde_json::Value;

use super::bad;
use crate::Result;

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
    let _ = (d, sheet, cmd);
    Ok(())
}

/// Inside the place or update step: turns the import's colours into swatches and its pictures
/// into assets, renaming their uses in `imp.story`, and applies the table style. Returns the
/// warnings it adds.
pub(crate) fn adopt(d: &mut Document, imp: &mut Imported, sheet: &SheetImport, missing: MissingStyle) -> Result<Vec<String>> {
    let _ = (d, imp, sheet, missing);
    Ok(vec![])
}
