use super::swatches::{parse_color, value_name};
use super::{CharAttrs, Result, Session, Styles, Swatch, SwatchValue, Value, bad, json, str_param};

fn gradient_json(name: &str, g: &designcraft_color::Gradient) -> Value {
    let stops: Vec<Value> = g
        .stops
        .iter()
        .map(|s| {
            let mut v = json!({"location": (s.offset as f64 * 1000.0).round() / 10.0, "color": s.color.to_hex(), "opacity": (s.opacity * 100.0).round(), "midpoint": (s.midpoint * 100.0).round()});
            if let (Some(o), Some(w)) = (v.as_object_mut(), &s.swatch) {
                o.insert("swatch".into(), json!(w));
            }
            v
        })
        .collect();
    json!({"swatch": name, "kind": if g.kind == designcraft_color::GradientKind::Radial { "radial" } else { "linear" }, "stops": stops})
}

pub(super) fn apply_gradient(s: &mut Session, p: &Value) -> Result<Value> {
    use designcraft_color::{GradientKind, GradientStop};
    let kind = match str_param(p, "kind") {
        Some("radial") => Some(GradientKind::Radial),
        Some("linear") => Some(GradientKind::Linear),
        Some(k) => return Err(bad("object.gradient", format!("unknown kind {k}"))),
        None => None,
    };
    let stops = match p.get("stops").and_then(Value::as_array) {
        Some(a) => {
            let doc = &s.doc()?.doc;
            let mut v = Vec::new();
            for st in a {
                // A swatch dropped on a stop gives it the swatch's color (a tint's mixed in) and
                // its inks for print.
                // A stop naming a swatch that's gone keeps the color given with it.
                let color = st.get("color").and_then(parse_color);
                let (color, swatch) = match st.get("swatch").and_then(Value::as_str) {
                    Some(name) => {
                        match doc.resolve_color(name, 1.0).filter(|_| designcraft_color::swatch::resolve_gradient(&doc.swatches, name).is_none()) {
                            Some(c) => (c, Some(name.to_string())),
                            None => (color.ok_or_else(|| bad("object.gradient", format!("`{name}` isn't a color swatch")))?, None),
                        }
                    }
                    None => (color.ok_or_else(|| bad("object.gradient", "a stop needs a color or a swatch"))?, None),
                };
                let pct = |k: &str, d: f64| st.get(k).and_then(Value::as_f64).unwrap_or(d).clamp(0.0, 100.0) as f32 / 100.0;
                v.push(GradientStop {
                    offset: pct("location", 0.0),
                    color,
                    opacity: pct("opacity", 100.0),
                    midpoint: pct("midpoint", 50.0).clamp(0.13, 0.87),
                    swatch,
                });
            }
            if v.len() < 2 {
                return Err(bad("object.gradient", "a gradient needs at least two stops"));
            }
            Some(v)
        }
        None => None,
    };
    let reverse = p.get("reverse").and_then(Value::as_bool).unwrap_or(false);
    let edit = GradientEdit { kind, stops, reverse };
    let angle = p.get("angle").and_then(Value::as_f64);
    let stroke = match str_param(p, "target") {
        None | Some("fill") => false,
        Some("stroke") => true,
        Some(t) => return Err(bad("object.gradient", format!("unknown target {t}"))),
    };
    let (from, to) = (crate::cmd::point_param(p, "from"), crate::cmd::point_param(p, "to"));
    if p.get("cells").and_then(Value::as_bool).unwrap_or(false) {
        if from.is_some() || to.is_some() {
            return Err(bad("object.gradient", "a gradient vector applies to frames; use angle for cells"));
        }
        if stroke {
            return Err(bad("object.gradient", "cells have no gradient strokes; use target fill"));
        }
        return gradient_cells(s, &edit, angle);
    }
    let ids = crate::cmd::targets(s, p)?;
    s.edit(|d, _| {
        let mut out = Value::Null;
        for id in &ids {
            let Some(it) = d.item(*id) else { continue };
            let cur_name = if stroke { it.stroke.swatch.clone() } else { it.fill.swatch.clone() };
            let cur = designcraft_color::swatch::resolve_gradient(&d.swatches, &cur_name).cloned();
            let g = edit.apply(cur.as_ref());
            let name = gradient_swatch(d, cur_name, cur.as_ref(), &g);
            let inv = d.find(*id).map(|l| d.parent_xf(&l)).zip(d.item(*id).map(|i| i.xf)).map(|(pxf, xf)| (pxf * xf).inverse());
            let Some(it) = d.item_mut(*id) else { continue };
            // The fill's or the stroke's paint: swatch, tint, angle, vector, ellipse proportions.
            let (swatch, tint, g_angle, g_vector, g_aspect) = if stroke {
                (
                    &mut it.stroke.swatch,
                    &mut it.stroke.tint,
                    &mut it.stroke.gradient_angle,
                    &mut it.stroke.gradient_vector,
                    &mut it.stroke.radial_aspect,
                )
            } else {
                (&mut it.fill.swatch, &mut it.fill.tint, &mut it.fill.gradient_angle, &mut it.fill.gradient_vector, &mut it.fill.radial_aspect)
            };
            *swatch = name.clone();
            *tint = 1.0;
            if let Some(a) = angle {
                *g_angle = Some(a);
                *g_vector = None;
                *g_aspect = None;
            }
            if let (Some(a), Some(b), Some(inv)) = (from, to, inv) {
                let (a, b) = (inv * a, inv * b);
                if (b - a).hypot() > 1e-6 {
                    *g_vector = Some([a.x, a.y, b.x, b.y]);
                    // A vector set here is the tool's own: it stretches with the box.
                    *g_aspect = None;
                }
            }
            if out.is_null() {
                out = gradient_json(&name, &g);
            }
        }
        Ok(out)
    })
}

