//! A decoded craft-objects payload as a clipping.
//!
//! What DesignCraft cannot hold goes in the report: a path keeps its topmost fill and stroke, and
//! its fill's opacity when fill and stroke differ; a radial gradient is centred, and its ellipse
//! follows the object's box; even-odd paths become non-zero ones of the same area; a clip group
//! whose clipping object is not one path keeps its objects unclipped; stroke dash offsets and
//! arrowhead scales are left out; colours keep their components without their profiles.

use std::sync::Arc;

use craft_objects::model::{self as co, Feature};
use designcraft_color::swatch::SwatchValue;
use designcraft_color::{Color, ColorType, GradientKind, GradientStop};
use designcraft_doc::{Asset, AssetData, AssetId, Content, Document, Fill, Item, ItemId, LayerId, Shape, SpreadRef, Stroke, StrokeType};
use designcraft_geom::{Affine, Anchor, AnchorKind, PathData, Rect, Size, SubPath, Vec2};

use super::super::ClipSnapshot;
use crate::cmd::paste_swatches::PasteSwatches;

/// The page a payload without a page or bounds pastes onto (US Letter).
const DEFAULT_PAGE: Size = Size::new(612.0, 792.0);

/// Builds the clipping for one payload.
pub(super) struct Reader<'a> {
    pub(super) doc: Document,
    pub(super) payload: &'a co::Payload,
    pub(super) report: co::Report,
    pub(super) layer: LayerId,
    swatches: PasteSwatches,
    /// The stories and styles read so far.
    pub(super) text: super::text::ReadState,
}

pub(super) fn clipping(decoded: craft_objects::Decoded) -> Result<(ClipSnapshot, co::Report), String> {
    let craft_objects::Decoded { payload, report } = decoded;
    let usable = |s: &Size| s.width.is_finite() && s.height.is_finite() && s.width > 0.0 && s.height > 0.0;
    let page = payload.page.filter(usable).or(payload.bounds.map(|b| b.size()).filter(usable)).unwrap_or(DEFAULT_PAGE);
    let new = designcraft_doc::build::NewDocument {
        width: page.width,
        height: page.height,
        pages: 1,
        facing_pages: false,
        primary_text_frame: false,
        ..Default::default()
    };
    let mut r = Reader::new(Document::new(&new), &payload, report);
    let items: Vec<Item> = payload.nodes.iter().filter_map(|n| r.node(n)).collect();
    super::text::thread_read(&mut r);
    let Reader { mut doc, report, .. } = r;
    if items.is_empty() {
        return Err("the copied objects hold nothing DesignCraft can paste".into());
    }
    for it in items {
        doc.insert_item(SpreadRef::Doc(0), it, None).map_err(|e| e.to_string())?;
    }
    // Point text pastes as auto-sized frames: fit them to their text now.
    let fit = crate::autosize::candidates(&doc, None);
    crate::autosize::fit(&mut doc, fit);
    Ok((ClipSnapshot { doc: Arc::new(doc), origin: 0.0 }, report))
}

fn blend(b: co::BlendMode) -> designcraft_color::BlendMode {
    use designcraft_color::BlendMode as B;
    match b {
        co::BlendMode::Darken => B::Darken,
        co::BlendMode::Multiply => B::Multiply,
        co::BlendMode::ColorBurn => B::ColorBurn,
        co::BlendMode::Lighten => B::Lighten,
        co::BlendMode::Screen => B::Screen,
        co::BlendMode::ColorDodge => B::ColorDodge,
        co::BlendMode::Overlay => B::Overlay,
        co::BlendMode::SoftLight => B::SoftLight,
        co::BlendMode::HardLight => B::HardLight,
        co::BlendMode::Difference => B::Difference,
        co::BlendMode::Exclusion => B::Exclusion,
        co::BlendMode::Hue => B::Hue,
        co::BlendMode::Saturation => B::Saturation,
        co::BlendMode::Color => B::Color,
        co::BlendMode::Luminosity => B::Luminosity,
        _ => B::Normal,
    }
}

