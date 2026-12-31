//! Window › Output › Separations Preview and Flattener Preview, for automation: the plates a
//! spread's print PDF prints, with ink coverage and the areas over an ink limit, and the areas
//! and objects the transparency flattener rasterises.

use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

const ID: &str = "ink.separations";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "ink.separations", "Separations Preview", [], None,
        "{page?: 1-based page position (default 1; its spread is separated), dpi?: 9–300 (default 72; lowered to fit 4 megapixels and 8192 pixels a side per plate, as for an A5 page or larger at 300; `dpi` then gives the value used, and a warning says so when it is more than 0.1 dpi lower), inkLimit?: percent, standard?: none|x4|a2b, compressImages?: bool, flatten?: high|medium|low|ppi (as file.exportPdf), show?: [ink names] (only these count as shown; statistics and the ink limit still cover every ink)} — the spread exported as Export PDF prints it and separated → {spread, dpi, width, height, conversion, inks: [{name, spot, print (the Ink Manager's print setting, which file.print with colorMode separations follows; this preview still shows and measures the plate), max, mean, area} (percent)], shown?: [names of the plates `show` shows], unseparated: [spot names past 32], maxTotal, maxTotalAt?: [x, y] (pt, spread), overLimit?: {limit, pixels, regions: [{x, y, width, height}] (pt, spread)}, warnings}",
        has_doc, separations),
        cmd!(query "file.flattenerPreview", "Flattener Preview", [], None,
        "{flatten?: high|medium|low|ppi (as file.exportPdf; default medium; the preview shows only the effect of the resolution: a settings object's members other than gradientPpi are ignored, without a warning here), page?: 1-based page position (default: every spread)} — what Export PDF's transparency flattener rasterises → {ppi, spreads: [{spread, whole (every page an image, for transparent parent items), regions: [{x, y, width, height}] (pt, spread), transparent: [ids], affected: [ids] (drawn into the regions)}]}; parent items are listed by their ids on the parent; an object on a layer that doesn't print makes no region (export's image of it doesn't print), though export's warning counts it",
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
    let limit = match p.get("inkLimit") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().filter(|v| v.is_finite() && *v >= 0.0).ok_or_else(|| bad(ID, "`inkLimit`: a percentage"))? as f32),
    };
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
    if let Some(limit) = limit {
        let above = pl.above(limit, &[]);
        let k = 72.0 / f64::from(pl.dpi.max(f32::MIN_POSITIVE));
        let regions: Vec<Value> = above
            .regions()
            .iter()
            .map(|r| {
                let [x, y] = pt(r.x, r.y);
                json!({"x": x, "y": y, "width": f64::from(r.width) * k, "height": f64::from(r.height) * k})
            })
            .collect();
        out["overLimit"] = json!({"limit": limit, "pixels": above.count, "regions": regions});
    }
    Ok(out)
}