/// The Gradient panel's edits, applied to a fill's current gradient (or the default one).
struct GradientEdit {
    kind: Option<designcraft_color::GradientKind>,
    stops: Option<Vec<designcraft_color::GradientStop>>,
    reverse: bool,
}

impl GradientEdit {
    fn apply(&self, cur: Option<&designcraft_color::Gradient>) -> designcraft_color::Gradient {
        let mut g = cur.cloned().unwrap_or_default();
        if let Some(k) = self.kind {
            g.kind = k;
        }
        if let Some(st) = &self.stops {
            g.stops = st.clone();
            g.sort();
        }
        if self.reverse {
            g.reverse();
        }
        g
    }
}

/// The swatch for gradient `g` edited from `cur`, the gradient of swatch `cur_name`: that swatch
/// while the gradient is unchanged, else an equal gradient swatch, else a new unnamed one.
fn gradient_swatch(
    d: &mut designcraft_doc::Document,
    cur_name: String,
    cur: Option<&designcraft_color::Gradient>,
    g: &designcraft_color::Gradient,
) -> String {
    if cur == Some(g) {
        return cur_name;
    }
    if let Some(w) = d.swatches.iter().find(|w| matches!(&w.value, SwatchValue::Gradient { gradient } if gradient == g)) {
        return w.name.clone();
    }
    let name = Styles::unique_name(|n| d.swatch(n).is_some(), "Gradient");
    d.swatches.push(Swatch { name: name.clone(), value: SwatchValue::Gradient { gradient: g.clone() }, locked: false, named: false, hidden: true });
    name
}

