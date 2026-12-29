//! A clipping's objects as a craft-objects payload.
//!
//! The core leaves out what only DesignCraft draws; it rides in DesignCraft's private flavour:
//! effects, stripe, wavy and hashed stroke types (written as solid strokes), gap colours,
//! overprint, text wrap, object styles, layers, nonprinting, live corners as options (their shape
//! is baked into the path), interactive features (buttons, form fields, media, object states),
//! and a placed raster image's own swatch and layer choices. A fill or stroke level at Normal
//! without effects is multiplied into that paint's opacity; other fill, stroke, text and graphic
//! levels ride in the private flavour only. Arrowheads go by the shared names:
//! Simple - Wide and Triangle - Wide are written as the plain shapes, and Curved, which has no
//! shared name, is left out.

use std::collections::HashMap;
use std::sync::Arc;

use craft_objects::model as co;
use designcraft_color::swatch::{Swatch, SwatchValue};
use designcraft_color::{BlendMode, Color, ColorType, GradientKind};
use designcraft_doc::{
    Content, Document, Fill, Item, ItemId, Page, Spread, SpreadRef, StoryId, StrokeType, Table, TextFrame, TextFrameOptions, Transparency,
};
use designcraft_geom::{Affine, BezPath, PathData, Point, Rect, Shape as _, Size, Vec2};

use super::super::ClipSnapshot;

/// Builds one payload: node ids, the swatch table and the embedded files.
pub(super) struct Writer<'a> {
    pub(super) doc: &'a Document,
    pub(super) cache: &'a designcraft_compose::Cache,
    pub(super) payload: co::Payload,
    next_id: u32,
    swatches: HashMap<String, co::SwatchId>,
    /// The stories, fonts and styles written so far.
    pub(super) text: super::text::Tables,
}

pub(super) fn payload(snap: &ClipSnapshot, cache: &designcraft_compose::Cache) -> co::Payload {
    let generator = co::Generator { app: "DesignCraft".into(), version: env!("CARGO_PKG_VERSION").into() };
    let doc = on_path_text_on_one_subpath(&snap.doc);
    let doc = doc.as_ref().unwrap_or(&snap.doc);
    let mut w = Writer::new(doc, cache, generator);
    let Some(sp) = doc.spreads.first() else { return w.payload };
    let bounds = sp.items.iter().filter(|it| it.is_group() || !it.path.is_empty()).map(|it| it.bounds()).reduce(|a, b| a.union(b));
    let page = source_page(sp, bounds);
    let shift = Affine::translate((-page.map_or(snap.origin, |p| p.x), 0.0));
    w.payload.page = page.map(|p| Size::new(p.width, p.height));
    w.payload.bounds = bounds.map(|b| shift.transform_rect_bbox(b));
    let nodes: Vec<co::Node> = sp.items.iter().filter_map(|it| w.item(it, shift)).collect();
    w.payload.nodes = nodes;
    super::text::thread_written(&mut w);
    w.payload
}

/// The page of `sp` that objects with `bounds` (spread coordinates) are on: the one they overlap
/// most, the first on a tie. `page` and `bounds` are in its points (design 3.2); pages start at
/// y 0.
fn source_page(sp: &Spread, bounds: Option<Rect>) -> Option<&Page> {
    let overlap = |p: &Page| {
        bounds.map_or(0.0, |b| {
            let w = (b.max_x().min(p.x + p.width) - b.min_x().max(p.x)).max(0.0);
            let h = (b.max_y().min(p.height) - b.min_y().max(0.0)).max(0.0);
            w * h
        })
    };
    sp.pages.iter().fold(None, |best: Option<&Page>, p| match best {
        Some(b) if overlap(p) <= overlap(b) => Some(b),
        _ => Some(p),
    })
}