fn arrowhead(a: Option<co::Arrowhead>) -> designcraft_doc::Arrowhead {
    use designcraft_doc::Arrowhead as A;
    match a.map(|a| a.shape) {
        Some(co::ArrowheadShape::OpenArrow) => A::Simple,
        Some(co::ArrowheadShape::Triangle) => A::Triangle,
        Some(co::ArrowheadShape::Barbed) => A::Barbed,
        Some(co::ArrowheadShape::Circle) => A::CircleSolid,
        Some(co::ArrowheadShape::CircleOpen) => A::Circle,
        Some(co::ArrowheadShape::Square) => A::SquareSolid,
        Some(co::ArrowheadShape::SquareOpen) => A::Square,
        Some(co::ArrowheadShape::Bar) => A::Bar,
        _ => A::None,
    }
}

pub(super) fn path_data(subpaths: &[co::SubPath]) -> PathData {
    PathData::new(
        subpaths
            .iter()
            .filter(|sp| !sp.anchors.is_empty())
            .map(|sp| {
                let anchors = sp
                    .anchors
                    .iter()
                    .map(|a| Anchor {
                        p: a.p,
                        h_in: a.h_in,
                        h_out: a.h_out,
                        kind: if a.kind == co::AnchorKind::Smooth { AnchorKind::Smooth } else { AnchorKind::Corner },
                    })
                    .collect();
                SubPath::new(anchors, sp.closed)
            })
            .collect(),
    )
}

/// `c` with tint `t` taken out again (the format gives colours with their tint applied).
fn untint(c: Color, t: f32) -> Color {
    if !(t > 0.0 && t < 1.0) {
        return c;
    }
    let ink = |v: f32| (v / t).clamp(0.0, 1.0);
    let light = |v: f32| (1.0 - (1.0 - v) / t).clamp(0.0, 1.0);
    match c {
        Color::Cmyk { c, m, y, k } => Color::cmyk(ink(c), ink(m), ink(y), ink(k)),
        Color::Gray { k } => Color::gray(ink(k)),
        Color::Rgb { r, g, b } => Color::rgb(light(r), light(g), light(b)),
    }
}

/// The aspect (height over width) a radial gradient's ellipse takes on an object with `b`.
fn box_aspect(b: Rect) -> f64 {
    if b.width() > 1e-9 && b.height() > 1e-9 { b.height() / b.width() } else { 1.0 }
}

impl<'a> Reader<'a> {
    /// A reader into `doc` (its first spread, with only the special swatches) for `payload`.
    pub(super) fn new(mut doc: Document, payload: &'a co::Payload, report: co::Report) -> Self {
        doc.spreads.truncate(1);
        // Only the swatches the objects use, so Paste brings no others along.
        doc.swatches.retain(|w| w.is_special());
        let layer = doc.default_layer();
        Reader { swatches: PasteSwatches::new(&doc), doc, payload, report, layer, text: Default::default() }
    }

    pub(super) fn drop(&mut self, f: Feature) {
        self.report.drop_feature(f);
    }

    pub(super) fn new_item(&mut self, shape: Shape, path: PathData) -> Item {
        let mut it = Item::new(ItemId(self.doc.alloc()), self.layer, shape, path);
        it.stroke = Stroke::none();
        it
    }

    fn group_of(&mut self, children: Vec<Item>) -> Option<Item> {
        if children.is_empty() {
            return None;
        }
        let mut g = self.new_item(Shape::Group, PathData::default());
        g.content = Content::Group { items: children.into_iter().map(Arc::new).collect() };
        Some(g)
    }