/// `object.gradient` with `cells: true`: the selected cells' fill. The first cell's gradient is the
/// one edited; every selected cell gets its swatch at full tint, and the angle when one is given.
fn gradient_cells(s: &mut Session, edit: &GradientEdit, angle: Option<f64>) -> Result<Value> {
    const ID: &str = "object.gradient";
    let sel = s.doc()?.selection.cells.ok_or_else(|| bad(ID, "select table cells"))?;
    // The selected owner cells, the first one's fill and its gradient, and that gradient after the edit.
    let plan = |d: &designcraft_doc::Document| {
        let t = d.story(sel.story).and_then(|x| x.find_table(sel.table)).ok_or_else(|| bad(ID, "no table"))?;
        let owners = t.selected_owners(sel.range);
        let cur_name = owners.first().and_then(|&(r, c)| t.cell(r, c)).map(|c| c.fill.clone()).ok_or_else(|| bad(ID, "select table cells"))?;
        let cur = designcraft_color::swatch::resolve_gradient(&d.swatches, &cur_name).cloned();
        let g = edit.apply(cur.as_ref());
        let unchanged = cur.as_ref() == Some(&g)
            && owners.iter().all(|&(r, c)| {
                t.cell(r, c)
                    .is_some_and(|cell| cell.fill == cur_name && cell.fill_tint == 1.0 && angle.is_none_or(|a| cell.gradient_angle == Some(a)))
            });
        Ok::<_, crate::EngineError>((owners, cur_name, cur, g, unchanged))
    };
    // Every selected cell has this gradient already: no edit, so no undo step.
    if let (_, name, _, g, true) = plan(&s.doc()?.doc)? {
        let mut out = gradient_json(&name, &g);
        out["cells"] = json!(true);
        return Ok(out);
    }
    s.edit(|d, _| {
        let (owners, cur_name, cur, g, _) = plan(d)?;
        let name = gradient_swatch(d, cur_name, cur.as_ref(), &g);
        let t = d.story_mut(sel.story).and_then(|x| x.find_table_mut(sel.table)).ok_or_else(|| bad(ID, "no table"))?;
        for (r, c) in owners {
            let Some(cell) = t.cell_mut(r, c) else { continue };
            cell.fill = name.clone();
            cell.fill_tint = 1.0;
            if angle.is_some() {
                cell.gradient_angle = angle;
            }
        }
        let mut out = gradient_json(&name, &g);
        out["cells"] = json!(true);
        Ok(out)
    })
}

pub(super) fn apply_color(s: &mut Session, p: &Value) -> Result<Value> {
    let color = p.get("color").and_then(parse_color).ok_or_else(|| bad("object.color", "missing or bad color"))?;
    let stroke = str_param(p, "target") == Some("stroke");
    let named = p.get("ids").is_some() || p.get("id").is_some();
    // Formatting Affects Container with cells selected: the cells' fill or the chosen edges' stroke.
    if !named && p.get("cells").and_then(Value::as_bool).unwrap_or(false) && s.doc()?.selection.cells.is_some() {
        return color_cells(s, p, color, stroke);
    }
    let text = !named
        && (p.get("text").and_then(Value::as_bool).unwrap_or(false) || s.doc()?.selection.text.is_some() || s.doc()?.selection.cells.is_some());
    // Nothing selected: the colour of new shapes (InDesign's document defaults).
    if !text && crate::cmd::object::nothing_targeted(s, p)? {
        return s.edit(|d, _| {
            let name = color_swatch(d, color);
            let c = &mut d.settings.new_object;
            if stroke {
                (c.stroke, c.stroke_tint) = (name.clone(), 1.0);
            } else {
                (c.fill, c.fill_tint) = (name.clone(), 1.0);
            }
            Ok(json!({"swatch": name, "newObject": true}))
        });
    }
    let (ids, texts) = if text { (vec![], crate::cmd::text::format_targets_pub(s)) } else { (crate::cmd::targets(s, p)?, vec![]) };
    if text && texts.is_empty() {
        return Err(bad("object.color", "select the text to colour"));
    }
    // A caret: the colour is for the next typing (once the swatch exists).
    let caret = matches!(texts.as_slice(), [t] if t.range.is_empty());
    let r = s.edit(|d, _| {
        let name = color_swatch(d, color);
        color_items(d, &ids, &name, stroke);
        if !caret {
            let a = if stroke {
                CharAttrs { stroke: Some(name.clone()), stroke_tint: Some(1.0), ..Default::default() }
            } else {
                CharAttrs { fill: Some(name.clone()), fill_tint: Some(1.0), ..Default::default() }
            };
            crate::cmd::text::apply_char_attrs(d, &texts, &a, &[]);
        }
        Ok(json!({"swatch": name}))
    })?;
    if caret && let Some(name) = r.get("swatch").cloned() {
        let attrs = if stroke { json!({"stroke": name, "strokeTint": 1.0}) } else { json!({"fill": name, "fillTint": 1.0}) };
        crate::cmd::text::format_chars(s, &attrs)?;
    }
    Ok(r)
}

