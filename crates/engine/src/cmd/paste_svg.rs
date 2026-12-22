//! Paste vector art copied in another app (Illustrator, VectorCraft, Figma, Inkscape) as editable
//! paths, as InDesign pastes Illustrator art. Those apps put the copied objects on the system
//! clipboard as SVG markup; each path becomes a DesignCraft path with its fill and stroke, groups
//! stay groups, and text comes in as outlines.

use std::sync::Arc;

use craft_svg::tree::document::{Document as SvgDocument, ImageKind, LineCap, LineJoin, Node as SvgNode, Paint as SvgPaint, Segment};
use designcraft_doc::{Asset, AssetId, Content, Fill, Graphic, Item, ItemId, Selection, Shape, Stroke, StrokeType};
use designcraft_geom::{Affine, BezPath, PathData, Point, Rect};
use serde_json::{Value, json};

use super::paste_swatches::PasteSwatches;
use super::{CommandSpec, Result, Session, bad, cmd, has_doc, spread_param, str_param};

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "edit.pasteSvg",
        "Paste Vector Art",
        [],
        None,
        "{svg: markup (what Illustrator, VectorCraft or Figma put on the clipboard), spread?, at?: [x, y] (spread coords of the art's centre; default the first page's centre)} → {ids, warnings} — paths with their fills and strokes, groups as groups, text as outlines, embedded raster images as placed graphics",
        has_doc,
        paste_svg
    )]
}

/// Is `text` SVG markup (rather than text to paste as text)?
pub fn is_svg_markup(text: &str) -> bool {
    designcraft_images::is_svg(text.as_bytes())
}

/// Cap conversion nesting too; the shared SVG scene builder enforces this limit.
const MAX_DEPTH: usize = 64;

/// A converted SVG node, in points.
enum Art {
    Path { path: BezPath, fill: Option<Paint>, stroke: Option<Box<(Paint, StrokeStyle)>>, opacity: f32 },
    Group(Vec<Art>, f32),
    Image { data: Arc<Vec<u8>>, format: (&'static str, &'static str), pixels: (u32, u32), transform: Affine, clip: Option<Rect>, opacity: f32 },
}

impl Art {
    /// Fold a wrapping group's opacity into this object.
    fn fade(&mut self, by: f32) {
        match self {
            Art::Path { opacity, .. } | Art::Group(_, opacity) | Art::Image { opacity, .. } => *opacity *= by,
        }
    }
}

#[derive(Clone)]
struct Paint {
    rgb: [u8; 3],
    opacity: f32,
    gradient: Option<GradientPaint>,
}

/// An SVG gradient as DesignCraft holds it: a gradient swatch plus a vector on the item, in points
/// before the paste shift.
#[derive(Clone)]
struct GradientPaint {
    gradient: designcraft_color::Gradient,
    /// Linear: start and end. Radial: centre and the point one horizontal radius to its right.
    vector: [f64; 4],
    /// A radial gradient's vertical over horizontal radius (1 for a circle).
    aspect: f64,
}

struct StrokeStyle {
    width: f64,
    cap: designcraft_doc::Cap,
    join: designcraft_doc::Join,
    miter: f64,
    dashes: Option<Vec<f64>>,
}

#[derive(Default)]
struct Notes {
    /// Patterns, which paste as their first colour.
    patterns: usize,
    /// Gradients with `spreadMethod` reflect or repeat (DesignCraft pads past the ends).
    spread: usize,
    /// Radial gradients with a focal point off their centre (DesignCraft's are centred).
    focus: usize,
    kept_images: usize,
    /// Paths whose fill-opacity and stroke-opacity differ (one object opacity holds only one).
    mixed_opacity: usize,
    too_deep: bool,
}

