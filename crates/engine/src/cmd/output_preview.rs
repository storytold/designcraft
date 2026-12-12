//! Print preview: one sheet of the PDF that File › Print or Export PDF would write, rasterised.

use serde_json::{Value, json};

use super::bad;
use super::print::PageOrder;
use crate::{Result, Session};

const ID: &str = "file.outputPreview";
const DEFAULT_SIDE: u64 = 800;
const MAX_SIDE: u64 = 2048;

pub(super) fn output_preview(s: &mut Session, p: &Value) -> Result<Value> {
    let d = &s.doc()?.doc;
    let page_count = d.page_count();
    let opts = super::export::options(p, page_count)?;
    // The pages in the order they come out: the layouts' or the range's, then File › Print's order.
    let base = match p.get("layouts") {
        None | Some(Value::Null) => opts.pages.clone(),
        Some(v) => {
            let names: Vec<String> = serde_json::from_value(v.clone()).map_err(|_| bad(ID, "`layouts` is a list of layout names"))?;
            Some(super::export_batch::layout_pages(ID, d, &names)?.into_iter().flat_map(|(_, pages)| pages).collect())
        }
    };
    let pages = PageOrder::parse(p)?.apply(base.as_deref(), page_count)?.or(base).unwrap_or_else(|| (0..page_count).collect());
    // A sheet is a page, or a whole spread shown once, where its first chosen page falls.
    let mut spreads = Vec::new();
    let sheets: Vec<usize> = pages
        .into_iter()
        .filter(|&page| {
            if !opts.spreads {
                return true;
            }
            let Some((spread, _)) = d.page_loc(page) else { return false };
            let new = !spreads.contains(&spread);
            spreads.push(spread);
            new
        })
        .collect();
    let sheet = match p.get("sheet") {
        None | Some(Value::Null) => 1,
        Some(v) => v.as_u64().ok_or_else(|| bad(ID, "`sheet` is a number, from 1"))?,
    };
    let page = usize::try_from(sheet)
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|n| sheets.get(n))
        .copied()
        .ok_or_else(|| bad(ID, format!("no sheet {sheet}: there are {}", sheets.len())))?;
    let max_side = p.get("maxSide").and_then(Value::as_u64).unwrap_or(DEFAULT_SIDE).clamp(16, MAX_SIDE) as u32;

    let mut params = p.clone();
    if let Some(o) = params.as_object_mut() {
        o.insert("pages".into(), json!([page.saturating_add(1)]));
    }
    let pdf = super::export::pdf_export(s, &params)?;
    let image = designcraft_render::render_pdf_page(&pdf.bytes, 0, max_side).ok_or_else(|| bad(ID, "the sheet could not be drawn"))?;
    let gray = p.get("grayscale").and_then(Value::as_bool).unwrap_or(false);
    // Over white paper (the pixels are premultiplied).
    let pixels = image
        .data()
        .iter()
        .flat_map(|c| {
            let paper = 255 - c.a;
            let [r, g, b] = [c.r, c.g, c.b].map(|v| v.saturating_add(paper));
            if gray {
                let l = ((u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000) as u8;
                [l, l, l, 255]
            } else {
                [r, g, b, 255]
            }
        })
        .collect();
    let (width, height) = (u32::from(image.width()), u32::from(image.height()));
    let png = designcraft_render::Rendered { width, height, pixels }.to_png();
    Ok(
        json!({"sheet": sheet, "sheets": sheets.len(), "width": width, "height": height, "base64": crate::cmd::base64_encode(&png), "warnings": pdf.warnings}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_follows_the_page_range_spreads_and_marks() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 5, "facingPages": true})).unwrap();
        let mut preview = |p: Value| s.execute("file.outputPreview", &p);
        let all = preview(json!({})).unwrap();
        assert_eq!(all["sheets"], 5);
        assert!(crate::cmd::base64_decode(all["base64"].as_str().unwrap()).starts_with(b"\x89PNG"));
        assert_eq!(preview(json!({"pages": "2-3"})).unwrap()["sheets"], 2);
        // Pages 2 and 3 share a spread: one sheet, wider than a page.
        let spread = preview(json!({"pages": "2-3", "spreads": true})).unwrap();
        assert_eq!(spread["sheets"], 1);
        let shape = |r: &Value| r["width"].as_f64().unwrap() / r["height"].as_f64().unwrap();
        assert!(shape(&spread) > shape(&all));
        // Marks add paper around the page.
        assert_ne!(preview(json!({"marks": true})).unwrap()["base64"], all["base64"]);
        assert!(preview(json!({"sheet": 6})).is_err());
        assert!(preview(json!({"sheet": 0})).is_err());
    }
}