/// The payload for a copy of `table`, a table of document story `host`, alone: one root table
/// node with a rendered PNG as its fallback. The node sits where the table's first part is laid
/// out, on the page it overlaps most, in that page's points; a table laid out in no frame sits at
/// the origin with no page.
pub(super) fn table_payload(doc: &Document, cache: &designcraft_compose::Cache, host: StoryId, table: &Table) -> co::Payload {
    let generator = co::Generator { app: "DesignCraft".into(), version: env!("CARGO_PKG_VERSION").into() };
    let mut w = Writer::new(doc, cache, generator);
    let (written, _) = super::table::table_out(&mut w, host, table);
    let size = Rect::new(0.0, 0.0, written.columns.iter().sum(), written.rows.iter().map(|r| r.height).sum());
    let mut node = w.node(co::NodeKind::Table(written));
    if let Some((sr, to_spread)) = laid_out(doc, cache, host, table.id) {
        let bounds = to_spread.transform_rect_bbox(size);
        let page = doc.spread(sr).and_then(|sp| source_page(sp, Some(bounds)));
        let xf = Affine::translate((-page.map_or(0.0, |p| p.x), 0.0)) * to_spread;
        w.payload.page = page.map(|p| Size::new(p.width, p.height));
        w.payload.bounds = Some(xf.transform_rect_bbox(size));
        node.transform = (xf != Affine::IDENTITY).then_some(xf);
    } else {
        w.payload.bounds = Some(size);
    }
    if let Some((png, transform)) = table_png(doc, cache, table, size.height()) {
        let asset = w.payload.add_asset("image/png", png);
        node.fallback = Some(co::Fallback::Image { asset, transform });
    }
    w.payload.nodes = vec![node];
    w.payload
}

/// Where table `id` of story `host` is first laid out: its spread, and the map from the table's
/// own space (origin at its top left) into the spread.
fn laid_out(doc: &Document, cache: &designcraft_compose::Cache, host: StoryId, id: u64) -> Option<(SpreadRef, Affine)> {
    let cs = cache.get(doc, host, None);
    let (frame, frag, place) =
        cs.frames.iter().find_map(|f| designcraft_compose::placed_table_frags(f, id).into_iter().next().map(|(t, place, _)| (f.frame, t, place)))?;
    let loc = doc.find(frame)?;
    let it = doc.item_at(&loc)?;
    let to_spread = doc.parent_xf(&loc) * it.xf * doc.text_local(it);
    Some((loc.spread, to_spread * place * Affine::translate(frag.rect.origin().to_vec2())))
}

/// `table` drawn alone at the copy PNG's resolution and limits, with the map from the PNG's pixels
/// into the table's own space. It is laid out in a frame of its own sized for `tall`, the rows'
/// height as the source lays them out, so a table split across frames shows whole; rows the source
/// never laid out may set taller, and the frame grows until every row fits.
fn table_png(doc: &Document, cache: &designcraft_compose::Cache, table: &Table, tall: f64) -> Option<(Vec<u8>, Affine)> {
    let first = doc.spreads.first()?.clone();
    let wide: f64 = table.columns.iter().map(|c| c.width).sum();
    let o = &table.options;
    let mut height = tall + o.space_before.max(0.0) + o.space_after.max(0.0) + 1.0;
    let mut tries = 0;
    let (d, cs, to_spread) = loop {
        let rect = Rect::new(0.0, 0.0, wide.max(1.0), height);
        let mut d = doc.clone();
        let page = Page { x: 0.0, width: rect.width(), height: rect.height(), parent: None, ..first.pages.first()?.clone() };
        d.spreads = vec![Arc::new(Spread { pages: vec![page], items: Vec::new().into(), parent: None, hidden: false, ..(*first).clone() })];
        let (id, sid) = (ItemId(d.alloc()), StoryId(d.alloc()));
        let mut story = designcraft_doc::Story::new(sid);
        story.insert_table(0, table.clone());
        story.frames.push(id);
        d.stories.insert(sid, Arc::new(story));
        let mut frame = Item::new(id, d.default_layer(), designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(rect));
        frame.content = Content::Text(TextFrame { story: sid, options: TextFrameOptions::default() });
        let to_spread = d.text_local(&frame);
        d.insert_item(SpreadRef::Doc(0), frame, None).ok()?;
        let cs = cache.get(&d, sid, None);
        tries += 1;
        if !cs.is_overset() || tries == 4 {
            break (d, cs, to_spread);
        }
        height *= 2.0;
    };
    let frag = cs.frames.first()?.tables.first()?;
    // Edges are centred on the grid lines.
    let half = frag.strokes.iter().map(|s| s.stroke.weight).fold(0.0, f64::max) / 2.0;
    let bounds = to_spread.transform_rect_bbox(frag.rect.inflate(half, half));
    let (png, _, view) = crate::cmd::spread_png(&d, cache, bounds)?;
    let to_table = Affine::translate(-frag.rect.origin().to_vec2()) * to_spread.inverse() * view.inverse();
    Some((png, to_table))
}