/// `to_pt` maps the path's own space to points.
fn paint(p: &SvgPaint, to_pt: Affine, notes: &mut Notes) -> Option<Paint> {
    use craft_svg::tree::document::{GradientKind as SvgKind, Spread};
    use designcraft_color::{Color, Gradient, GradientKind, GradientStop};
    match p {
        SvgPaint::Color { rgb, opacity } => Some(Paint { rgb: *rgb, opacity: *opacity, gradient: None }),
        SvgPaint::Gradient { kind, stops, transform, spread, opacity } => {
            let first = stops.first()?.rgb;
            let solid = Paint { rgb: first, opacity: *opacity, gradient: None };
            if stops.len() < 2 {
                return Some(solid);
            }
            if *spread != Spread::Pad {
                notes.spread += 1;
            }
            let g = to_pt * Affine::new(*transform);
            let at = |q: [f64; 2]| g * Point::new(q[0], q[1]);
            let (kind, vector, aspect) = match kind {
                SvgKind::Linear { start, end } => {
                    let (a, b) = (at(*start), at(*end));
                    (GradientKind::Linear, [a.x, a.y, b.x, b.y], 1.0)
                }
                SvgKind::Radial { center, radius, focus, .. } => {
                    if (focus[0] - center[0]).hypot(focus[1] - center[1]) > radius * 1e-3 {
                        notes.focus += 1;
                    }
                    let c = at(*center);
                    let rx = (g * Point::new(center[0] + radius, center[1]) - c).hypot();
                    let ry = (g * Point::new(center[0], center[1] + radius) - c).hypot();
                    (GradientKind::Radial, [c.x, c.y, c.x + rx, c.y], if rx > 1e-9 { ry / rx } else { 1.0 })
                }
            };
            let stops = stops
                .iter()
                .map(|s| GradientStop { opacity: s.opacity, ..GradientStop::new(s.offset as f32, Color::rgb8(s.rgb[0], s.rgb[1], s.rgb[2])) })
                .collect();
            Some(Paint { gradient: Some(GradientPaint { gradient: Gradient { kind, stops }, vector, aspect }), ..solid })
        }
        SvgPaint::Pattern { .. } => {
            notes.patterns += 1;
            None
        }
    }
}

