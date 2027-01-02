//! What the transparency flattener does to a document spread, worked out without rendering: the
//! areas Export PDF rasterises and the objects drawn into them. Export's flattener
//! (`cmd::export::flatten`) follows [`plan_spread`], and Window › Output › Flattener Preview and
//! `file.flattenerPreview` show [`preview_spread`], so the preview is what export does.

mod presets;

use std::collections::HashSet;

use designcraft_doc::{Document, FlattenerSettings, Item, ItemId, SpreadRef};
use designcraft_geom::Rect;

pub(crate) use presets::unapplied;
pub use presets::{PRESETS, builtin, preset_ppi, resolve};

/// The largest image, in pixels, the flattener renders for one object; a larger area keeps its
/// transparency.
pub(crate) const MAX_REGION_PIXELS: u64 = 80_000_000;

/// The most pixels of a picture the flattener makes: the smallest limit on its way into the PDF, where the renderer draws
/// it and the PDF writer decodes it. An object's picture is well within it.
pub(crate) const MAX_PICTURE_PIXELS: u64 = {
    let (drawn, decoded) = (designcraft_render::MAX_PAGE_PIXELS, designcraft_images::MAX_DECODED_PIXELS);
    if drawn < decoded { drawn } else { decoded }
};
const _: () = assert!(MAX_REGION_PIXELS <= MAX_PICTURE_PIXELS);

/// The one resolution the renderer's flattener takes from `settings`: the gradient resolution,
/// since its pictures hold gradients and flat artwork alike.
pub(crate) fn renderer_ppi(settings: &FlattenerSettings) -> f64 {
    f64::from(settings.gradient_ppi)
}

/// What the flattener does to one document spread.
#[derive(Clone, Debug, Default)]
pub struct SpreadPlan {
    /// Parent items showing on the spread involve transparency: all of it becomes an image, bleed and slug included.
    pub whole: bool,
    /// Otherwise, bottom to top: the index in the spread's items of each object involving
    /// transparency that becomes an image, and the area of the image (spread coordinates).
    pub regions: Vec<(usize, Rect)>,
}

/// Everything `it` paints, its stroke and effects included, with a point to spare.
pub(crate) fn region_reach(it: &Item) -> Rect {
    let out = designcraft_render::effect_outset(it) + it.stroke.extent() + 1.0;
    it.bounds().inflate(out, out)
}

/// What the flattener does to document spread `si` at `ppi`.
pub fn plan_spread(d: &Document, si: usize, ppi: f64) -> SpreadPlan {
    let Some(sp) = d.spreads.get(si) else { return SpreadPlan::default() };
    let parents = (0..sp.pages.len()).any(|pi| d.shown_parent_items(SpreadRef::Doc(si), pi).iter().any(|s| s.item.involves_transparency()));
    if parents {
        // With no layer that prints, the flattener leaves the spread alone (export writes empty pages).
        return SpreadPlan { whole: d.layers.iter().any(designcraft_pdf::layer_exported), regions: Vec::new() };
    }
    let k = ppi / 72.0;
    let regions = sp
        .items
        .iter()
        .enumerate()
        .filter(|(_, it)| !it.hidden && it.involves_transparency())
        .map(|(idx, it)| (idx, region_reach(it)))
        .filter(|(_, r)| {
            // `as u32` saturates, so the product fits in a u64 however large the area.
            let (w, h) = ((r.width() * k).ceil().max(1.0) as u32, (r.height() * k).ceil().max(1.0) as u32);
            u64::from(w) * u64::from(h) <= MAX_REGION_PIXELS
        })
        .collect();
    SpreadPlan { whole: false, regions }
}

/// Window › Output › Flattener Preview for one document spread. Rectangles are in spread
/// coordinates; parent items are where the spread's pages show them.
#[derive(Clone, Debug, Default)]
pub struct SpreadPreview {
    /// The whole spread is rasterised, for the parent items that show on it.
    pub whole: bool,
    /// The areas export rasterises. When `whole`, that is the spread with the document's bleed; an export takes in
    /// as much around the pages as it shows, which its own settings say. An object on a layer that
    /// doesn't print is left out: export's image of it doesn't print either.
    pub regions: Vec<Rect>,
    /// The objects that involve transparency and what each paints.
    pub transparent: Vec<(ItemId, Rect)>,
    /// The objects export draws into the rasterised areas (wholly or in part) and what each
    /// paints: the objects involving transparency and those under them.
    pub affected: Vec<(ItemId, Rect)>,
}

impl SpreadPreview {
    /// Nothing on the spread is rasterised.
    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    /// How many different objects are affected (a parent item shown on two pages counts once).
    pub fn affected_objects(&self) -> usize {
        self.affected.iter().map(|(id, _)| *id).collect::<HashSet<_>>().len()
    }
}

/// What `it` paints on the spread, moved by `dx` (a parent item shown on a page).
fn painted(it: &Item, dx: f64) -> Rect {
    let out = designcraft_render::effect_outset(it) + it.stroke.extent();
    it.bounds().inflate(out, out) + designcraft_geom::Vec2::new(dx, 0.0)
}

/// Whether the spread's export draws `it`.
fn prints(d: &Document, it: &Item) -> bool {
    designcraft_pdf::item_exported(it) && d.layer(it.layer).is_some_and(designcraft_pdf::layer_exported)
}