/// craft-objects lays text on a path along one subpath; DesignCraft along all of a compound path's.
/// The clipping with each on-path text frame cut to its first subpath, so the frame written, the
/// start and end measured on it and the outlines composed along it agree; `None` when no on-path
/// text frame has more than one subpath.
fn on_path_text_on_one_subpath(doc: &Document) -> Option<Document> {
    fn compound_on_path(it: &Item) -> bool {
        it.text_frame().is_some_and(|tf| tf.options.path.is_some()) && it.path.subpaths.len() > 1
    }
    fn needs_cut(it: &Arc<Item>) -> bool {
        let mut found = false;
        it.walk(&mut |i| found |= compound_on_path(i));
        found
    }
    fn cut(it: &mut Arc<Item>) {
        if !needs_cut(it) {
            return;
        }
        let it = Arc::make_mut(it);
        if compound_on_path(it) {
            it.path.subpaths.truncate(1);
        }
        for c in it.children_mut().into_iter().flatten() {
            cut(c);
        }
    }
    let sp = doc.spreads.first()?;
    if !sp.items.iter().any(needs_cut) {
        return None;
    }
    let mut d = doc.clone();
    let sp = Arc::make_mut(&mut d.spreads[0]);
    for it in sp.items.iter_mut() {
        cut(it);
    }
    Some(d)
}

pub(super) fn blend(b: designcraft_color::BlendMode) -> co::BlendMode {
    use designcraft_color::BlendMode as B;
    match b {
        B::Normal => co::BlendMode::Normal,
        B::Darken => co::BlendMode::Darken,
        B::Multiply => co::BlendMode::Multiply,
        B::ColorBurn => co::BlendMode::ColorBurn,
        B::Lighten => co::BlendMode::Lighten,
        B::Screen => co::BlendMode::Screen,
        B::ColorDodge => co::BlendMode::ColorDodge,
        B::Overlay => co::BlendMode::Overlay,
        B::SoftLight => co::BlendMode::SoftLight,
        B::HardLight => co::BlendMode::HardLight,
        B::Difference => co::BlendMode::Difference,
        B::Exclusion => co::BlendMode::Exclusion,
        B::Hue => co::BlendMode::Hue,
        B::Saturation => co::BlendMode::Saturation,
        B::Color => co::BlendMode::Color,
        B::Luminosity => co::BlendMode::Luminosity,
    }
}

/// A DesignCraft colour in the format's terms. DesignCraft's grey is ink (0 is white), the
/// format's is light (0 is black).
pub(super) fn colour(c: Color) -> co::Colour {
    let (space, components) = match c {
        Color::Rgb { r, g, b } => (co::ColourSpace::Rgb, vec![r, g, b]),
        Color::Cmyk { c, m, y, k } => (co::ColourSpace::Cmyk, vec![c, m, y, k]),
        Color::Gray { k } => (co::ColourSpace::Gray, vec![1.0 - k]),
    };
    co::Colour { space, components: components.into_iter().map(f64::from).collect(), profile: None, spot: None }
}