/// `object.color` on the selected cells: the colour's swatch, then `table.setCell` with it (the fill,
/// or the stroke of the `edges` given), in the one undo step of `object.color`.
fn color_cells(s: &mut Session, p: &Value, color: designcraft_color::Color, stroke: bool) -> Result<Value> {
    // Checked first: a refused edit leaves no new swatch behind.
    if stroke {
        crate::cmd::table::check_stroke_edges(p.get("edges"), "object.color")?;
    }
    // A swatch that exists already needs no edit, so a colour the cells have makes no undo step.
    let existing = existing_color_swatch(&s.doc()?.doc, color);
    let name = match existing {
        Some(name) => name,
        None => s.edit(|d, _| Ok(color_swatch(d, color)))?,
    };
    let cell = if stroke {
        let mut st = json!({"color": name, "tint": 1.0});
        if let Some(e) = p.get("edges").filter(|e| !e.is_null()) {
            st["edges"] = e.clone();
        }
        json!({ "stroke": st })
    } else {
        json!({"fill": name, "tint": 1.0})
    };
    let set_cell = crate::cmd::find_command("table.setCell").ok_or_else(|| bad("object.color", "no table.setCell"))?;
    (set_cell.run)(s, &cell)?;
    Ok(json!({"swatch": name, "cells": true}))
}

/// A process swatch holding this colour to the precision its name shows (whole CMYK percents,
/// 0-255 RGB), else a new unnamed one (hidden from the Swatches panel until Add to Swatches):
/// values a fraction of a percent apart would otherwise add hidden "C=0 M=50 Y=100 K=0 2" twins.
fn color_swatch(d: &mut designcraft_doc::Document, color: designcraft_color::Color) -> String {
    if let Some(n) = existing_color_swatch(d, color) {
        return n;
    }
    let shown = value_name(color);
    let name = Styles::unique_name(|n| d.swatch(n).is_some(), &shown);
    d.swatches.push(Swatch {
        name: name.clone(),
        value: SwatchValue::Color { color, color_type: designcraft_color::ColorType::Process },
        locked: false,
        named: false,
        hidden: true,
    });
    name
}

/// The process swatch [`color_swatch`] reuses for this colour, if there is one.
fn existing_color_swatch(d: &designcraft_doc::Document, color: designcraft_color::Color) -> Option<String> {
    let shown = value_name(color);
    let process = |w: &&Swatch| match &w.value {
        SwatchValue::Color { color: c, color_type: designcraft_color::ColorType::Process } => Some(*c),
        _ => None,
    };
    d.swatches
        .iter()
        .find(|w| process(w) == Some(color))
        .or_else(|| {
            d.swatches
                .iter()
                .find(|w| process(w).is_some_and(|c| std::mem::discriminant(&c) == std::mem::discriminant(&color) && value_name(c) == shown))
        })
        .map(|w| w.name.clone())
}

fn color_items(d: &mut designcraft_doc::Document, ids: &[designcraft_doc::ItemId], name: &str, stroke: bool) {
    for id in ids {
        if let Some(it) = d.item_mut(*id) {
            if stroke {
                it.stroke.swatch = name.to_string();
                it.stroke.tint = 1.0;
            } else {
                it.fill.swatch = name.to_string();
                it.fill.tint = 1.0;
            }
        }
    }
}

