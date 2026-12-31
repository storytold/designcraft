//! Total ink over a limit (#2950): the areas of the printed pages whose total area coverage, the
//! sum of every ink's tint, is over `preflight.run`'s `inkLimit`, such as a 400% rich black or a
//! [Registration] fill. Each spread is separated as Separations Preview separates it (the print
//! PDF read back into plates), so the check sees what the PDF prints. That exports every spread,
//! so it runs only when asked for and not in the live Preflight panel.

use designcraft_compose::Cache;
use designcraft_doc::Document;

use super::Issue;
use crate::Result;
use crate::preflight_profile::Rule;
use crate::separations::{Print, over_limit, separate};

/// The issue's `kind`.
pub(super) const KIND: &str = "inkLimit";

/// The resolution spreads are separated at, as `ink.separations` by default. A thin rule can
/// average under the limit at it.
pub(super) const DPI: f32 = 72.0;

/// One warning per area over `limit` percent ([`over_limit`], as Separations Preview marks it) on every spread of `d`, largest first within a
/// spread, with the highest total in it and its place on the spread in points.
pub(super) fn check(d: &Document, cache: &Cache, limit: f32) -> Result<Vec<Issue>> {
    let mut out = Vec::new();
    for si in 0..d.spreads.len() {
        let Some(sp) = d.spreads.get(si) else { continue };
        let sheet = separate(d, cache, si, DPI, &Print::default())?;
        let plates = &sheet.plates;
        let above = over_limit(plates, limit);
        if above.count == 0 {
            continue;
        }
        let tac = plates.tac(&[]);
        let width = plates.width as usize;
        let k = 72.0 / f64::from(plates.dpi.max(f32::MIN_POSITIVE));
        for r in above.regions() {
            // The highest total over the limit in the region's box.
            let rows = r.y as usize..(r.y as usize).saturating_add(r.height as usize);
            let cols = r.x as usize..(r.x as usize).saturating_add(r.width as usize);
            let max = rows
                .flat_map(|y| cols.clone().map(move |x| y * width + x))
                .filter(|&i| above.mask.get(i).copied().unwrap_or(false))
                .filter_map(|i| tac.get(i).copied())
                .fold(0.0_f32, f32::max);
            let at = sheet.to_spread(r.x, r.y);
            let (w, h) = (f64::from(r.width) * k, f64::from(r.height) * k);
            let page = d.first_page_of_spread(si) + sp.page_at_x(at.x + w / 2.0).unwrap_or(0);
            let message =
                format!("Total ink {max:.0}% is over the {limit:.0}% limit: {w:.0} × {h:.0} pt at {:.0}, {:.0} pt on the spread", at.x, at.y);
            out.push(Issue::new(Rule::InkLimit, KIND, message, None, Some(page)));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::Session;

    /// A letter page with a 400% rich black square at (72, 400) and a 100% black one at
    /// (300, 400), each 100 pt.
    fn document() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("swatch.create", &json!({"name": "Rich", "color": {"c": 100, "m": 100, "y": 100, "k": 100}})).unwrap();
        for (rect, swatch) in [([72, 400, 172, 500], "Rich"), ([300, 400, 400, 500], "[Black]")] {
            let id = s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].clone();
            s.execute("object.fill", &json!({"swatch": swatch, "ids": [id]})).unwrap();
        }
        s
    }

    fn ink_issues(r: &Value) -> Vec<Value> {
        r["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == super::KIND).cloned().collect()
    }

    #[test]
    fn total_ink_over_the_limit_is_reported_only_when_asked_for() {
        let mut s = document();
        let r = s.execute("preflight.run", &json!({})).unwrap();
        assert!(ink_issues(&r).is_empty(), "no limit, no check: {r}");

        let r = s.execute("preflight.run", &json!({"inkLimit": 300})).unwrap();
        let found = ink_issues(&r);
        assert_eq!(found.len(), 1, "the rich black square, not the 100% black one: {r}");
        assert_eq!(found[0]["page"], 0, "{r}");
        assert!(found[0]["message"].as_str().unwrap().contains("400%"), "{r}");
        assert!(r["warnings"].as_u64().unwrap() >= 1, "{r}");

        let r = s.execute("preflight.run", &json!({"inkLimit": 400})).unwrap();
        assert!(ink_issues(&r).is_empty(), "400% is not over a 400% limit: {r}");

        // 50% is held as 128 of 255, a little more than was entered: still not over the 300% it adds up to.
        s.execute("swatch.create", &json!({"name": "Exact", "color": {"c": 100, "m": 100, "y": 50, "k": 50}})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "Exact", "ids": [id]})).unwrap();
        let r = s.execute("preflight.run", &json!({"inkLimit": 300})).unwrap();
        assert_eq!(ink_issues(&r).len(), 1, "the rich black square alone: {r}");
    }

    #[test]
    fn a_registration_fill_is_over_any_newsprint_limit() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let id = s.execute("frame.create", &json!({"rect": [36, 520, 559, 560]})).unwrap()["id"].clone();
        s.execute("object.fill", &json!({"swatch": "[Registration]", "ids": [id]})).unwrap();
        let r = s.execute("preflight.run", &json!({"inkLimit": 240})).unwrap();
        assert_eq!(ink_issues(&r).len(), 1, "{r}");
    }

    #[test]
    fn a_bad_limit_is_refused() {
        let mut s = document();
        assert!(s.execute("preflight.run", &json!({"inkLimit": "high"})).is_err());
        assert!(s.execute("preflight.run", &json!({"inkLimit": -1})).is_err());
    }
}