fn solid(colour: co::Colour) -> co::Paint {
    co::Paint::Solid(co::Solid { colour, ..Default::default() })
}

pub(super) fn subpaths(path: &PathData) -> Vec<co::SubPath> {
    path.subpaths
        .iter()
        .map(|sp| {
            let anchors = sp
                .anchors
                .iter()
                .map(|a| co::Anchor {
                    p: a.p,
                    h_in: a.h_in,
                    h_out: a.h_out,
                    kind: match a.kind {
                        designcraft_geom::AnchorKind::Corner => co::AnchorKind::Corner,
                        designcraft_geom::AnchorKind::Smooth => co::AnchorKind::Smooth,
                    },
                })
                .collect();
            co::SubPath::new(anchors, sp.closed)
        })
        .collect()
}

fn arrowhead(a: designcraft_doc::Arrowhead) -> Option<co::Arrowhead> {
    use designcraft_doc::Arrowhead as A;
    let shape = match a {
        A::None | A::Curved => return None,
        A::Simple | A::SimpleWide => co::ArrowheadShape::OpenArrow,
        A::Triangle | A::TriangleWide => co::ArrowheadShape::Triangle,
        A::Barbed => co::ArrowheadShape::Barbed,
        A::Circle => co::ArrowheadShape::CircleOpen,
        A::CircleSolid => co::ArrowheadShape::Circle,
        A::Square => co::ArrowheadShape::SquareOpen,
        A::SquareSolid => co::ArrowheadShape::Square,
        A::Bar => co::ArrowheadShape::Bar,
    };
    Some(co::Arrowhead::new(shape))
}

/// An item's outline as the renderer draws it: live corners applied.
pub(super) fn outline(it: &Item) -> (PathData, BezPath) {
    if it.corners.is_none() {
        return (it.path.clone(), it.path.to_bezpath());
    }
    let bp = designcraft_render::stroked_path(it);
    (PathData::from_bezpath(&bp), bp)
}

impl<'a> Writer<'a> {
    /// A writer of an empty payload from `generator` for objects of `doc`, laid out by `cache`.
    pub(super) fn new(doc: &'a Document, cache: &'a designcraft_compose::Cache, generator: co::Generator) -> Self {
        Writer { doc, cache, payload: co::Payload::new(generator), next_id: 0, swatches: HashMap::new(), text: Default::default() }
    }

    /// A node of `kind` with a fresh id.
    pub(super) fn node(&mut self, kind: co::NodeKind) -> co::Node {
        let id = co::NodeId(self.next_id);
        self.next_id += 1;
        co::Node::new(id, kind)
    }

    pub(super) fn path(&mut self, subpaths: Vec<co::SubPath>, fills: Vec<co::Paint>, strokes: Vec<co::Stroke>) -> co::Node {
        self.node(co::NodeKind::Path(co::Path { subpaths, fill_rule: co::FillRule::NonZero, fills, strokes }))
    }

    /// `it` and what it holds; `parent` goes before its transform.
    pub(super) fn item(&mut self, it: &Item, parent: Affine) -> Option<co::Node> {
        let mut node = match &it.content {
            Content::Group { items } if it.is_group() => {
                let children: Vec<co::Node> = items.iter().filter_map(|c| self.item(c, Affine::IDENTITY)).collect();
                if children.is_empty() {
                    return None;
                }
                self.node(co::NodeKind::Group(co::Group { children, isolate: it.isolate, knockout: it.knockout, ..Default::default() }))
            }
            Content::Group { items } => self.paste_into(it, items),
            Content::Graphic(_) => self.graphic(it),
            Content::Text(frame) => match super::text::write_text(self, it, frame) {
                Some(node) => node,
                None => self.plain(it)?,
            },
            Content::Unassigned => self.plain(it)?,
        };
        node.name = it.name.clone();
        node.visible = !it.hidden;
        node.locked = it.locked;
        node.opacity = f64::from(it.opacity);
        node.blend = blend(it.blend);
        // A lone image node keeps its pixel-to-frame transform after the frame's.
        let xf = parent * it.xf * node.transform.unwrap_or(Affine::IDENTITY);
        node.transform = (xf != Affine::IDENTITY).then_some(xf);
        Some(node)
    }