    /// Node `n` as an item whose transform maps into the parent's space.
    pub(super) fn node(&mut self, n: &co::Node) -> Option<Item> {
        let xf = n.transform.unwrap_or(Affine::IDENTITY);
        let mut it = match &n.kind {
            co::NodeKind::Group(g) => self.group(g, xf)?,
            co::NodeKind::Path(p) => self.path(p, xf)?,
            co::NodeKind::Image(img) => {
                if img.link.is_some() {
                    self.drop(Feature::ImageLink);
                }
                self.image(img.asset, img.width, img.height, img.clip.as_ref(), xf)?
            }
            co::NodeKind::Text(t) => match super::text::read_text(self, n, t, xf) {
                Some(it) => it,
                None => {
                    self.drop(Feature::Text);
                    self.fallback(n, xf)?
                }
            },
            // `table_frame` reports a table it can't hold.
            co::NodeKind::Table(t) => match super::table::table_frame(self, t, xf) {
                Some(it) => it,
                None => self.fallback(n, xf)?,
            },
            _ => return None,
        };
        it.name = n.name.clone();
        it.hidden = !n.visible;
        it.locked = n.locked;
        // A path's paint opacity is already in its opacity.
        it.opacity = (it.opacity * n.opacity as f32).clamp(0.0, 1.0);
        it.blend = blend(n.blend);
        Some(it)
    }

    /// A node's fallback, when it has one.
    fn fallback(&mut self, n: &co::Node, xf: Affine) -> Option<Item> {
        match n.fallback.as_ref()? {
            co::Fallback::Nodes(nodes) => {
                let children = nodes.iter().filter_map(|c| self.node(c)).collect();
                let mut g = self.group_of(children)?;
                g.xf = xf;
                Some(g)
            }
            co::Fallback::Image { asset, transform } => {
                let bytes = &self.payload.assets.get(*asset)?.bytes;
                let (w, h) = designcraft_images::pixel_size(bytes)?;
                self.image(*asset, w, h, None, xf * *transform)
            }
            _ => None,
        }
    }

    fn group(&mut self, g: &co::Group, xf: Affine) -> Option<Item> {
        let mut children = g.children.as_slice();
        if g.clip == co::ClipMode::Outline
            && let Some((first, rest)) = children.split_first()
        {
            if let co::NodeKind::Path(p) = &first.kind {
                // Paste Into: a frame whose path is the clipping path, holding the rest.
                let mut path = self.path_data(p, true);
                path.transform(first.transform.unwrap_or(Affine::IDENTITY));
                let items: Vec<Arc<Item>> = rest.iter().filter_map(|c| self.node(c)).map(Arc::new).collect();
                let mut frame = self.new_item(Shape::Path, path);
                frame.xf = xf;
                frame.isolate = g.isolate;
                frame.knockout = g.knockout;
                if !items.is_empty() {
                    frame.content = Content::Group { items };
                }
                return Some(frame);
            }
            self.drop(Feature::ClipGroup);
            children = rest;
        }
        let children = children.iter().filter_map(|c| self.node(c)).collect();
        let mut it = self.group_of(children)?;
        it.xf = xf;
        it.isolate = g.isolate;
        it.knockout = g.knockout;
        Some(it)
    }

    /// The path's subpaths. DesignCraft fills non-zero, so a filled even-odd path becomes the
    /// non-zero path of the same area; one it can't become keeps its outline and is reported.
    fn path_data(&mut self, p: &co::Path, filled: bool) -> PathData {
        self.outline(&p.subpaths, p.fill_rule, filled)
    }

    fn outline(&mut self, subpaths: &[co::SubPath], rule: co::FillRule, filled: bool) -> PathData {
        use designcraft_geom::pathfinder::{NonZero, even_odd_to_nonzero};
        let data = path_data(subpaths);
        if rule != co::FillRule::EvenOdd || !filled {
            return data;
        }
        match even_odd_to_nonzero(&data) {
            NonZero::Same => data,
            // The non-zero outlines are closed: an open subpath would gain a side its stroke shows.
            NonZero::Path(nonzero) if data.subpaths.iter().all(|s| s.closed) => nonzero,
            NonZero::Path(_) | NonZero::Unresolved => {
                self.drop(Feature::FillRule);
                data
            }
        }
    }

