//! Affinity document → DesignCraft document (DesignCraft's own mapping; the reader in the other
//! modules is shared with VectorCraft and PhotoCraft).
//!
//! Publisher pages become DesignCraft pages, one spread per Affinity spread. Documents without
//! pages (Designer, Photo) get a page per artboard, or one page for the canvas. Top-level Affinity
//! layers become document layers by name; nested layers and groups become groups. Shapes become
//! path frames, text becomes text frames with one story each, and images become graphic frames.
//! Colours stay in their own space (CMYK stays CMYK) as unnamed colours. Everything the reader
//! or this mapping can't represent is listed in [`Imported::warnings`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use designcraft_color::{BlendMode, Color, ColorType, Gradient, GradientKind, GradientStop, Swatch, SwatchValue, swatch};
use designcraft_doc::build::NewDocument;
use designcraft_doc::{
    Align, Cap, Capitalization, CharAttrs, CharFormat, Content, Document, Fill, FirstBaseline, Graphic, Intent, Item, Join, LAYER_COLORS, Layer,
    LayerId, Leading, Margins, NO_CHAR_STYLE, Page, PageId, PageSide, Shape, Spread, SpreadId, Story, StoryId, Stroke, StrokeAlign, StrokeType,
    TextFrame, TextFrameOptions,
};
use designcraft_doc::{AssetId, Cell, CellStroke, ItemId, Row, RowHeightMode, RowKind, Table, TableOptions, VerticalJustification};
use designcraft_geom::{Affine, BezPath, PathData, Point, Rect, Unit};

use crate::model::{self, Kind, Node, Pixels};
use crate::paint::{self, Paint};
use crate::{Error, Limits};

/// An imported document and what could not be imported faithfully, one line per kind.
#[derive(Debug)]
pub struct Imported {
    pub document: Document,
    pub warnings: Vec<String>,
}

/// Read an Affinity document (`.afpub`, `.af`, `.afdesign`, `.afphoto`) as a DesignCraft document.
pub fn import(bytes: &[u8]) -> Result<Imported, Error> {
    let src = model::read(bytes, Limits::default())?;
    Builder::new(&src).build(&src)
}

/// Largest page side DesignCraft accepts (216 in).
const MAX_PAGE: f64 = 15552.0;
/// Nested groups followed; the reader already caps nesting at 128 levels.
const MAX_DEPTH: usize = 160;

/// A DesignCraft spread to build: its origin and pages in Affinity document pixels, and the
/// top-level nodes placed on it.
struct PageSet<'a> {
    origin: model::Point,
    pages: Vec<model::Rect>,
    nodes: Vec<&'a Node>,
}

/// A text or table node's transform split into DesignCraft's terms: `to_frame` scales node space
/// to points, `place` rotates and moves that frame space onto the spread.
struct Placement {
    to_frame: Affine,
    place: Affine,
    rotated: bool,
    /// How much font sizes grow (the vertical scale), and the horizontal scale on top of that.
    size_scale: f64,
    h_scale: f64,
}

struct Builder {
    doc: Document,
    /// Document pixels → points.
    scale: f64,
    /// DesignCraft parents made from Affinity master pages, by (master spread, its page).
    parents: HashMap<(usize, usize), Option<SpreadId>>,
    /// Top-level Affinity layers by name.
    layers: HashMap<String, LayerId>,
    /// Swatch names by colour, for reuse.
    colors: Vec<(Color, String)>,
    /// Every swatch name in the document, and the next number to try after each base name: a
    /// document can have thousands of gradients, each named after the ones before it.
    swatch_names: HashSet<String>,
    next_suffix: HashMap<String, u64>,
    /// Gradient swatches by their gradient (its debug form, which equal gradients share).
    gradients: HashMap<String, String>,
    warnings: BTreeMap<String, usize>,
    images: usize,
    /// Fonts' line heights and line gaps in em, by family and style.
    line_heights: HashMap<(String, String), (f64, f64)>,
    /// What baking colour and gradient overlays may still take ([`crate::overlay::MAX_WORK`]).
    overlay_work: u64,
    /// The document's CMYK profile, until [`Builder::cmyk_lut`] makes its table.
    cmyk_profile: Option<Vec<u8>>,
    /// The table CMYK pixel layers go through, once made: the document's profile, or the
    /// working CMYK conversion when it has none or one that doesn't read.
    cmyk_lut: Option<Arc<CmykLut>>,
    /// What winding tests of even-odd outlines may still take ([`MAX_WINDING_WORK`]).
    winding_work: u64,
    /// What the check for crossing subpaths of even-odd outlines may still take ([`MAX_CROSSING_WORK`]).
    crossing_work: u64,
    /// Outline effects of the node being mapped that go around its own stroke: (the outline as
    /// a stroke, whether it lies over the node). See [`Builder::with_outlines`].
    outlines: Vec<(Stroke, bool)>,
}

impl Builder {
    fn new(src: &model::Document) -> Self {
        let scale = 72.0 / src.dpi;
        let first = src.spreads.iter().flat_map(|s| s.pages.first().copied().or(Some(s.bounds))).next();
        let (w, h) =
            first.map(|r| ((r.x1 - r.x0) * scale, (r.y1 - r.y0) * scale)).filter(|(w, h)| valid_size(*w) && valid_size(*h)).unwrap_or((595.0, 842.0));
        let nd = NewDocument {
            title: "Untitled".into(),
            intent: Intent::Print,
            width: w,
            height: h,
            pages: 1,
            facing_pages: src.spreads.iter().any(|s| s.pages.len() == 2),
            columns: 1,
            margins: Margins::uniform(0.0),
            units: Unit::Millimeters,
            ..NewDocument::default()
        };
        let mut doc = Document::new(&nd);
        // Parents come from the Affinity masters the pages use (see `parent_for`).
        doc.parents.clear();
        let swatch_names = doc.swatches.iter().map(|w| w.name.clone()).collect();
        let gradients = doc
            .swatches
            .iter()
            .filter_map(|w| match &w.value {
                SwatchValue::Gradient { gradient } => Some((format!("{gradient:?}"), w.name.clone())),
                _ => None,
            })
            .collect();
        Self {
            doc,
            scale,
            parents: HashMap::new(),
            layers: HashMap::new(),
            colors: Vec::new(),
            swatch_names,
            next_suffix: HashMap::new(),
            gradients,
            warnings: BTreeMap::new(),
            images: 0,
            line_heights: HashMap::new(),
            overlay_work: crate::overlay::MAX_WORK,
            cmyk_profile: src.cmyk_profile.clone(),
            cmyk_lut: None,
            winding_work: MAX_WINDING_WORK,
            crossing_work: MAX_CROSSING_WORK,
            outlines: Vec::new(),
        }
    }

    fn warn(&mut self, what: &str) {
        *self.warnings.entry(what.to_string()).or_default() += 1;
    }

    fn build(mut self, src: &model::Document) -> Result<Imported, Error> {
        let default_layer = self.doc.default_layer();
        let mut spreads = Vec::new();
        let sets = self.page_sets(src);
        let facing = self.doc.settings.facing_pages;
        for (si, set) in sets.iter().enumerate() {
            let to_spread = Affine::scale(self.scale) * Affine::translate((-set.origin.x, -set.origin.y));
            let mut pages = Vec::new();
            let count = set.pages.len();
            let owners = page_masters(&master_instances(set.nodes.iter().copied()), count);
            for (pi, r) in set.pages.iter().enumerate() {
                // The master page Affinity shows on this page, as a DesignCraft parent.
                let parent = owners.get(pi).copied().flatten().and_then(|(master, page, master_page)| {
                    self.parent_for(src, master, master_page.saturating_add(pi.saturating_sub(page)), default_layer)
                });
                let (w, h) = ((r.x1 - r.x0) * self.scale, (r.y1 - r.y0) * self.scale);
                if !valid_size(w) || !valid_size(h) {
                    self.warn("pages larger than 216 in or without a size (left out)");
                    continue;
                }
                if (r.y0 - set.origin.y).abs() * self.scale > 0.5 {
                    self.warn("pages of a spread not side by side (aligned at the top)");
                }
                let side = match (facing, count, pi) {
                    (false, ..) => PageSide::Single,
                    (true, 2, 0) => PageSide::Left,
                    (true, 2, _) => PageSide::Right,
                    (true, 1, _) if si == 0 => PageSide::Right,
                    (true, 1, _) => PageSide::Left,
                    _ => PageSide::Single,
                };
                pages.push(Page {
                    id: PageId(self.doc.alloc()),
                    width: w,
                    height: h,
                    x: (r.x0 - set.origin.x) * self.scale,
                    margins: Margins::uniform(0.0),
                    columns: Default::default(),
                    parent,
                    side,
                    overridden: vec![],
                    guides: vec![],
                    // The margins set here are the page's own, as in Affinity.
                    local_margins: true,
                    show_parent_overlay: false,
                    show_parent_items: true,
                    liquid: Default::default(),
                    transition: None,
                    view_rotation: 0,
                });
            }
            if pages.is_empty() {
                continue;
            }
            let mut items = Vec::new();
            for node in &set.nodes {
                self.top_level(node, to_spread, default_layer, &mut items);
            }
            spreads.push(Arc::new(Spread {
                id: SpreadId(self.doc.alloc()),
                pages,
                items: items.into_iter().map(Arc::new).collect(),
                parent: None,
                allow_shuffle: true,
            }));
        }
        if spreads.is_empty() {
            if self.warnings.keys().any(|w| w.starts_with("pages larger than")) {
                return Err(Error::Unsupported("its pages are larger than 216 in, DesignCraft's largest page"));
            }
            return Err(Error::Malformed("document has no pages"));
        }
        self.doc.spreads = spreads;
        if let Some(p) = self.doc.spreads.first().and_then(|s| s.pages.first()) {
            self.doc.settings.page_width = p.width;
            self.doc.settings.page_height = p.height;
        }
        // The new document's own layer goes when every object, on pages and parents alike, came in
        // on an Affinity layer.
        let used = |d: &Document, id: LayerId| d.spreads.iter().chain(&d.parents).any(|s| s.items.iter().any(|i| i.layer == id));
        if self.doc.layers.len() > 1 && !used(&self.doc, default_layer) {
            self.doc.layers.retain(|l| l.id != default_layer);
        }
        self.doc.check().map_err(|_| Error::Malformed("the document's structure could not be mapped"))?;
        let mut warnings: Vec<String> = src.warnings.clone();
        warnings.extend(self.warnings.into_iter().map(|(w, n)| if n > 1 { format!("{w} ({n}×)") } else { w }));
        Ok(Imported { document: self.doc, warnings })
    }