    /// A frame or path with its own fill and stroke and nothing in it.
    fn plain(&mut self, it: &Item) -> Option<co::Node> {
        let (path, bp) = outline(it);
        if path.is_empty() {
            return None;
        }
        let bounds = bp.bounding_box();
        let fills: Vec<co::Paint> = self.item_fill(it, bounds).into_iter().collect();
        let strokes: Vec<co::Stroke> = self.stroke(it, bounds).into_iter().collect();
        Some(self.path(subpaths(&path), fills, strokes))
    }

    /// `content` in frame `it`: the frame's fill below it and its stroke above, as DesignCraft
    /// draws a frame. The nodes are in the frame's inner space.
    pub(super) fn framed(&mut self, it: &Item, content: co::Node) -> co::Node {
        let (path, bp) = outline(it);
        let bounds = bp.bounding_box();
        let fill = self.item_fill(it, bounds);
        let stroke = self.stroke(it, bounds);
        if fill.is_none() && stroke.is_none() {
            return content;
        }
        let mut children = Vec::new();
        if let Some(f) = fill {
            children.push(self.path(subpaths(&path), vec![f], Vec::new()));
        }
        children.push(content);
        if let Some(s) = stroke {
            children.push(self.path(subpaths(&path), Vec::new(), vec![s]));
        }
        self.node(co::NodeKind::Group(co::Group { children, ..Default::default() }))
    }

    /// A frame holding pasted-in objects: a clip group whose first child is the frame's outline.
    fn paste_into(&mut self, it: &Item, items: &[Arc<Item>]) -> co::Node {
        let (path, _) = outline(it);
        let mut children = vec![self.path(subpaths(&path), Vec::new(), Vec::new())];
        children.extend(items.iter().filter_map(|c| self.item(c, Affine::IDENTITY)));
        let clip = self.node(co::NodeKind::Group(co::Group { children, clip: co::ClipMode::Outline, isolate: it.isolate, knockout: it.knockout }));
        self.framed(it, clip)
    }

    /// A graphic frame: its image clipped by the frame, between the frame's fill and stroke.
    fn graphic(&mut self, it: &Item) -> co::Node {
        match self.image(it) {
            Some(image) => self.framed(it, image),
            None => self.plain(it).unwrap_or_else(|| self.node(co::NodeKind::Group(co::Group::default()))),
        }
    }

    /// The frame's placed graphic as an image node in the frame's inner space, clipped by the
    /// frame (and by the graphic's own clipping path, when it has one).
    pub(super) fn image(&mut self, it: &Item) -> Option<co::Node> {
        let g = it.drawn_graphic(&self.doc.assets)?;
        let (gw, gh) = g.size;
        if !(gw > 0.0 && gh > 0.0) {
            return None;
        }
        let (mime, bytes, (pw, ph)) = self.embeddable(&g)?;
        let asset = self.payload.add_asset(mime, bytes);
        // Pixel space to the frame's inner space: the pixel grid covers the graphic's natural size.
        let px = g.xf * Affine::scale_non_uniform(gw / f64::from(pw), gh / f64::from(ph));
        if px.determinant().abs() < 1e-12 {
            return None;
        }
        let to_px = px.inverse();
        let (path, _) = outline(it);
        let mut image = co::Image::new(asset, pw, ph);
        let region = g.clip_region();
        image.clip = Some(match &region {
            Some((bp, inverted)) => co::ClipPath {
                subpaths: subpaths(&PathData::from_bezpath(&(to_px * bp.clone()))),
                fill_rule: if *inverted { co::FillRule::EvenOdd } else { co::FillRule::NonZero },
            },
            None => co::ClipPath { subpaths: subpaths(&path.transformed(to_px)), fill_rule: co::FillRule::NonZero },
        });
        let mut node = self.node(co::NodeKind::Image(image));
        node.transform = Some(px);
        if region.is_none() {
            return Some(node);
        }
        let frame = self.path(subpaths(&path), Vec::new(), Vec::new());
        Some(self.node(co::NodeKind::Group(co::Group { children: vec![frame, node], clip: co::ClipMode::Outline, ..Default::default() })))
    }

