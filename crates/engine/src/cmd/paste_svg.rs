//! Paste vector art copied in another app (Illustrator, VectorCraft, Figma, Inkscape) as editable
//! paths, as InDesign pastes Illustrator art. Those apps put the copied objects on the system
//! clipboard as SVG markup; each path becomes a DesignCraft path with its fill and stroke, groups
//! stay groups, gradients stay gradients, and text comes in as outlines.

use std::collections::HashMap;
use std::sync::Arc;

use craft_svg::tree::document::{Document as SvgDocument, GradientStop as SvgStop, LineCap, LineJoin, Node as SvgNode, Paint as SvgPaint, Segment};
use designcraft_doc::{Content, Fill, Item, ItemId, Selection, Shape, Stroke, StrokeType};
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
        "{svg: markup (what Illustrator, VectorCraft or Figma put on the clipboard), spread?, at?: [x, y] (spread coords of the art's centre; default the first page's centre)} → {ids, warnings} — paths with their fills and strokes, groups as groups, text as outlines",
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
}

impl Art {
    /// Fold a wrapping group's opacity into this object.
    fn fade(&mut self, by: f32) {
        match self {
            Art::Path { opacity, .. } | Art::Group(_, opacity) => *opacity *= by,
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
    /// Shared by every paint with the same kind and stops ([`GradientDefs`]).
    gradient: Arc<designcraft_color::Gradient>,
    /// Linear: start and end. Radial: centre and the point one horizontal radius to its right.
    /// `None` when that has no length or isn't finite: the gradient then fits the object.
    vector: Option<[f64; 4]>,
    /// A radial gradient's ellipse height over its width, when [`Fill::is_usable_radial_aspect`].
    aspect: Option<f64>,
}

/// The gradient definitions converted so far, by a hash of their kind and stops. The scene gives
/// each use its own copy of the stops, so one gradient of many stops referenced by many paths
/// must not be converted (or kept) once per path.
#[derive(Default)]
struct GradientDefs {
    by_hash: HashMap<u64, Vec<Arc<designcraft_color::Gradient>>>,
}

impl GradientDefs {
    /// The definition of `stops`, converted on first sight. A hash collision is checked by
    /// comparing the stops, so two different gradients never share a definition.
    fn get(&mut self, kind: designcraft_color::GradientKind, stops: &[SvgStop]) -> Arc<designcraft_color::Gradient> {
        use designcraft_color::{Color, Gradient, GradientKind, GradientStop};
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        matches!(kind, GradientKind::Radial).hash(&mut h);
        stops.len().hash(&mut h);
        for s in stops {
            s.offset.to_bits().hash(&mut h);
            s.rgb.hash(&mut h);
            s.opacity.to_bits().hash(&mut h);
        }
        let color = |s: &SvgStop| Color::rgb8(s.rgb[0], s.rgb[1], s.rgb[2]);
        let bucket = self.by_hash.entry(h.finish()).or_default();
        let same = |d: &&Arc<Gradient>| {
            d.kind == kind
                && d.stops.len() == stops.len()
                && d.stops.iter().zip(stops).all(|(g, s)| g.offset == s.offset as f32 && g.opacity == s.opacity && g.color == color(s))
        };
        if let Some(def) = bucket.iter().find(same) {
            return Arc::clone(def);
        }
        let stops = stops.iter().map(|s| GradientStop { opacity: s.opacity, ..GradientStop::new(s.offset as f32, color(s)) }).collect();
        let def = Arc::new(Gradient { kind, stops });
        bucket.push(Arc::clone(&def));
        def
    }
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
    /// Radial gradients whose ellipse is rotated, sheared or too extreme to store.
    ellipses: usize,
    images: usize,
    too_deep: bool,
}

/// The far end of a linear gradient's axis after `g`. SVG's constant-colour lines are
/// perpendicular to the gradient vector in the gradient's own space, and an affine transform
/// needn't keep them perpendicular to the transformed vector; so this is the foot of the
/// perpendicular from the transformed start onto the transformed end's constant-colour line, not
/// the transformed end. Under a non-uniform scale the two differ, and the colours would sit in
/// the wrong places.
fn linear_end(g: Affine, start: [f64; 2], end: [f64; 2]) -> Point {
    let a = g * Point::new(start[0], start[1]);
    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
    let [sx, ky, kx, sy, ..] = g.as_coeffs();
    let det = sx * sy - kx * ky;
    // `det` times the transformed lines' normal: the inverse transpose of the transform's linear
    // part, applied to the gradient vector.
    let (nx, ny) = (sy * dx - ky * dy, sx * dy - kx * dx);
    let n2 = nx * nx + ny * ny;
    if det.abs() <= f64::EPSILON || n2 <= f64::EPSILON {
        // A singular transform: the transformed end is all there is.
        return g * Point::new(end[0], end[1]);
    }
    let s = (dx * dx + dy * dy) * det / n2;
    Point::new(a.x + nx * s, a.y + ny * s)
}

/// `to_pt` maps the path's own space to points.
fn paint(p: &SvgPaint, to_pt: Affine, defs: &mut GradientDefs, notes: &mut Notes) -> Option<Paint> {
    use craft_svg::tree::document::{GradientKind as SvgKind, Spread};
    use designcraft_color::GradientKind;
    match p {
        SvgPaint::Color { rgb, opacity } => Some(Paint { rgb: *rgb, opacity: *opacity, gradient: None }),
        SvgPaint::Gradient { kind, stops, transform, spread, opacity } => {
            let first = stops.first()?.rgb;
            let solid = Paint { rgb: first, opacity: *opacity, gradient: None };
            if stops.len() < 2 {
                return Some(solid);
            }
            // Coincident endpoints leave a linear gradient no axis to ramp along: SVG paints it
            // as the last stop's colour, not as a ramp fitted to the object (SVG 2 §13.2.3).
            if matches!(kind, SvgKind::Linear { start, end } if start == end) {
                let last = stops.last()?;
                return Some(Paint { rgb: last.rgb, opacity: opacity * last.opacity, gradient: None });
            }
            if *spread != Spread::Pad {
                notes.spread += 1;
            }
            let g = to_pt * Affine::new(*transform);
            let at = |q: [f64; 2]| g * Point::new(q[0], q[1]);
            let (kind, a, b, aspect) = match kind {
                SvgKind::Linear { start, end } => (GradientKind::Linear, at(*start), linear_end(g, *start, *end), None),
                SvgKind::Radial { center, radius, focus, focus_radius } => {
                    if (focus[0] - center[0]).hypot(focus[1] - center[1]) > radius * 1e-3 || *focus_radius > 0.0 {
                        notes.focus += 1;
                    }
                    // The circle's radius along each axis after the transforms: the transformed
                    // circle's extents, which are its radii when the ellipse is axis-aligned.
                    let [sx, ky, kx, sy, ..] = g.as_coeffs();
                    let (rx, ry) = (radius * sx.hypot(kx), radius * ky.hypot(sy));
                    // The ellipse is axis-aligned when the off-diagonal of M·Mᵀ is zero.
                    let tilted = (sx * ky + kx * sy).abs() > 1e-6 * (sx * sx + kx * kx + ky * ky + sy * sy);
                    // Without an aspect, the object's box sets the proportions.
                    let aspect = Some(ry / rx).filter(|k| Fill::is_usable_radial_aspect(*k));
                    if tilted || aspect.is_none() {
                        notes.ellipses += 1;
                    }
                    let c = at(*center);
                    (GradientKind::Radial, c, Point::new(c.x + rx, c.y), aspect)
                }
            };
            let vector = Some([a.x, a.y, b.x, b.y]).filter(|v| v.iter().all(|n| n.is_finite()) && (b - a).hypot() > 1e-9);
            Some(Paint { gradient: Some(GradientPaint { gradient: defs.get(kind, stops), vector, aspect }), ..solid })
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
fn convert(nodes: &[SvgNode], parent: Affine, defs: &mut GradientDefs, notes: &mut Notes, out: &mut Vec<Art>) {
    for node in nodes {
        match node {
            SvgNode::Path(path) => {
                let to_px = parent * Affine::new(path.transform);
                let to_pt = Affine::scale(designcraft_images::PT_PER_PX) * to_px;
                // Lengths (stroke width, dashes) scale by the transform's mean scale, in points.
                let scale = to_px.determinant().abs().sqrt() * designcraft_images::PT_PER_PX;
                let fill = path.fill.as_ref().and_then(|p| paint(p, to_pt, defs, notes));
                let stroke = path.stroke.as_ref().and_then(|s| {
                    let c = paint(&s.paint, to_pt, defs, notes)?;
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
                out.push(Art::Path { path: bezpath(&path.segments, to_pt), fill, stroke: stroke.map(Box::new), opacity: 1.0 });
            }
            SvgNode::Group { children, opacity, transform, .. } => {
                let mut items = Vec::new();
                convert(children, parent * Affine::new(*transform), defs, notes, &mut items);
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
            // Embedded images are left out; the scene's image count gives the warning.
            SvgNode::Image(_) => {}
        }
    }
}

fn bounds(art: &[Art]) -> Option<Rect> {
    art.iter()
        .filter_map(|a| match a {
            Art::Path { path, .. } => Some(designcraft_geom::Shape::bounding_box(path)),
            Art::Group(items, _) => bounds(items),
        })
        .reduce(|a, b| a.union(b))
}

/// A pasted fill's or stroke's swatch, gradient vector and radial ellipse proportions, in the
/// item's space (`shift` moves the vector with the path; pasted items aren't transformed).
fn paint_swatch(d: &mut designcraft_doc::Document, known: &mut PasteSwatches, p: &Paint, shift: Affine) -> (String, Option<[f64; 4]>, Option<f64>) {
    let Some(g) = &p.gradient else { return (known.color(d, designcraft_color::Color::rgb8(p.rgb[0], p.rgb[1], p.rgb[2])), None, None) };
    let vector = g.vector.map(|[x0, y0, x1, y1]| {
        let a = shift * Point::new(x0, y0);
        let b = shift * Point::new(x1, y1);
        [a.x, a.y, b.x, b.y]
    });
    (known.gradient(d, &g.gradient), vector, g.aspect.filter(|_| vector.is_some()))
}

fn build(d: &mut designcraft_doc::Document, known: &mut PasteSwatches, art: Vec<Art>, layer: designcraft_doc::LayerId, shift: Affine) -> Vec<Item> {
    let mut out = Vec::new();
    for a in art {
        match a {
            Art::Path { path, fill, stroke, opacity } => {
                let path = shift * path;
                let data = PathData::from_bezpath(&path);
                if data.subpaths.is_empty() {
                    continue;
                }
                let anchors: usize = data.subpaths.iter().map(|s| s.anchors.len()).sum();
                // A straight two-point segment is a graphic line (Line tool); anything else a path.
                let straight = |a: &designcraft_geom::Anchor| a.h_in == a.p && a.h_out == a.p;
                let line = data.subpaths.len() == 1 && anchors == 2 && data.subpaths.iter().all(|s| !s.closed && s.anchors.iter().all(straight));
                let mut it = Item::new(ItemId(d.alloc()), layer, if line { Shape::GraphicLine } else { Shape::Path }, data);
                // `fill-opacity` and `stroke-opacity` are the fill and stroke levels.
                it.fill = match &fill {
                    Some(f) => {
                        it.levels.fill.opacity = f.opacity.clamp(0.0, 1.0);
                        let (swatch, gradient_vector, radial_aspect) = paint_swatch(d, known, f, shift);
                        Fill { gradient_vector, radial_aspect, ..Fill::swatch(&swatch) }
                    }
                    None => Fill::none(),
                };
                it.stroke = match stroke.map(|s| *s) {
                    Some((c, s)) => {
                        it.levels.stroke.opacity = c.opacity.clamp(0.0, 1.0);
                        let (swatch, gradient_vector, radial_aspect) = paint_swatch(d, known, &c, shift);
                        Stroke {
                            swatch,
                            gradient_vector,
                            radial_aspect,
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
                it.opacity = opacity.clamp(0.0, 1.0);
                out.push(it);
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
    let mut notes = Notes { images: scene.images, too_deep: scene.too_deep, ..Default::default() };
    let mut art = Vec::new();
    let root = tree.root().abs_transform();
    let root = Affine::new([root.sx, root.ky, root.kx, root.sy, root.tx, root.ty].map(f64::from));
    convert(&scene.nodes, root, &mut GradientDefs::default(), &mut notes, &mut art);
    let b = bounds(&art).ok_or_else(|| bad(ID, "the SVG on the clipboard has no paths to paste"))?;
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
    if notes.ellipses > 0 {
        warnings.push(format!("{} radial gradient(s) pasted without their rotated or extreme ellipse", notes.ellipses));
    }
    if notes.too_deep {
        warnings.push(format!("objects nested more than {MAX_DEPTH} groups deep left out"));
    }
    if notes.images > 0 {
        warnings.push(format!("{} embedded image(s) left out (place images with File › Place)", notes.images));
    }
    s.edit(|d, sel| {
        let mut known = PasteSwatches::new(d);
        let items = build(d, &mut known, art, layer, shift);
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
    use std::collections::HashSet;

    const SPIRAL: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 400" width="400pt" height="400pt">
<path fill="none" stroke="#000000" stroke-width="1" d="M200,200 C200,210 210,220 220,220 C240,220 250,200 250,180 L300,100"/>
</svg>"##;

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
    fn differing_fill_and_stroke_opacity_go_to_the_fill_and_stroke_levels() {
        let mut s = session();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100pt" height="100pt" viewBox="0 0 100 100"><rect width="100" height="100" fill="#ff0000" fill-opacity="0.4" stroke="#000" stroke-opacity="0.8"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg})).unwrap();
        assert_eq!(r["warnings"], json!([]), "both opacities are kept: {r}");
        let st = s.doc().unwrap();
        let it = st.doc.item(ItemId(r["ids"][0].as_u64().unwrap())).unwrap();
        let (fill, stroke) = (it.levels.fill.opacity, it.levels.stroke.opacity);
        assert!((fill - 0.4).abs() < 1e-3 && (stroke - 0.8).abs() < 1e-3, "fill {fill}, stroke {stroke}");
        assert!(it.opacity >= 1.0, "the object level stays opaque: {}", it.opacity);
    }

    /// Issue #2714: a logo's gradient copied in VectorCraft pasted as its first colour.
    #[test]
    fn gradients_paste_as_gradient_swatches_where_they_were() {
        use designcraft_color::{Color, GradientKind, swatch::SwatchValue};
        let mut s = session();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <defs><linearGradient id="a"><stop offset="0" stop-color="#ff0000"/><stop offset="0.25" stop-color="#00ff00" stop-opacity="0.5"/><stop offset="1" stop-color="#0000ff"/></linearGradient>
            <radialGradient id="b" gradientUnits="userSpaceOnUse" cx="150" cy="50" r="40"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
            <rect x="0" y="0" width="100" height="100" fill="url(#a)" stroke="url(#a)" stroke-width="4"/>
            <circle cx="150" cy="50" r="40" fill="url(#b)" transform="translate(100 0) scale(0.5) translate(-100 0)"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg, "at": [300, 400]})).unwrap();
        assert_eq!(r["warnings"], json!([]), "nothing lost: {r}");
        let st = s.doc().unwrap();
        let ids: Vec<ItemId> = r["ids"].as_array().unwrap().iter().map(|v| ItemId(v.as_u64().unwrap())).collect();
        assert_eq!(ids.len(), 2, "{r}");
        let (rect, circle) = (st.doc.item(ids[0]).unwrap(), st.doc.item(ids[1]).unwrap());
        let gradient = |name: &str| match &st.doc.swatch(name).unwrap().value {
            SwatchValue::Gradient { gradient } => gradient.clone(),
            v => panic!("{name} is {v:?}, not a gradient"),
        };
        // The linear gradient, all three stops, on both fill and stroke: one swatch.
        let g = gradient(&rect.fill.swatch);
        assert_eq!(g.kind, GradientKind::Linear);
        assert_eq!(
            g.stops.iter().map(|s| (s.offset, s.color, s.opacity)).collect::<Vec<_>>(),
            [(0.0, Color::rgb8(255, 0, 0), 1.0), (0.25, Color::rgb8(0, 255, 0), 0.5), (1.0, Color::rgb8(0, 0, 255), 1.0)]
        );
        assert_eq!(rect.stroke.swatch, rect.fill.swatch);
        // Across the square from its left edge to its right (objectBoundingBox), at its top.
        let b = rect.bounds();
        let v = rect.fill.gradient_vector.unwrap();
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        assert!(near(v[0], b.x0) && near(v[1], b.y0) && near(v[2], b.x1) && near(v[3], b.y0), "{v:?} on {b:?}");
        assert_eq!(rect.stroke.gradient_vector, rect.fill.gradient_vector);
        // The radial gradient, centred on the circle, with the circle's radius after its
        // transform: 40 px × 0.5 = 20 px, which is 15 pt (0.75 pt per px).
        let g = gradient(&circle.fill.swatch);
        assert_eq!(g.kind, GradientKind::Radial);
        assert_eq!(g.stops.len(), 2);
        let b = circle.bounds();
        let v = circle.fill.gradient_vector.unwrap();
        assert!(near(v[0], b.center().x) && near(v[1], b.center().y) && near(v[2] - v[0], 15.0) && near(v[3], v[1]), "{v:?} on {b:?}");
        assert!(near(b.width(), 30.0), "{b:?}");
        assert_eq!(circle.fill.radial_aspect, Some(1.0), "a circle stays a circle");
    }

    /// A repeat spread, a focal point and a rotated ellipse aren't in DesignCraft's gradients:
    /// they paste as gradients, and say what they lost. A rotated circle loses nothing.
    #[test]
    fn gradient_features_beyond_the_model_paste_with_a_warning() {
        use designcraft_color::swatch::SwatchValue;
        let mut s = session();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="100"><defs>
            <linearGradient id="a" x2="0.5" spreadMethod="repeat"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>
            <radialGradient id="b" fx="0.3"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient>
            <radialGradient id="c" gradientUnits="userSpaceOnUse" cx="250" cy="50" r="40" gradientTransform="rotate(30 250 50) translate(250 50) scale(1 0.5) translate(-250 -50)"><stop offset="0" stop-color="#ff0"/><stop offset="1" stop-color="#000"/></radialGradient>
            <radialGradient id="d" gradientUnits="userSpaceOnUse" cx="350" cy="50" r="40" gradientTransform="rotate(30 350 50)"><stop offset="0" stop-color="#0ff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
            <rect width="100" height="100" fill="url(#a)"/><rect x="100" width="100" height="100" fill="url(#b)"/>
            <rect x="200" width="100" height="100" fill="url(#c)"/><rect x="300" width="100" height="100" fill="url(#d)"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg})).unwrap();
        assert_eq!(
            r["warnings"],
            json!([
                "1 gradient(s) with a reflect or repeat spread pasted padded (the end colours continue)",
                "1 radial gradient(s) with a focal point pasted centred",
                "1 radial gradient(s) pasted without their rotated or extreme ellipse"
            ]),
            "{r}"
        );
        let st = s.doc().unwrap();
        for id in r["ids"].as_array().unwrap() {
            let it = st.doc.item(ItemId(id.as_u64().unwrap())).unwrap();
            assert!(matches!(st.doc.swatch(&it.fill.swatch).unwrap().value, SwatchValue::Gradient { .. }), "still a gradient: {r}");
        }
    }

    /// An ellipse too thin or too tall to store ([`Fill::RADIAL_ASPECT_RANGE`]) takes the object's
    /// proportions, in a fill and in a stroke, and the paste says so.
    #[test]
    fn a_radial_ellipse_past_the_aspect_limit_pastes_with_a_warning() {
        let mut s = session();
        let mut paste = |scale: &str| {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
                <defs><radialGradient id="a" gradientUnits="userSpaceOnUse" cx="100" cy="0" r="40" gradientTransform="scale({scale})"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
                <rect width="200" height="100" fill="url(#a)"/><rect width="200" height="100" fill="none" stroke="url(#a)"/></svg>"##
            );
            let r = s.execute("edit.pasteSvg", &json!({"svg": svg})).unwrap();
            let st = s.doc().unwrap();
            let item = |i: usize| st.doc.item(ItemId(r["ids"][i].as_u64().unwrap())).unwrap();
            (item(0).fill.radial_aspect, item(1).stroke.radial_aspect, r["warnings"].clone())
        };
        let (fill, stroke, warnings) = paste("1 10000000");
        assert_eq!((fill, stroke), (None, None), "the aspect is not stored");
        assert_eq!(warnings, json!(["2 radial gradient(s) pasted without their rotated or extreme ellipse"]));
        // One within the range is kept, with nothing to say.
        let (fill, stroke, warnings) = paste("1 1000");
        assert!([fill, stroke].iter().all(|k| k.is_some_and(|k| (k - 1000.0).abs() < 1e-3)), "{fill:?} {stroke:?}");
        assert_eq!(warnings, json!([]));
    }

    /// SVG 2 §13.2.3: a linear gradient whose endpoints coincide paints its last stop's colour and
    /// opacity, not a ramp fitted to the object.
    #[test]
    fn a_linear_gradient_with_coincident_endpoints_pastes_as_its_last_stop() {
        use designcraft_color::{Color, swatch::SwatchValue};
        let mut s = session();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <defs><linearGradient id="a" x1="50" y1="50" x2="50" y2="50"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff" stop-opacity="0.5"/></linearGradient></defs>
            <rect width="100" height="100" fill="url(#a)"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg, "at": [300, 400]})).unwrap();
        assert_eq!(r["warnings"], json!([]), "nothing lost: {r}");
        let st = s.doc().unwrap();
        let it = st.doc.item(ItemId(r["ids"][0].as_u64().unwrap())).unwrap();
        assert_eq!(it.fill.gradient_vector, None, "no axis, so no ramp");
        assert_eq!(it.fill.radial_aspect, None);
        // The last stop's colour and its half opacity, as one solid paint.
        assert!(matches!(&st.doc.swatch(&it.fill.swatch).unwrap().value, SwatchValue::Color { color, .. } if *color == Color::rgb8(0, 0, 255)));
        assert!((it.levels.fill.opacity - 0.5).abs() < 1e-6, "{}", it.levels.fill.opacity);
    }

    /// A circular user-space radial gradient stays a circle on a box of another shape: the SVG
    /// ellipse's proportions travel with the paint, not the object's box.
    #[test]
    fn a_circular_radial_gradient_keeps_its_circle_on_a_non_square_object() {
        let mut s = session();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <defs><radialGradient id="a" gradientUnits="userSpaceOnUse" cx="100" cy="50" r="40"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
            <rect width="200" height="100" fill="url(#a)"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg, "at": [300, 400]})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        let st = s.doc().unwrap();
        let it = st.doc.item(ItemId(r["ids"][0].as_u64().unwrap())).unwrap();
        assert_eq!(it.fill.radial_aspect, Some(1.0));
        let b = it.bounds();
        // 200 × 100 px is 150 × 75 pt; the box's own ellipse would be 30 × 15 pt.
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        assert!(near(b.width(), 150.0) && near(b.height(), 75.0), "{b:?}");
        let (c, rx, ry) = it.fill.radial_ellipse(b);
        assert!(near(rx, 30.0) && near(ry, 30.0), "{rx} {ry} on {b:?}");
        assert!(near(c.x, b.center().x) && near(c.y, b.center().y), "{c:?} on {b:?}");
        // It's part of the document, so it survives a save and load.
        let saved = serde_json::to_value(&*st.doc).unwrap();
        let back: designcraft_doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(back.item(it.id).unwrap().fill.radial_aspect, Some(1.0));
    }

    /// A paste of many gradients takes one free name each, resuming the search where the last one
    /// stopped and skipping the names the document already has.
    #[test]
    fn gradient_swatch_names_are_unique_and_skip_the_documents_own() {
        use designcraft_color::{
            Color, ColorType,
            swatch::{Swatch, SwatchValue},
        };
        let mut s = session();
        Arc::make_mut(&mut s.doc_mut().unwrap().doc).swatches.push(Swatch {
            name: "Gradient 2".into(),
            value: SwatchValue::Color { color: Color::rgb8(1, 2, 3), color_type: ColorType::Process },
            locked: false,
            named: true,
            hidden: false,
        });
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="100">
            <defs><linearGradient id="a"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#000"/></linearGradient>
            <linearGradient id="b"><stop offset="0" stop-color="#00ff00"/><stop offset="1" stop-color="#000"/></linearGradient>
            <linearGradient id="c"><stop offset="0" stop-color="#0000ff"/><stop offset="1" stop-color="#000"/></linearGradient></defs>
            <rect width="100" height="100" fill="url(#a)"/>
            <rect x="100" width="100" height="100" fill="url(#b)"/>
            <rect x="200" width="100" height="100" fill="url(#c)"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        let st = s.doc().unwrap();
        let added: Vec<&str> = st
            .doc
            .swatches
            .iter()
            .filter(|w| w.hidden && !w.named && matches!(w.value, SwatchValue::Gradient { .. }))
            .map(|w| w.name.as_str())
            .collect();
        // Each path's fill names its own swatch: three distinct names, none the document's own,
        // and each swatch holds that path's gradient.
        let used: Vec<&str> =
            r["ids"].as_array().unwrap().iter().map(|id| st.doc.item(ItemId(id.as_u64().unwrap())).unwrap().fill.swatch.as_str()).collect();
        assert_eq!(used.len(), 3, "{r}");
        let names: HashSet<&str> = used.iter().copied().collect();
        assert_eq!(names.len(), 3, "one free name each: {used:?}");
        assert!(!names.contains("Gradient 2"), "the document's own swatch is not reused: {used:?}");
        assert_eq!(added.iter().copied().collect::<HashSet<_>>(), names, "the added swatches are the ones the fills use: {added:?}");
        let first_stops: Vec<_> = used
            .iter()
            .map(|n| match &st.doc.swatch(n).unwrap().value {
                SwatchValue::Gradient { gradient } => gradient.stops[0].color,
                v => panic!("{n} is {v:?}, not a gradient"),
            })
            .collect();
        assert_eq!(first_stops, [Color::rgb8(255, 0, 0), Color::rgb8(0, 255, 0), Color::rgb8(0, 0, 255)]);
    }

    /// A non-square objectBoundingBox gradient's colours follow SVG's constant-colour lines, which
    /// a non-uniform scale does not keep perpendicular to the transformed endpoints.
    #[test]
    fn a_diagonal_gradient_on_a_non_square_rectangle_keeps_svg_colour_placement() {
        let mut s = session();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <defs><linearGradient id="a" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
            <rect width="200" height="100" fill="url(#a)"/></svg>"##;
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg, "at": [300, 400]})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        let st = s.doc().unwrap();
        let it = st.doc.item(ItemId(r["ids"][0].as_u64().unwrap())).unwrap();
        let b = it.bounds();
        let v = it.fill.gradient_vector.unwrap();
        let (dx, dy) = (v[2] - v[0], v[3] - v[1]);
        // The gradient's parameter (0..1) at a point given in box fractions.
        let t = |fx: f64, fy: f64| {
            let (x, y) = (b.x0 + fx * b.width() - v[0], b.y0 + fy * b.height() - v[1]);
            (x * dx + y * dy) / (dx * dx + dy * dy)
        };
        // SVG (objectBoundingBox, (0,0) → (1,1)): t = (x + y) / 2 in box fractions.
        for (fx, fy) in [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (1.0, 1.0), (1.0, 0.0), (0.0, 1.0)] {
            let want = (fx + fy) / 2.0;
            assert!((t(fx, fy) - want).abs() < 1e-3, "({fx}, {fy}): {} != {want} ({v:?} on {b:?})", t(fx, fy));
        }
    }

    /// A hostile SVG can reference one large gradient from many paths; the stops must be kept
    /// once, not once per path.
    #[test]
    fn a_gradient_shared_by_many_paths_is_converted_once() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <defs><linearGradient id="a"><stop offset="0" stop-color="#ff0000"/><stop offset="0.5" stop-color="#00ff00"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
            <rect x="0" y="0" width="50" height="50" fill="url(#a)"/>
            <rect x="50" y="0" width="50" height="50" fill="url(#a)"/>
            <rect x="100" y="0" width="50" height="50" fill="url(#a)"/></svg>"##;
        let tree = designcraft_images::svg_tree(svg.as_bytes()).unwrap();
        let scene = SvgDocument::from_tree_local(&tree, MAX_DEPTH);
        let mut art = Vec::new();
        convert(&scene.nodes, Affine::IDENTITY, &mut GradientDefs::default(), &mut Notes::default(), &mut art);
        assert_eq!(art.len(), 3);
        let def = |a: &Art| match a {
            Art::Path { fill: Some(Paint { gradient: Some(g), .. }), .. } => Arc::clone(&g.gradient),
            _ => panic!("a gradient"),
        };
        let first = def(&art[0]);
        for entry in &art[1..] {
            assert!(Arc::ptr_eq(&first, &def(entry)), "one definition for every path");
        }
        // Through the command the shared gradient is one swatch, however many paths use it.
        let mut s = session();
        let gradient_swatches = |s: &Session| {
            s.doc().unwrap().doc.swatches.iter().filter(|w| matches!(w.value, designcraft_color::swatch::SwatchValue::Gradient { .. })).count()
        };
        let before = gradient_swatches(&s);
        let r = s.execute("edit.pasteSvg", &json!({"svg": svg})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        assert_eq!(gradient_swatches(&s), before + 1, "one swatch shared by all three paths");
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
