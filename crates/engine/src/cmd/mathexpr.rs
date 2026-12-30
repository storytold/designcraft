//! Math expressions: LaTeX typeset by [`crate::math`] and placed as a graphic, inline at the
//! text insertion point (an anchored object) or as a frame. The LaTeX is kept as the object's
//! alt text, so it can be edited and exports accessibly.

use designcraft_doc::{Asset, AssetId, Content, Document, Graphic, Item, ItemId, Shape, Storage};
use designcraft_geom::{Affine, Rect, shapes};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, str_param};
use crate::math::{is_generated_svg, is_math_svg};
use crate::{Result, Session};

pub(crate) fn math_item(d: &mut designcraft_doc::Document, latex: &str, size: f64, lid: designcraft_doc::LayerId, at: (f64, f64)) -> Item {
    let (svg, (w, h)) = crate::math::to_svg(latex, size);
    let fresh = AssetId(d.alloc());
    let aid = d.add_asset(Asset {
        id: fresh,
        name: "math.svg".into(),
        mime: "image/svg+xml".into(),
        data: designcraft_doc::AssetData::embedded(svg),
        ..Default::default()
    });
    let id = ItemId(d.alloc());
    let r = Rect::new(at.0, at.1, at.0 + w, at.1 + h);
    let mut it = Item::new(id, lid, Shape::Rectangle, shapes::rectangle(r));
    it.content = Content::Graphic(Graphic {
        transparency: Default::default(),
        layer_options: None,
        asset: aid,
        size: (w, h),
        xf: Affine::translate(at),
        auto_fit: Default::default(),
        fit_align: 4,
        crop: [0.0; 4],
        wrap: Default::default(),
        clip: None,
        fill: Default::default(),
        color: None,
        source_asset: None,
    });
    it.alt_text = latex.to_string();
    it.name = "Math".into();
    it
}

/// The `size` parameter in points: 12 by default (also for non-finite values), clamped to 2..=400.
fn size_param(p: &Value) -> f64 {
    p.get("size").and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(12.0).clamp(2.0, 400.0)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "math.insert",
            "Insert Math Expression…",
            ["Type"],
            None,
            "{latex, size?: points (12), x?, y?, spread?} or {id, latex, size?} — at the text insertion point (inline), else as a frame; with `id`: edits that equation",
            has_doc,
            insert
        ),
        cmd!(query "math.svg", "Math Expression SVG", [], None, "{latex, size?} → {svg, width, height} — typeset without placing", has_doc, |_s, p| {
            let latex = str_param(p, "latex").ok_or_else(|| bad("math.svg", "`latex` required"))?;
            let (svg, (w, h)) = crate::math::to_svg(latex, size_param(p));
            Ok(json!({"svg": String::from_utf8_lossy(&svg), "width": w, "height": h}))
        }),
        cmd!(
            "math.convert",
            "Convert Graphic to Equation",
            ["Type"],
            None,
            "{ids?} → {converted, skipped} — convert placed EPS/PDF/SVG graphics with MathType (MTEF) data into editable equations, keeping graphics without convertible MTEF",
            super::has_selection,
            convert
        ),
    ]
}

/// Where the graphic of `it` starts in the item's inner space: the top left of the graphic as
/// placed, which a frame larger than its graphic doesn't share. The frame's own corner for an item
/// without a graphic; `None` when neither is a place.
fn content_origin(it: &Item) -> Option<(f64, f64)> {
    let at = match it.graphic() {
        Some(g) => g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1)),
        None => it.path.bounds()?,
    };
    (at.x0.is_finite() && at.y0.is_finite()).then_some((at.x0, at.y0))
}