    /// The graphic's file as the format takes it, with its pixel size: PNG and JPEG as stored,
    /// other rasters as PNG, PDF, EPS and SVG drawn to a PNG.
    fn embeddable(&self, g: &designcraft_doc::Graphic) -> Option<(&'static str, Vec<u8>, (u32, u32))> {
        let asset = self.doc.assets.get(&g.asset)?;
        let bytes = asset.data.load().ok()?;
        let png = bytes.starts_with(b"\x89PNG\r\n\x1a\n");
        let jpeg = bytes.starts_with(&[0xff, 0xd8, 0xff]);
        if png || jpeg {
            let size = designcraft_images::pixel_size(&bytes).filter(|(w, h)| *w > 0 && *h > 0)?;
            return Some((if png { "image/png" } else { "image/jpeg" }, bytes.to_vec(), size));
        }
        let vector = designcraft_images::is_pdf(&bytes)
            || designcraft_images::is_svg(&bytes)
            || asset.mime.contains("postscript")
            || asset.mime.ends_with("eps");
        if vector {
            return self.drawn(g).map(|(png, w, h)| ("image/png", png, (w, h)));
        }
        let rgba = designcraft_images::decode_rgba(&bytes)?;
        let (w, h) = rgba.dimensions();
        Some(("image/png", designcraft_images::png_from_rgba(w, h, rgba.into_raw())?, (w, h)))
    }

    /// A vector graphic drawn at its natural size, at the copy PNG's resolution and limits.
    fn drawn(&self, g: &designcraft_doc::Graphic) -> Option<(Vec<u8>, u32, u32)> {
        let natural = Rect::new(0.0, 0.0, g.size.0, g.size.1);
        let mut d = self.doc.clone();
        let mut frame =
            Item::new(ItemId(d.alloc()), d.default_layer(), designcraft_doc::Shape::Rectangle, designcraft_geom::shapes::rectangle(natural));
        frame.content = Content::Graphic(designcraft_doc::Graphic { xf: Affine::IDENTITY, clip: None, ..g.clone() });
        let sp = d.spreads.first_mut()?;
        Arc::make_mut(sp).items = vec![Arc::new(frame)].into();
        let (png, (w, h), _) = crate::cmd::spread_png(&d, self.cache, natural)?;
        Some((png, w, h))
    }

    /// The swatch table entry for `s`, added on first use.
    fn swatch_id(&mut self, s: &Swatch) -> co::SwatchId {
        if let Some(id) = self.swatches.get(&s.name) {
            return *id;
        }
        let (paint, spot) = match &s.value {
            SwatchValue::Color { color, color_type } => {
                let spot = *color_type == ColorType::Spot;
                let mut c = colour(*color);
                c.spot = spot.then(|| s.name.clone());
                (solid(c), spot)
            }
            SwatchValue::Gradient { gradient } => {
                let (start, end) = (Point::ZERO, Point::new(1.0, 0.0));
                (co::Paint::Gradient(co::Gradient { start, end, ..self.gradient_stops(gradient) }), false)
            }
            _ => (co::Paint::None, false),
        };
        let id = co::SwatchId(self.payload.swatches.len() as u32);
        self.payload.swatches.push(co::Swatch { name: s.name.clone(), paint, global: true, spot });
        self.swatches.insert(s.name.clone(), id);
        id
    }