/// To 1/10000 pt: SVG numbers are 32-bit floats (a 1 pt stroke reads as 0.99999994).
fn round(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

/// `to_pt` maps the segments' space to points.
fn bezpath(segments: &[Segment], to_pt: Affine) -> BezPath {
    let p = |q: [f64; 2]| to_pt * Point::new(q[0], q[1]);
    let mut bp = BezPath::new();
    for seg in segments {
        match seg {
            Segment::MoveTo(a) => bp.move_to(p(*a)),
            Segment::LineTo(a) => bp.line_to(p(*a)),
            Segment::QuadTo(a, b) => bp.quad_to(p(*a), p(*b)),
            Segment::CubicTo(a, b, c) => bp.curve_to(p(*a), p(*b), p(*c)),
            Segment::Close => bp.close_path(),
        }
    }
    bp
}

/// `parent` maps the nodes' parent space to document pixels (the scene keeps every node in its
/// own space, which is where a gradient's geometry is defined).
fn convert(nodes: &[SvgNode], parent: Affine, root: &designcraft_images::usvg::Group, clip: Option<Rect>, notes: &mut Notes, out: &mut Vec<Art>) {
    for node in nodes {
        match node {
            SvgNode::Path(path) => {
                let to_px = parent * Affine::new(path.transform);
                let to_pt = Affine::scale(designcraft_images::PT_PER_PX) * to_px;
                // Lengths (stroke width, dashes) scale by the transform's mean scale, in points.
                let scale = to_px.determinant().abs().sqrt() * designcraft_images::PT_PER_PX;
                let fill = path.fill.as_ref().and_then(|p| paint(p, to_pt, notes));
                let stroke = path.stroke.as_ref().and_then(|s| {
                    let c = paint(&s.paint, to_pt, notes)?;
                    let width = round(s.width * scale);
                    let dashes = s.dash_array.as_ref().map(|d| d.iter().map(|v| round(v * scale)).collect::<Vec<_>>());
                    let style = StrokeStyle {
                        width,
                        cap: match s.cap {
                            LineCap::Butt => designcraft_doc::Cap::Butt,
                            LineCap::Round => designcraft_doc::Cap::Round,
                            LineCap::Square => designcraft_doc::Cap::Projecting,
                        },
                        join: match s.join {
                            LineJoin::Round => designcraft_doc::Join::Round,
                            LineJoin::Bevel => designcraft_doc::Join::Bevel,
                            _ => designcraft_doc::Join::Miter,
                        },
                        miter: s.miter_limit,
                        dashes,
                    };
                    Some((c, style))
                });
                if fill.is_none() && stroke.is_none() {
                    continue;
                }
                if let (Some(f), Some((c, _))) = (&fill, &stroke)
                    && (f.opacity - c.opacity).abs() > f32::EPSILON
                {
                    notes.mixed_opacity += 1;
                }
                out.push(Art::Path { path: bezpath(&path.segments, to_pt), fill, stroke: stroke.map(Box::new), opacity: 1.0 });
            }
            SvgNode::Group { children, opacity, transform, source_path, features, .. } => {
                let mut items = Vec::new();
                let parent = parent * Affine::new(*transform);
                let next_clip = features.clip_path.then(|| group_clip(root, source_path.indices(), parent)).flatten();
                let clip = match (clip, next_clip) {
                    (Some(a), Some(b)) => Some(a.intersect(b)),
                    (a, b) => a.or(b),
                };
                convert(children, parent, root, clip, notes, &mut items);
                // usvg wraps nodes in groups for transforms and opacity; only a group of several
                // objects stays a group. Its opacity goes to what it holds.
                if items.len() > 1 {
                    out.push(Art::Group(items, *opacity));
                } else {
                    for mut a in items {
                        a.fade(*opacity);
                        out.push(a);
                    }
                }
            }
            SvgNode::Image(image) if image.visible => {
                let format = match image.kind {
                    ImageKind::Jpeg => Some(("jpg", "image/jpeg")),
                    ImageKind::Png => Some(("png", "image/png")),
                    ImageKind::Gif => Some(("gif", "image/gif")),
                    ImageKind::WebP => Some(("webp", "image/webp")),
                    ImageKind::Svg => None,
                };
                let [x, y, w, h] = image.bounds;
                let to_pt = Affine::scale(designcraft_images::PT_PER_PX) * parent * Affine::new(image.transform);
                if let Some(format) = format
                    && let Some(data) = &image.encoded
                    && let Some((pw, ph)) = designcraft_images::pixel_size(data)
                    && super::paste_image::check_pasted_size(pw, ph).is_ok()
                {
                    let (pixels, origin, scale) = if format.0 == "jpg" && (5..=8).contains(&designcraft_images::orientation(data)) {
                        let (pw, ph) = (ph, pw);
                        let k = (w / f64::from(pw)).min(h / f64::from(ph));
                        ((pw, ph), (x + (w - k * f64::from(pw)) / 2.0, y + (h - k * f64::from(ph)) / 2.0), (k, k))
                    } else {
                        ((pw, ph), (x, y), (w / f64::from(pw), h / f64::from(ph)))
                    };
                    let transform = to_pt * Affine::translate(origin) * Affine::scale_non_uniform(scale.0, scale.1);
                    if transform.as_coeffs().iter().all(|n| n.is_finite()) && transform.determinant() != 0.0 {
                        out.push(Art::Image { data: data.clone(), format, pixels, transform, clip, opacity: 1.0 });
                        notes.kept_images += 1;
                        continue;
                    }
                }
            }
            SvgNode::Image(_) => {}
        }
    }
}

/// The rectangular extent of a clip generated for an SVG image viewport.
fn group_clip(root: &designcraft_images::usvg::Group, indices: &[usize], parent: Affine) -> Option<Rect> {
    use designcraft_images::usvg::Node;
    let group = indices.iter().try_fold(root, |group, &index| match group.children().get(index)? {
        Node::Group(child) => Some(child.as_ref()),
        _ => None,
    })?;
    let clip = group.clip_path()?;
    let bounds = clip.root().bounding_box();
    let xf = clip.transform();
    let xf = Affine::new([xf.sx, xf.ky, xf.kx, xf.sy, xf.tx, xf.ty].map(f64::from));
    let to_pt = Affine::scale(designcraft_images::PT_PER_PX) * parent * xf;
    Some(to_pt.transform_rect_bbox(Rect::new(
        f64::from(bounds.left()),
        f64::from(bounds.top()),
        f64::from(bounds.right()),
        f64::from(bounds.bottom()),
    )))
}

fn bounds(art: &[Art]) -> Option<Rect> {
    art.iter()
        .filter_map(|a| match a {
            Art::Path { path, .. } => Some(designcraft_geom::Shape::bounding_box(path)),
            Art::Group(items, _) => bounds(items),
            Art::Image { pixels: (w, h), transform, clip, .. } => {
                let bounds = transform.transform_rect_bbox(Rect::new(0.0, 0.0, f64::from(*w), f64::from(*h)));
                Some(clip.map_or(bounds, |clip| bounds.intersect(clip)))
            }
        })
        .reduce(|a, b| a.union(b))
}

/// A paint's swatch and its gradient vector in the item's space (`shift` moves it with the path).
fn paint_swatch(d: &mut designcraft_doc::Document, known: &mut Known, p: &Paint, shift: Affine, box_aspect: f64) -> (String, Option<[f64; 4]>) {
    let Some(g) = &p.gradient else { return (known.swatches.color(d, designcraft_color::Color::rgb8(p.rgb[0], p.rgb[1], p.rgb[2])), None) };
    let a = shift * Point::new(g.vector[0], g.vector[1]);
    let b = shift * Point::new(g.vector[2], g.vector[3]);
    if g.gradient.kind == designcraft_color::GradientKind::Radial && box_aspect > 0.0 && (g.aspect / box_aspect - 1.0).abs() > 0.05 {
        known.stretched += 1;
    }
    (known.swatches.gradient(d, &g.gradient), Some([a.x, a.y, b.x, b.y]))
}

/// The paste's swatches, and how many radial gradients differ from their object's box (they
/// stretch with the box).
struct Known {
    swatches: PasteSwatches,
    stretched: usize,
}

fn build(d: &mut designcraft_doc::Document, known: &mut Known, art: Vec<Art>, layer: designcraft_doc::LayerId, shift: Affine) -> Vec<Item> {
    let mut out = Vec::new();
    for a in art {
        match a {
            Art::Path { path, fill, stroke, opacity } => {
                let data = PathData::from_bezpath(&(shift * path));
                if data.subpaths.is_empty() {
                    continue;
                }
                let anchors: usize = data.subpaths.iter().map(|s| s.anchors.len()).sum();
                // A straight two-point segment is a graphic line (Line tool); anything else a path.
                let straight = |a: &designcraft_geom::Anchor| a.h_in == a.p && a.h_out == a.p;
                let line = data.subpaths.len() == 1 && anchors == 2 && data.subpaths.iter().all(|s| !s.closed && s.anchors.iter().all(straight));
                // The object's opacity: its own times the paint's. Items have no separate fill and
                // stroke opacity, so a path with both takes the fill's (`Notes::mixed_opacity`).
                let paint = fill.as_ref().map(|f| f.opacity).or(stroke.as_ref().map(|s| s.0.opacity)).unwrap_or(1.0);
                let mut it = Item::new(ItemId(d.alloc()), layer, if line { Shape::GraphicLine } else { Shape::Path }, data);
                let bb = it.bounds();
                let box_aspect = if bb.width() > 1e-9 { bb.height() / bb.width() } else { 0.0 };
                it.fill = match &fill {
                    Some(f) => {
                        let (swatch, vector) = paint_swatch(d, known, f, shift, box_aspect);
                        Fill { gradient_vector: vector, ..Fill::swatch(&swatch) }
                    }
                    None => Fill::none(),
                };
                it.stroke = match stroke.map(|s| *s) {
                    Some((c, s)) => {
                        let (swatch, vector) = paint_swatch(d, known, &c, shift, box_aspect);
                        Stroke {
                            swatch,
                            gradient_vector: vector,
                            weight: s.width,
                            cap: s.cap,
                            join: s.join,
                            miter_limit: s.miter,
                            kind: s.dashes.map_or(StrokeType::Solid, |pattern| StrokeType::Dashed { pattern }),
                            ..Stroke::default()
                        }
                    }
                    None => Stroke::none(),
                };
                it.opacity = (opacity * paint).clamp(0.0, 1.0);
                out.push(it);
            }
            Art::Image { data, format: (ext, mime), pixels: (w, h), transform, clip, opacity } => {
                let id = AssetId(d.alloc());
                let asset = d.add_asset(Asset {
                    id,
                    name: format!("Pasted SVG image.{ext}"),
                    mime: mime.into(),
                    data: designcraft_doc::AssetData::embedded(data),
                    pixels: Some((w, h)),
                    ..Asset::default()
                });
                let size = (f64::from(w), f64::from(h));
                let placement = shift * transform;
                let mut path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, size.0, size.1));
                path.transform(placement);
                if let Some(clip) = clip {
                    let extent = designcraft_geom::Shape::bounding_box(&path).intersect(shift.transform_rect_bbox(clip));
                    path = designcraft_geom::shapes::rectangle(extent);
                }
                let mut item = Item::new(ItemId(d.alloc()), layer, Shape::Rectangle, path);
                item.fill = Fill::none();
                item.stroke = Stroke::none();
                item.opacity = opacity.clamp(0.0, 1.0);
                item.content = Content::Graphic(Graphic {
                    asset,
                    size,
                    xf: placement,
                    layer_options: None,
                    clip: None,
                    auto_fit: Default::default(),
                    fit_align: 4,
                    crop: [0.0; 4],
                    wrap: Default::default(),
                    fill: Fill::none(),
                });
                out.push(item);
            }
            Art::Group(items, opacity) => {
                let children = build(d, known, items, layer, shift);
                if children.is_empty() {
                    continue;
                }
                let mut g = Item::new(ItemId(d.alloc()), layer, Shape::Group, PathData::default());
                g.stroke = Stroke::none();
                g.opacity = opacity.clamp(0.0, 1.0);
                g.content = Content::Group { items: children.into_iter().map(std::sync::Arc::new).collect() };
                out.push(g);
            }
        }
    }
    out
}