/// The Eyedropper on a placed image: the colour the page shows under the pointer, as an unnamed
/// colour, fills the selected text (characters), or the selected objects.
pub(super) fn sample_color(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "color.sample";
    let at = crate::cmd::point_param(p, "at").ok_or_else(|| bad(ID, "missing at"))?;
    let sr = crate::cmd::spread_param(p, ID)?;
    let st = s.doc()?;
    let Some((from, file_color)) = image_color_at(&st.doc, sr, at) else {
        // No opaque image pixel there (an empty part of an image frame, a transparent pixel): the
        // Eyedropper applies the clicked object's attributes instead.
        return match p.get("matchFrom") {
            Some(from) => {
                let mut params = p.clone();
                params["from"] = from.clone();
                crate::cmd::object::match_attributes(s, &params)
            }
            None => Err(bad(ID, "no placed image under the point")),
        };
    };
    // The objects being coloured are left out, so a selected object over the point doesn't tint
    // its own sample.
    let mut hidden = if p.get("ids").is_some() || p.get("id").is_some() || st.selection.text.is_none() {
        crate::cmd::targets(s, p).unwrap_or_default()
    } else {
        vec![]
    };
    // The sampled image, and every group or frame holding it, stays: leaving it out would sample
    // the bare paper instead of the image.
    if let Some(loc) = st.doc.find(from) {
        let mut keep = vec![from];
        keep.extend(
            (1..=loc.path.len())
                .filter_map(|n| st.doc.item_at(&designcraft_doc::ItemLoc { spread: loc.spread, path: loc.path[..n].to_vec() }).map(|it| it.id)),
        );
        hidden.retain(|id| !keep.contains(id));
    }
    let color = shown_color_at(&st.doc, &s.cache, sr, at, hidden).unwrap_or(file_color);
    let hex = color.to_hex();
    let mut params = p.clone();
    params["color"] = json!(hex);
    let mut result = apply_color(s, &params)?;
    result["color"] = json!(hex);
    result["from"] = json!(from.0);
    Ok(result)
}

/// The colour the page shows at `at` on spread `sr`, as the canvas draws it over the paper: the
/// file's pixel changed by what the page does to it (a swatch applied to a greyscale image, its
/// opacity and effects, text and strokes over it), without the `hidden` objects. Blacks show as
/// rich black and transparency blends in the document's blend space, as the canvas shows them by
/// default; Proof Colors and Preview mode are not followed (non-printing objects are drawn too).
/// None where nothing was drawn.
fn shown_color_at(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    sr: designcraft_doc::SpreadRef,
    at: designcraft_geom::Point,
    hidden: Vec<designcraft_doc::ItemId>,
) -> Option<designcraft_color::Color> {
    // One pixel an eighth of a point wide: inside a single image pixel up to 576 ppi, so the
    // colour is not averaged with its neighbours.
    const SCALE: f64 = 8.0;
    let placed = [designcraft_render::Placed { spread: sr, xf: designcraft_geom::Affine::IDENTITY }];
    let view = designcraft_geom::Affine::scale(SCALE) * designcraft_geom::Affine::translate((-at.x, -at.y));
    let opts = designcraft_render::RenderOptions { paper: true, hidden, rich_black: true, blend_space_view: true, ..Default::default() };
    let img = designcraft_render::Renderer::new().render(d, cache, &placed, (1, 1), view, &opts);
    let [r, g, b, a] = <[u8; 4]>::try_from(img.pixels.get(..4)?).ok()?;
    if a == 0 {
        return None;
    }
    // Premultiplied, over the paper (an image on the pasteboard has no page under it).
    let paper = d.resolve_color(designcraft_color::swatch::PAPER, 1.0).unwrap_or(designcraft_color::Color::WHITE).to_rgba8(1.0);
    let over = |c: u8, p: u8| (u32::from(c) + u32::from(p) * (255 - u32::from(a)) / 255).min(255) as u8;
    Some(designcraft_color::Color::rgb8(over(r, paper[0]), over(g, paper[1]), over(b, paper[2])))
}