    /// Swatch `name` at `tint` as a solid paint: a tint swatch resolves to its base colour at the
    /// combined tint, so the paste links to the base swatch. Only swatches the Swatches panel
    /// lists go in the swatch table.
    pub(super) fn solid(&mut self, name: &str, tint: f32) -> co::Paint {
        let doc = self.doc;
        let (mut name, mut tint) = (name, tint);
        // As deep as `designcraft_color::swatch::resolve` follows tints.
        for _ in 0..=8 {
            let Some(s) = doc.swatches.iter().find(|s| s.name == name) else { return co::Paint::None };
            let base = match &s.value {
                SwatchValue::Tint { base, tint: t } => {
                    (name, tint) = (base, tint * t);
                    continue;
                }
                SwatchValue::None => return co::Paint::None,
                SwatchValue::Paper { .. } => return solid(colour(Color::WHITE)),
                SwatchValue::Registration => Color::cmyk(1.0, 1.0, 1.0, 1.0),
                SwatchValue::Gradient { gradient } => match gradient.stops.first() {
                    Some(stop) => stop.color,
                    None => return co::Paint::None,
                },
                SwatchValue::Color { color, .. } => *color,
            };
            let mut c = colour(designcraft_color::swatch::apply_tint(base, tint));
            let mut hint = None;
            if let SwatchValue::Color { color_type, .. } = &s.value {
                if *color_type == ColorType::Spot {
                    c.spot = Some(s.name.clone());
                }
                if !s.hidden {
                    hint = Some(self.swatch_id(s));
                }
            }
            let tint = (tint < 1.0).then(|| f64::from(tint.clamp(0.0, 1.0)));
            return co::Paint::Solid(co::Solid { colour: c, opacity: 1.0, swatch: hint, tint });
        }
        co::Paint::None
    }

    /// The gradient's stops in one colour space (CMYK when any stop is CMYK, grey when all are,
    /// else RGB), without its geometry.
    fn gradient_stops(&self, g: &designcraft_color::Gradient) -> co::Gradient {
        let cmyk = g.stops.iter().any(|s| matches!(s.color, Color::Cmyk { .. }));
        let gray = g.stops.iter().all(|s| matches!(s.color, Color::Gray { .. }));
        let convert = |c: Color| match c {
            Color::Gray { .. } if gray => c,
            Color::Cmyk { .. } => c,
            _ if cmyk => {
                let [c, m, y, k] = c.to_cmyk();
                Color::cmyk(c, m, y, k)
            }
            Color::Rgb { .. } => c,
            _ => {
                let [r, g, b] = c.to_rgb();
                Color::rgb(r, g, b)
            }
        };
        let stops = g
            .stops
            .iter()
            .map(|s| co::Stop {
                offset: f64::from(s.offset),
                colour: colour(convert(s.color)),
                opacity: f64::from(s.opacity),
                midpoint: f64::from(s.midpoint),
            })
            .collect();
        let shape = if g.kind == GradientKind::Radial { co::GradientShape::Radial } else { co::GradientShape::Linear };
        co::Gradient { shape, stops, ..Default::default() }
    }

    /// `fill` on an object whose (corner-applied) path has `bounds` in its own space, placed as
    /// the renderer places it: a freeform gradient goes as a linear one.
    pub(super) fn fill_paint(&mut self, fill: &Fill, bounds: Rect) -> Option<co::Paint> {
        if fill.is_none() {
            return None;
        }
        let doc = self.doc;
        let swatch = doc.swatches.iter().find(|s| s.name == fill.swatch)?;
        let SwatchValue::Gradient { gradient } = &swatch.value else {
            return Some(self.solid(&fill.swatch, fill.tint)).filter(|p| !matches!(p, co::Paint::None));
        };
        if gradient.stops.is_empty() {
            return None;
        }
        let mut g = self.gradient_stops(gradient);
        if gradient.kind == GradientKind::Radial {
            let (c, rx, ry) = fill.radial_ellipse(bounds);
            let rx = rx.max(1e-3);
            g.start = c;
            g.end = c + Vec2::new(rx, 0.0);
            if (ry / rx - 1.0).abs() > 1e-9 {
                g.transform = Some(Affine::translate(c.to_vec2()) * Affine::scale_non_uniform(1.0, ry / rx) * Affine::translate(-c.to_vec2()));
            }
        } else {
            (g.start, g.end) = fill.linear_axis(bounds);
        }
        if !swatch.hidden {
            g.swatch = Some(self.swatch_id(swatch));
        }
        Some(co::Paint::Gradient(g))
    }

