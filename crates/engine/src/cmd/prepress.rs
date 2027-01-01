//! Window › Output › Separations Preview and Flattener Preview, for automation: the plates a
//! spread's print PDF prints, with ink coverage and the areas over an ink limit, and the areas
//! and objects the transparency flattener rasterises.

use std::ops::RangeInclusive;

use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc};
use crate::separations::{Overlay, RICH_BLACK_START};
use crate::{Result, Session};

const ID: &str = "ink.separations";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "ink.separations", "Separations Preview", [], None,
        "{page?: 1-based page position (default 1; its spread is separated), dpi?: 9–300 (default 72; lowered to fit 4 megapixels and 8192 pixels a side per plate, as for an A5 page or larger at 300; `dpi` then gives the value used, and a warning says so when it is more than 0.1 dpi lower), inkLimit?: percent (0 or more; inks entered at percentages that add up to it are not over it, though a plate, which holds 255 steps per ink, can read a little more), richBlack?: percent (50–100; marks areas with Black from this percentage and any Cyan, Magenta or Yellow under it; not with inkLimit), standard?: none|x4|a2b, compressImages?: bool, flatten?: high|medium|low|ppi (as file.exportPdf), show?: [ink names] (only these count as shown; statistics, the ink limit and rich black still cover every ink)} — the spread exported as Export PDF prints it and separated → {spread, dpi, width, height, conversion, inks: [{name, spot, print (the Ink Manager's print setting, which file.print with colorMode separations follows; this preview still shows and measures the plate), max, mean, area} (percent)], shown?: [names of the plates `show` shows], unseparated: [spot names past 32], maxTotal, maxTotalAt?: [x, y] (pt, spread), overLimit?: {limit, pixels, severe (pixels 50 points or more over), worst (the highest total percent over the limit; null when none is), regions: [{x, y, width, height}] (pt, spread; the largest 256)}, richBlack?: {start, pixels, regions (as overLimit)}, warnings}",
        has_doc, separations),
        cmd!(query "file.flattenerPreview", "Flattener Preview", [], None,
        "{flatten?: high|medium|low|ppi (as file.exportPdf; default medium; the preview shows only the effect of the resolution: a settings object's members other than gradientPpi are ignored, without a warning here), page?: 1-based page position (default: every spread)} — what Export PDF's transparency flattener rasterises → {ppi, spreads: [{spread, whole (one image of the spread with its bleed, for transparent parent items), regions: [{x, y, width, height}] (pt, spread), transparent: [ids], affected: [ids] (drawn into the regions)}]}; parent items are listed by their ids on the parent; an object on a layer that doesn't print makes no region (export's image of it doesn't print), though export's warning counts it",
        has_doc, flattener_preview),
    ]
}

const PREVIEW: &str = "file.flattenerPreview";

fn flattener_preview(s: &mut Session, p: &Value) -> Result<Value> {
    let d = &s.doc()?.doc;
    let settings = match p.get("flatten") {
        None | Some(Value::Null) => crate::flattener::builtin("medium").map(|(_, settings)| settings).unwrap_or_default(),
        _ => super::export::flatten_settings(s, PREVIEW, p)?
            .ok_or_else(|| bad(PREVIEW, "`flatten`: preset name, ppi 36 to 1200 or settings object"))?,
    };
    let ppi = crate::flattener::renderer_ppi(&settings);
    let spreads: Vec<usize> = match p.get("page") {
        None | Some(Value::Null) => (0..d.spreads.len()).collect(),
        Some(v) => {
            let page = v
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| (1..=d.page_count()).contains(n))
                .ok_or_else(|| bad(PREVIEW, format!("bad page {v}")))?;
            vec![d.page_loc(page - 1).ok_or_else(|| bad(PREVIEW, format!("bad page {v}")))?.0]
        }
    };
    let ids = |v: &[(designcraft_doc::ItemId, designcraft_geom::Rect)]| {
        let mut seen = std::collections::HashSet::new();
        v.iter().map(|(id, _)| id.0).filter(|id| seen.insert(*id)).collect::<Vec<u64>>()
    };
    let out: Vec<Value> = spreads
        .into_iter()
        .map(|si| {
            let pv = crate::flattener::preview_spread(d, si, ppi);
            let regions: Vec<Value> = pv.regions.iter().map(|r| json!({"x": r.x0, "y": r.y0, "width": r.width(), "height": r.height()})).collect();
            json!({"spread": si, "whole": pv.whole, "regions": regions, "transparent": ids(&pv.transparent), "affected": ids(&pv.affected)})
        })
        .collect();
    Ok(json!({"ppi": ppi, "spreads": out}))
}