/// The flattener's work on document spread `si` at `ppi`, as Flattener Preview highlights it.
pub fn preview_spread(d: &Document, si: usize, ppi: f64) -> SpreadPreview {
    let Some(sp) = d.spreads.get(si) else { return SpreadPreview::default() };
    let sr = SpreadRef::Doc(si);
    // The parent items each page shows, with their offset onto the spread.
    let shown: Vec<(&Item, f64)> = (0..sp.pages.len()).flat_map(|pi| d.shown_parent_items(sr, pi)).map(|s| (s.item, s.dx)).collect();
    let transparent: Vec<(ItemId, Rect)> = shown
        .iter()
        .filter(|(it, _)| !it.hidden && it.involves_transparency())
        .map(|(it, dx)| (it.id, painted(it, *dx)))
        .chain(sp.items.iter().filter(|it| !it.hidden && it.involves_transparency()).map(|it| (it.id, painted(it, 0.0))))
        .collect();
    let plan = plan_spread(d, si, ppi);
    let mut seen = HashSet::new();
    let mut affected = Vec::new();
    let mut add = |it: &Item, dx: f64| {
        if seen.insert((it.id, dx.to_bits())) {
            affected.push((it.id, painted(it, dx)));
        }
    };
    let regions = if plan.whole {
        for (it, dx) in shown.iter().filter(|(it, _)| prints(d, it)) {
            add(it, *dx);
        }
        for it in sp.items.iter().filter(|it| prints(d, it)) {
            add(it, 0.0);
        }
        vec![sp.bleed_rect(d.settings.bleed).unwrap_or_else(|| sp.bounds())]
    } else {
        // An image on a layer that doesn't print leaves the PDF as it was.
        let regions: Vec<(usize, Rect)> =
            plan.regions.into_iter().filter(|(idx, _)| d.layer(sp.items[*idx].layer).is_some_and(designcraft_pdf::layer_exported)).collect();
        for (idx, reach) in &regions {
            let under = |r: Rect| r.intersect(*reach).area() > 0.0;
            for (it, dx) in shown.iter().filter(|(it, dx)| prints(d, it) && under(painted(it, *dx))) {
                add(it, *dx);
            }
            for it in sp.items.iter().take(idx + 1).filter(|it| prints(d, it) && under(painted(it, 0.0))) {
                add(it, 0.0);
            }
        }
        regions.into_iter().map(|(_, r)| r).collect()
    };
    SpreadPreview { whole: plan.whole, regions, transparent, affected }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    fn frame(s: &mut Session, rect: [f64; 4]) -> u64 {
        let id = s.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].as_u64().unwrap();
        s.execute("object.fill", &json!({"swatch": "[Black]", "ids": [id]})).unwrap();
        id
    }

    fn ids(v: &[(designcraft_doc::ItemId, designcraft_geom::Rect)]) -> Vec<u64> {
        v.iter().map(|(id, _)| id.0).collect()
    }

    /// The preview names what export rasterises: the transparent object's area and the objects
    /// under it there, not those above it or away from it, and as many areas as export reports.
    /// A parent item involving transparency rasterises the whole spread.
    #[test]
    fn the_preview_shows_what_export_flattens() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 2, "facingPages": false})).unwrap();
        let below = frame(&mut s, [80, 80, 200, 200].map(f64::from));
        let away = frame(&mut s, [300, 500, 400, 600].map(f64::from));
        let glass = frame(&mut s, [150, 150, 260, 260].map(f64::from));
        s.execute("object.opacity", &json!({"ids": [glass], "opacity": 0.5})).unwrap();
        let above = frame(&mut s, [240, 240, 300, 300].map(f64::from));
        let d = &s.doc().unwrap().doc;
        let p = super::preview_spread(d, 0, 72.0);
        assert!(!p.whole);
        assert_eq!(ids(&p.transparent), [glass]);
        let affected = ids(&p.affected);
        assert!(affected.contains(&glass) && affected.contains(&below), "{affected:?}");
        assert!(!affected.contains(&above) && !affected.contains(&away), "{affected:?}");
        let glass_box = p.transparent[0].1;
        assert!(p.regions.iter().any(|r| r.contains(glass_box.origin()) && r.area() >= glass_box.area()), "the region covers the object");
        let r = s.execute("file.exportPdf", &json!({"flatten": "low"})).unwrap();
        let said = format!("flattened: {} ", p.regions.len());
        assert!(r["warnings"].to_string().contains(&said), "export rasterised as many areas: {}", r["warnings"]);

        // The same object on the parent page: the spreads become images, everything on them affected.
        let on_parent =
            s.execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [100, 100, 300, 300]})).unwrap()["id"].clone();
        s.execute("object.opacity", &json!({"ids": [on_parent], "opacity": 0.5})).unwrap();
        let d = &s.doc().unwrap().doc;
        let p = super::preview_spread(d, 0, 72.0);
        assert!(p.whole && !p.regions.is_empty());
        let affected = ids(&p.affected);
        assert!([below, away, glass, above, on_parent.as_u64().unwrap()].iter().all(|id| affected.contains(id)), "{affected:?}");
    }
}