    /// The spreads to build: Publisher spreads as they are; otherwise a page per artboard, or the
    /// canvas as one page.
    fn page_sets<'a>(&mut self, src: &'a model::Document) -> Vec<PageSet<'a>> {
        let mut sets = Vec::new();
        for spread in &src.spreads {
            // Artboards are the pages where there are any: Designer documents also store the
            // document's page, which their artboards replace.
            let boards = spread.nodes.iter().any(|n| matches!(n.kind, Kind::Artboard { .. }));
            if !spread.pages.is_empty() && !boards {
                let origin = spread
                    .pages
                    .iter()
                    .fold(model::Point { x: f64::INFINITY, y: f64::INFINITY }, |o, r| model::Point { x: o.x.min(r.x0), y: o.y.min(r.y0) });
                sets.push(PageSet { origin, pages: spread.pages.clone(), nodes: spread.nodes.iter().collect() });
                continue;
            }
            let first = sets.len();
            let mut loose = Vec::new();
            for node in &spread.nodes {
                match &node.kind {
                    Kind::Artboard { rect, .. } => {
                        sets.push(PageSet { origin: model::Point { x: rect.x0, y: rect.y0 }, pages: vec![*rect], nodes: vec![node] })
                    }
                    _ => loose.push(node),
                }
            }
            if sets.len() == first {
                let b = spread.bounds;
                sets.push(PageSet { origin: model::Point { x: b.x0, y: b.y0 }, pages: vec![b], nodes: loose });
            } else if !loose.is_empty() {
                self.warn("objects outside artboards (placed with the first artboard)");
                if let Some(set) = sets.get_mut(first) {
                    // Behind the artboard, as they were on the canvas.
                    let boards = std::mem::take(&mut set.nodes);
                    set.nodes = loose.into_iter().chain(boards).collect();
                }
            }
        }
        sets
    }

    /// The DesignCraft parent showing page `page` of Affinity master spread `master`, made the
    /// first time a page uses it: one page, with the master's objects on that page.
    fn parent_for(&mut self, src: &model::Document, master: usize, page: usize, default_layer: LayerId) -> Option<SpreadId> {
        if let Some(id) = self.parents.get(&(master, page)) {
            return *id;
        }
        self.parents.insert((master, page), None);
        let page_index = page;
        let m = src.masters.get(master)?;
        let r = m.pages.get(page).or_else(|| m.pages.last()).copied().unwrap_or(m.bounds);
        let (w, h) = ((r.x1 - r.x0) * self.scale, (r.y1 - r.y0) * self.scale);
        if !valid_size(w) || !valid_size(h) {
            return None;
        }
        if !master_instances(&m.nodes).is_empty() {
            self.warn("master pages based on other master pages (only their own objects are used)");
        }
        let to_spread = Affine::scale(self.scale) * Affine::translate((-r.x0, -r.y0));
        let mut items = Vec::new();
        for node in &m.nodes {
            self.top_level(node, to_spread, default_layer, &mut items);
        }
        // A master spread's other page draws its own objects. Those left out take their text
        // with them: a story whose frames are gone would leave the document inconsistent.
        let area = Rect::new(0.0, 0.0, w, h);
        let (kept, left_out): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|it| {
            let b = it.bounds();
            b.x1 > area.x0 && b.x0 < area.x1 && b.y1 > area.y0 && b.y0 < area.y1
        });
        let items = kept;
        let mut gone = std::collections::HashSet::new();
        for it in &left_out {
            it.walk(&mut |i| {
                gone.insert(i.id);
            });
        }
        if !gone.is_empty() {
            self.doc.stories.retain(|_, story| !story.frames.iter().any(|f| gone.contains(f)));
        }
        let index = self.doc.parents.len();
        let prefix = parent_prefix(index);
        let id = SpreadId(self.doc.alloc());
        let page = Page {
            id: PageId(self.doc.alloc()),
            width: w,
            height: h,
            x: 0.0,
            margins: Margins::uniform(0.0),
            columns: Default::default(),
            parent: None,
            side: PageSide::Single,
            overridden: vec![],
            guides: vec![],
            show_parent_items: true,
            // The margins set here are the page's own, as in Affinity.
            local_margins: true,
            show_parent_overlay: false,
            liquid: Default::default(),
            transition: None,
            view_rotation: 0,
        };
        let name = if m.pages.len() > 1 { format!("Master {} page {}", master + 1, page_index + 1) } else { format!("Master {}", master + 1) };
        self.doc.parents.push(Arc::new(Spread {
            id,
            pages: vec![page],
            items: items.into_iter().map(Arc::new).collect(),
            parent: Some(designcraft_doc::ParentInfo { prefix, name, based_on: None }),
            allow_shuffle: true,
        }));
        self.parents.insert((master, page_index), Some(id));
        Some(id)
    }

    /// A node directly on a spread: Affinity layers become document layers, their content items.
    fn top_level(&mut self, node: &Node, xf: Affine, default_layer: LayerId, out: &mut Vec<Item>) {
        let node = &*self.overlaid(node);
        // A layer with anything that applies to it as a whole (effects too) becomes a group, which
        // can carry it; a plain one becomes a document layer.
        let plain = node.opacity >= 1.0
            && matches!(node.blend, model::Blend::Normal | model::Blend::PassThrough)
            && node.mask.is_none()
            && node.pixel_mask.is_none()
            && node.effects.is_empty();
        if matches!(node.kind, Kind::Layer) && plain {
            let layer = self.layer(&node.name);
            for child in &node.children {
                if let Some(mut it) = self.item(child, xf, layer, 1) {
                    it.hidden |= !node.visible;
                    it.locked |= node.locked;
                    out.push(it);
                }
            }
            return;
        }
        // A layer that becomes a group still gets a document layer of its own, so it stays in
        // its place among the other layers: DesignCraft paints layer by layer.
        let layer = if matches!(node.kind, Kind::Layer) { self.layer(&node.name) } else { default_layer };
        if let Some(it) = self.item(node, xf, layer, 0) {
            out.push(it);
        }
    }

    fn layer(&mut self, name: &str) -> LayerId {
        let name = if name.trim().is_empty() { "Layer" } else { name.trim() };
        if let Some(id) = self.layers.get(name) {
            return *id;
        }
        let id = LayerId(self.doc.alloc());
        let color = LAYER_COLORS.get(self.layers.len() % LAYER_COLORS.len().max(1)).map_or([43, 155, 255], |c| c.1);
        // Affinity lists layers bottom to top; DesignCraft's first layer is the frontmost.
        self.doc.layers.insert(
            0,
            Layer {
                id,
                name: name.to_string(),
                color,
                visible: true,
                locked: false,
                printable: true,
                show_guides: true,
                lock_guides: false,
                suppress_wrap_when_hidden: false,
            },
        );
        self.layers.insert(name.to_string(), id);
        id
    }

    fn new_item(&mut self, layer: LayerId, shape: Shape, path: PathData) -> Item {
        Item::new(ItemId(self.doc.alloc()), layer, shape, path)
    }

    /// One node and its children. `xf` maps Affinity document pixels to spread points.
    fn item(&mut self, node: &Node, xf: Affine, layer: LayerId, depth: usize) -> Option<Item> {
        if depth > MAX_DEPTH {
            self.warn("objects nested too deeply (left out)");
            return None;
        }
        let node = &*self.overlaid(node);
        let mut it = match &node.kind {
            Kind::Layer | Kind::Group | Kind::Unsupported => {
                let kids = self.children(node, xf, layer, depth)?;
                let mut g = self.new_item(layer, Shape::Group, PathData::default());
                g.content = Content::Group { items: kids };
                g
            }
            Kind::Shape { path, fills, strokes, even_odd } => {
                let (mut it, open_stroke) = self.shape((path, *even_odd), fills, strokes, xf, layer, !node.children.is_empty())?;
                if !node.children.is_empty() {
                    // Children of a shape are clipped by it: DesignCraft's frame with pasted-into items.
                    if let Some(kids) = self.children(node, xf, layer, depth) {
                        it.content = Content::Group { items: kids };
                    }
                }
                match open_stroke {
                    // An open curve's stroke, over what its closed outline clips.
                    Some(stroke) => {
                        let mut g = self.new_item(layer, Shape::Group, PathData::default());
                        g.content = Content::Group { items: vec![Arc::new(it), Arc::new(stroke)] };
                        g
                    }
                    None => it,
                }
            }
            Kind::Artboard { path, even_odd, background, strokes, .. } => {
                let (mut it, _) = self.shape((path, *even_odd), background, strokes, xf, layer, true)?;
                it.shape = Shape::Rectangle;
                if let Some(kids) = self.children(node, xf, layer, depth) {
                    it.content = Content::Group { items: kids };
                }
                it
            }
            Kind::Text(t) => self.text(t, xf, layer)?,
            Kind::Table(t) => self.table(t, xf, layer)?,
            Kind::Image(img) => self.image_node(node, img, xf, layer, depth, &[])?,
            // Shown through the page's parent (see `parent_for`).
            Kind::MasterInstance { .. } => return None,
        };
        if matches!(node.kind, Kind::Text(_) | Kind::Table(_)) && !node.children.is_empty() {
            self.warn("objects inside text (left out)");
        }
        self.outlines.clear();
        self.node_props(node, &mut it);
        let it = self.with_outlines(it, layer);
        // An image's pixel mask is part of its pixels (see `image_node`).
        if node.pixel_mask.is_some() && !matches!(node.kind, Kind::Image(_)) {
            self.warn("pixel masks on objects other than images (imported without them)");
        }
        Some(self.masked(node, it, xf, layer))
    }

    /// `it` inside a frame of `node`'s vector mask, when it has one: the frame clips it.
    fn masked(&mut self, node: &Node, it: Item, xf: Affine, layer: LayerId) -> Item {
        let Some(mask) = &node.mask else { return it };
        let path = self.path_data(mask, xf, false);
        if path.is_empty() {
            return it;
        }
        let mut clip = self.new_item(layer, Shape::Path, path);
        clip.content = Content::Group { items: vec![Arc::new(it)] };
        clip
    }

    /// `it` with the outlines [`Builder::effects`] left in `self.outlines`: a group of `it` and
    /// copies of its outline that only stroke, under or over it.
    fn with_outlines(&mut self, mut it: Item, layer: LayerId) -> Item {
        let outlines = std::mem::take(&mut self.outlines);
        if outlines.is_empty() {
            return it;
        }
        let (mut under, mut over) = (Vec::new(), Vec::new());
        for (stroke, above) in outlines {
            let mut o = self.new_item(layer, it.shape, it.path.clone());
            o.xf = it.xf;
            o.stroke = stroke;
            o.name = "Outline".to_string();
            if above { over.push(Arc::new(o)) } else { under.push(Arc::new(o)) }
        }
        // The group shows what the object did: its name, visibility, lock, opacity, blend mode
        // and effects, over the outlines too.
        let mut g = self.new_item(layer, Shape::Group, PathData::default());
        g.name = std::mem::take(&mut it.name);
        g.hidden = std::mem::take(&mut it.hidden);
        g.locked = std::mem::take(&mut it.locked);
        g.opacity = std::mem::replace(&mut it.opacity, 1.0);
        g.blend = std::mem::take(&mut it.blend);
        g.effects = std::mem::take(&mut it.effects);
        under.push(Arc::new(it));
        under.extend(over);
        g.content = Content::Group { items: under };
        g
    }

    /// Name, visibility, lock, opacity and blend mode of `node` onto `it`.
    fn node_props(&mut self, node: &Node, it: &mut Item) {
        self.effects(&node.effects, it);
        it.name = node.name.clone();
        it.hidden |= !node.visible;
        it.locked |= node.locked;
        it.opacity = (f64::from(it.opacity) * node.opacity.clamp(0.0, 1.0)) as f32;
        it.blend = self.blend(node.blend);
    }

    /// An image node with its pixel mask applied, and the images inside it, which Affinity clips
    /// to its pixels: each is masked by everything that masks its parent and by the parent's
    /// own transparency. `inherited` are the masks of the enclosing images.
    fn image_node(&mut self, node: &Node, img: &model::Image, xf: Affine, layer: LayerId, depth: usize, inherited: &[AlphaMask]) -> Option<Item> {
        if depth > MAX_DEPTH {
            self.warn("objects nested too deeply (left out)");
            return None;
        }
        let mut masks = inherited.to_vec();
        if let Some(m) = &node.pixel_mask {
            masks.push(AlphaMask { image: m, alpha: false });
        }
        let it = self.image(img, xf, layer, &node.name, &masks)?;
        if node.children.iter().any(|c| !matches!(c.kind, Kind::Image(_))) {
            self.warn("objects other than images inside pixel layers (left out)");
        }
        if !node.children.iter().any(|c| matches!(c.kind, Kind::Image(_))) {
            return Some(it);
        }
        let mut clip = masks;
        clip.push(AlphaMask { image: img, alpha: true });
        let mut items = vec![Arc::new(it)];
        for child in &node.children {
            // Its own overlays, unless this image's own were baked into it already, and its
            // vector mask, as for any object.
            let child = &*self.overlaid(child);
            let Kind::Image(ci) = &child.kind else { continue };
            if let Some(mut c) = self.image_node(child, ci, xf, layer, depth + 1, &clip) {
                self.node_props(child, &mut c);
                let c = self.masked(child, c, xf, layer);
                items.push(Arc::new(c));
            }
        }
        let mut g = self.new_item(layer, Shape::Group, PathData::default());
        g.content = Content::Group { items };
        Some(g)
    }

    /// Shadows and glows. Affinity gives the direction a shadow goes; DesignCraft (like InDesign)
    /// the direction its light comes from. Their blend mode isn't read: they blend Normal, as
    /// they were drawn before DesignCraft's effects had modes.
    fn effects(&mut self, effects: &[model::Effect], it: &mut Item) {
        let k = self.scale;
        let pt = move |v: f64| (v * k).clamp(0.0, 1000.0);
        let degrees = |a: f64| (180.0 - a.to_degrees()).rem_euclid(360.0);
        for e in effects {
            match e {
                model::Effect::DropShadow { color, opacity, radius, distance, angle } => {
                    let (color, alpha) = self.color(color);
                    it.effects.drop_shadow = designcraft_doc::DropShadow {
                        on: true,
                        color: self.swatch(color),
                        opacity: (opacity * alpha) as f32,
                        angle: degrees(*angle),
                        global_light: false,
                        distance: pt(*distance),
                        size: pt(*radius),
                        spread: 0.0,
                        mode: BlendMode::Normal,
                    };
                }
                model::Effect::InnerShadow { color, opacity, radius, distance, angle } => {
                    let (color, alpha) = self.color(color);
                    it.effects.inner_shadow = designcraft_doc::InnerShadow {
                        on: true,
                        color: self.swatch(color),
                        opacity: (opacity * alpha) as f32,
                        angle: degrees(*angle),
                        global_light: false,
                        distance: pt(*distance),
                        size: pt(*radius),
                        choke: 0.0,
                        mode: BlendMode::Normal,
                    };
                }
                model::Effect::Outline { color, opacity, width, align } => {
                    let (color, alpha) = self.color(color);
                    let swatch = self.swatch(color);
                    // The effect's radius is how far it reaches from the outline: on each side when
                    // centred (measured on a sign whose 40 px centred outline shows 9.6 pt inside
                    // the artboard it lies on the edge of, in Affinity's own PDF export).
                    let radius = pt(*width);
                    if radius <= 0.0 {
                        continue;
                    }
                    let weight = if *align == 2 { 2.0 * radius } else { radius };
                    if (opacity * alpha) < 0.999 {
                        self.warn("semi-transparent outline effects (imported opaque)");
                    }
                    let shape = !matches!(it.content, Content::Group { .. } | Content::Graphic(_));
                    match &it.content {
                        // Text: an outline on the characters.
                        Content::Text(tf) => {
                            let id = tf.story;
                            if let Some(story) = self.doc.stories.get_mut(&id) {
                                let story = Arc::make_mut(story);
                                let n = story.text.len();
                                story.format_chars(0..n, |f| {
                                    f.over.stroke = Some(swatch.clone());
                                    f.over.stroke_weight = Some(weight);
                                });
                            }
                        }
                        // A shape without a stroke of its own: the outline is its stroke.
                        _ if it.stroke.is_none() && shape => {
                            it.stroke = Stroke {
                                swatch,
                                weight,
                                align: match align {
                                    1 => StrokeAlign::Inside,
                                    2 => StrokeAlign::Center,
                                    _ => StrokeAlign::Outside,
                                },
                                join: Join::Round,
                                ..Stroke::default()
                            };
                        }
                        // A stroked shape: an outline around its stroke, drawn by an object of its own
                        // (see `with_outlines`). Outside it reaches from the path past the stroke,
                        // under it; centred and inside it lies over the stroke.
                        _ if shape => {
                            let reach = match it.stroke.align {
                                StrokeAlign::Center => it.stroke.weight / 2.0,
                                StrokeAlign::Outside => it.stroke.weight,
                                StrokeAlign::Inside => 0.0,
                            };
                            let reach = if reach.is_finite() { reach.max(0.0) } else { 0.0 };
                            let line = |align, weight: f64| Stroke {
                                swatch: swatch.clone(),
                                weight: weight.min(1000.0),
                                align,
                                join: Join::Round,
                                ..Stroke::default()
                            };
                            match align {
                                1 => self.outlines.push((line(StrokeAlign::Inside, weight), true)),
                                // Centred on the stroke's outer edge, `radius` either side of it: from
                                // `reach - radius` to `reach + radius` off the path, over the stroke.
                                // Where that crosses the path, a line outside and one inside draw it.
                                2 if radius > reach => {
                                    self.outlines.push((line(StrokeAlign::Outside, reach + radius), true));
                                    self.outlines.push((line(StrokeAlign::Inside, radius - reach), true));
                                }
                                2 => {
                                    // Wholly outside the path: a line can't start off it, so this one
                                    // also covers the stroke between the path and the outline.
                                    self.warn("outline effects centred inside a wider stroke (approximated)");
                                    self.outlines.push((line(StrokeAlign::Outside, reach + radius), true));
                                }
                                _ => self.outlines.push((line(StrokeAlign::Outside, weight + reach), false)),
                            }
                        }
                        _ => self.warn("outline effects on groups or images (left out)"),
                    }
                }
                model::Effect::OuterGlow { color, opacity, radius } => {
                    let (color, alpha) = self.color(color);
                    it.effects.outer_glow = designcraft_doc::OuterGlow {
                        on: true,
                        color: self.swatch(color),
                        opacity: (opacity * alpha) as f32,
                        size: pt(*radius),
                        spread: 0.0,
                        mode: BlendMode::Normal,
                    };
                }
                model::Effect::Bevel { size, depth, angle, highlight, highlight_opacity, shadow, shadow_opacity, inner } => {
                    // Fitted on no visible example yet: Affinity's defaults (depth 5, light from
                    // 135°) map to DesignCraft's (100 %, the light's angle).
                    self.warn("bevel and emboss effects (approximated)");
                    if !inner {
                        self.warn("outer bevel, emboss and pillow emboss effects (imported as inner bevels)");
                    }
                    let (highlight, ha) = self.color(highlight);
                    let (shadow, sa) = self.color(shadow);
                    it.effects.bevel = designcraft_doc::Bevel {
                        on: true,
                        size: pt(*size),
                        depth: (depth * 20.0).clamp(1.0, 1000.0),
                        angle: angle.to_degrees().rem_euclid(360.0),
                        global_light: false,
                        highlight: self.swatch(highlight),
                        highlight_opacity: (highlight_opacity * ha) as f32,
                        shadow: self.swatch(shadow),
                        shadow_opacity: (shadow_opacity * sa) as f32,
                    };
                }
                // Baked into the paint (see `overlaid`).
                model::Effect::ColorOverlay { .. } | model::Effect::GradientOverlay { .. } => {}
            }
        }
    }

    /// `node` with its colour and gradient overlays baked into its paint and pixels.
    fn overlaid<'n>(&mut self, node: &'n Node) -> std::borrow::Cow<'n, Node> {
        // Each kind of message once, however often it is heard.
        let mut warnings: Vec<String> = Vec::new();
        let mut work = self.overlay_work;
        let out = crate::overlay::apply(node, &mut work, &mut |w| {
            if !warnings.iter().any(|x| x == w) {
                warnings.push(w.to_string());
            }
        });
        self.overlay_work = work;
        for w in warnings {
            self.warn(&w);
        }
        out
    }

    fn children(&mut self, node: &Node, xf: Affine, layer: LayerId, depth: usize) -> Option<Vec<Arc<Item>>> {
        let kids: Vec<Arc<Item>> = node.children.iter().filter_map(|c| self.item(c, xf, layer, depth + 1)).map(Arc::new).collect();
        (!kids.is_empty()).then_some(kids)
    }

    fn blend(&mut self, b: model::Blend) -> BlendMode {
        use model::Blend as B;
        match b {
            B::Normal | B::PassThrough => BlendMode::Normal,
            B::Darken => BlendMode::Darken,
            B::Multiply => BlendMode::Multiply,
            B::ColorBurn => BlendMode::ColorBurn,
            B::Lighten => BlendMode::Lighten,
            B::Screen => BlendMode::Screen,
            B::ColorDodge => BlendMode::ColorDodge,
            B::Overlay => BlendMode::Overlay,
            B::SoftLight => BlendMode::SoftLight,
            B::HardLight => BlendMode::HardLight,
            B::Difference => BlendMode::Difference,
            B::Exclusion => BlendMode::Exclusion,
            B::Hue => BlendMode::Hue,
            B::Saturation => BlendMode::Saturation,
            B::Color => BlendMode::Color,
            B::Luminosity => BlendMode::Luminosity,
            _ => {
                self.warn("blend modes DesignCraft doesn't have (imported as Normal)");
                BlendMode::Normal
            }
        }
    }

    // ---------- shapes and paint ----------

    fn path_data(&mut self, path: &model::Path, xf: Affine, even_odd: bool) -> PathData {
        let mut subpaths: Vec<BezPath> = Vec::new();
        for sp in &path.subpaths {
            let p = |q: model::Point| xf * Point::new(q.x, q.y);
            let mut bp = BezPath::new();
            let mut last = p(sp.start);
            bp.move_to(last);
            for [c1, c2, e] in &sp.segments {
                let (c1, c2, e) = (p(*c1), p(*c2), p(*e));
                // Straight segments stay lines (corner points without handles in DesignCraft).
                if on_chord(last, c1, e) && on_chord(last, c2, e) {
                    bp.line_to(e);
                } else {
                    bp.curve_to(c1, c2, e);
                }
                last = e;
            }
            if sp.closed {
                bp.close_path();
            }
            if bp.elements().iter().any(|e| e.end_point().is_some_and(|q| !q.x.is_finite() || !q.y.is_finite())) {
                self.warn("outlines with invalid coordinates (left out)");
                continue;
            }
            subpaths.push(bp);
        }
        if even_odd && subpaths.len() > 1 {
            match nonzero_like_even_odd(&mut subpaths, &mut self.winding_work, &mut self.crossing_work) {
                Some(true) => {}
                Some(false) => {
                    self.warn("even-odd outlines whose parts cross (where they overlap, filled as DesignCraft's nonzero filling fills them)")
                }
                None => self.warn("even-odd outlines too complex to convert to DesignCraft's nonzero filling (their holes may fill)"),
            }
        }
        let mut all = BezPath::new();
        for bp in subpaths {
            all.extend(bp);
        }
        PathData::from_bezpath(&all)
    }

    /// A shape item of an outline and whether it fills even-odd. `clip` when it clips children
    /// (its outline must be closed).
    fn shape(
        &mut self,
        (path, even_odd): (&model::Path, bool),
        fills: &[Paint],
        strokes: &[paint::Stroke],
        xf: Affine,
        layer: LayerId,
        clip: bool,
    ) -> Option<(Item, Option<Item>)> {
        let data = self.path_data(path, xf, even_odd);
        if data.is_empty() {
            return None;
        }
        let shape = shape_kind(&data);
        let mut it = self.new_item(layer, shape, data);
        let fill = fills.iter().find(|p| visible(p));
        let stroke = strokes.iter().find(|s| visible(&s.paint) && s.width > 0.0);
        let mut alpha = 1.0;
        if let Some(f) = fill {
            let (fill, a) = self.fill(f, xf);
            it.fill = fill;
            alpha = a;
        }
        if let Some(s) = stroke {
            let (stroke, a) = self.stroke(s, xf);
            it.stroke = stroke;
            if fill.is_none() {
                alpha = a;
            } else if (a - alpha).abs() > 1e-3 {
                self.warn("different fill and stroke opacity (the fill's is used)");
            }
            if s.behind && fill.is_some() {
                self.warn("strokes behind the fill (drawn over it)");
            }
        }
        if alpha < 1.0 {
            it.opacity = alpha.clamp(0.0, 1.0) as f32;
        }
        // Affinity fills open curves as if closed; DesignCraft fills closed paths only.
        if !it.fill.is_none() && !it.path.is_closed() {
            let mut closed = it.path.clone();
            closed.subpaths.iter_mut().for_each(|sp| sp.closed = true);
            if it.stroke.is_none() {
                it.shape = shape_kind(&closed);
                it.path = closed;
            } else if clip {
                // The fill and the clip closed, the stroke still open: the stroke is an object of
                // its own, for the caller to put over what the outline clips.
                let mut stroke = self.new_item(layer, it.shape, it.path.clone());
                stroke.stroke = std::mem::replace(&mut it.stroke, Stroke::none());
                stroke.opacity = it.opacity;
                it.shape = shape_kind(&closed);
                it.path = closed;
                return Some((it, Some(stroke)));
            } else {
                // The fill closed, the stroke still open: a group of the two.
                let mut filled = self.new_item(layer, shape_kind(&closed), closed);
                filled.fill = std::mem::replace(&mut it.fill, Fill::none());
                filled.opacity = it.opacity;
                let mut g = self.new_item(layer, Shape::Group, PathData::default());
                g.content = Content::Group { items: vec![Arc::new(filled), Arc::new(it)] };
                return Some((g, None));
            }
        }
        Some((it, None))
    }

    /// A fill and its opacity (colour alpha becomes the object's opacity).
    fn fill(&mut self, p: &Paint, xf: Affine) -> (Fill, f64) {
        match p {
            Paint::None => (Fill::none(), 1.0),
            Paint::Solid(c) => {
                let (color, alpha) = self.color(c);
                (Fill::swatch(&self.swatch(color)), alpha)
            }
            Paint::Gradient(g) => {
                let kind = match g.kind {
                    paint::GradientKind::Linear => GradientKind::Linear,
                    paint::GradientKind::Radial => GradientKind::Radial,
                    paint::GradientKind::Conical => {
                        self.warn("conical gradients (imported as radial)");
                        GradientKind::Radial
                    }
                };
                let mut stops: Vec<GradientStop> = g
                    .stops
                    .iter()
                    .map(|s| {
                        let (color, alpha) = self.color(&s.color);
                        GradientStop {
                            offset: s.offset.clamp(0.0, 1.0) as f32,
                            color,
                            opacity: alpha.clamp(0.0, 1.0) as f32,
                            midpoint: s.half_point().clamp(0.13, 0.87) as f32,
                            swatch: None,
                        }
                    })
                    .collect();
                if stops.is_empty() {
                    return (Fill::none(), 1.0);
                }
                stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
                let gradient = Gradient { kind, stops };
                let name = self.gradient_swatch(gradient);
                let m = xf * affine(g.transform);
                let (a, b) = (m * Point::ZERO, m * Point::new(1.0, 0.0));
                if g.kind != paint::GradientKind::Linear
                    && (m * Point::new(0.0, 1.0) - a).hypot() > 0.0
                    && ((m * Point::new(0.0, 1.0) - a).hypot() - (b - a).hypot()).abs() > 1e-3 * (b - a).hypot().max(1.0)
                {
                    self.warn("elliptical gradients (imported as circular)");
                }
                let mut fill = Fill::swatch(&name);
                if [a.x, a.y, b.x, b.y].iter().all(|v| v.is_finite()) && (b - a).hypot() > 1e-9 {
                    fill.gradient_vector = Some([a.x, a.y, b.x, b.y]);
                }
                (fill, 1.0)
            }
        }
    }

    fn stroke(&mut self, s: &paint::Stroke, xf: Affine) -> (Stroke, f64) {
        let scale = xf.determinant().abs().sqrt();
        let mut alpha = 1.0;
        let swatch = match &s.paint {
            Paint::Solid(c) => {
                let (color, a) = self.color(c);
                alpha = a;
                self.swatch(color)
            }
            Paint::Gradient(g) => {
                self.warn("gradient strokes (imported in their first colour)");
                match g.stops.first() {
                    Some(stop) => {
                        let (color, a) = self.color(&stop.color);
                        alpha = a;
                        self.swatch(color)
                    }
                    None => swatch::NONE.to_string(),
                }
            }
            Paint::None => swatch::NONE.to_string(),
        };
        let weight = s.width * scale;
        let kind = match &s.dash {
            Some((dashes, phase)) if dashes.iter().any(|d| *d > 0.0) => {
                // DesignCraft's dashes always start at the path's start.
                if phase.is_finite() && phase.abs() > 1e-9 {
                    self.warn("dashed lines that start part way into their pattern (imported starting with a whole dash)");
                }
                let pattern: Vec<f64> = dashes.iter().take(16).map(|d| (d * scale).max(0.0)).filter(|d| d.is_finite()).collect();
                if pattern.is_empty() { StrokeType::Solid } else { StrokeType::Dashed { pattern } }
            }
            _ => StrokeType::Solid,
        };
        let stroke = Stroke {
            swatch,
            weight: if weight.is_finite() { weight.clamp(0.0, 1000.0) } else { 1.0 },
            kind,
            align: match s.align {
                paint::Align::Center => StrokeAlign::Center,
                paint::Align::Inside => StrokeAlign::Inside,
                paint::Align::Outside => StrokeAlign::Outside,
            },
            cap: match s.cap {
                paint::Cap::Butt => Cap::Butt,
                paint::Cap::Round => Cap::Round,
                paint::Cap::Square => Cap::Projecting,
            },
            join: match s.join {
                paint::Join::Miter => Join::Miter,
                paint::Join::Round => Join::Round,
                paint::Join::Bevel => Join::Bevel,
            },
            miter_limit: if s.miter_limit.is_finite() { s.miter_limit.clamp(1.0, 500.0) } else { 4.0 },
            ..Stroke::default()
        };
        (stroke, alpha)
    }

    /// A colour in DesignCraft's terms and its alpha.
    fn color(&mut self, c: &paint::Color) -> (Color, f64) {
        let u = |v: f64| if v.is_finite() { v.clamp(0.0, 1.0) as f32 } else { 0.0 };
        let color = match *c {
            paint::Color::Rgb { r, g, b, .. } => Color::rgb(u(r), u(g), u(b)),
            paint::Color::Cmyk { c, m, y, k, .. } => Color::cmyk(u(c), u(m), u(y), u(k)),
            // Affinity's grey is a lightness; DesignCraft's is an amount of black ink.
            paint::Color::Gray { v, .. } => Color::gray(1.0 - u(v)),
            paint::Color::Lab { l, a, b, .. } => {
                self.warn("Lab colours (imported as RGB)");
                let f = |v: f64| if v.is_finite() { v as f32 } else { 0.0 };
                let [r, g, b] = designcraft_color::cms::lab::lab_to_srgb(designcraft_color::cms::Lab { l: f(l), a: f(a), b: f(b) });
                Color::rgb(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
            }
        };
        let a = c.alpha();
        (color, if a.is_finite() { a.clamp(0.0, 1.0) } else { 1.0 })
    }

    /// The swatch holding `color`: an existing one, else a new unnamed colour.
    fn swatch(&mut self, color: Color) -> String {
        if let Some((_, name)) = self.colors.iter().find(|(c, _)| *c == color) {
            return name.clone();
        }
        let existing = self
            .doc
            .swatches
            .iter()
            .find(|w| matches!(&w.value, SwatchValue::Color { color: c, color_type: ColorType::Process } if *c == color))
            .map(|w| w.name.clone());
        let name = match existing {
            Some(n) => n,
            None => {
                let name = self.unique_swatch_name(&color_name(color));
                self.doc.swatches.push(Swatch {
                    name: name.clone(),
                    value: SwatchValue::Color { color, color_type: ColorType::Process },
                    locked: false,
                    named: false,
                    hidden: true,
                });
                name
            }
        };
        self.colors.push((color, name.clone()));
        name
    }

    fn gradient_swatch(&mut self, gradient: Gradient) -> String {
        let key = format!("{gradient:?}");
        if let Some(name) = self.gradients.get(&key) {
            return name.clone();
        }
        let name = self.unique_swatch_name("Gradient");
        self.doc.swatches.push(Swatch { name: name.clone(), value: SwatchValue::Gradient { gradient }, locked: false, named: false, hidden: true });
        self.gradients.insert(key, name.clone());
        name
    }

    /// `base`, or `base 2`, `base 3`… whichever no swatch has yet, taken for the swatch about to
    /// be made. Each base name remembers how far its numbers went.
    fn unique_swatch_name(&mut self, base: &str) -> String {
        if self.swatch_names.insert(base.to_string()) {
            return base.to_string();
        }
        let next = self.next_suffix.entry(base.to_string()).or_insert(2);
        loop {
            let name = format!("{base} {next}");
            *next = next.saturating_add(1);
            if self.swatch_names.insert(name.clone()) {
                return name;
            }
        }
    }

    // ---------- text ----------

    /// How a text or table node sits on the spread: `None` (warned) for an unusable transform.
    /// `m` places the node, `type_m` scales its type (see [`model::Text::text_transform`]).
    fn placement(&mut self, m: Affine, type_m: Affine) -> Option<Placement> {
        let [a, b, c, d, e, f] = m.as_coeffs();
        let sx = a.hypot(b);
        let det = a * d - b * c;
        if !(sx > 1e-9 && det.is_finite() && det.abs() > 1e-12) {
            self.warn("text with an invalid transform (left out)");
            return None;
        }
        let sy = det / sx;
        let shear = (a * c + b * d) / (sx * sx);
        if shear.abs() > 1e-3 || sy < 0.0 {
            self.warn("skewed or flipped text (imported without the skew or flip)");
        }
        let angle = b.atan2(a);
        let rotated = angle.abs() > 1e-9;
        // The type's vertical scale gives the font size, its horizontal scale relative to that the
        // characters' width.
        let [ta, tb, tc, td, ..] = type_m.as_coeffs();
        let (tsx, tdet) = (ta.hypot(tb), ta * td - tb * tc);
        let type_scale = if tsx > 1e-9 && tdet.is_finite() && tdet.abs() > 1e-12 {
            let tsy = (tdet / tsx).abs();
            (tsy, tsx / tsy)
        } else {
            self.warn("text with an invalid text scale (imported unscaled)");
            (xf_scale(m), 1.0)
        };
        Some(Placement {
            to_frame: Affine::scale_non_uniform(sx, sy.abs()),
            place: if rotated { Affine::translate((e, f)) * Affine::rotate(angle) } else { Affine::translate((e, f)) },
            rotated,
            size_scale: type_scale.0,
            h_scale: type_scale.1,
        })
    }

    /// A text frame for `story` over `rect` (frame space).
    fn frame(&mut self, rect: Rect, p: &Placement, layer: LayerId, mut story: Story, options: TextFrameOptions) -> Option<Item> {
        if ![rect.x0, rect.y0, rect.x1, rect.y1].iter().all(|v| v.is_finite()) || rect.width() <= 0.0 || rect.height() <= 0.0 {
            self.warn("text frames without a size (left out)");
            return None;
        }
        let corners = [Point::new(rect.x0, rect.y0), Point::new(rect.x1, rect.y0), Point::new(rect.x1, rect.y1), Point::new(rect.x0, rect.y1)];
        let (path, item_xf) = if p.rotated { (rect_path(&corners), p.place) } else { (rect_path(&corners.map(|q| p.place * q)), Affine::IDENTITY) };
        let mut it = self.new_item(layer, Shape::Rectangle, path);
        it.xf = item_xf;
        story.frames = vec![it.id];
        it.content = Content::Text(TextFrame { story: story.id, options });
        self.doc.stories.insert(story.id, Arc::new(story));
        Some(it)
    }

    fn text(&mut self, t: &model::Text, xf: Affine, layer: LayerId) -> Option<Item> {
        let p = self.placement(xf * affine(t.transform), xf * affine(t.text_transform))?;
        let id = StoryId(self.doc.alloc());
        let (story, max_size) = self.story(id, &t.runs, (p.size_scale, p.h_scale), t.frame.is_none());
        let alpha = self.text_alpha(&t.runs);
        let mut options = TextFrameOptions::default();
        let rect = match t.frame {
            Some(r) => {
                // Affinity hangs frame text from the cap height, and shows each line whose baseline
                // is inside the frame, its descenders below it; DesignCraft leaves such a line
                // out. The frame reaches down by the deepest descent of its fonts, so that line
                // shows (measured on signs against Affinity's PDF export; a line whose baseline is
                // outside stays out, the next baseline being a whole line further down).
                options.first_baseline = FirstBaseline::CapHeight;
                let r = Rect::from_points(p.to_frame * Point::new(r.x0, r.y0), p.to_frame * Point::new(r.x1, r.y1));
                let descent = self.deepest_descent(&story);
                if descent.is_finite() && descent > 0.0 { Rect::new(r.x0, r.y0, r.x1, r.y1 + descent.min(r.height().max(0.0) + 1000.0)) } else { r }
            }
            None => {
                // Artistic text: a frame wide enough for its longest line, with the first baseline
                // exactly at Affinity's anchor.
                let lines = story.text.split(['\n', '\u{2028}']).collect::<Vec<_>>();
                let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f64;
                let w = (longest * max_size * 0.75 + max_size).max(1.0);
                let line = story_leading(&story).unwrap_or(max_size * 1.2).max(max_size * 1.2);
                let h = (lines.len() as f64 + 1.0) * line;
                let anchor = p.to_frame * Point::new(t.anchor.x, t.anchor.y);
                let x0 = match t.align {
                    model::Align::Center => anchor.x - w / 2.0,
                    model::Align::Right => anchor.x - w,
                    _ => anchor.x,
                };
                options.first_baseline = FirstBaseline::Fixed;
                options.first_baseline_min = max_size;
                Rect::new(x0, anchor.y - max_size, x0 + w, anchor.y - max_size + h)
            }
        };
        let mut it = self.frame(rect, &p, layer, story, options)?;
        it.opacity = alpha as f32;
        Some(it)
    }

    /// The opacity a text frame takes from its characters' colour: DesignCraft has no per-character
    /// opacity, so text whose characters share one becomes a frame with that opacity.
    fn text_alpha(&mut self, runs: &[model::TextRun]) -> f64 {
        let alphas: Vec<f64> =
            runs.iter().filter_map(|r| if let Paint::Solid(c) = &r.fill { Some(c.alpha()) } else { None }).filter(|a| a.is_finite()).collect();
        let (lo, hi) = alphas.iter().fold((1.0f64, 0.0f64), |(lo, hi), a| (lo.min(*a), hi.max(*a)));
        if alphas.is_empty() || lo >= 1.0 {
            return 1.0;
        }
        if hi - lo > 0.01 {
            self.warn("text with characters of different transparency (imported opaque)");
            return 1.0;
        }
        lo.clamp(0.0, 1.0)
    }

    /// A table: a text frame over the table's bounds whose story holds just the table.
    fn table(&mut self, t: &model::Table, xf: Affine, layer: LayerId) -> Option<Item> {
        let p = self.placement(xf * affine(t.transform), xf * affine(t.text_transform))?;
        let (ncols, nrows) = (t.ncols(), t.nrows());
        let (&x0, &x1, &y0, &y1) = (t.columns.first()?, t.columns.last()?, t.rows.first()?, t.rows.last()?);
        let rect = Rect::from_points(p.to_frame * Point::new(x0, y0), p.to_frame * Point::new(x1, y1));
        let [sx, _, _, sy, _, _] = p.to_frame.as_coeffs();
        let id = self.doc.alloc();
        let mut table = Table::new(id, nrows, ncols, 0, 0, rect.width());
        for (col, w) in table.columns.iter_mut().zip(t.columns.windows(2)) {
            col.width = ((w[1] - w[0]) * sx).max(1.0);
        }
        for (row, h) in table.rows.iter_mut().zip(t.rows.windows(2)) {
            *row = Row { height: ((h[1] - h[0]) * sy).max(1.0), mode: RowHeightMode::AtLeast, kind: RowKind::Body };
        }
        let edge = |b: &mut Self, s: Option<&Option<paint::Stroke>>| -> CellStroke {
            match s {
                Some(Some(s)) => {
                    let (stroke, _) = b.stroke(s, xf);
                    CellStroke { weight: stroke.weight, color: stroke.swatch, tint: 1.0, kind: stroke.kind, ..CellStroke::default() }
                }
                _ => CellStroke::none(),
            }
        };
        for (i, src) in t.cells.iter().enumerate() {
            if src.merged_left {
                continue;
            }
            let (r, c) = (i / ncols.max(1), i % ncols.max(1));
            // Cells to the right merged into this one widen it.
            let span = 1 + t.cells.iter().skip(i + 1).take(ncols - c - 1).take_while(|n| n.merged_left).count();
            let last = c + span - 1;
            let (mut text, _) = self.story(StoryId(0), &src.runs, (p.size_scale, p.h_scale), false);
            if src.runs.iter().any(|r| matches!(&r.fill, Paint::Solid(c) if c.alpha() < 1.0)) {
                self.warn("semi-transparent text in tables (imported opaque)");
            }
            let top: Vec<CellStroke> = (c..=last).map(|k| edge(self, t.horizontal.get(r * ncols + k))).collect();
            let bottom: Vec<CellStroke> = (c..=last).map(|k| edge(self, t.horizontal.get((r + 1) * ncols + k))).collect();
            let strokes = [
                widest(top),
                edge(self, t.vertical.get(r * (ncols + 1) + c)),
                widest(bottom),
                edge(self, t.vertical.get(r * (ncols + 1) + last + 1)),
            ];
            let [l, tp, rt, bt] = src.inset;
            let row_height = table.rows.get(r).map_or(0.0, |row| row.height);
            let (top, bottom) = fit_cell_text(&mut text, row_height, tp * sy, bt * sy);
            let Some(cell) = table.cell_mut(r, c) else { continue };
            *cell = Cell {
                text,
                col_span: span as u32,
                insets: [top, l * sx, bottom, rt * sx],
                vj: match src.valign {
                    model::VAlign::Top => VerticalJustification::Top,
                    model::VAlign::Center => VerticalJustification::Center,
                    model::VAlign::Bottom => VerticalJustification::Bottom,
                },
                strokes,
                border_overrides: [true; 4],
                ..Cell::default()
            };
        }
        table.options = TableOptions {
            border: CellStroke::none(),
            space_before: 0.0,
            space_after: 0.0,
            repeat_header: false,
            repeat_footer: false,
            ..TableOptions::default()
        };
        let mut story = Story::new(StoryId(self.doc.alloc()));
        story.insert_table(0, table);
        // The anchor's paragraph is the story's last.
        if story.text.ends_with('\n') {
            let n = story.text.len();
            story.delete(n - 1..n);
        }
        // Room below the table, so rows that grow with their text (other fonts) are never cut off.
        let rect = Rect::new(rect.x0, rect.y0, rect.x1, rect.y1 + rect.height() * 0.5);
        self.frame(rect, &p, layer, story, TextFrameOptions::default())
    }

    /// A story from runs → (the story, its largest font size in points). Each paragraph takes the
    /// alignment of the run it starts with.
    fn story(&mut self, id: StoryId, runs: &[model::TextRun], scale: (f64, f64), artistic: bool) -> (Story, f64) {
        let mut story = Story::new(id);
        let mut max_size: f64 = 0.0;
        let mut formats: Vec<(usize, model::Paragraph)> = Vec::new();
        // The text and its runs, built in one pass (inserting run by run looks each insertion's
        // paragraph up from the start: quadratic in a story of many runs).
        let mut all = String::new();
        let mut chars: Vec<designcraft_doc::CharRun> = Vec::new();
        let push = |chars: &mut Vec<designcraft_doc::CharRun>, len: usize, format: &CharFormat| match chars.last_mut() {
            Some(last) if last.format == *format => last.len += len,
            _ => chars.push(designcraft_doc::CharRun { len, format: format.clone() }),
        };
        let mut previous: Option<CharFormat> = None;
        // The line gap of the font the current paragraph starts with (see below).
        let mut para_gap = 0.0;
        for run in runs {
            let text: String = run
                .text
                .chars()
                .filter_map(|c| match c {
                    '\u{2029}' | '\r' | '\n' => Some('\n'),
                    '\u{2028}' | '\t' => Some(c),
                    c if c.is_control() => None,
                    // DesignCraft's special characters (private use, U+E000 on) can't come from Affinity
                    // text; icon fonts further up the private use area stay.
                    '\u{E000}'..='\u{E0FF}' => None,
                    c => Some(c),
                })
                .collect();
            if text.is_empty() {
                continue;
            }
            let mut attrs = self.char_attrs(run, scale);
            max_size = max_size.max(attrs.size.unwrap_or(12.0));
            // A paragraph's fixed leading, where its characters don't set their own (an empty
            // paragraph's line is only its mark, which this covers too).
            if attrs.leading.is_none()
                && let Some(l) = run.paragraph.leading.map(|l| l * scale.0).filter(|l| l.is_finite() && *l > 0.0)
            {
                attrs.leading = Some(Leading::Points(l.min(5000.0)));
            }
            let rest = text.trim_start_matches('\n');
            let marks = text.len() - rest.len();
            // Artistic text's automatic leading is the size plus the font's line gap, for each
            // character (see the paragraphs below). DesignCraft's applies the paragraph's ratio,
            // made from its first character's font, to all of it: a run in a paragraph begun in a
            // font with another gap (a line break from Bebas Neue to DIN Condensed) gets its own.
            let gap = self.line_height(attrs.font_family.as_deref().unwrap_or_default(), attrs.font_style.as_deref().unwrap_or_default()).1;
            let starts_paragraph = marks > 0 || all.is_empty() || all.ends_with('\n');
            if artistic && !starts_paragraph && (gap - para_gap).abs() > 1e-3 && attrs.leading.is_none() {
                let l = attrs.size.unwrap_or(12.0) * (1.0 + gap) * run.paragraph.auto_leading;
                if l.is_finite() && l > 0.0 {
                    attrs.leading = Some(Leading::Points(l.min(5000.0)));
                }
            }
            if starts_paragraph || rest.trim_end_matches('\n').contains('\n') {
                para_gap = gap;
            }
            let format = CharFormat { style: NO_CHAR_STYLE.into(), over: attrs };
            formats.push((all.len(), run.paragraph));
            // A paragraph mark that starts a run after a character ends that character's paragraph:
            // it takes the character's format. Affinity sizes no line by its paragraph mark;
            // DesignCraft's leading counts the mark's size (a big "-70%" would push the line before
            // it down). Marks after it end empty paragraphs of their own and keep the run's.
            let ends_previous = usize::from(marks > 0 && !all.is_empty() && !all.ends_with('\n'));
            if ends_previous > 0 {
                push(&mut chars, 1, previous.as_ref().unwrap_or(&format));
            }
            if text.len() > ends_previous {
                push(&mut chars, text.len() - ends_previous, &format);
            }
            all.push_str(&text);
            previous = Some(format);
        }
        if !all.is_empty() {
            story.paras = vec![designcraft_doc::ParaFormat::default(); all.matches('\n').count() + 1];
            story.chars = chars;
            story.text = all;
        }
        // Affinity ends a story with a paragraph mark; DesignCraft's last paragraph has none.
        if story.text.ends_with('\n') {
            let n = story.text.len();
            story.delete(n - 1..n);
        }
        let ranges = story.para_ranges();
        // Each paragraph's first character's font, in one walk over the runs.
        let fonts: Vec<(String, String)> = formats_at(&story, ranges.iter().map(|r| r.start))
            .into_iter()
            .map(|f| (f.over.font_family.clone().unwrap_or_default(), f.over.font_style.clone().unwrap_or_default()))
            .collect();
        let line_heights: HashMap<(String, String), f64> = fonts.iter().map(|f| (f.clone(), self.line_height(&f.0, &f.1).0)).collect();
        let line_gaps: HashMap<(String, String), f64> = fonts.iter().map(|f| (f.clone(), self.line_height(&f.0, &f.1).1)).collect();
        let (v, h) = (scale.0, scale.0 * scale.1);
        let mut previous_after = 0.0;
        for (pi, range) in ranges.iter().enumerate() {
            let f = formats
                .partition_point(|(at, _)| *at <= range.start)
                .checked_sub(1)
                .and_then(|i| formats.get(i))
                .map(|(_, f)| *f)
                .unwrap_or_default();
            let Some(p) = story.paras.get_mut(pi) else { continue };
            let pt = |x: f64, k: f64| if (x * k).is_finite() { x * k } else { 0.0 };
            let align = align_of(f.align);
            if align != Align::Left {
                p.para.align = Some(align);
            }
            // Affinity places the first line and the others from the left edge; DesignCraft's
            // first-line indent is relative to its left indent.
            let left = pt(f.left, h);
            let first = pt(f.first - f.left, h);
            let right = pt(f.right, h);
            for (value, field) in [(left, &mut p.para.left_indent), (first, &mut p.para.first_line_indent), (right, &mut p.para.right_indent)] {
                if value.abs() > 1e-9 {
                    *field = Some(value.clamp(-5000.0, 5000.0));
                }
            }
            // Between two paragraphs Affinity keeps the larger of the space after the first and
            // before the second; DesignCraft adds them.
            let (before, after) = (pt(f.space_before, v).clamp(0.0, 5000.0), pt(f.space_after, v).clamp(0.0, 5000.0));
            let before = if pi == 0 { before } else { (before - previous_after).max(0.0) };
            if before > 1e-9 {
                p.para.space_before = Some(before);
            }
            if after > 1e-9 {
                p.para.space_after = Some(after);
            }
            previous_after = after;
            // Automatic leading, measured on thumbnails and an Affinity PDF export: artistic text
            // spaces its lines by the font size plus the font's line gap (Bebas Neue Pro and
            // Impact lines exactly 1 em apart, DIN Condensed, with a gap of 0.2 em, 1.2 em), frame
            // text by the font's own line height (Arial 1.14–1.17 em); DesignCraft uses 120 % of
            // the size.
            let font = fonts.get(pi);
            let ratio = if artistic {
                (1.0 + font.and_then(|f| line_gaps.get(f)).copied().unwrap_or(0.0)) * f.auto_leading
            } else {
                font.and_then(|f| line_heights.get(f)).copied().unwrap_or(1.2) * f.auto_leading
            };
            // Affinity documents use tiny factors for spacer paragraphs (a quarter or half of a
            // line between two blocks); DesignCraft takes them as they are.
            if ratio.is_finite() && (0.01..=5.0).contains(&ratio) && (ratio - 1.2).abs() > 0.005 {
                p.para.auto_leading = Some(ratio);
            }
            // Affinity's hyphenation settings aren't read yet; none of the documents checked
            // hyphenates, while DesignCraft's paragraphs do by default.
            p.para.hyphenate = Some(false);
        }
        (story, if max_size > 0.0 { max_size } else { 12.0 })
    }

    /// How far the characters of `story` reach below their baseline at most, in points.
    fn deepest_descent(&mut self, story: &Story) -> f64 {
        let db = designcraft_fonts::FontDb::global();
        let defaults = designcraft_doc::CharProps::default();
        let mut seen: HashMap<(&str, &str), f64> = HashMap::new();
        let mut deepest: f64 = 0.0;
        for r in story.chars.iter().filter(|r| r.len > 0) {
            let f = &r.format.over;
            let family = f.font_family.as_deref().filter(|s| !s.is_empty()).unwrap_or(defaults.font_family.as_str());
            let style = f.font_style.as_deref().filter(|s| !s.is_empty()).unwrap_or(defaults.font_style.as_str());
            let em = *seen.entry((family, style)).or_insert_with(|| {
                let face = db.face(family, style);
                if face.upem > 0.0 { face.descent / face.upem } else { 0.25 }
            });
            let d = em * f.size.unwrap_or(defaults.size);
            if d.is_finite() {
                deepest = deepest.max(d);
            }
        }
        deepest
    }

    /// A font's own line height (ascent plus descent) and line gap in em, as DesignCraft will lay
    /// it out (an installed face, or the fallback DesignCraft uses for a missing one).
    fn line_height(&mut self, family: &str, style: &str) -> (f64, f64) {
        let key = (family.to_string(), style.to_string());
        if let Some(h) = self.line_heights.get(&key) {
            return *h;
        }
        let defaults = designcraft_doc::CharProps::default();
        let family = if family.is_empty() { defaults.font_family.as_str() } else { family };
        let style = if style.is_empty() { defaults.font_style.as_str() } else { style };
        let face = designcraft_fonts::FontDb::global().face(family, style);
        let h = if face.upem > 0.0 { (face.ascent + face.descent) / face.upem } else { 1.2 };
        let h = if h.is_finite() && h > 0.0 { h } else { 1.2 };
        let gap = if face.upem > 0.0 { face.line_gap / face.upem } else { 0.0 };
        let gap = if gap.is_finite() { gap.clamp(0.0, 2.0) } else { 0.0 };
        self.line_heights.insert(key, (h, gap));
        (h, gap)
    }

    /// Character attributes; `scale` is the vertical scale to points and the horizontal scale
    /// relative to it.
    fn char_attrs(&mut self, run: &model::TextRun, (size_scale, h_scale): (f64, f64)) -> CharAttrs {
        let finite = |v: f64, d: f64| if v.is_finite() { v } else { d };
        let size = finite(run.size * size_scale, 12.0).clamp(0.1, 1296.0);
        let mut a = CharAttrs { size: Some(size), ..CharAttrs::default() };
        if !run.family.trim().is_empty() {
            a.font_family = Some(run.family.trim().to_string());
            a.font_style = Some(style_name(run.weight, run.italic));
        }
        // Text squeezed or stretched by its frame's transform keeps that as horizontal scaling, on
        // top of its own.
        let h_scale = h_scale * run.h_scale;
        if h_scale.is_finite() && (h_scale - 1.0).abs() > 1e-3 {
            a.h_scale = Some(h_scale.clamp(0.01, 10.0));
        }
        if run.tracking != 0.0 {
            a.tracking = Some(finite(run.tracking * 1000.0, 0.0).clamp(-1000.0, 10000.0));
        }
        if let Some(l) = run.leading {
            let l = finite(l * size_scale, 0.0);
            if l > 0.0 {
                a.leading = Some(Leading::Points(l.min(5000.0)));
            }
        }
        if run.all_caps {
            a.capitalization = Some(Capitalization::AllCaps);
        }
        if run.underline {
            a.underline = Some(true);
        }
        if run.strikethrough {
            a.strikethrough = Some(true);
        }
        if !run.features.is_empty() {
            a.otf_features = Some(run.features.clone());
        }
        match &run.fill {
            Paint::Solid(c) => {
                // Transparency is the frame's (see `text_alpha`).
                let (color, _) = self.color(c);
                a.fill = Some(self.swatch(color));
            }
            Paint::Gradient(g) => {
                self.warn("gradient text (imported in its first colour)");
                if let Some(stop) = g.stops.first() {
                    let (color, _) = self.color(&stop.color);
                    a.fill = Some(self.swatch(color));
                }
            }
            Paint::None => a.fill = Some(swatch::NONE.to_string()),
        }
        if let Some(st) = &run.stroke {
            let color = match &st.paint {
                Paint::Solid(c) => Some(self.color(c).0),
                Paint::Gradient(g) => g.stops.first().map(|stop| self.color(&stop.color).0),
                Paint::None => None,
            };
            let weight = st.width * size_scale;
            if let Some(color) = color
                && weight.is_finite()
                && weight > 0.0
            {
                a.stroke = Some(self.swatch(color));
                a.stroke_weight = Some(weight.min(1000.0));
            }
        }
        a
    }

    // ---------- images ----------

    /// A CMYK pixel layer's RGBA pixels (`inks`: ink amounts and alpha, 5 bytes a pixel).
    fn cmyk_pixels(&mut self, width: u32, height: u32, inks: &[u8]) -> Option<Vec<u8>> {
        let n = (width as usize).checked_mul(height as usize)?;
        let px = inks.get(..n.checked_mul(5)?)?.as_chunks::<5>().0;
        let lut = self.cmyk_lut();
        Some(
            px.iter()
                .flat_map(|&[c, m, y, k, a]| {
                    let [r, g, b] = lut.apply8([c, m, y, k]);
                    [r, g, b, a]
                })
                .collect(),
        )
    }

    /// The table CMYK pixel layers go through, made once: the document's CMYK profile (relative
    /// colorimetric with black-point compensation, as Affinity's pixel layers convert), or the
    /// working CMYK conversion.
    fn cmyk_lut(&mut self) -> Arc<CmykLut> {
        use designcraft_color::cms::{IccProfile, Intent, ProfileKind};
        if let Some(lut) = &self.cmyk_lut {
            return lut.clone();
        }
        let embedded = self.cmyk_profile.is_some();
        let profile = self.cmyk_profile.take().and_then(|bytes| {
            let p = IccProfile::from_bytes(None, &bytes).ok().filter(|p| p.kind == ProfileKind::Cmyk)?;
            p.to_srgb(&[0.0; 4], Intent::RelativeColorimetric, true)?;
            Some(p)
        });
        let working = |[c, m, y, k]: [f32; 4]| Color::cmyk(c, m, y, k).to_rgb();
        let lut = Arc::new(match profile {
            Some(p) => CmykLut::build(|inks| p.to_srgb(&inks, Intent::RelativeColorimetric, true).unwrap_or_else(|| working(inks))),
            None => {
                self.warn(if embedded {
                    "CMYK pixel layers whose document's colour profile could not be read (shown through the working CMYK profile)"
                } else {
                    "CMYK pixel layers in a document without a CMYK profile (shown through the working CMYK profile)"
                });
                CmykLut::build(working)
            }
        });
        self.cmyk_lut = Some(lut.clone());
        lut
    }

    fn image(&mut self, img: &model::Image, xf: Affine, layer: LayerId, name: &str, masks: &[AlphaMask]) -> Option<Item> {
        // CMYK pixel layers show through the document's CMYK profile, as Affinity shows them.
        let converted;
        let img = match &img.pixels {
            Pixels::Cmyka8(inks) => {
                let pixels = Pixels::Rgba8(self.cmyk_pixels(img.width, img.height, inks)?);
                converted = model::Image { width: img.width, height: img.height, pixels, transform: img.transform };
                &converted
            }
            _ => img,
        };
        let (w, h) = (f64::from(img.width), f64::from(img.height));
        if img.width == 0 || img.height == 0 {
            return None;
        }
        let masked = if masks.is_empty() {
            None
        } else {
            let baked = bake(img, masks).and_then(|px| png(img.width, img.height, &px));
            if baked.is_none() {
                self.warn("pixel masks that could not be applied (imported without them)");
            }
            baked
        };
        let (data, mime) = match (masked, &img.pixels) {
            (Some(png), _) => (png, "image/png".to_string()),
            (None, Pixels::Encoded(bytes)) => (bytes.clone(), designcraft_images::mime(bytes).to_string()),
            (None, Pixels::Rgba8(rgba)) => match png(img.width, img.height, rgba) {
                Some(png) => (png, "image/png".to_string()),
                None => {
                    self.warn("pixel layers that could not be stored (left out)");
                    return None;
                }
            },
            // Converted above.
            (None, Pixels::Cmyka8(_)) => {
                self.warn("pixel layers that could not be stored (left out)");
                return None;
            }
        };
        let m = xf * affine(img.transform);
        let corners = [Point::ZERO, Point::new(w, 0.0), Point::new(w, h), Point::new(0.0, h)].map(|p| m * p);
        if corners.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            self.warn("images with an invalid transform (left out)");
            return None;
        }
        self.images += 1;
        let aid = AssetId(self.doc.alloc());
        let asset_name = if name.trim().is_empty() { format!("Image {}", self.images) } else { name.trim().to_string() };
        self.doc.assets.insert(
            aid,
            Arc::new(designcraft_doc::Asset {
                id: aid,
                name: asset_name,
                mime,
                link: None,
                data: designcraft_doc::AssetData::embedded(data),
                pixels: Some((img.width, img.height)),
                page: 0,
                ..Default::default()
            }),
        );
        let mut it = self.new_item(layer, Shape::Rectangle, rect_path(&corners));
        it.content = Content::Graphic(Graphic {
            asset: aid,
            size: (w, h),
            xf: m,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            layer_options: None,
        });
        Some(it)
    }
}