    fn path(&mut self, p: &co::Path, xf: Affine) -> Option<Item> {
        let filled = p.fills.iter().any(|f| !matches!(f, co::Paint::None));
        let data = self.path_data(p, filled);
        if data.subpaths.is_empty() {
            return None;
        }
        let anchors = data.anchor_count();
        let straight = |a: &Anchor| a.h_in == a.p && a.h_out == a.p;
        let line = data.subpaths.len() == 1 && anchors == 2 && data.subpaths.iter().all(|s| !s.closed && s.anchors.iter().all(straight));
        let open = data.subpaths.iter().all(|s| !s.closed);
        let bounds = data.bounds().unwrap_or(Rect::ZERO);
        let mut it = self.new_item(if line { Shape::GraphicLine } else { Shape::Path }, data);
        it.xf = xf;
        if p.fills.len() > 1 {
            self.drop(Feature::MultipleFills);
        }
        if p.strokes.len() > 1 {
            self.drop(Feature::MultipleStrokes);
        }
        let fill = p.fills.last().and_then(|f| self.paint(f, bounds));
        let stroke = p.strokes.last().and_then(|s| self.stroke(s, bounds, open));
        // DesignCraft has one opacity per object: the fill's, or the stroke's on a path without fill.
        let opacity = match (&fill, &stroke) {
            (Some((_, f)), Some((_, s))) => {
                if (f - s).abs() > 1e-6 {
                    self.drop(Feature::Opacity);
                }
                *f
            }
            (Some((_, o)), None) | (None, Some((_, o))) => *o,
            (None, None) => 1.0,
        };
        it.opacity = opacity.clamp(0.0, 1.0) as f32;
        if let Some((f, _)) = fill {
            it.fill = f;
        }
        if let Some((s, _)) = stroke {
            it.stroke = s;
        }
        Some(it)
    }

    fn color(&mut self, c: &co::Colour) -> Color {
        if c.profile.is_some() {
            self.drop(Feature::Profile);
        }
        let v = |i: usize| c.components.get(i).copied().unwrap_or(0.0) as f32;
        match c.space {
            co::ColourSpace::Rgb => Color::rgb(v(0), v(1), v(2)),
            co::ColourSpace::Cmyk => Color::cmyk(v(0), v(1), v(2), v(3)),
            co::ColourSpace::Gray => Color::gray((1.0 - v(0)).clamp(0.0, 1.0)),
            // As IDML import converts Lab swatches.
            co::ColourSpace::Lab => {
                use designcraft_color::cms::lab;
                let [r, g, b] = lab::xyz_to_srgb(lab::lab_to_xyz(lab::Lab::new(v(0), v(1), v(2))));
                Color::rgb(r, g, b)
            }
            _ => Color::BLACK,
        }
    }

    /// The table swatch a paint's hint names, when it has a name.
    fn hinted(&self, id: Option<co::SwatchId>) -> Option<&co::Swatch> {
        self.payload.swatches.get(id?.0 as usize).filter(|s| !s.name.is_empty())
    }

    /// `paint` as a fill (swatch, tint, gradient vector) on an object with `bounds`, and the
    /// paint's opacity.
    pub(super) fn paint(&mut self, paint: &co::Paint, bounds: Rect) -> Option<(Fill, f64)> {
        match paint {
            co::Paint::Solid(s) => {
                let (swatch, tint) = self.solid(s);
                Some((Fill { swatch, tint, ..Fill::none() }, s.opacity))
            }
            co::Paint::Gradient(g) if !g.stops.is_empty() => {
                let (swatch, vector) = self.gradient(g, bounds);
                Some((Fill { swatch, gradient_vector: Some(vector), ..Fill::none() }, 1.0))
            }
            _ => None,
        }
    }