/// The pixel of the placed raster image at `at` on spread `sr`, as its file has it: the frontmost
/// visible image whose frame shows that point (locked ones too, as sampling changes nothing).
/// (image frame, colour); None over no image, a transparent pixel, or a graphic that is not a raster (PDF, EPS).
pub(crate) fn image_color_at(
    d: &designcraft_doc::Document,
    sr: designcraft_doc::SpreadRef,
    at: designcraft_geom::Point,
) -> Option<(designcraft_doc::ItemId, designcraft_color::Color)> {
    let sp = d.spread(sr)?;
    let mut items: Vec<&designcraft_doc::Item> = sp.items.iter().map(|i| &**i).collect();
    items.sort_by_key(|i| d.layer_rank(i.layer));
    items
        .into_iter()
        .rev()
        .filter(|it| d.layer(it.layer).is_none_or(|l| l.visible))
        .find_map(|it| sample_item(d, it, designcraft_geom::Affine::IDENTITY, at, 0))
}

fn sample_item(
    d: &designcraft_doc::Document,
    it: &designcraft_doc::Item,
    outer: designcraft_geom::Affine,
    at: designcraft_geom::Point,
    depth: usize,
) -> Option<(designcraft_doc::ItemId, designcraft_color::Color)> {
    use designcraft_doc::Content;
    if it.hidden || depth > 64 {
        return None;
    }
    let xf = outer * it.xf;
    match &it.content {
        // Only the active state of a multi-state object shows.
        Content::Group { .. } => {
            let shown: Vec<_> = it.shown_children().collect();
            shown.into_iter().rev().find_map(|c| sample_item(d, c, xf, at, depth + 1))
        }
        Content::Graphic(g) => {
            let inner = xf.inverse() * at;
            if !designcraft_geom::hit::fill_contains(&it.path.to_bezpath(), designcraft_geom::FillRule::NonZero, inner) {
                return None;
            }
            // A clipping path hides the image outside it.
            if let Some((region, even_odd)) = g.clip_region() {
                let rule = if even_odd { designcraft_geom::FillRule::EvenOdd } else { designcraft_geom::FillRule::NonZero };
                if !designcraft_geom::hit::fill_contains(&region, rule, inner) {
                    return None;
                }
            }
            let gp = g.xf.inverse() * inner;
            let (w, h) = g.size;
            // Written so that NaN (a degenerate transform) is outside too.
            if !(w > 0.0 && h > 0.0 && gp.x >= 0.0 && gp.y >= 0.0 && gp.x < w && gp.y < h) {
                return None;
            }
            let asset = d.assets.get(&g.asset).filter(|a| a.is_raster())?;
            let img = designcraft_images::decode_rgba(&asset.data.load().ok()?)?;
            let (pw, ph) = img.dimensions();
            let px = ((gp.x / w * f64::from(pw)) as u32).min(pw.checked_sub(1)?);
            let py = ((gp.y / h * f64::from(ph)) as u32).min(ph.checked_sub(1)?);
            let [r, gr, b, a] = img.get_pixel_checked(px, py)?.0;
            (a > 0).then(|| (it.id, designcraft_color::Color::rgb8(r, gr, b)))
        }
        _ => None,
    }
}

/// Renaming a swatch walks every text inside a story (table cells, notes): refuse the whole edit
/// for nesting deeper than 32 levels rather than leave deeper references at a removed name.
pub(super) fn check_text_nesting(d: &designcraft_doc::Document, id: &str) -> Result<()> {
    fn within(st: &designcraft_doc::Story, depth: usize) -> bool {
        depth <= 32
            && st.tables.values().all(|t| t.cells.iter().all(|c| within(&c.text, depth + 1)))
            && st.notes.iter().chain(&st.endnotes).all(|n| within(&n.text, depth + 1))
    }
    if d.stories.values().all(|st| within(st, 0)) { Ok(()) } else { Err(bad(id, "story nesting exceeds 32 levels")) }
}