/// Does the paint show? A fully transparent colour is the same as none.
fn visible(p: &Paint) -> bool {
    match p {
        Paint::None => false,
        Paint::Solid(c) => c.alpha() > 0.0,
        Paint::Gradient(g) => g.stops.iter().any(|s| s.color.alpha() > 0.0),
    }
}

/// Affinity lets a cell's text run over its top and bottom insets, and even past the row; a
/// DesignCraft row grows to fit its text instead. Shrink the insets, and if that isn't enough the
/// line spacing, so the rows stay as close to Affinity's as the fonts allow → the insets.
fn fit_cell_text(story: &mut Story, row: f64, top: f64, bottom: f64) -> (f64, f64) {
    let lines = story.text.split(['\n', '\u{2028}']).count().max(1) as f64;
    let size = story.chars.iter().map(|run| run.format.over.size.unwrap_or(12.0)).fold(0.0f64, f64::max);
    let line = story
        .chars
        .iter()
        .map(|run| match run.format.over.leading {
            Some(Leading::Points(l)) => l,
            _ => run.format.over.size.unwrap_or(12.0) * 1.2,
        })
        .fold(0.0f64, f64::max);
    // A first line takes about its font's ascent and descent; later lines their leading.
    let first = size * 1.2;
    let need = first + (lines - 1.0) * line;
    if !(row > 0.0 && need.is_finite()) || need + top + bottom <= row {
        return (top, bottom);
    }
    if need <= row {
        let spare = (row - need) / 2.0;
        return (top.min(spare), bottom.min(spare));
    }
    if lines > 1.0 {
        let fitted = Leading::Points(((row - first) / (lines - 1.0)).max(size * 0.8));
        for run in &mut story.chars {
            run.format.over.leading = Some(fitted);
        }
        story.rev += 1;
    }
    (0.0, 0.0)
}