    /// A solid paint's swatch and tint: the hinted swatch when the table has it (the clipping
    /// keeps its own definition of a name it already has), a spot ink's swatch, else an unnamed
    /// swatch of the colour.
    fn solid(&mut self, s: &co::Solid) -> (String, f32) {
        let tint = s.tint.map_or(1.0, |t| t.clamp(0.0, 1.0) as f32);
        if let Some(sw) = self.hinted(s.swatch)
            && let co::Paint::Solid(base) = &sw.paint
        {
            let (name, spot, base) = (sw.name.clone(), sw.spot || base.colour.spot.is_some(), base.colour.clone());
            let color = self.color(&base);
            let color_type = if spot { ColorType::Spot } else { ColorType::Process };
            return (self.swatches.named(&mut self.doc, &name, SwatchValue::Color { color, color_type }), tint);
        }
        let color = self.color(&s.colour);
        if let Some(ink) = &s.colour.spot {
            let value = SwatchValue::Color { color: untint(color, tint), color_type: ColorType::Spot };
            return (self.swatches.named(&mut self.doc, ink, value), tint);
        }
        (self.swatches.color(&mut self.doc, color), 1.0)
    }

    /// A gradient's swatch and its vector in the object's space. DesignCraft's radial gradients
    /// are centred circles stretched to the object's box: a focal point, or an ellipse of another
    /// shape, is approximated and reported.
    fn gradient(&mut self, g: &co::Gradient, bounds: Rect) -> (String, [f64; 4]) {
        let mut clamped = false;
        let mut stops = Vec::with_capacity(g.stops.len());
        for s in &g.stops {
            let midpoint = s.midpoint.clamp(0.13, 0.87);
            clamped |= (midpoint - s.midpoint).abs() > 1e-6;
            let color = self.color(&s.colour);
            stops.push(GradientStop {
                opacity: s.opacity.clamp(0.0, 1.0) as f32,
                midpoint: midpoint as f32,
                ..GradientStop::new(s.offset.clamp(0.0, 1.0) as f32, color)
            });
        }
        if clamped {
            self.drop(Feature::GradientMidpoint);
        }
        let radial = g.shape == co::GradientShape::Radial;
        let gradient = designcraft_color::Gradient { kind: if radial { GradientKind::Radial } else { GradientKind::Linear }, stops };
        let name = match self.hinted(g.swatch).filter(|s| matches!(s.paint, co::Paint::Gradient(_))).map(|s| s.name.clone()) {
            Some(name) => self.swatches.named(&mut self.doc, &name, SwatchValue::Gradient { gradient }),
            None => self.swatches.gradient(&mut self.doc, &gradient),
        };
        let t = g.transform.unwrap_or(Affine::IDENTITY);
        let [a, b, c, d, _, _] = t.as_coeffs();
        let start = t * g.start;
        let axis = g.end - g.start;
        if radial {
            let r = axis.hypot();
            // The gradient's circle under the transform: axis-aligned when the transform has no
            // rotation or skew.
            let aligned = b.abs() <= 1e-9 * a.abs().max(d.abs()) && c.abs() <= 1e-9 * a.abs().max(d.abs());
            let (rx, ry) = if aligned { (a.abs() * r, d.abs() * r) } else { (t.determinant().abs().sqrt() * r, t.determinant().abs().sqrt() * r) };
            let rx = rx.max(1e-3);
            let off_centre = g.focal.is_some_and(|f| (f - g.start).hypot() > 1e-6 * r.max(1.0));
            if !aligned || off_centre || (ry / rx - box_aspect(bounds)).abs() > 0.01 * box_aspect(bounds) {
                self.drop(Feature::RadialGradient);
            }
            return (name, [start.x, start.y, start.x + rx, start.y]);
        }
        // A linear gradient stays linear under any affine: its colour changes along the
        // transformed axis's normal direction, `L^-T · axis / |axis|²`.
        let len2 = axis.hypot2();
        let det = t.determinant();
        if len2 < 1e-18 || det.abs() < 1e-18 {
            let end = t * g.end;
            return (name, [start.x, start.y, end.x, end.y]);
        }
        let n = Vec2::new(d * axis.x - b * axis.y, -c * axis.x + a * axis.y) / (det * len2);
        let end = start + n / n.hypot2();
        (name, [start.x, start.y, end.x, end.y])
    }