/// Turn item `id` into the equation `new` (from [`math_item`]), keeping a reference to the file a
/// placed graphic came from when the document holds its bytes, and the old graphic's own opacity,
/// blend mode, effects and text wrap.
fn replace_content(d: &mut Document, id: ItemId, mut new: Item, cmd: &'static str) -> Result<()> {
    let old = d.item(id).ok_or_else(|| bad(cmd, "no such object"))?;
    // An equation whose alt text was cleared keeps its source too: its own `math.svg` isn't one.
    // A linked file has no bytes to keep, and referencing it would leave a link nothing shows.
    let generated = |a: &AssetId| d.assets.get(a).is_some_and(|a| is_generated_svg(a));
    let source = old
        .graphic()
        .and_then(|g| g.source_asset.or_else(|| (!generated(&g.asset)).then_some(g.asset)))
        .filter(|a| d.assets.get(a).is_some_and(|a| a.storage == Storage::Embedded));
    let kept = old.graphic().map(|g| (g.transparency.clone(), g.wrap.clone(), g.xf));
    if let Content::Graphic(g) = &mut new.content {
        g.source_asset = source;
        if let Some((transparency, mut wrap, old_xf)) = kept {
            g.transparency = transparency;
            // A custom boundary is in the graphic's own space: keep it where it is in the frame.
            if let Some(path) = &mut wrap.path {
                path.transform(g.xf.inverse() * old_xf);
            }
            g.wrap = wrap;
        }
    }
    let target = d.item_mut(id).ok_or_else(|| bad(cmd, "no such object"))?;
    target.path = new.path;
    target.content = new.content;
    target.alt_text = new.alt_text;
    Ok(())
}

fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = super::targets(s, p)?;
    let lid = s.doc()?.active_layer;
    let mut plan: Vec<(ItemId, String, f64, (f64, f64))> = Vec::new();
    let mut skipped: Vec<u64> = Vec::new();
    {
        let d = &s.doc()?.doc;
        for id in ids {
            let Some(old) = d.item(id) else {
                skipped.push(id.0);
                continue;
            };
            if is_math_svg(d, old) {
                skipped.push(id.0);
                continue;
            }
            if super::object::path_editable(d, id, "math.convert").is_ok()
                && let Some((latex, size)) = crate::math::equation(d, id)
                && let Some(at) = content_origin(old)
            {
                plan.push((id, latex, size, at));
            } else {
                skipped.push(id.0);
            }
        }
    }
    if plan.is_empty() {
        return Ok(json!({"converted": [], "skipped": skipped}));
    }
    let converted: Vec<u64> = plan.iter().map(|(id, ..)| id.0).collect();
    s.edit(|d, _| {
        for (id, latex, size, at) in plan {
            let it = math_item(d, &latex, size, lid, at);
            replace_content(d, id, it, "math.convert")?;
            let target = d.item_mut(id).ok_or_else(|| bad("math.convert", "no such object"))?;
            target.name = "Math".into();
        }
        Ok(json!({"converted": converted, "skipped": skipped}))
    })
}

fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    let latex = str_param(p, "latex").ok_or_else(|| bad("math.insert", "`latex` required"))?.to_string();
    let size = size_param(p);
    let lid = s.doc()?.active_layer;
    // Edit an existing expression in place.
    if let Some(id) = super::id_param(p, "id") {
        return s.edit(|d, _| {
            let old = d.item(id).ok_or_else(|| bad("math.insert", "no such object"))?;
            if super::object::path_editable(d, id, "math.insert").is_err() {
                return Err(bad("math.insert", "the object, its group or its layer is locked"));
            }
            // An equation takes the place of a graphic or fills an empty frame, nothing else.
            if !matches!(old.content, Content::Unassigned | Content::Graphic(_)) {
                return Err(bad("math.insert", "a text frame or group can't become an equation"));
            }
            let generated = old.graphic().and_then(|g| d.assets.get(&g.asset)).is_some_and(|a| is_generated_svg(a));
            // The new graphic would show what the clipping path of a placed one hides.
            if !generated && old.graphic().is_some_and(|g| g.clip.is_some()) {
                return Err(bad("math.insert", "the graphic has a clipping path"));
            }
            if !generated && old.graphic().is_some_and(crate::math::is_turned) {
                return Err(bad("math.insert", "the graphic is rotated, sheared or flipped in its frame"));
            }
            if !generated && old.graphic().is_some_and(|g| crate::math::frame_hides_part(old, g)) {
                return Err(bad("math.insert", "the frame shows only part of the graphic"));
            }
            // Whatever else keeps `math.convert` from reading a placed file keeps it here too, and
            // so does a graphic of any other kind: an image is no equation to edit, and would be
            // kept as the new equation's source. A `math.svg` is let through by name: an equation
            // with cleared alt text stays editable.
            if old.graphic().is_some() && !generated && crate::math::equation(d, id).is_none() {
                return Err(bad("math.insert", "the graphic can't be converted to an equation"));
            }
            // The path and graphic live in the item's inner space, which `xf` maps to the spread:
            // build the new ones where the old graphic starts there and keep `xf`.
            let at = content_origin(old).ok_or_else(|| bad("math.insert", "equation has no geometry"))?;
            let it = math_item(d, &latex, size, lid, at);
            replace_content(d, id, it, "math.insert")?;
            Ok(json!({"id": id.0}))
        });
    }
    let text = s.doc()?.selection.text.filter(|t| t.cell.is_none());
    let spread = super::spread_param(p, "math.insert")?;
    let (px, py) = (p.get("x").and_then(Value::as_f64), p.get("y").and_then(Value::as_f64));
    s.edit(|d, sel| {
        if let Some(t) = text {
            let it = math_item(d, &latex, size, lid, (0.0, 0.0));
            let r = t.range();
            let del = r.start.min(d.story(t.story).map_or(0, |st| st.len()))..r.end.min(d.story(t.story).map_or(0, |st| st.len()));
            if let Some(st) = d.story_mut(t.story) {
                st.delete(del.clone());
            }
            d.adjust_text_ranges(t.story, del, 0);
            let end = super::anchored::anchor_items(d, t.story, None, r.start, vec![it], &Default::default())?;
            sel.text = Some(designcraft_doc::TextSel { anchor: end, focus: end, ..t });
            return Ok(json!({"inline": true, "pos": end}));
        }
        let pr = d.spread(spread).and_then(|sp| sp.pages.first()).map(|pg| pg.margin_rect()).unwrap_or(Rect::new(36.0, 36.0, 300.0, 300.0));
        let it = math_item(d, &latex, size, lid, (px.unwrap_or(pr.x0), py.unwrap_or(pr.y0)));
        let id = it.id;
        d.insert_item(spread, it, None)?;
        sel.items = vec![id];
        sel.text = None;
        sel.anchored = None;
        Ok(json!({"id": id.0}))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn math_svg_clamps_size_like_insert() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let dims = |s: &mut Session, size: f64| {
            let r = s.execute("math.svg", &json!({"latex": "x", "size": size})).unwrap();
            (r["width"].as_f64().unwrap(), r["height"].as_f64().unwrap())
        };
        let (w2, h2) = dims(&mut s, 2.0);
        let (w400, h400) = dims(&mut s, 400.0);
        for size in [0.0, -5.0, 1e-300] {
            assert_eq!(dims(&mut s, size), (w2, h2), "size {size}");
        }
        for size in [1e9, 1e300] {
            assert_eq!(dims(&mut s, size), (w400, h400), "size {size}");
        }
    }

    #[test]
    fn an_equation_with_cleared_alt_text_is_not_kept_as_its_own_source() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("math.insert", &json!({"latex": "x", "x": 100, "y": 100})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        s.execute("object.altText", &json!({"text": "", "ids": [id.0]})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(id).unwrap().alt_text, "", "control: alt text cleared");
        s.execute("math.insert", &json!({"id": id.0, "latex": "y"})).unwrap();
        let d = s.doc().unwrap().doc.clone();
        let it = d.item(id).unwrap();
        assert_eq!(it.alt_text, "y");
        assert_eq!(it.graphic().unwrap().source_asset, None);
    }

    #[test]
    fn an_equation_with_cleared_alt_text_stays_editable_in_a_smaller_frame() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("math.insert", &json!({"latex": "x", "x": 100, "y": 100})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        s.execute("object.altText", &json!({"text": "", "ids": [id.0]})).unwrap();
        s.edit(|d, _| {
            let it = d.item_mut(id).unwrap();
            let r = it.inner_bounds();
            let half = designcraft_geom::Rect::new(r.x0, r.y0, r.x0 + r.width() / 2.0, r.y1);
            it.path = designcraft_geom::shapes::rectangle(half);
            Ok(serde_json::Value::Null)
        })
        .unwrap();
        s.execute("math.insert", &json!({"id": id.0, "latex": "y"})).unwrap();
        assert_eq!(s.doc().unwrap().doc.item(id).unwrap().alt_text, "y");
    }

    #[test]
    fn a_graphic_that_is_no_equation_is_not_replaced_by_one() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("math.insert", &json!({"latex": "x", "x": 100, "y": 100})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        // Any embedded artwork that is neither an equation nor a file with MathType data.
        s.edit(|d, _| {
            let aid = d.item(id).unwrap().graphic().unwrap().asset;
            let asset = std::sync::Arc::make_mut(d.assets.get_mut(&aid).unwrap());
            asset.name = "photo.png".into();
            asset.mime = "image/png".into();
            d.item_mut(id).unwrap().alt_text = "A photo".into();
            Ok(serde_json::Value::Null)
        })
        .unwrap();
        let before = s.doc().unwrap().doc.item(id).unwrap().clone();
        assert!(s.execute("math.insert", &json!({"id": id.0, "latex": "y"})).is_err());
        assert_eq!(s.doc().unwrap().doc.item(id).unwrap(), &before);
        // A frame without a graphic still takes one.
        let f = s.execute("frame.create", &json!({"rect": [300, 300, 400, 400]})).unwrap();
        s.execute("math.insert", &json!({"id": f["id"], "latex": "y"})).unwrap();
        let framed = s.doc().unwrap().doc.item(designcraft_doc::ItemId(f["id"].as_u64().unwrap())).unwrap().clone();
        assert_eq!((framed.alt_text.as_str(), framed.graphic().unwrap().source_asset), ("y", None));
    }

    #[test]
    fn a_text_frame_or_group_is_not_replaced_by_an_equation() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let text = s.execute("frame.create", &json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Keep me"})).unwrap();
        let a = s.execute("frame.create", &json!({"rect": [72, 300, 100, 340]})).unwrap();
        let b = s.execute("frame.create", &json!({"rect": [120, 300, 160, 340]})).unwrap();
        let group = s.execute("object.group", &json!({"ids": [a["id"], b["id"]]})).unwrap();
        for target in [&text["id"], &group["id"]] {
            let id = designcraft_doc::ItemId(target.as_u64().unwrap());
            let before = s.doc().unwrap().doc.item(id).unwrap().clone();
            assert!(s.execute("math.insert", &json!({"id": id.0, "latex": "y"})).is_err());
            assert_eq!(s.doc().unwrap().doc.item(id).unwrap(), &before);
        }
        let story = designcraft_doc::StoryId(text["story"].as_u64().unwrap());
        assert_eq!(s.doc().unwrap().doc.stories[&story].len(), "Keep me".len());
        // Control: an empty graphic frame takes an equation, which then edits.
        let empty = s.execute("frame.create", &json!({"rect": [300, 300, 400, 400]})).unwrap();
        let id = designcraft_doc::ItemId(empty["id"].as_u64().unwrap());
        for latex in ["y", "z"] {
            s.execute("math.insert", &json!({"id": id.0, "latex": latex})).unwrap();
            assert_eq!(s.doc().unwrap().doc.item(id).unwrap().alt_text, latex);
        }
    }

    #[test]
    fn math_places_inline_and_as_frames() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("math.insert", &json!({"latex": r"\frac{a}{b} + \sqrt{x}", "x": 100, "y": 100})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        let d = s.doc().unwrap().doc.clone();
        let it = d.item(id).unwrap();
        assert_eq!(it.alt_text, r"\frac{a}{b} + \sqrt{x}");
        assert!(it.bounds().height() > 20.0, "a fraction is tall");
        // It draws: dark pixels inside the frame.
        let mut rr = designcraft_render::Renderer::new();
        rr.threads = 0;
        let img = rr.render_page(&d, &s.cache, 0, 2.0, false, &Default::default()).unwrap();
        let b = it.bounds();
        let dark = (b.x0 as u32 * 2..b.x1 as u32 * 2)
            .flat_map(|x| (b.y0 as u32 * 2..b.y1 as u32 * 2).map(move |y| (x, y)))
            .filter(|&(x, y)| img.pixel(x, y)[0] < 100)
            .count();
        assert!(dark > 30, "{dark}");
        // Edit in place.
        s.execute("math.insert", &json!({"id": id.0, "latex": "x"})).unwrap();
        assert!(s.doc().unwrap().doc.item(id).unwrap().bounds().height() < b.height());
        // Inline at the insertion point.
        let f = s.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "Area: "})).unwrap();
        s.execute("text.select", &json!({"story": f["story"], "anchor": 6, "focus": 6})).unwrap();
        assert_eq!(s.execute("math.insert", &json!({"latex": r"\pi r^2"})).unwrap()["inline"], true);
        let st = &s.doc().unwrap().doc.stories[&designcraft_doc::StoryId(f["story"].as_u64().unwrap())];
        assert_eq!(st.objects.len(), 1);
    }

    /// The item's top-left corner in spread space (inner path corner through its transform).
    fn origin(s: &Session, id: designcraft_doc::ItemId) -> designcraft_geom::Point {
        let d = &s.doc().unwrap().doc;
        let it = d.item(id).unwrap();
        let r = it.path.bounds().unwrap();
        it.xf * designcraft_geom::Point::new(r.x0, r.y0)
    }

    #[test]
    fn editing_a_transformed_equation_keeps_its_place() {
        for step in ["move", "rotate", "scale"] {
            let mut s = Session::new();
            s.execute("file.new", &json!({})).unwrap();
            let r = s.execute("math.insert", &json!({"latex": r"\frac{a}{b}", "x": 100, "y": 100})).unwrap();
            let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
            match step {
                "move" => s.execute("transform.move", &json!({"ids": [id.0], "dx": 50, "dy": 40})),
                "rotate" => s.execute("transform.rotate", &json!({"ids": [id.0], "angle": 30})),
                _ => s.execute("transform.scale", &json!({"ids": [id.0], "sx": 2.0, "sy": 1.5})),
            }
            .unwrap();
            let before = origin(&s, id);
            s.execute("math.insert", &json!({"id": id.0, "latex": r"\frac{a}{b}"})).unwrap();
            let after = origin(&s, id);
            assert!((before.x - after.x).abs() < 1e-6 && (before.y - after.y).abs() < 1e-6, "{step}: {before:?} -> {after:?}");
        }
    }

    #[test]
    fn equations_are_recognised_with_their_size() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("math.insert", &json!({"latex": r"\frac{a}{b}", "size": 30})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        let f = s.execute("frame.create", &json!({"rect": [300, 300, 400, 400]})).unwrap();
        let d = &s.doc().unwrap().doc;
        assert_eq!(crate::math::equation(d, id), Some((r"\frac{a}{b}".to_string(), 30.0)));
        assert_eq!(crate::math::equation(d, designcraft_doc::ItemId(f["id"].as_u64().unwrap())), None);
        assert_eq!(crate::math::equation(d, designcraft_doc::ItemId(u64::MAX)), None);
        // Below the minimum rule thickness the height is not linear in the size.
        let r = s.execute("math.insert", &json!({"latex": r"\sqrt{x}", "size": 4})).unwrap();
        let small = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        let (_, size) = crate::math::equation(&s.doc().unwrap().doc, small).unwrap();
        assert!((size - 4.0).abs() < 0.011, "{size}");
    }

    #[test]
    fn editing_a_moved_equation_keeps_its_bounds() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("math.insert", &json!({"latex": "x", "x": 100, "y": 100})).unwrap();
        let id = designcraft_doc::ItemId(r["id"].as_u64().unwrap());
        s.execute("transform.move", &json!({"ids": [id.0], "dx": 50, "dy": 40})).unwrap();
        let before = s.doc().unwrap().doc.item(id).unwrap().bounds();
        s.execute("math.insert", &json!({"id": id.0, "latex": "x"})).unwrap();
        let after = s.doc().unwrap().doc.item(id).unwrap().bounds();
        assert_eq!((before.x0, before.y0), (after.x0, after.y0));
        assert_eq!((after.x0, after.y0), (150.0, 140.0));
    }
}