fn paste_svg(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "edit.pasteSvg";
    let svg = str_param(p, "svg").ok_or_else(|| bad(ID, "missing svg"))?;
    if !is_svg_markup(svg) {
        return Err(bad(ID, "the clipboard doesn't hold SVG markup"));
    }
    let tree = designcraft_images::svg_tree(svg.as_bytes()).ok_or_else(|| bad(ID, "the SVG on the clipboard can't be read"))?;
    let scene = SvgDocument::from_tree_local(&tree, MAX_DEPTH);
    let mut notes = Notes { too_deep: scene.too_deep, ..Default::default() };
    let mut art = Vec::new();
    let root = tree.root().abs_transform();
    let root = Affine::new([root.sx, root.ky, root.kx, root.sy, root.tx, root.ty].map(f64::from));
    convert(&scene.nodes, root, tree.root(), None, &mut notes, &mut art);
    let b = bounds(&art).ok_or_else(|| bad(ID, "the SVG on the clipboard has no supported artwork to paste"))?;
    let sr = spread_param(p, ID)?;
    let layer = s.doc()?.active_layer;
    let at = match super::point_param(p, "at") {
        Some(at) => at,
        None => {
            let d = &s.doc()?.doc;
            let sp = d.spread(sr).ok_or_else(|| bad(ID, "no such spread"))?;
            sp.pages.first().map_or(Point::ZERO, |pg| pg.bounds().center())
        }
    };
    if !(at.x.is_finite() && at.y.is_finite()) {
        return Err(bad(ID, "at must be finite"));
    }
    let shift = Affine::translate(at - b.center());
    let mut warnings = Vec::new();
    if notes.patterns > 0 {
        warnings.push(format!("{} pattern paint(s) pasted as their first colour", notes.patterns));
    }
    if notes.spread > 0 {
        warnings.push(format!("{} gradient(s) with a reflect or repeat spread pasted padded (the end colours continue)", notes.spread));
    }
    if notes.focus > 0 {
        warnings.push(format!("{} radial gradient(s) with a focal point pasted centred", notes.focus));
    }
    if notes.too_deep {
        warnings.push(format!("objects nested more than {MAX_DEPTH} groups deep left out"));
    }
    if notes.mixed_opacity > 0 {
        warnings.push(format!("{} object(s) with different fill and stroke opacity pasted with the fill's opacity for both", notes.mixed_opacity));
    }
    let skipped_images = scene.images.saturating_sub(notes.kept_images);
    if skipped_images > 0 {
        warnings.push(format!("{skipped_images} embedded image(s) left out (place images with File › Place)"));
    }
    s.edit(|d, sel| {
        let mut known = Known { swatches: PasteSwatches::new(d), stretched: 0 };
        let items = build(d, &mut known, art, layer, shift);
        if known.stretched > 0 {
            warnings.push(format!("{} radial gradient(s) stretch to the shape of their object", known.stretched));
        }
        let mut ids = Vec::new();
        for it in items {
            ids.push(it.id);
            d.insert_item(sr, it, None)?;
        }
        *sel = Selection::items(ids.clone());
        Ok(json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>(), "warnings": warnings}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use designcraft_doc::SpreadRef;

    const SPIRAL: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 400" width="400pt" height="400pt">
<path fill="none" stroke="#000000" stroke-width="1" d="M200,200 C200,210 210,220 220,220 C240,220 250,200 250,180 L300,100"/>
</svg>"##;

    #[test]
    fn pasted_svg_keeps_embedded_rasters_and_editable_paths() {
        let png = designcraft_images::png_from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        let encoded = crate::cmd::base64_encode(&png);
        for path in ["", r#"<path d="M 0 0 L 1 0 L 1 1 Z" fill="red"/>"#] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{path}<image href="data:image/png;base64,{encoded}" x="10" y="20" width="40" height="20"/></svg>"#
            );
            let mut s = session();
            let result = s.execute("edit.pasteSvg", &json!({"svg": svg, "at": [100, 100]})).unwrap();
            assert!(result["warnings"].as_array().unwrap().is_empty());
            let doc = &s.active().unwrap().doc;
            let items = &doc.spreads[0].items;
            assert_eq!(items.len(), if path.is_empty() { 1 } else { 2 });
            let image = items.last().unwrap();
            let Content::Graphic(graphic) = &image.content else { panic!("the raster remains a placed graphic") };
            let asset = doc.assets.get(&graphic.asset).unwrap();
            assert_eq!(asset.pixels, Some((2, 1)));
            assert_eq!(image.xf, Affine::IDENTITY);
            assert_ne!(graphic.xf, Affine::IDENTITY);
            assert_eq!(image.bounds().width(), 30.0);
            assert_eq!(image.bounds().height(), 15.0);
            if path.is_empty() {
                assert_eq!(image.bounds().center(), Point::new(100.0, 100.0));
            }
        }
    }

    #[test]
    fn sliced_svg_image_pastes_with_its_viewport_crop() {
        let png = designcraft_images::png_from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        let encoded = crate::cmd::base64_encode(&png);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><image href="data:image/png;base64,{encoded}" width="100" height="100" preserveAspectRatio="xMidYMid slice"/></svg>"#
        );
        let mut s = session();
        s.execute("edit.pasteSvg", &json!({"svg": svg, "at": [100, 100]})).unwrap();
        let doc = &s.active().unwrap().doc;
        let image = doc.spreads[0].items.last().unwrap();
        let bounds = image.bounds();
        assert_eq!(bounds.size(), designcraft_geom::Size::new(75.0, 75.0));
        assert_eq!(bounds.center(), Point::new(100.0, 100.0));
    }

    fn session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s
    }

    #[test]
    fn an_illustrator_path_pastes_as_an_editable_path_in_points() {
        let mut s = session();
        let undo = s.doc().unwrap().history.undo.len();
        let r = s.execute("edit.pasteSvg", &json!({"svg": SPIRAL, "at": [300, 400]})).unwrap();
        let ids = r["ids"].as_array().unwrap();
        assert_eq!(ids.len(), 1, "{r}");
        let st = s.doc().unwrap();
        let it = st.doc.item(ItemId(ids[0].as_u64().unwrap())).unwrap();
        assert_eq!(it.shape, Shape::Path);
        // Five anchors: three curve ends and a line, editable with the Direct Selection tool.
        assert_eq!(it.path.subpaths.len(), 1);
        assert_eq!(it.path.subpaths[0].anchors.len(), 4);
        assert!(it.fill.is_none());
        assert_eq!(it.stroke.weight, 1.0, "a 1-unit stroke in a pt-sized SVG is 1 pt");
        let c = st.doc.swatch(&it.stroke.swatch).unwrap();
        assert!(matches!(&c.value, designcraft_color::swatch::SwatchValue::Color { color, .. } if color.to_rgb() == [0.0, 0.0, 0.0]));
        // Centred on `at`, at its own size (100 × 120 user units of a 400 pt viewBox).
        let b = it.bounds();
        assert!((b.center().x - 300.0).abs() < 0.01 && (b.center().y - 400.0).abs() < 0.01, "{b:?}");
        assert!((b.width() - 100.0).abs() < 0.01 && (b.height() - 120.0).abs() < 0.01, "{b:?}");
        assert_eq!(st.selection.items, vec![it.id]);
        assert_eq!(st.history.undo.len(), undo + 1, "one undo step");
    }

    #[test]
    fn groups_fills_strokes_and_px_units_come_through() {
        let mut s = session();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <g id="logo"><rect x="0" y="0" width="100" height="100" fill="#e92819" opacity="0.5"/>
            <circle cx="150" cy="50" r="50" fill="none" stroke="#0000ff" stroke-width="8" stroke-dasharray="4 2" stroke-linecap="round"/></g>
            <line x1="0" y1="0" x2="200" y2="0" stroke="#000"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg})).unwrap();
        let st = s.doc().unwrap();
        let ids: Vec<ItemId> = r["ids"].as_array().unwrap().iter().map(|v| ItemId(v.as_u64().unwrap())).collect();
        assert_eq!(ids.len(), 2, "the group and the line: {r}");
        let g = st.doc.item(ids[0]).unwrap();
        let Content::Group { items } = &g.content else { panic!("group") };
        assert_eq!(items.len(), 2);
        let (rect, circle) = (&items[0], &items[1]);
        assert_eq!(st.doc.swatch(&rect.fill.swatch).unwrap().name, "R=233 G=40 B=25");
        assert!((rect.opacity - 0.5).abs() < 1e-3);
        // CSS pixels: 8 px = 6 pt, the 200 px art is 150 pt wide.
        assert!((circle.stroke.weight - 6.0).abs() < 1e-6);
        assert_eq!(circle.stroke.cap, designcraft_doc::Cap::Round);
        assert!(matches!(&circle.stroke.kind, StrokeType::Dashed { pattern } if (pattern[0] - 3.0).abs() < 1e-6));
        assert_eq!(st.doc.item(ids[1]).unwrap().shape, Shape::GraphicLine);
        let all = g.bounds().union(st.doc.item(ids[1]).unwrap().bounds());
        assert!((all.width() - 150.0).abs() < 0.5, "{all:?}");
        // Centred on the first page by default.
        let page = st.doc.spread(SpreadRef::Doc(0)).unwrap().pages[0].bounds();
        assert!((all.center().x - page.center().x).abs() < 0.5, "{all:?} {page:?}");
    }

    #[test]
    fn a_linear_gradient_pastes_as_a_gradient_fill_with_its_stops_and_direction() {
        let mut s = session();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200pt" height="100pt" viewBox="0 0 200 100">
            <defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="200" y2="0">
            <stop offset="0" stop-color="#ff0000"/><stop offset="0.5" stop-color="#00ff00" stop-opacity="0.5"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
            <rect width="200" height="100" fill="url(#g)" stroke="url(#g)" stroke-width="4"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg, "at": [300, 200]})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        let st = s.doc().unwrap();
        let it = st.doc.item(ItemId(r["ids"][0].as_u64().unwrap())).unwrap();
        let Some(designcraft_color::swatch::SwatchValue::Gradient { gradient }) = st.doc.swatch(&it.fill.swatch).map(|w| &w.value) else {
            panic!("a gradient swatch: {}", it.fill.swatch)
        };
        assert_eq!(gradient.kind, designcraft_color::GradientKind::Linear);
        let stops: Vec<(f32, f32)> = gradient.stops.iter().map(|s| (s.offset, s.opacity)).collect();
        assert_eq!(stops, vec![(0.0, 1.0), (0.5, 0.5), (1.0, 1.0)]);
        assert_eq!(gradient.stops[1].color.to_rgb(), [0.0, 1.0, 0.0]);
        // Left to right across the 200 pt wide art, centred on x = 300.
        let [x0, y0, x1, y1] = it.fill.gradient_vector.expect("a vector");
        assert!((x0 - 200.0).abs() < 0.01 && (x1 - 400.0).abs() < 0.01 && (y0 - y1).abs() < 0.01, "{x0} {y0} {x1} {y1}");
        // The stroke shares the swatch and carries its own vector.
        assert_eq!(it.stroke.swatch, it.fill.swatch);
        assert!(it.stroke.gradient_vector.is_some());
        assert_eq!(st.doc.swatches.iter().filter(|w| matches!(w.value, designcraft_color::swatch::SwatchValue::Gradient { .. })).count(), 1);
    }

    #[test]
    fn a_radial_gradient_keeps_its_centre_and_radius() {
        let mut s = session();
        // Bounding-box units, centred at (25%, 50%) of a 100 x 100 square with radius 40%.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100pt" height="100pt" viewBox="0 0 100 100">
            <defs><radialGradient id="g" cx="0.25" cy="0.5" r="0.4"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
            <rect width="100" height="100" fill="url(#g)"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg, "at": [200, 200]})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        let st = s.doc().unwrap();
        let it = st.doc.item(ItemId(r["ids"][0].as_u64().unwrap())).unwrap();
        assert!(
            matches!(st.doc.swatch(&it.fill.swatch).map(|w| &w.value), Some(designcraft_color::swatch::SwatchValue::Gradient { gradient }) if gradient.kind == designcraft_color::GradientKind::Radial)
        );
        // The art spans 150..250; the centre is 25 pt in, the radius 40 pt.
        let [cx, cy, rx, _] = it.fill.gradient_vector.expect("a vector");
        assert!((cx - 175.0).abs() < 0.01 && (cy - 200.0).abs() < 0.01 && (rx - cx - 40.0).abs() < 0.01, "{cx} {cy} {rx}");
    }

    #[test]
    fn differing_fill_and_stroke_opacity_takes_the_fills_and_warns() {
        let mut s = session();
        let svg = |stroke_opacity: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="100pt" height="100pt" viewBox="0 0 100 100"><rect width="100" height="100" fill="#ff0000" fill-opacity="0.4" stroke="#000" stroke-opacity="{stroke_opacity}"/></svg>"##
            )
        };
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg("0.9")})).unwrap();
        let id = ItemId(r["ids"][0].as_u64().unwrap());
        assert!((s.doc().unwrap().doc.item(id).unwrap().opacity - 0.4).abs() < 1e-3);
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("fill's opacity")), "{r}");
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg("0.4")})).unwrap();
        let id = ItemId(r["ids"][0].as_u64().unwrap());
        assert!((s.doc().unwrap().doc.item(id).unwrap().opacity - 0.4).abs() < 1e-3);
        assert_eq!(r["warnings"], json!([]), "equal opacities fit the object's");
    }

    #[test]
    fn text_and_garbage_are_refused_without_an_undo_step() {
        let mut s = session();
        let undo = s.doc().unwrap().history.undo.len();
        for bad in ["just words", "<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"] {
            assert!(s.execute("edit.pasteSvg", &json!({"svg": bad})).is_err(), "{bad}");
        }
        assert_eq!(s.doc().unwrap().history.undo.len(), undo);
        assert!(is_svg_markup(SPIRAL) && !is_svg_markup("R=233 G=40 B=25"));
    }

    #[test]
    fn deeply_nested_groups_do_not_exhaust_the_stack() {
        let mut s = session();
        let before = serde_json::to_value(&s.doc().unwrap().doc).unwrap();
        let undo = s.doc().unwrap().history.undo.len();
        let depth = 2000;
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{}<rect width="10" height="10"/>{}</svg>"#,
            "<g opacity=\"0.99\">".repeat(depth),
            "</g>".repeat(depth)
        );
        assert!(s.execute("edit.pasteSvg", &json!({"svg": svg})).is_err());
        assert_eq!(serde_json::to_value(&s.doc().unwrap().doc).unwrap(), before);
        assert_eq!(s.doc().unwrap().history.undo.len(), undo);
    }
}