    fn stroke(&mut self, s: &co::Stroke, bounds: Rect, open: bool) -> Option<(Stroke, f64)> {
        let (fill, opacity) = self.paint(&s.paint, bounds)?;
        // The Stroke weight field's range.
        let w = super::text::within(s.width, 0.0, 1000.0);
        let dotted = s.dash.len() == 2 && s.dash[0] == 0.0 && (s.dash[1] - 2.0 * w).abs() <= 1e-6 * w.max(1.0) && s.cap == co::Cap::Round;
        let kind = if s.dash.is_empty() {
            StrokeType::Solid
        } else if dotted {
            StrokeType::Dotted
        } else {
            StrokeType::Dashed { pattern: s.dash.clone() }
        };
        if !s.dash.is_empty() && s.dash_offset != 0.0 {
            self.drop(Feature::Dash);
        }
        let scaled = |a: Option<co::Arrowhead>| a.is_some_and(|a| (a.scale - 1.0).abs() > 1e-9);
        if scaled(s.arrowheads.start) || scaled(s.arrowheads.end) {
            self.drop(Feature::Arrowheads);
        }
        let stroke = Stroke {
            swatch: fill.swatch,
            tint: fill.tint,
            gradient_vector: fill.gradient_vector,
            weight: w,
            kind,
            align: match s.align {
                co::Align::Inside if !open => designcraft_doc::StrokeAlign::Inside,
                co::Align::Outside if !open => designcraft_doc::StrokeAlign::Outside,
                _ => designcraft_doc::StrokeAlign::Center,
            },
            cap: match s.cap {
                co::Cap::Round => designcraft_doc::Cap::Round,
                co::Cap::Square => designcraft_doc::Cap::Projecting,
                _ => designcraft_doc::Cap::Butt,
            },
            join: match s.join {
                co::Join::Round => designcraft_doc::Join::Round,
                co::Join::Bevel => designcraft_doc::Join::Bevel,
                _ => designcraft_doc::Join::Miter,
            },
            // The Miter Limit field's range.
            miter_limit: super::text::within(s.miter, 1.0, 500.0),
            start: arrowhead(s.arrowheads.start),
            end: arrowhead(s.arrowheads.end),
            ..Stroke::default()
        };
        Some((stroke, opacity))
    }

    /// An image as a graphic frame: the frame's path is the image's clip (or its rectangle) and
    /// the frame has no transform of its own, so its path is in the parent's space. `xf` maps
    /// the image's pixels there.
    fn image(&mut self, asset: co::AssetId, w: u32, h: u32, clip: Option<&co::ClipPath>, xf: Affine) -> Option<Item> {
        let file = self.payload.assets.get(asset)?;
        let (w, h) = (w.max(1), h.max(1));
        let (pw, ph) = (f64::from(w), f64::from(h));
        let natural = designcraft_render::natural_size(&file.bytes, 0)
            .filter(|(nw, nh)| nw.is_finite() && nh.is_finite() && *nw > 0.0 && *nh > 0.0)
            .unwrap_or((pw, ph));
        let mut outline = match clip {
            Some(c) => self.outline(&c.subpaths, c.fill_rule, true),
            None => designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, pw, ph)),
        };
        outline.transform(xf);
        let id = AssetId(self.doc.alloc());
        let data = AssetData::embedded(file.bytes.clone());
        let asset =
            self.doc.add_asset(Asset { id, name: "Pasted image".into(), mime: file.mime.clone(), data, pixels: Some((w, h)), ..Default::default() });
        let mut frame = self.new_item(Shape::Rectangle, outline);
        frame.content = Content::Graphic(designcraft_doc::Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset,
            size: natural,
            xf: xf * Affine::scale_non_uniform(pw / natural.0, ph / natural.1),
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Fill::none(),
        });
        Some(frame)
    }
}