/// One stroke for a merged cell's edge made of several: the heaviest.
fn widest(strokes: Vec<CellStroke>) -> CellStroke {
    strokes.into_iter().reduce(|a, b| if b.weight > a.weight { b } else { a }).unwrap_or_else(CellStroke::none)
}

/// How much a transform scales (the average of its axes).
fn xf_scale(m: Affine) -> f64 {
    m.determinant().abs().sqrt()
}

/// The master page instances among `nodes` (also inside layers and groups): (master, first page,
/// first master page, page count).
fn master_instances<'a>(nodes: impl IntoIterator<Item = &'a Node>) -> Vec<(usize, usize, usize, usize)> {
    fn visit(n: &Node, depth: usize, out: &mut Vec<(usize, usize, usize, usize)>) {
        if depth > MAX_DEPTH || !n.visible {
            return;
        }
        match n.kind {
            Kind::MasterInstance { master, page, master_page, count } => out.push((master, page, master_page, count)),
            Kind::Layer | Kind::Group => n.children.iter().for_each(|c| visit(c, depth + 1, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    nodes.into_iter().for_each(|n| visit(n, 0, &mut out));
    out
}

/// Which master page instance each of `pages` pages shows: (master, first page, first master
/// page) of the first instance in `instances` that covers it. Each page is settled once (the
/// next page still open is found by a path-halving jump), so this is about linear in pages and
/// instances however much their ranges overlap.
fn page_masters(instances: &[(usize, usize, usize, usize)], pages: usize) -> Vec<Option<(usize, usize, usize)>> {
    fn open_from(next: &mut [usize], mut i: usize) -> usize {
        while let Some(&n) = next.get(i) {
            if n == i {
                break;
            }
            let skip = next.get(n).copied().unwrap_or(n);
            if let Some(slot) = next.get_mut(i) {
                *slot = skip;
            }
            i = n;
        }
        i
    }
    let mut owner = vec![None; pages];
    // `next[p]` leads towards the first page from `p` on with no master yet (`pages`: none).
    let mut next: Vec<usize> = (0..=pages).collect();
    for &(master, first, master_page, count) in instances {
        let end = first.saturating_add(count).min(pages);
        let mut p = open_from(&mut next, first.min(pages));
        while p < end {
            if let Some(o) = owner.get_mut(p) {
                *o = Some((master, first, master_page));
            }
            if let Some(n) = next.get_mut(p) {
                *n = p + 1;
            }
            p = open_from(&mut next, p + 1);
        }
    }
    owner
}

/// Parent prefixes: A, B … Z, then A1, B1 ….
fn parent_prefix(index: usize) -> String {
    let letter = char::from(b'A' + (index % 26) as u8);
    match index / 26 {
        0 => letter.to_string(),
        n => format!("{letter}{n}"),
    }
}

fn align_of(a: model::Align) -> Align {
    match a {
        model::Align::Left => Align::Left,
        model::Align::Center => Align::Center,
        model::Align::Right => Align::Right,
        model::Align::Justify => Align::LeftJustified,
    }
}

fn valid_size(v: f64) -> bool {
    v.is_finite() && v > 0.0 && v <= MAX_PAGE
}

fn affine(m: model::Affine) -> Affine {
    Affine::new(m.0)
}

fn rect_path(corners: &[Point; 4]) -> PathData {
    PathData::single(designcraft_geom::SubPath::polyline(corners, true))
}

/// Does control point `c` lie on the segment from `a` to `b`?
fn on_chord(a: Point, c: Point, b: Point) -> bool {
    let (ab, ac) = (b - a, c - a);
    let len = ab.hypot();
    if len < 1e-9 {
        return ac.hypot() < 1e-6;
    }
    let along = ac.dot(ab) / len;
    (ab.cross(ac) / len).abs() < 1e-6 * len.max(1.0) && along >= -1e-9 && along <= len + 1e-9
}

/// Rectangle for a closed four-corner axis-aligned outline, line for one straight segment.
fn shape_kind(p: &PathData) -> Shape {
    let [sp] = p.subpaths.as_slice() else { return Shape::Path };
    let straight = (0..sp.segment_count()).all(|i| sp.segment_is_line(i));
    if !straight {
        return Shape::Path;
    }
    if !sp.closed && sp.anchors.len() == 2 {
        return Shape::GraphicLine;
    }
    if sp.closed && sp.anchors.len() == 4 {
        let pts: Vec<Point> = sp.anchors.iter().map(|a| a.p).collect();
        let axis = |a: Point, b: Point| (a.x - b.x).abs() < 1e-6 || (a.y - b.y).abs() < 1e-6;
        if pts.iter().zip(pts.iter().cycle().skip(1)).all(|(a, b)| axis(*a, *b)) {
            return Shape::Rectangle;
        }
    }
    Shape::Path
}

/// Winding tests all even-odd outlines of one import may take together (subpaths times the
/// path elements each is tested against); past it, outlines keep their stored directions.
const MAX_WINDING_WORK: u64 = 1 << 26;

/// Tests for crossing subpaths all even-odd outlines of one import may take together (points
/// along one subpath times the path elements of another): kept apart from the conversion's, so
/// the check for a warning never leaves an outline unconverted. Past it, crossings go unsaid.
const MAX_CROSSING_WORK: u64 = 1 << 26;

/// Subpaths of one even-odd outline converted to nonzero filling, at most.
const MAX_WINDING_SUBPATHS: usize = 4096;

/// DesignCraft fills by the nonzero rule. For an even-odd outline whose subpaths don't cross,
/// alternating the direction of nested subpaths gives the same holes. Each subpath's start is
/// tested against every other subpath, which `work` pays for: `None` (and nothing changed) when
/// what is left can't, or when there are more subpaths than are converted. `Some(false)` when
/// two subpaths cross, where no choice of directions fills as even-odd does (converted as if
/// nested): seen where some points along one's segments lie inside the other and some outside,
/// tested for subpaths whose boxes overlap while `checks` lasts.
fn nonzero_like_even_odd(subpaths: &mut [BezPath], work: &mut u64, checks: &mut u64) -> Option<bool> {
    use designcraft_geom::{ParamCurve as _, Shape as _};
    let n = subpaths.len();
    if n > MAX_WINDING_SUBPATHS {
        return None;
    }
    let elements: u64 = subpaths.iter().map(|bp| bp.elements().len() as u64).sum();
    *work = work.checked_sub((n as u64).saturating_mul(elements))?;
    let starts: Vec<Option<Point>> = subpaths.iter().map(|bp| bp.elements().first().and_then(|e| e.end_point())).collect();
    let boxes: Vec<designcraft_geom::Rect> = subpaths.iter().map(|bp| bp.bounding_box()).collect();
    // Two points a segment: one could lie on the other subpath's outline, where it is neither in nor out.
    let mids: Vec<Vec<Point>> = subpaths.iter().map(|bp| bp.segments().flat_map(|s| [s.eval(1.0 / 3.0), s.eval(2.0 / 3.0)]).collect()).collect();
    let apart = |a: &designcraft_geom::Rect, b: &designcraft_geom::Rect| a.x1 <= b.x0 || b.x1 <= a.x0 || a.y1 <= b.y0 || b.y1 <= a.y0;
    let mut depth = vec![0usize; n];
    let (mut crossing, mut checking) = (false, true);
    for i in 0..n {
        let Some(Some(p)) = starts.get(i) else { continue };
        let (Some(own), Some(points)) = (boxes.get(i), mids.get(i)) else { continue };
        for (j, other) in subpaths.iter().enumerate() {
            if j == i {
                continue;
            }
            if other.winding(*p) != 0
                && let Some(d) = depth.get_mut(i)
            {
                *d += 1;
            }
            // Apart, nested or side by side, this one's segments are all inside the other or
            // all outside it; crossing, some are each.
            if checking && !crossing && boxes.get(j).is_some_and(|theirs| !apart(own, theirs)) {
                let cost = (points.len() as u64).saturating_mul(other.elements().len() as u64);
                let Some(left) = checks.checked_sub(cost) else {
                    checking = false;
                    continue;
                };
                *checks = left;
                let mut sides = points.iter().map(|q| other.winding(*q) != 0);
                if let Some(first) = sides.next() {
                    crossing = sides.any(|s| s != first);
                }
            }
        }
    }
    let Some(outer) = subpaths.first().map(|bp| bp.area().signum()) else { return Some(true) };
    for (bp, d) in subpaths.iter_mut().zip(depth) {
        let want = if d % 2 == 0 { outer } else { -outer };
        if bp.area().signum() != want {
            *bp = bp.reverse_subpaths();
        }
    }
    Some(!crossing)
}

/// `Bold Italic`, `Light`, `Regular`…: the style names DesignCraft's font matching understands.
fn style_name(weight: i64, italic: bool) -> String {
    let w = match weight {
        ..=149 => "Thin",
        150..=249 => "ExtraLight",
        250..=349 => "Light",
        350..=449 => "Regular",
        450..=549 => "Medium",
        550..=649 => "SemiBold",
        650..=749 => "Bold",
        750..=849 => "ExtraBold",
        _ => "Black",
    };
    match (w, italic) {
        ("Regular", true) => "Italic".into(),
        (w, true) => format!("{w} Italic"),
        (w, false) => w.into(),
    }
}

fn color_name(c: Color) -> String {
    let p = |v: f32| (v * 100.0).round() as i32;
    let b = |v: f32| (v * 255.0).round() as i32;
    match c {
        Color::Cmyk { c, m, y, k } => swatch::cmyk_name(c, m, y, k),
        Color::Rgb { r, g, b: bl } => format!("R={} G={} B={}", b(r), b(g), b(bl)),
        Color::Gray { k } => format!("K={}", p(k)),
    }
}

fn story_leading(story: &Story) -> Option<f64> {
    story.chars.iter().filter_map(|r| if let Some(Leading::Points(l)) = r.format.over.leading { Some(l) } else { None }).reduce(f64::max)
}

/// What hides parts of an image: a grey pixel mask (white shows), or another image's
/// transparency (`alpha`). Outside the mask the image is hidden.
#[derive(Clone, Copy)]
struct AlphaMask<'a> {
    image: &'a model::Image,
    alpha: bool,
}

/// The formats of the characters at `positions` (increasing), in one walk over the story's runs.
/// The character at a position, not the typing format there ([`Story::char_format_at`] gives
/// the character before it at the start of a run); past the end, the last run's.
fn formats_at(story: &Story, positions: impl IntoIterator<Item = usize>) -> Vec<&CharFormat> {
    let mut out = Vec::new();
    let (mut i, mut start) = (0, 0);
    let fallback = story.chars.last().map(|r| &r.format);
    for pos in positions {
        while let Some(r) = story.chars.get(i) {
            if pos < start + r.len {
                break;
            }
            start += r.len;
            i += 1;
        }
        if let Some(f) = story.chars.get(i).map(|r| &r.format).or(fallback) {
            out.push(f);
        }
    }
    out
}

/// Grid points per ink of [`CmykLut`].
const LUT_N: usize = 17;

/// CMYK ink amounts → sRGB, sampled on a 17⁴ grid and interpolated: a photo's millions of
/// pixels then cost one table, not millions of colour transforms.
struct CmykLut {
    data: Vec<[f32; 3]>,
}

impl CmykLut {
    fn build(f: impl Fn([f32; 4]) -> [f32; 3]) -> Self {
        let s = (LUT_N - 1) as f32;
        let mut data = Vec::with_capacity(LUT_N.pow(4));
        for c in 0..LUT_N {
            for m in 0..LUT_N {
                for y in 0..LUT_N {
                    for k in 0..LUT_N {
                        data.push(f([c, m, y, k].map(|i| i as f32 / s)));
                    }
                }
            }
        }
        Self { data }
    }

    /// 8-bit ink amounts → 8-bit sRGB, interpolated between the 16 surrounding grid points.
    fn apply8(&self, inks: [u8; 4]) -> [u8; 3] {
        const STRIDE: [usize; 4] = [LUT_N * LUT_N * LUT_N, LUT_N * LUT_N, LUT_N, 1];
        let p = inks.map(|v| f32::from(v) / 255.0 * (LUT_N - 1) as f32);
        let i = p.map(|v| (v as usize).min(LUT_N - 2));
        let base: usize = (0..4).map(|d| i[d] * STRIDE[d]).sum();
        let mut out = [0.0f32; 3];
        for corner in 0..16 {
            let (mut w, mut at) = (1.0f32, base);
            for d in 0..4 {
                let t = p[d] - i[d] as f32;
                if corner >> d & 1 == 1 {
                    w *= t;
                    at += STRIDE[d];
                } else {
                    w *= 1.0 - t;
                }
            }
            if w > 0.0
                && let Some(v) = self.data.get(at)
            {
                for (o, v) in out.iter_mut().zip(v) {
                    *o += w * v;
                }
            }
        }
        out.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

/// Largest image (pixels) whose masks are worked into its pixels.
const MAX_BAKE_PIXELS: usize = 100_000_000;

/// An image's straight-alpha RGBA pixels (placed files are decoded).
fn rgba(img: &model::Image) -> Option<std::borrow::Cow<'_, [u8]>> {
    let pixels = (img.width as usize).checked_mul(img.height as usize).filter(|n| *n <= MAX_BAKE_PIXELS)?;
    let len = pixels.checked_mul(4)?;
    match &img.pixels {
        Pixels::Rgba8(p) => p.get(..len).map(std::borrow::Cow::Borrowed),
        Pixels::Encoded(bytes) => {
            // Decoded only if it is as large as its layer says, within the decoder's limits.
            crate::overlay::decode(bytes, img.width, img.height).map(std::borrow::Cow::Owned)
        }
        // Masks use only their alpha (CMYK images are converted before they are masked).
        Pixels::Cmyka8(p) => Some(std::borrow::Cow::Owned(
            p.get(..pixels.checked_mul(5)?)?
                .as_chunks::<5>()
                .0
                .iter()
                .flat_map(|&[c, m, y, k, a]| {
                    let w = 255 - u16::from(k);
                    let ch = |v: u8| ((u16::from(255 - v) * w + 127) / 255) as u8;
                    [ch(c), ch(m), ch(y), a]
                })
                .collect(),
        )),
    }
}

/// `img`'s pixels with `masks` multiplied into their alpha, sampling each mask (nearest pixel)
/// where the image's pixel centres fall in document space.
fn bake(img: &model::Image, masks: &[AlphaMask]) -> Option<Vec<u8>> {
    let mut px = rgba(img)?.into_owned();
    let width = img.width as usize;
    for mask in masks {
        let src = rgba(mask.image)?;
        // Image pixels → document → mask pixels.
        let to_mask = img.transform.then(invert(mask.image.transform)?);
        let (mw, mh) = (mask.image.width as usize, mask.image.height as usize);
        for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = ((i % width.max(1)) as f64 + 0.5, (i / width.max(1)) as f64 + 0.5);
            let q = to_mask.apply(model::Point { x, y });
            let inside = q.x >= 0.0 && q.y >= 0.0 && q.x < mw as f64 && q.y < mh as f64;
            let at = if inside { (q.y as usize).checked_mul(mw).and_then(|r| r.checked_add(q.x as usize)) } else { None };
            let level = match at.and_then(|k| src.get(k * 4..k * 4 + 4)) {
                Some([v, _, _, a]) if !mask.alpha => u32::from(*v) * u32::from(*a) / 255,
                Some([_, _, _, a]) => u32::from(*a),
                _ => 0,
            };
            p[3] = (u32::from(p[3]) * level / 255) as u8;
        }
    }
    Some(px)
}

fn invert(m: model::Affine) -> Option<model::Affine> {
    let [a, b, c, d, e, f] = m.0;
    let det = a * d - b * c;
    if !(det.is_finite() && det.abs() > 1e-12) {
        return None;
    }
    let (ia, ib, ic, id) = (d / det, -b / det, -c / det, a / det);
    Some(model::Affine([ia, ib, ic, id, -(ia * e + ic * f), -(ib * e + id * f)]))
}

fn png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let pixels = rgba.get(..expected)?.to_vec();
    let img = image::RgbaImage::from_raw(width, height, pixels)?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_geom::Shape as _;

    fn square(x0: f64, size: f64, clockwise: bool) -> BezPath {
        let x1 = x0 + size;
        let mut pts = [Point::new(x0, x0), Point::new(x1, x0), Point::new(x1, x1), Point::new(x0, x1)];
        if !clockwise {
            pts.reverse();
        }
        let mut bp = BezPath::new();
        bp.move_to(pts[0]);
        for p in &pts[1..] {
            bp.line_to(*p);
        }
        bp.close_path();
        bp
    }

    #[test]
    fn even_odd_conversion_stops_at_its_work_budget() {
        // 4096 subpaths of 5 elements: 4096 × 20480 tests, more than this budget pays for.
        let mut subpaths: Vec<BezPath> = (0..4096).map(|i| square(f64::from(i) * 3.0, 2.0, true)).collect();
        let before = subpaths.clone();
        let mut work = 1_000_000;
        assert!(nonzero_like_even_odd(&mut subpaths, &mut work, &mut { u64::MAX }).is_none());
        assert_eq!((work, subpaths), (1_000_000, before), "nothing changed, nothing charged");
        // More subpaths than are converted: none is changed (not just those past the limit).
        let mut subpaths: Vec<BezPath> = (0..=MAX_WINDING_SUBPATHS).map(|i| square(i as f64 * 3.0, 2.0, true)).collect();
        let before = subpaths.clone();
        assert!(nonzero_like_even_odd(&mut subpaths, &mut { u64::MAX }, &mut { u64::MAX }).is_none());
        assert_eq!(subpaths, before);
    }

    /// The check for crossings, there for a warning, has its own budget: spent, it leaves the
    /// conversion of later outlines alone, and their crossings go unsaid.
    #[test]
    fn checking_for_crossings_leaves_the_conversion_its_budget() {
        let mut nested = vec![square(0.0, 100.0, true), square(20.0, 20.0, true)];
        let mut work = 1_000;
        assert_eq!(nonzero_like_even_odd(&mut nested, &mut work, &mut 0), Some(true));
        assert!(nested[0].area().signum() != nested[1].area().signum(), "converted: the hole runs the other way");
        assert_eq!(work, 1_000 - 2 * 10, "the conversion paid only its own tests");
        let mut crossing = vec![square(0.0, 20.0, true), square(10.0, 20.0, true)];
        assert_eq!(nonzero_like_even_odd(&mut crossing, &mut { u64::MAX }, &mut 0), Some(true));
    }

    /// Two subpaths that cross can't be filled even-odd by any choice of directions: said, not
    /// passed off as converted. Apart and nested ones convert exactly.
    #[test]
    fn crossing_even_odd_subpaths_are_reported() {
        let crossing = |a: f64, b: f64| {
            let mut s = vec![square(a, 20.0, true), square(b, 20.0, true)];
            nonzero_like_even_odd(&mut s, &mut { u64::MAX }, &mut { u64::MAX })
        };
        assert_eq!(crossing(0.0, 10.0), Some(false), "overlapping, neither inside the other");
        assert_eq!(crossing(0.0, 50.0), Some(true), "apart");
        let mut nested = vec![square(0.0, 100.0, true), square(20.0, 20.0, true)];
        assert_eq!(nonzero_like_even_odd(&mut nested, &mut { u64::MAX }, &mut { u64::MAX }), Some(true));
        // An L and a box in its notch, reaching past it: their boxes overlap, the outlines don't cross.
        let poly = |pts: &[(f64, f64)]| {
            let mut bp = BezPath::new();
            bp.move_to(pts[0]);
            pts[1..].iter().for_each(|p| bp.line_to(*p));
            bp.close_path();
            bp
        };
        let ell = poly(&[(0.0, 0.0), (10.0, 0.0), (10.0, 20.0), (30.0, 20.0), (30.0, 30.0), (0.0, 30.0)]);
        let mut side_by_side = vec![ell, poly(&[(15.0, 0.0), (40.0, 0.0), (40.0, 15.0), (15.0, 15.0)])];
        assert_eq!(nonzero_like_even_odd(&mut side_by_side, &mut { u64::MAX }, &mut { u64::MAX }), Some(true));
    }

    #[test]
    fn even_odd_holes_survive_nonzero_filling() {
        // Three nested squares drawn the same way round: even-odd shows a ring and a centre.
        let mut subpaths = vec![square(0.0, 100.0, true), square(20.0, 60.0, true), square(40.0, 20.0, true)];
        assert_eq!(nonzero_like_even_odd(&mut subpaths, &mut { u64::MAX }, &mut { u64::MAX }), Some(true));
        let mut all = BezPath::new();
        for bp in subpaths {
            all.extend(bp);
        }
        assert_ne!(all.winding(Point::new(10.0, 50.0)), 0, "ring");
        assert_eq!(all.winding(Point::new(30.0, 50.0)), 0, "hole");
        assert_ne!(all.winding(Point::new(50.0, 50.0)), 0, "centre");
    }

    #[test]
    fn style_names_follow_weight_and_slant() {
        assert_eq!(style_name(400, false), "Regular");
        assert_eq!(style_name(400, true), "Italic");
        assert_eq!(style_name(700, true), "Bold Italic");
        assert_eq!(style_name(300, false), "Light");
        assert_eq!(style_name(i64::MIN, false), "Thin");
        assert_eq!(style_name(i64::MAX, false), "Black");
    }

    #[test]
    fn straight_cubic_segments_become_lines() {
        let (a, b) = (Point::new(0.0, 0.0), Point::new(30.0, 0.0));
        assert!(on_chord(a, Point::new(10.0, 0.0), b));
        assert!(!on_chord(a, Point::new(10.0, 1.0), b));
        assert!(!on_chord(a, Point::new(-5.0, 0.0), b), "a control point beyond the end makes a curve");
        assert!(on_chord(a, a, a));
    }

    fn node(kind: Kind, children: Vec<Node>, pixel_mask: Option<model::Image>) -> Node {
        Node {
            class: crate::stream::Tag::of(b"Rstr"),
            name: String::new(),
            visible: true,
            locked: false,
            opacity: 1.0,
            blend: model::Blend::Normal,
            kind,
            mask: None,
            pixel_mask,
            effects: vec![],
            children,
        }
    }

    fn rgba(width: u32, height: u32, px: &[[u8; 4]]) -> model::Image {
        model::Image { width, height, pixels: Pixels::Rgba8(px.concat()), transform: model::Affine::IDENTITY }
    }

    fn alpha_of(d: &Document, item: &Item) -> Vec<u8> {
        let Content::Graphic(g) = &item.content else { panic!("not an image") };
        let png = d.assets[&g.asset].data.load().unwrap();
        image::load_from_memory(&png).unwrap().to_rgba8().pixels().map(|p| p.0[3]).collect()
    }

    #[test]
    fn pixel_masks_and_parent_pixels_clip_images() {
        // A 2 × 2 parent whose right column is transparent, masked to hide its bottom row; a child
        // image covering it twice as large (each child pixel is half a parent pixel).
        const O: [u8; 4] = [10, 20, 30, 255];
        const T: [u8; 4] = [10, 20, 30, 0];
        let parent = rgba(2, 2, &[O, T, O, T]);
        let mask = rgba(2, 2, &[[255, 255, 255, 255], [255, 255, 255, 255], [0, 0, 0, 255], [0, 0, 0, 255]]);
        let mut child = rgba(4, 4, &[O; 16]);
        child.transform = model::Affine([0.5, 0.0, 0.0, 0.5, 0.0, 0.0]);
        let tree = node(Kind::Image(parent), vec![node(Kind::Image(child), vec![], None)], Some(mask));
        let src = model::Document {
            dpi: 72.0,
            spreads: vec![model::Spread {
                bounds: model::Rect { x0: 0.0, y0: 0.0, x1: 100.0, y1: 100.0 },
                pages: vec![model::Rect { x0: 0.0, y0: 0.0, x1: 100.0, y1: 100.0 }],
                transparent: false,
                nodes: vec![tree],
            }],
            masters: vec![],
            saved_by: None,
            warnings: vec![],
            cmyk_profile: None,
        };
        let imported = Builder::new(&src).build(&src).unwrap();
        let d = &imported.document;
        let group = d.spreads[0].items.first().unwrap();
        let Content::Group { items } = &group.content else { panic!("parent and child form a group") };
        assert_eq!(alpha_of(d, &items[0]), [255, 0, 0, 0], "the mask hides the parent's bottom row");
        let child = alpha_of(d, &items[1]);
        assert_eq!(child[..4], [255, 255, 0, 0], "top row: shown over the parent's opaque pixel only");
        assert!(child[8..].iter().all(|a| *a == 0), "bottom rows: masked away with the parent");
        assert!(imported.warnings.iter().all(|w| !w.contains("pixel mask")), "{:?}", imported.warnings);
    }

    /// An image inside another is an object like any: its colour overlay is baked into its
    /// pixels, and its vector mask clips it, also when the image it lies in has neither.
    #[test]
    fn images_inside_images_keep_their_overlays_and_vector_masks() {
        const W: [u8; 4] = [255, 255, 255, 255];
        let mut tinted = node(Kind::Image(rgba(2, 2, &[W; 4])), vec![], None);
        tinted.name = "Tinted".into();
        tinted.effects = vec![model::Effect::ColorOverlay {
            color: paint::Color::Rgb { r: 1.0, g: 0.0, b: 0.0, a: 1.0 },
            opacity: 1.0,
            blend: model::Blend::Normal,
        }];
        let p = |x: f64, y: f64| model::Point { x, y };
        let line = |b: model::Point| [b, b, b];
        let mut masked = node(Kind::Image(rgba(2, 2, &[W; 4])), vec![], None);
        masked.name = "Masked".into();
        masked.mask = Some(model::Path {
            subpaths: vec![model::SubPath {
                start: p(0.0, 0.0),
                segments: vec![line(p(1.0, 0.0)), line(p(1.0, 2.0)), line(p(0.0, 2.0))],
                closed: true,
            }],
        });
        let tree = node(Kind::Image(rgba(2, 2, &[W; 4])), vec![tinted, masked], None);
        let src = one_page(vec![tree]);
        let imported = Builder::new(&src).build(&src).unwrap();
        let d = &imported.document;
        let Content::Group { items } = &d.spreads[0].items[0].content else { panic!("parent and children form a group") };

        let tinted = items.iter().find(|i| i.name == "Tinted").expect("the tinted image");
        let Content::Graphic(g) = &tinted.content else { panic!("an image") };
        let png = d.assets[&g.asset].data.load().unwrap();
        let first = image::load_from_memory(&png).unwrap().to_rgba8().get_pixel(0, 0).0;
        assert_eq!(first, [255, 0, 0, 255], "the overlay is in its pixels");

        let clip = items.iter().find(|i| matches!(&i.content, Content::Group { items } if items.iter().any(|c| c.name == "Masked")));
        let clip = clip.expect("the masked image inside a frame of its mask");
        // At 72 dpi a pixel is a point: the mask is 1 wide, the image 2.
        assert!(clip.bounds().width() < 1.5, "{:?}", clip.bounds());
    }

    /// Each new gradient is named after those before it without trying all their names again
    /// (20,000 gradients took that many name lookups, each through every swatch).
    #[test]
    fn many_gradients_are_named_at_once() {
        let src = one_page(vec![]);
        let mut b = Builder::new(&src);
        let gradient = |i: usize| {
            let stop =
                |offset: f32| GradientStop { offset, color: Color::rgb(i as f32 / 20_000.0, 0.0, 0.0), opacity: 1.0, midpoint: 0.5, swatch: None };
            Gradient { kind: GradientKind::Linear, stops: vec![stop(0.0), stop(1.0)] }
        };
        let started = std::time::Instant::now();
        let names: Vec<String> = (0..20_000).map(|i| b.gradient_swatch(gradient(i))).collect();
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
        assert_eq!((names[0].as_str(), names[1].as_str(), names[19_999].as_str()), ("Gradient", "Gradient 2", "Gradient 20000"));
        assert_eq!(b.gradient_swatch(gradient(7)), names[7], "an equal gradient keeps its swatch");
        let unique: HashSet<&String> = b.doc.swatches.iter().map(|w| &w.name).collect();
        assert_eq!(unique.len(), b.doc.swatches.len());
    }

    fn one_page(nodes: Vec<Node>) -> model::Document {
        model::Document {
            dpi: 72.0,
            spreads: vec![model::Spread {
                bounds: model::Rect { x0: 0.0, y0: 0.0, x1: 100.0, y1: 100.0 },
                pages: vec![model::Rect { x0: 0.0, y0: 0.0, x1: 100.0, y1: 100.0 }],
                transparent: false,
                nodes,
            }],
            masters: vec![],
            saved_by: None,
            warnings: vec![],
            cmyk_profile: None,
        }
    }

    #[test]
    fn open_curves_are_filled_like_affinity_fills_them() {
        let p = |x: f64, y: f64| model::Point { x, y };
        let line = |a: model::Point, b: model::Point| [a, b, b];
        // An open "V" with a fill: Affinity fills it as if closed.
        let open = model::Path {
            subpaths: vec![model::SubPath {
                start: p(0.0, 0.0),
                segments: vec![line(p(0.0, 0.0), p(50.0, 50.0)), line(p(50.0, 50.0), p(100.0, 0.0))],
                closed: false,
            }],
        };
        let blue = Paint::Solid(paint::Color::Rgb { r: 0.0, g: 0.0, b: 1.0, a: 1.0 });
        let black = paint::Stroke {
            paint: Paint::Solid(paint::Color::Rgb { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }),
            width: 2.0,
            cap: paint::Cap::Butt,
            join: paint::Join::Miter,
            miter_limit: 4.0,
            align: paint::Align::Center,
            dash: None,
            behind: false,
        };
        let shape =
            |strokes: Vec<paint::Stroke>| node(Kind::Shape { path: open.clone(), fills: vec![blue.clone()], strokes, even_odd: false }, vec![], None);
        let child = node(Kind::Image(rgba(1, 1, &[[0, 0, 0, 255]])), vec![], None);
        let clipping =
            node(Kind::Shape { path: open.clone(), fills: vec![blue.clone()], strokes: vec![black.clone()], even_odd: false }, vec![child], None);
        let src = one_page(vec![shape(vec![]), shape(vec![black]), clipping]);
        let d = Builder::new(&src).build(&src).unwrap().document;
        let items = &d.spreads[0].items;
        assert!(items[0].path.is_closed() && !items[0].fill.is_none(), "fill only: the outline is closed");
        let Content::Group { items: parts } = &items[1].content else { panic!("fill and stroke: a group") };
        assert!(parts[0].path.is_closed() && !parts[0].fill.is_none() && parts[0].stroke.is_none(), "the closed fill");
        assert!(!parts[1].path.is_closed() && parts[1].fill.is_none() && !parts[1].stroke.is_none(), "the open stroke");
        // Clipping a child: the closed outline fills and clips it, the stroke stays open, over it.
        let Content::Group { items: parts } = &items[2].content else { panic!("clip and stroke: a group") };
        assert!(parts[0].path.is_closed() && !parts[0].fill.is_none() && parts[0].stroke.is_none(), "the closed clip");
        assert!(matches!(&parts[0].content, Content::Group { items } if items.len() == 1), "the clip holds the child");
        assert!(!parts[1].path.is_closed() && parts[1].fill.is_none() && !parts[1].stroke.is_none(), "the open stroke");
    }

    #[test]
    fn affine_inverse_round_trips() {
        let m = model::Affine([2.0, 0.5, -1.0, 3.0, 10.0, -4.0]);
        let p = model::Point { x: 3.0, y: 7.0 };
        let q = invert(m).unwrap().apply(m.apply(p));
        assert!((q.x - p.x).abs() < 1e-9 && (q.y - p.y).abs() < 1e-9);
        assert!(invert(model::Affine([0.0; 6])).is_none());
        assert!(invert(model::Affine([f64::NAN, 0.0, 0.0, 1.0, 0.0, 0.0])).is_none());
    }

    #[test]
    fn hostile_pixel_buffers_are_refused_not_indexed() {
        assert!(png(4, 4, &[0; 10]).is_none());
        assert!(png(u32::MAX, u32::MAX, &[]).is_none());
        assert!(png(1, 1, &[1, 2, 3, 4]).is_some());
    }
}