    /// `it`'s own fill, with its fill level's opacity.
    fn item_fill(&mut self, it: &Item, bounds: Rect) -> Option<co::Paint> {
        let paint = self.fill_paint(&it.fill, bounds)?;
        Some(with_opacity(paint, level_opacity(&it.levels.fill)))
    }

    /// `it`'s stroke, with its stroke level's opacity; `bounds` places a gradient as on the fill.
    fn stroke(&mut self, it: &Item, bounds: Rect) -> Option<co::Stroke> {
        let st = &it.stroke;
        if st.is_none() {
            return None;
        }
        let paint = with_opacity(self.fill_paint(&st.as_fill(), bounds)?, level_opacity(&it.levels.stroke));
        let mut s = co::Stroke::new(paint, st.weight);
        s.cap = match st.cap {
            designcraft_doc::Cap::Butt => co::Cap::Butt,
            designcraft_doc::Cap::Round => co::Cap::Round,
            designcraft_doc::Cap::Projecting => co::Cap::Square,
        };
        s.join = match st.join {
            designcraft_doc::Join::Miter => co::Join::Miter,
            designcraft_doc::Join::Round => co::Join::Round,
            designcraft_doc::Join::Bevel => co::Join::Bevel,
        };
        s.miter = st.miter_limit;
        s.align = match st.align {
            designcraft_doc::StrokeAlign::Center => co::Align::Centre,
            designcraft_doc::StrokeAlign::Inside => co::Align::Inside,
            designcraft_doc::StrokeAlign::Outside => co::Align::Outside,
        };
        match self.doc.stroke_kind(&st.kind) {
            kind @ StrokeType::Dashed { .. } => s.dash = kind.dashes(st.weight).unwrap_or_default(),
            // As the renderer draws dots: zero-length dashes with round caps, one every two weights.
            StrokeType::Dotted => {
                s.dash = vec![0.0, st.weight * 2.0];
                s.cap = co::Cap::Round;
            }
            _ => {}
        }
        s.arrowheads = co::Arrowheads { start: arrowhead(st.start), end: arrowhead(st.end) };
        Some(s)
    }
}

/// The opacity a fill or stroke level puts into its paint: its own at Normal without effects. A
/// level with a blend mode or effects can't be a paint opacity, so the paint keeps its own.
fn level_opacity(t: &Transparency) -> f64 {
    if t.blend == BlendMode::Normal && !t.effects.any() { f64::from(t.opacity.clamp(0.0, 1.0)) } else { 1.0 }
}

/// `paint` with its opacity (a gradient's, stop by stop) multiplied by `k`. A gradient faded this
/// way drops its swatch hint, so the reader neither makes the named swatch from faded stops nor
/// takes an existing swatch of that name in place of them.
fn with_opacity(paint: co::Paint, k: f64) -> co::Paint {
    if k.is_nan() || k >= 1.0 {
        return paint;
    }
    match paint {
        co::Paint::Solid(mut s) => {
            s.opacity *= k;
            co::Paint::Solid(s)
        }
        co::Paint::Gradient(mut g) => {
            for stop in &mut g.stops {
                stop.opacity *= k;
            }
            g.swatch = None;
            co::Paint::Gradient(g)
        }
        other => other,
    }
}