/// What `inkLimit` or `richBlack` marks.
fn overlay(p: &Value) -> Result<Overlay> {
    let percent = |key: &str, range: RangeInclusive<f64>, refusal: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|v| range.contains(v)).map(|v| Some((v as f32).min(f32::MAX))).ok_or_else(|| bad(ID, refusal)),
    };
    match (percent("inkLimit", 0.0..=f64::MAX, "`inkLimit`: a percentage")?, percent("richBlack", RICH_BLACK_START, "`richBlack`: 50-100")?) {
        (Some(_), Some(_)) => Err(bad(ID, "give `inkLimit` or `richBlack`, not both")),
        (Some(limit), None) => Ok(Overlay::InkLimit(limit)),
        (None, Some(start)) => Ok(Overlay::RichBlack(start)),
        (None, None) => Ok(Overlay::None),
    }
}

fn separations(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let d = &st.doc;
    let page = match p.get("page") {
        None | Some(Value::Null) => 0,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=d.page_count()).contains(n))
            .map(|n| n - 1)
            .ok_or_else(|| bad(ID, format!("bad page {v}")))?,
    };
    let (si, _) = d.page_loc(page).ok_or_else(|| bad(ID, "the document has no pages"))?;
    let dpi = match p.get("dpi") {
        None | Some(Value::Null) => 72.0,
        Some(v) => v
            .as_f64()
            .filter(|v| (f64::from(crate::separations::MIN_DPI)..=f64::from(crate::separations::MAX_DPI)).contains(v))
            .ok_or_else(|| bad(ID, "`dpi`: 9–300"))? as f32,
    };
    let overlay = overlay(p)?;
    let standard = match super::str_param(p, "standard") {
        Some(v) => designcraft_pdf::Standard::parse(v).ok_or_else(|| bad(ID, format!("unknown standard `{v}` (none, x4, a2b)")))?,
        None => designcraft_pdf::Standard::None,
    };
    let print = crate::separations::Print {
        standard,
        compress_images: p.get("compressImages").and_then(Value::as_bool).unwrap_or(false),
        flatten: super::export::flatten_settings(s, ID, p)?,
    };
    let show: Option<Vec<&str>> = match p.get("show") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_array()
                .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
                .ok_or_else(|| bad(ID, format!("`show`: a list of ink names, not {v}")))?,
        ),
    };
    let sheet = crate::separations::separate(d, &s.cache, si, dpi, &print)?;
    let pl = &sheet.plates;
    let stats = pl.stats(&[]);
    let inks: Vec<Value> = pl
        .inks
        .iter()
        .zip(&stats.inks)
        .map(|((_, ink), st)| {
            json!({"name": ink.name(), "spot": ink.is_spot(), "print": designcraft_pdf::inks::prints(d, ink.name()), "max": st.max, "mean": st.mean, "area": st.area})
        })
        .collect();
    let mut warnings = sheet.warnings.clone();
    warnings.extend(crate::flattener::unapplied(p.get("flatten")).map(String::from));
    let shown = show.map(|names| {
        for name in names.iter().filter(|n| sheet.ink(n).is_none()) {
            warnings.push(format!("this spread prints no `{name}` plate"));
        }
        let ids: Vec<_> = names.iter().filter_map(|n| sheet.ink(n)).collect();
        pl.inks.iter().filter(|(id, _)| ids.contains(id)).map(|(_, ink)| ink.name().to_string()).collect::<Vec<_>>()
    });
    let conversion = match &pl.conversion {
        craft_prepress::Conversion::OutputIntent { profile, .. } => format!("output intent: {profile}"),
        craft_prepress::Conversion::Fallback { profile } => profile.clone(),
        craft_prepress::Conversion::DeviceFormulas => "device formulas".into(),
        // `Conversion` is non-exhaustive; a later craft-prepress conversion reports its debug form.
        other => format!("{other:?}"),
    };
    let pt = |x: u32, y: u32| {
        let p = sheet.to_spread(x, y);
        [p.x, p.y]
    };
    let mut out = json!({
        "spread": si,
        "dpi": pl.dpi,
        "width": pl.width,
        "height": pl.height,
        "conversion": conversion,
        "inks": inks,
        "unseparated": pl.unseparated,
        "maxTotal": stats.max_total,
        "maxTotalAt": stats.max_total_at.map(|(x, y)| pt(x, y)),
        "warnings": warnings,
    });
    if let Some(shown) = shown {
        out["shown"] = json!(shown);
    }
    if let Some(marked) = overlay.marked(pl) {
        let k = 72.0 / f64::from(pl.dpi.max(f32::MIN_POSITIVE));
        let regions: Vec<Value> = marked
            .regions()
            .iter()
            .map(|r| {
                let [x, y] = pt(r.x, r.y);
                json!({"x": x, "y": y, "width": f64::from(r.width) * k, "height": f64::from(r.height) * k})
            })
            .collect();
        match overlay {
            Overlay::InkLimit(limit) => {
                let worst = pl.tac(&[]).into_iter().zip(&marked.mask).filter(|(_, over)| **over).map(|(total, _)| total).reduce(f32::max);
                let severe = crate::separations::severe_pixels(pl, limit);
                out["overLimit"] = json!({"limit": limit, "pixels": marked.count, "severe": severe, "worst": worst, "regions": regions});
            }
            Overlay::RichBlack(start) => out["richBlack"] = json!({"start": start, "pixels": marked.count, "regions": regions}),
            Overlay::None => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    /// PRE-015: rich black is Black with colour under it, listed where it lies; Black alone isn't.
    /// The two marks are asked for one at a time, each within its range.
    #[test]
    fn rich_black_lists_the_rich_square_and_not_black_alone() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        for (name, [c, m, y, k], x) in [("Rich", [60, 40, 40, 100], 72), ("Plain", [0, 0, 0, 100], 300)] {
            s.execute("swatch.create", &json!({"name": name, "color": {"c": c, "m": m, "y": y, "k": k}})).unwrap();
            let id = s.execute("frame.create", &json!({"rect": [x, 400, x + 100, 500]})).unwrap()["id"].clone();
            s.execute("object.fill", &json!({"swatch": name, "ids": [id]})).unwrap();
        }
        let r = s.execute("ink.separations", &json!({"dpi": 36, "richBlack": 95})).unwrap();
        let regions = r["richBlack"]["regions"].as_array().unwrap();
        assert_eq!(regions.len(), 1, "{r}");
        assert!((regions[0]["x"].as_f64().unwrap() - 72.0).abs() < 3.0 && (regions[0]["y"].as_f64().unwrap() - 400.0).abs() < 3.0, "{r}");
        for (params, why) in [
            (json!({"richBlack": 95, "inkLimit": 300}), "not both"),
            (json!({"richBlack": 49}), "50-100"),
            (json!({"richBlack": 1e9}), "50-100"),
            (json!({"richBlack": "NaN"}), "50-100"),
            (json!({"inkLimit": -5}), "a percentage"),
            (json!({"inkLimit": "NaN"}), "a percentage"),
        ] {
            let e = s.execute("ink.separations", &params).unwrap_err().to_string();
            assert!(e.contains(why), "{params}: {e}");
        }
    }
}
