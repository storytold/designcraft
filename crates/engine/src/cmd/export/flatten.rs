use super::{EngineError, Result};

/// Does this object (or anything in it) need the transparency flattener?
pub(super) fn transparent(it: &designcraft_doc::Item) -> bool {
    it.involves_transparency()
}

/// Image Color Settings for an image rendered here. Its pixels are display sRGB, so in a
/// document whose RGB space is another profile they are read as sRGB, not with that profile.
fn rendered_colour(d: &designcraft_doc::Document) -> Option<designcraft_doc::ImageColor> {
    (!designcraft_color::cms::for_document(&d.color_profiles).rgb_is_srgb())
        .then(|| designcraft_doc::ImageColor { profile: designcraft_doc::ImageProfile::Named(designcraft_color::cms::SRGB.into()), intent: None })
}

/// Transparency Flattener: each object involving transparency becomes an opaque image of its
/// area as it looks over what's beneath it (so the rest stays vector); spreads whose parent items
/// involve transparency become an image each, of all that `sheets`, the output pages, show of them: bleed and
/// slug too, which hold nothing else then. One for the spread, as the bleed of a page lies over the page beside it, cut into
/// several where it is too large for one. Works on a copy of the document made for export. Fails when an image can't be made.
pub(super) fn flatten(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    ppi: f64,
    sheets: &[designcraft_pdf::PageSheet],
) -> Result<Flattened> {
    flatten_within(d, cache, ppi, sheets, Budget::PDF)
}

/// [`flatten`] with the spread's images in `budget`.
fn flatten_within(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    ppi: f64,
    sheets: &[designcraft_pdf::PageSheet],
    budget: Budget,
) -> Result<Flattened> {
    use designcraft_doc::{Asset, AssetId, Content, Graphic, Item, ItemId, Shape, SpreadRef};
    let mut out = d.clone();
    let mut n = 0;
    let mut covered = Vec::new();
    let mut lowered: Option<f64> = None;
    let mut rr = designcraft_render::Renderer::new();
    rr.threads = designcraft_render::default_threads();
    let k = ppi / 72.0;
    // An opaque image item showing `img` over `r`.
    let image_item =
        |out: &mut designcraft_doc::Document, r: designcraft_geom::Rect, img: designcraft_render::Rendered, layer: designcraft_doc::LayerId| {
            let (w, h) = (img.width, img.height);
            let aid = AssetId(out.alloc());
            out.assets.insert(
                aid,
                std::sync::Arc::new(Asset {
                    id: aid,
                    name: format!("flattened-{}.png", aid.0),
                    mime: "image/png".into(),
                    data: designcraft_doc::AssetData::embedded(img.to_png()),
                    role: designcraft_doc::AssetRole::Rendered,
                    pixels: Some((w, h)),
                    ..Default::default()
                }),
            );
            let mut it = Item::new(ItemId(out.alloc()), layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
            it.content = Content::Graphic(Graphic {
                transparency: Default::default(),
                layer_options: None,
                asset: aid,
                size: (w as f64, h as f64),
                xf: designcraft_geom::Affine::translate((r.x0, r.y0))
                    * designcraft_geom::Affine::scale_non_uniform(r.width() / w as f64, r.height() / h as f64),
                clip: None,
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                color: rendered_colour(d),
            });
            it.stroke.weight = 0.0;
            it
        };
    // White where nothing prints. The page itself isn't drawn, as the PDF doesn't draw it: in its [Paper] color it would end at
    // the trim, beside a white bleed.
    let opts = designcraft_render::RenderOptions { printing_only: true, paper: false, background: Some([255; 4]), ..Default::default() };
    for (si, sp) in d.spreads.iter().enumerate() {
        let plan = crate::flattener::plan_spread(d, si, ppi);
        if plan.whole {
            // Parent items involve transparency: what the output shows of the spread as one image.
            let shown = sheets.iter().filter(|sheet| sheet.spread == si).map(designcraft_pdf::PageSheet::shown).reduce(|a, b| a.union(b));
            let Some(area) = shown else { continue };
            // The image must survive the PDF layer filter. Layers are listed top first, so
            // this is the default (top) layer when it prints, else the top-most printing one.
            // The spread's own items and parent items are all removed below, so the layer's
            // stacking order can't change what composites. If nothing can print, leave the
            // spread alone: the normal export pipeline already emits an empty page.
            let Some(lid) = out.layers.iter().find(|layer| designcraft_pdf::layer_exported(layer)).map(|layer| layer.id) else { continue };
            let unmade = || {
                let page = d.page_name(d.first_page_of_spread(si));
                EngineError::Other(format!("the flattened picture of the spread of page {page} could not be made; try a lower resolution"))
            };
            let cut = Cut::new(area, k, budget).ok_or_else(unmade)?;
            if cut.scale < k {
                lowered = Some(lowered.map_or(cut.scale * 72.0, |ppi| ppi.min(cut.scale * 72.0)));
            }
            let mut pictures = Vec::new();
            for part in cut.parts(area) {
                let img = rr.render_spread_area(d, cache, si, part, cut.scale, &opts).ok_or_else(unmade)?;
                pictures.push(image_item(&mut out, part, img, lid));
            }
            let osp = std::sync::Arc::make_mut(&mut out.spreads[si]);
            osp.items.clear();
            for pg in &mut osp.pages {
                pg.show_parent_items = false;
            }
            for picture in pictures {
                out.insert_item(SpreadRef::Doc(si), picture, None).map_err(|e| EngineError::Other(e.to_string()))?;
            }
            n += 1;
            continue;
        }
        // Region by region, bottom to top.
        for &(idx, reach) in &plan.regions {
            let it = &sp.items[idx];
            let (w, h) = ((reach.width() * k).ceil().max(1.0) as u32, (reach.height() * k).ceil().max(1.0) as u32);
            // The stack up to and including this object.
            let mut below = d.clone();
            std::sync::Arc::make_mut(&mut below.spreads[si]).items.truncate(idx + 1);
            let view = designcraft_geom::Affine::scale(k) * designcraft_geom::Affine::translate((-reach.x0, -reach.y0));
            let img = rr.render(
                &below,
                cache,
                &[designcraft_render::Placed { spread: SpreadRef::Doc(si), xf: designcraft_geom::Affine::translate(designcraft_geom::Vec2::ZERO) }],
                (w, h),
                view,
                &opts,
            );
            covered.push(Covered { spread: si, items: idx + 1, reach });
            let new = image_item(&mut out, reach, img, it.layer);
            let osp = std::sync::Arc::make_mut(&mut out.spreads[si]);
            let Some(pos) = osp.items.iter().position(|x| x.id == it.id) else {
                continue;
            };
            if threaded(d, it) {
                // Keep the frame (its story flows on) under the image.
                osp.items.insert(pos + 1, std::sync::Arc::new(new));
            } else {
                osp.items[pos] = std::sync::Arc::new(new);
            }
            n += 1;
        }
    }
    Ok(Flattened { doc: out, regions: n, covered, lowered })
}

/// What the images of one spread may take.
#[derive(Clone, Copy)]
struct Budget {
    /// The most pixels of an image.
    pixels: f64,
    /// The most images. A spread that would need more is drawn at a lower resolution.
    images: u32,
}

impl Budget {
    /// Two A3 pages at 1200 ppi take three images.
    const PDF: Self = Self { pixels: crate::flattener::MAX_PICTURE_PIXELS as f64, images: 8 };
}

/// How the image of a spread is cut into images that overlap.
#[derive(Clone, Copy, Debug)]
struct Cut {
    /// Pixels per point.
    scale: f64,
    /// The whole image, in pixels.
    size: [f64; 2],
    /// Images across and down.
    count: [u32; 2],
    /// The pixels from the start of an image to that of the next, across and down.
    step: [f64; 2],
    /// The pixels two images share.
    overlap: f64,
}

impl Cut {
    /// How far, in points, two images lie over each other. Where images only meet, a viewer that smooths their edges shows a
    /// light line between them; over a tenth of an inch it can't, down to a display at a tenth of the page's size.
    const OVERLAP: f64 = 7.2;

    /// The fewest images of `area` in `budget`, at `scale` pixels per point or the most that `budget` has room for.
    fn new(area: designcraft_geom::Rect, scale: f64, budget: Budget) -> Option<Self> {
        let side = f64::from(designcraft_render::MAX_SIDE);
        let images = f64::from(budget.images);
        let most = (budget.pixels * images / area.area()).sqrt().min(side * images / area.width().max(area.height()));
        let mut scale = scale.min(most);
        for _ in 0..100 {
            if let Some(cut) = Self::at(area, scale, budget, side) {
                return Some(cut);
            }
            scale *= 0.97;
        }
        None
    }

    fn at(area: designcraft_geom::Rect, scale: f64, budget: Budget, side: f64) -> Option<Self> {
        let size = [area.width(), area.height()].map(|length| (length * scale).round().max(1.0));
        let overlap = (Self::OVERLAP * scale).ceil();
        (1..=budget.images).find_map(|images| {
            (1..=images).rev().filter(|across| images.is_multiple_of(*across)).find_map(|across| {
                let count = [across, images / across];
                let step = [0, 1].map(|i| if count[i] == 1 { size[i] } else { ((size[i] - overlap) / f64::from(count[i])).ceil() });
                let image = [0, 1].map(|i| if count[i] == 1 { size[i] } else { step[i] + overlap });
                let fits = image.iter().all(|length| *length <= side) && image[0] * image[1] <= budget.pixels;
                (fits && step.iter().all(|step| *step >= 1.0)).then_some(Self { scale, size, count, step, overlap })
            })
        })
    }

    /// The parts of `area` the images show. Each starts and ends between two pixels of the whole image, so the pixels two of
    /// them share are the same.
    fn parts(self, area: designcraft_geom::Rect) -> impl Iterator<Item = designcraft_geom::Rect> {
        let Self { size, count, step, overlap, .. } = self;
        let along = move |i: usize, at: u32| {
            let from = f64::from(at) * step[i];
            let to = if at + 1 == count[i] { size[i] } else { from + step[i] + overlap };
            (from / size[i], to / size[i])
        };
        (0..count[1]).flat_map(move |row| (0..count[0]).map(move |column| (along(0, column), along(1, row)))).map(move |((x0, x1), (y0, y1))| {
            let (x, y) = (|at: f64| area.x0 + at * area.width(), |at: f64| area.y0 + at * area.height());
            designcraft_geom::Rect::new(x(x0), y(y0), x(x1), y(y1))
        })
    }
}

/// What [`flatten`] made of a document.
pub(super) struct Flattened {
    pub(super) doc: designcraft_doc::Document,
    /// The number of rasterised regions.
    pub(super) regions: usize,
    /// For each region drawn object by object, its part of the source (the images show it as the renderer draws it).
    pub(super) covered: Vec<Covered>,
    /// The lowest resolution a spread's image has because it would have been too large at the one asked for.
    pub(super) lowered: Option<f64>,
}

/// A region of a spread that [`flatten`] rendered into an image: the first `items` of the spread's
/// items and the parent items its pages show, as far as they reach into `reach`.
pub(super) struct Covered {
    pub(super) spread: usize,
    pub(super) items: usize,
    pub(super) reach: designcraft_geom::Rect,
}

/// A text frame in a story that runs through other frames (replacing it would reflow the story).
pub(super) fn threaded(d: &designcraft_doc::Document, it: &designcraft_doc::Item) -> bool {
    it.text_frame().and_then(|t| d.story(t.story)).is_some_and(|st| st.frames.len() > 1)
}

/// Soft effects other than the object's gradient feather (which PDF export draws itself), or any
/// effect on the fill, stroke, text or graphic level: the PDF writer draws none of those.
fn raster_effects(it: &designcraft_doc::Item) -> bool {
    let e = &it.effects;
    e.drop_shadow.on
        || e.feather > 0.0
        || e.inner_shadow.on
        || e.outer_glow.on
        || e.inner_glow.on
        || e.bevel.on
        || e.satin.on
        || e.directional_feather.on
        || level_effects(it)
}

/// Whether a level other than the object level carries effects.
fn level_effects(it: &designcraft_doc::Item) -> bool {
    let l = &it.levels;
    l.fill.effects.any()
        || l.stroke.effects.any()
        || it.text_level().is_some_and(|t| t.effects.any())
        || it.graphic().is_some_and(|g| g.transparency.effects.any())
}

/// A copy of `d` where spread-level objects with soft effects, on themselves or on an object
/// inside them, are 300 ppi images of their whole appearance (transparent around them, so they
/// composite over what's behind). Objects in `skip` stay as they are, and so do objects holding a
/// frame of a threaded story or a printed button or form field (an image has no widget, so the
/// PDF writer draws such an object, without these effects). Parent items are drawn by the PDF
/// writer, without these effects. With `placed`, the compression of placed images, an object that
/// shows placed rasters and nothing that needs sharp edges ([`Contents`]) is an image at their
/// target resolution when that is lower.
pub(super) fn rasterize_effects(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    skip: &std::collections::HashMap<designcraft_doc::ItemId, designcraft_pdf::ShadowMask>,
    placed: Option<&designcraft_pdf::CompressionSettings>,
) -> (Option<designcraft_doc::Document>, usize) {
    const PPI: f64 = 300.0;
    let ppi = |it: &designcraft_doc::Item| placed.and_then(|c| Contents::of(d, cache, c, it).placed_ppi()).map_or(PPI, |ppi| ppi.min(PPI));
    rasterize_where_with_links(d, cache, ppi, true, true, |it| effects_image(d, skip, it))
}

/// What an object shows, at any depth, as far as it decides the resolution of an image of it.
struct Contents<'a> {
    d: &'a designcraft_doc::Document,
    cache: &'a designcraft_compose::Cache,
    placed: &'a designcraft_pdf::CompressionSettings,
    /// The highest target resolution of the placed rasters found.
    raster: Option<f64>,
    /// Text that shows, a placed PDF or SVG, or a picture the export made of one.
    sharp: bool,
}

impl<'a> Contents<'a> {
    fn of(
        d: &'a designcraft_doc::Document,
        cache: &'a designcraft_compose::Cache,
        placed: &'a designcraft_pdf::CompressionSettings,
        it: &designcraft_doc::Item,
    ) -> Self {
        let mut found = Self { d, cache, placed, raster: None, sharp: false };
        found.item(it, 0);
        found
    }

    /// The resolution its placed rasters go out at, when it shows some and nothing sharp.
    fn placed_ppi(&self) -> Option<f64> {
        self.raster.filter(|_| !self.sharp)
    }

    fn item(&mut self, it: &designcraft_doc::Item, depth: usize) {
        if self.sharp || it.hidden || it.nonprinting {
            return;
        }
        if depth > MAX_STAND_IN_DEPTH {
            // Too deep to tell.
            self.sharp = true;
            return;
        }
        if it.mark.is_some() {
            self.sharp = true;
            return;
        }
        if let Some(g) = it.drawn_graphic(&self.d.assets) {
            self.graphic(&g);
        }
        for child in printed_children(it) {
            self.item(child, depth + 1);
        }
        if let Some(text) = it.text_frame() {
            let story = self.cache.get(self.d, text.story, None);
            if let Some(frame) = story.frame(it.id) {
                self.text(&story, frame, depth + 1);
            }
        }
    }

    fn text(&mut self, story: &designcraft_compose::ComposedStory, frame: &designcraft_compose::FrameText, depth: usize) {
        use designcraft_color::swatch::NONE;
        let painted = |g: &designcraft_compose::PlacedGlyph| {
            let style = story.styles.get(g.style as usize);
            // A tab that is drawn is a leader's glyph.
            let blank = g.rendered_char.is_whitespace() && g.rendered_char != '\t' || g.rendered_char == designcraft_doc::OBJECT_MARK;
            g.visible && !blank && style.is_none_or(|st| st.fill != NONE || st.stroke != NONE && st.stroke_weight > 0.0)
        };
        if self.sharp || depth > MAX_STAND_IN_DEPTH || frame.lines.iter().flat_map(|line| &line.glyphs).any(painted) {
            self.sharp = true;
            return;
        }
        for object in &frame.objects {
            self.item(&object.object.item, depth + 1);
        }
        for note in &frame.notes {
            if let Some(text) = note.text.frames.first() {
                self.text(&note.text, text, depth + 1);
            }
        }
        for cell in frame.tables.iter().flat_map(|t| &t.cells) {
            match (&cell.graphic, cell.text.frames.first()) {
                (Some(g), _) => self.graphic(g),
                (None, Some(text)) => self.text(&cell.text, text, depth + 1),
                (None, None) => {}
            }
        }
    }

    fn graphic(&mut self, g: &designcraft_doc::Graphic) {
        let Some(asset) = self.d.assets.get(&g.asset) else { return };
        let raster = asset.role == designcraft_doc::AssetRole::File
            && !matches!(asset.mime.as_str(), "application/pdf" | "image/svg+xml")
            && designcraft_doc::media_kind(&asset.mime).is_none();
        if !raster {
            self.sharp = true;
            return;
        }
        let tones = self.placed.color.ppi.max(self.placed.gray.ppi);
        let art = self.placed.mono.ppi;
        // Telling black-and-white art may decode the file, so only where it makes a difference.
        let ppi = if art > tones && asset.data.load().is_ok_and(|b| designcraft_pdf::is_monochrome(&b)) { art } else { tones };
        self.raster = Some(self.raster.map_or(ppi, |have| have.max(ppi)));
    }
}

fn effects_image(
    d: &designcraft_doc::Document,
    skip: &std::collections::HashMap<designcraft_doc::ItemId, designcraft_pdf::ShadowMask>,
    it: &designcraft_doc::Item,
) -> bool {
    raster_effects_within(it) && !threaded_within(d, it, 0) && !interactive_within(it) && !skip.contains_key(&it.id)
}

/// Spread objects on exported layers whose soft or level effects stay undrawn because the object
/// holds a button or form field, which an effects image would lose: the export says so.
pub(super) fn interactive_effects_kept(
    d: &designcraft_doc::Document,
    skip: &std::collections::HashMap<designcraft_doc::ItemId, designcraft_pdf::ShadowMask>,
) -> usize {
    d.spreads
        .iter()
        .flat_map(|sp| sp.items.iter())
        .filter(|it| !it.hidden && d.layer(it.layer).is_some_and(designcraft_pdf::layer_exported))
        .filter(|it| !skip.contains_key(&it.id) && raster_effects_within(it) && interactive_within(it))
        .count()
}

/// Whether `it` or an object a printing render draws inside it is a button or form field.
fn interactive_within(it: &designcraft_doc::Item) -> bool {
    let mut found = false;
    walk_printed(it, &mut |x| found |= x.button.is_some() || x.form_field.is_some());
    found
}

/// Whether `it` or an object a printing render draws inside it has [`raster_effects`]: the PDF
/// writer draws a group's or frame's items with their opacity and blend, but not those effects.
fn raster_effects_within(it: &designcraft_doc::Item) -> bool {
    let mut soft = raster_effects(it);
    walk_printed(it, &mut |x| soft |= raster_effects(x));
    soft
}

/// Whether `it` or an item in it is a frame of a threaded story ([`threaded`]): replacing the
/// object would take the frame out of the thread.
pub(super) fn threaded_within(d: &designcraft_doc::Document, it: &designcraft_doc::Item, depth: usize) -> bool {
    threaded(d, it) || (depth < MAX_STAND_IN_DEPTH && it.children().iter().any(|c| threaded_within(d, c, depth + 1)))
}

/// The area an image of `it`'s whole appearance covers (spread space): what it and each object a
/// printing render draws inside it paint, each grown by its stroke, which scales with the object,
/// and then by its soft effects, which the renderer offsets and blurs in spread space. A group's
/// reach takes in its objects' reach before its own effects grow it, so it can only be too large.
/// Glyphs that overhang a text frame are not counted.
fn effects_reach(it: &designcraft_doc::Item) -> designcraft_geom::Rect {
    // None: a group that prints nothing, which adds nothing to the group holding it.
    fn reach(x: &designcraft_doc::Item, parent: designcraft_geom::Affine, depth: usize) -> Option<designcraft_geom::Rect> {
        let xf = parent * x.xf;
        // A group has no stroke of its own; its local bounds would take in states and objects that don't print.
        let s = if x.is_group() || x.stroke.is_none() { 0.0 } else { x.stroke.extent() };
        let mut r = if x.is_group() { None } else { x.bounds_under(parent) };
        let mut add = |b: designcraft_geom::Rect| r = Some(r.map_or(b, |have| have.union(b)));
        if s > 0.0 {
            add(xf.transform_rect_bbox(x.local_bounds().inflate(s, s)));
        }
        if depth <= MAX_STAND_IN_DEPTH {
            for c in printed_children(x) {
                if let Some(b) = reach(c, xf, depth + 1) {
                    add(b);
                }
            }
        }
        let o = designcraft_render::effect_outset_through(x, xf) + 2.0;
        r.map(|r| r.inflate(o, o))
    }
    // A group that prints nothing paints nothing: only its place counts.
    reach(it, designcraft_geom::Affine::IDENTITY, 0).unwrap_or_else(|| it.xf.transform_rect_bbox(designcraft_geom::Rect::ZERO))
}

/// Whether the renderer draws `asset` into an effects image: a raster too large to decode in full
/// is drawn from a reduced decode (JPEGs and TIFFs), else from the asset's preview image.
fn drawn_by_renderer(asset: &designcraft_doc::Asset, bytes: &[u8]) -> bool {
    if !designcraft_images::too_large_to_decode(bytes) {
        return true;
    }
    let reduced = designcraft_images::supports_reduced_decode(bytes)
        && (1..=designcraft_images::MAX_REDUCED_SHRINK).any(|shrink| designcraft_images::reduced_estimate(bytes, shrink).is_some());
    reduced || asset.proxy.as_ref().is_some_and(|p| p.data.load().is_ok_and(|b| !designcraft_images::too_large_to_decode(&b)))
}

/// The names of placed images in the objects [`rasterize_effects`] draws that the renderer can't
/// draw: too large to decode, with no reduced decode or preview to draw instead. The PDF writer
/// reports such an image it draws itself; inside an effects image it would go unsaid.
pub(super) fn undecodable_in_effects(
    d: &designcraft_doc::Document,
    skip: &std::collections::HashMap<designcraft_doc::ItemId, designcraft_pdf::ShadowMask>,
) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for it in d
        .spreads
        .iter()
        .flat_map(|sp| sp.items.iter())
        .filter(|it| !it.hidden && d.layer(it.layer).is_some_and(designcraft_pdf::layer_exported) && effects_image(d, skip, it))
    {
        walk_printed(it, &mut |x| {
            // A placeholder's frame is drawn, whatever its file.
            if let Some(a) = x.graphic().and_then(|g| d.assets.get(&g.asset))
                && a.role != designcraft_doc::AssetRole::Placeholder
                && a.data.load().is_ok_and(|b| !drawn_by_renderer(a, &b))
            {
                names.insert(a.name.clone());
            }
        });
    }
    names.into_iter().collect()
}

/// `it` and the descendants a printing render draws: not hidden, not nonprinting, and only the
/// active state of a multi-state group (a frame draws every object pasted into it).
fn walk_printed<'a>(it: &'a designcraft_doc::Item, f: &mut impl FnMut(&'a designcraft_doc::Item)) {
    if it.hidden || it.nonprinting {
        return;
    }
    f(it);
    for c in printed_children(it) {
        walk_printed(c, f);
    }
}

/// The objects directly inside `it` that a printing render draws: not hidden, not nonprinting,
/// and only the active state of a multi-state group (a frame draws every object pasted into it).
fn printed_children(it: &designcraft_doc::Item) -> impl Iterator<Item = &designcraft_doc::Item> {
    let kids: Box<dyn Iterator<Item = &std::sync::Arc<designcraft_doc::Item>> + '_> =
        if it.has_nested_items() { Box::new(it.children().iter()) } else { Box::new(it.shown_children()) };
    kids.map(|c| &**c).filter(|c| !c.hidden && !c.nonprinting)
}

/// A drop shadow is the object's only soft effect, no other level draws differently from Normal
/// 100 % without effects (settings of an effect switched off don't count), and the PDF writer
/// draws its shadow itself (a leaf object, not a group or a frame with items pasted into it).
fn shadow_only(it: &designcraft_doc::Item) -> bool {
    let e = &it.effects;
    e.drop_shadow.on
        && !(e.feather > 0.0
            || e.inner_shadow.on
            || e.outer_glow.on
            || e.inner_glow.on
            || e.bevel.on
            || e.satin.on
            || e.directional_feather.on
            || e.gradient_feather.on)
        && !(it.levels.fill.any() || it.levels.stroke.any() || it.text_level().is_some_and(designcraft_doc::Transparency::any))
        && it.graphic().is_none_or(|g| !g.transparency.any())
        && it.children().is_empty()
        && !it.has_nested_items()
}

/// For PDF/X-1a: the coverage of each spread object's soft drop shadow at `ppi`, so the PDF draws
/// the shadow in its own swatch's inks through a mask (which craft-prepress flattens per ink)
/// instead of an RGB image of the object. Objects whose only soft effect is the drop shadow.
///
/// The coverage comes from the object drawn alone, at full opacity and Normal blending, with its
/// shadow and without it ([`shadow_coverage`]): the shadow's own alpha, its opacity included. The
/// object's own opacity and blend mode stay on the object's group in the PDF.
pub(super) fn shadow_masks(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    ppi: f64,
) -> std::collections::HashMap<designcraft_doc::ItemId, designcraft_pdf::ShadowMask> {
    use designcraft_doc::SpreadRef;
    let mut out = std::collections::HashMap::new();
    let todo: Vec<(usize, designcraft_doc::ItemId)> = d
        .spreads
        .iter()
        .enumerate()
        .flat_map(|(si, sp)| sp.items.iter().filter(|it| !it.hidden && shadow_only(it)).map(move |it| (si, it.id)))
        .collect();
    if todo.is_empty() {
        return out;
    }
    let mut rr = designcraft_render::Renderer::new();
    rr.threads = designcraft_render::default_threads();
    let k = ppi.clamp(36.0, 1200.0) / 72.0;
    for (si, id) in todo {
        let Some(it) = d.item(id) else { continue };
        let reach = effects_reach(it);
        let (w, h) = ((reach.width() * k).ceil().max(1.0), (reach.height() * k).ceil().max(1.0));
        if !(w.is_finite() && h.is_finite()) || w * h > 60_000_000.0 {
            continue;
        }
        let (w, h) = (w as u32, h as u32);
        let mut alpha = |shadow: bool| {
            let mut solo = d.clone();
            let Some(sp) = solo.spreads.get_mut(si) else { return Vec::new() };
            let sp = std::sync::Arc::make_mut(sp);
            sp.items.retain(|x| x.id == id);
            for pg in &mut sp.pages {
                pg.show_parent_items = false;
            }
            if let Some(x) = sp.items.first_mut() {
                let x = std::sync::Arc::make_mut(x);
                x.opacity = 1.0;
                x.blend = Default::default();
                x.effects.drop_shadow.on = shadow;
            }
            let view = designcraft_geom::Affine::scale(k) * designcraft_geom::Affine::translate((-reach.x0, -reach.y0));
            let opts = designcraft_render::RenderOptions { paper: false, background: None, printing_only: true, ..Default::default() };
            let placed = [designcraft_render::Placed { spread: SpreadRef::Doc(si), xf: designcraft_geom::Affine::IDENTITY }];
            rr.render(&solo, cache, &placed, (w, h), view, &opts).pixels.as_chunks::<4>().0.iter().map(|px| px[3]).collect::<Vec<u8>>()
        };
        let (with, without) = (alpha(true), alpha(false));
        let n = w as usize * h as usize;
        if with.len() != n || without.len() != n {
            continue;
        }
        let coverage: Vec<u8> = with.iter().zip(&without).map(|(a, b)| shadow_coverage(*a, *b)).collect();
        out.insert(id, designcraft_pdf::ShadowMask { rect: reach, width: w, height: h, coverage: std::sync::Arc::new(coverage) });
    }
    out
}

/// The shadow's alpha `s` at a pixel where the object alone has alpha `without` and the object
/// over its shadow `with`: `with = a + s(1 − a)` for the object's alpha `a`, so the PDF, which
/// draws the object over the shadow, gets the same pixel back. 0 where the object is opaque.
pub(super) fn shadow_coverage(with: u8, without: u8) -> u8 {
    let rest = 255 - u32::from(without);
    if rest == 0 {
        return 0;
    }
    let shown = u32::from(with.saturating_sub(without));
    u8::try_from(((shown * 255 + rest / 2) / rest).min(255)).unwrap_or(u8::MAX)
}

/// A copy of `d` where the spread-level objects `pred` picks are images of their appearance at
/// `ppi` (transparent around them). With `keep_wrap`, each object also stays behind as a
/// nonprinting [`wrap_stand_in`], so text wraps around it as before.
pub(super) fn rasterize_where(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    ppi: f64,
    keep_wrap: bool,
    pred: impl Fn(&designcraft_doc::Item) -> bool,
) -> (Option<designcraft_doc::Document>, usize) {
    rasterize_where_with_links(d, cache, |_| ppi, keep_wrap, false, pred)
}

/// The most pixels in one object's image.
const MAX_EFFECT_PIXELS: f64 = 60_000_000.0;
const _: () = assert!(MAX_EFFECT_PIXELS <= crate::flattener::MAX_PICTURE_PIXELS as f64);

fn rasterize_where_with_links(
    d: &designcraft_doc::Document,
    cache: &designcraft_compose::Cache,
    ppi: impl Fn(&designcraft_doc::Item) -> f64,
    keep_wrap: bool,
    keep_links: bool,
    pred: impl Fn(&designcraft_doc::Item) -> bool,
) -> (Option<designcraft_doc::Document>, usize) {
    use designcraft_doc::{Asset, AssetId, Content, Graphic, Item, ItemId, Shape, SpreadRef};
    let todo: Vec<(usize, ItemId)> =
        d.spreads.iter().enumerate().flat_map(|(si, sp)| sp.items.iter().filter(|it| !it.hidden && pred(it)).map(move |it| (si, it.id))).collect();
    if todo.is_empty() {
        return (None, 0);
    }
    let mut out = d.clone();
    let mut rr = designcraft_render::Renderer::new();
    rr.threads = designcraft_render::default_threads();
    let mut n = 0;
    for (si, id) in todo {
        let Some(it) = d.item(id) else { continue };
        let k = ppi(it) / 72.0;
        let reach = effects_reach(it);
        // Just this object on its spread, no paper, at Normal blending: the image takes the
        // object's blend mode, so it blends with what's behind it as the object did.
        let mut solo = d.clone();
        let sp = std::sync::Arc::make_mut(&mut solo.spreads[si]);
        sp.items.retain(|x| x.id == id);
        for pg in &mut sp.pages {
            pg.show_parent_items = false;
        }
        if let Some(x) = sp.items.first_mut() {
            std::sync::Arc::make_mut(x).blend = Default::default();
        }
        // A blend mode inside the object reaches what's behind it, which the object alone lacks.
        let backdrop = reaches_backdrop(it);
        // Skipped, the PDF would draw a soft shadow as the frame's hard outline: too big an
        // object is an image at a lower resolution instead.
        let side = f64::from(designcraft_render::MAX_SIDE);
        let fit =
            (MAX_EFFECT_PIXELS / (reach.width() * reach.height() * k * k)).sqrt().min(side / (reach.width() * k)).min(side / (reach.height() * k));
        let k = if fit >= 1.0 {
            k
        } else if fit > 0.0 {
            k * fit * 0.99
        } else {
            continue;
        };
        let (w, h) = ((reach.width() * k).ceil().max(1.0) as u32, (reach.height() * k).ceil().max(1.0) as u32);
        if w > designcraft_render::MAX_SIDE || h > designcraft_render::MAX_SIDE || w as u64 * h as u64 > MAX_EFFECT_PIXELS as u64 {
            continue;
        }
        let view = designcraft_geom::Affine::scale(k) * designcraft_geom::Affine::translate((-reach.x0, -reach.y0));
        let opts = designcraft_render::RenderOptions { paper: false, background: None, printing_only: true, ..Default::default() };
        let placed = [designcraft_render::Placed { spread: SpreadRef::Doc(si), xf: designcraft_geom::Affine::IDENTITY }];
        let mut img = rr.render(&solo, cache, &placed, (w, h), view, &opts);
        if backdrop {
            // What the spread draws up to the object, without it and with it (its blend mode
            // included).
            let above = drawn_above(d, si, id);
            let mut stack = |hidden: Vec<ItemId>| {
                let opts = designcraft_render::RenderOptions { hidden, ..opts.clone() };
                rr.render(d, cache, &placed, (w, h), view, &opts)
            };
            let under = stack(above.iter().copied().chain([id]).collect());
            let over = stack(above);
            img = matte(&img, &under, &over);
        }
        let aid = AssetId(out.alloc());
        out.assets.insert(
            aid,
            std::sync::Arc::new(Asset {
                id: aid,
                name: format!("effects-{}.png", id.0),
                mime: "image/png".into(),
                data: designcraft_doc::AssetData::embedded(img.to_png()),
                role: designcraft_doc::AssetRole::Rendered,
                pixels: Some((w, h)),
                ..Default::default()
            }),
        );
        let mut img_item = Item::new(ItemId(out.alloc()), it.layer, Shape::Rectangle, designcraft_geom::shapes::rectangle(reach));
        img_item.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: aid,
            size: (w as f64, h as f64),
            xf: designcraft_geom::Affine::translate((reach.x0, reach.y0)) * designcraft_geom::Affine::scale(1.0 / k),
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: rendered_colour(d),
        });
        img_item.stroke.weight = 0.0;
        // The object's opacity is in the image; a matted image has its blend mode in it too.
        if !backdrop {
            img_item.blend = it.blend;
        }
        img_item.alt_text = it.alt_text.clone();
        img_item.export_options = it.export_options.clone();
        let linked = keep_links
            && d.hyperlinks.iter().any(|link| match &link.source {
                designcraft_doc::HyperlinkSource::Item { id: source } => d.top_level_of(*source) == Some(id),
                designcraft_doc::HyperlinkSource::Text { story, .. } => {
                    d.story(*story).is_some_and(|st| st.frames.iter().any(|frame| d.top_level_of(*frame) == Some(id)))
                }
            });
        // Same place in the stacking order.
        let osp = std::sync::Arc::make_mut(&mut out.spreads[si]);
        if let Some(pos) = osp.items.iter().position(|x| x.id == id) {
            osp.items[pos] = std::sync::Arc::new(img_item);
            if linked {
                // Annotation bounds and text composition still need the original frame, not
                // the image's larger effect bounds. This copy also keeps any text wrap. It keeps
                // the frame's ItemId, which hyperlink sources and the story's frame list name,
                // while the image takes a fresh id.
                osp.items.insert(pos, std::sync::Arc::new(link_stand_in(it, 0)));
            } else if keep_wrap && has_wrap(it, 0) {
                osp.items.insert(pos, std::sync::Arc::new(wrap_stand_in(it, 0)));
            }
            n += 1;
        }
    }
    (Some(out), n)
}

/// The items spread `si` draws after its item `id`, in the renderer's order (layers back to
/// front; within a layer, the shown parent items first, then the spread's items in order): the
/// spread's items later in its layer or on a layer above it, and the parent items on a layer above.
fn drawn_above(d: &designcraft_doc::Document, si: usize, id: designcraft_doc::ItemId) -> Vec<designcraft_doc::ItemId> {
    let sp = &d.spreads[si];
    let Some(pos) = sp.items.iter().position(|x| x.id == id) else { return Vec::new() };
    // `doc.layers` lists layers front to back. An item on a layer not in the list isn't drawn.
    let rank = |l: designcraft_doc::LayerId| d.layers.iter().position(|x| x.id == l);
    let own = rank(sp.items[pos].layer);
    let in_front = |l| rank(l) < own;
    let mut out: Vec<_> =
        sp.items.iter().enumerate().filter(|(i, x)| in_front(x.layer) || (*i > pos && x.layer == sp.items[pos].layer)).map(|(_, x)| x.id).collect();
    for pi in 0..sp.pages.len() {
        out.extend(d.shown_parent_items(designcraft_doc::SpreadRef::Doc(si), pi).iter().filter(|s| in_front(s.item.layer)).map(|s| s.item.id));
    }
    out
}

/// Whether a blend mode inside `it`'s object level blends with what's behind `it`: a fill,
/// stroke, text or graphic level's, or an object's inside it, where no Isolate Blending or
/// Knockout Group keeps it inside a group.
fn reaches_backdrop(it: &designcraft_doc::Item) -> bool {
    use designcraft_color::BlendMode;
    if it.isolate || it.knockout {
        return false;
    }
    let l = &it.levels;
    l.fill.blend != BlendMode::Normal
        || l.stroke.blend != BlendMode::Normal
        || it.text_level().is_some_and(|t| t.blend != BlendMode::Normal)
        || it.graphic().is_some_and(|g| g.transparency.blend != BlendMode::Normal)
        || it.children().iter().any(|c| c.blend != BlendMode::Normal || reaches_backdrop(c))
}

/// The image that, laid with Normal blending over `under` (what's behind an object), gives `over`
/// (the object drawn over it), with the alpha of `solo` (the object alone), so the image is
/// transparent around the object and nothing behind it is drawn twice. Premultiplied pixels:
/// `over = image + (1 − a)·under` for the object's alpha `a`, each channel kept within `a`.
fn matte(
    solo: &designcraft_render::Rendered,
    under: &designcraft_render::Rendered,
    over: &designcraft_render::Rendered,
) -> designcraft_render::Rendered {
    if under.pixels.len() != solo.pixels.len() || over.pixels.len() != solo.pixels.len() {
        return solo.clone();
    }
    let mut pixels = Vec::with_capacity(solo.pixels.len());
    for ((s, u), o) in solo.pixels.as_chunks::<4>().0.iter().zip(under.pixels.as_chunks::<4>().0).zip(over.pixels.as_chunks::<4>().0) {
        let a = i32::from(s[3]);
        for c in 0..3 {
            let v = (i32::from(o[c]) * 255 - (255 - a) * i32::from(u[c]) + 127).div_euclid(255);
            pixels.push(u8::try_from(v.clamp(0, a)).unwrap_or(0));
        }
        pixels.push(s[3]);
    }
    designcraft_render::Rendered { width: solo.width, height: solo.height, pixels }
}

/// Whether `it`, its placed graphic or an item in it wraps text.
fn has_wrap(it: &designcraft_doc::Item, depth: usize) -> bool {
    use designcraft_doc::{Content, WrapMode};
    if depth > MAX_STAND_IN_DEPTH {
        return false;
    }
    it.wrap.mode != WrapMode::None
        || match &it.content {
            Content::Graphic(g) => g.wrap.mode != WrapMode::None,
            Content::Group { items } => items.iter().any(|c| has_wrap(c, depth + 1)),
            _ => false,
        }
}

/// Nesting depth past which groups inside a rasterised object keep no stand-in children.
const MAX_STAND_IN_DEPTH: usize = 64;

/// Nonprinting link geometry, retaining text stories and wrap but no interactive annotations.
fn link_stand_in(it: &designcraft_doc::Item, depth: usize) -> designcraft_doc::Item {
    use designcraft_doc::Content;
    let mut c = it.clone();
    c.nonprinting = true;
    c.form_field = None;
    c.button = None;
    c.media = None;
    c.mark = None;
    drop_layer_options(&mut c);
    if let Content::Group { items } = &it.content {
        c.content = Content::Group {
            items: if depth < MAX_STAND_IN_DEPTH {
                items.iter().map(|i| std::sync::Arc::new(link_stand_in(i, depth + 1))).collect()
            } else {
                Vec::new()
            },
        };
    }
    c
}

/// A nonprinting copy of `it` that keeps its text wrap (and its graphic's and its items') and
/// nothing else that reaches the PDF: no text, form field, button or media. The image of the
/// object stands in for all of that, as it does without the copy.
fn wrap_stand_in(it: &designcraft_doc::Item, depth: usize) -> designcraft_doc::Item {
    use designcraft_doc::Content;
    let mut c = it.clone();
    c.nonprinting = true;
    c.form_field = None;
    c.button = None;
    c.media = None;
    c.mark = None;
    c.content = match &it.content {
        Content::Text(_) => Content::Unassigned,
        Content::Group { items } if depth < MAX_STAND_IN_DEPTH => {
            Content::Group { items: items.iter().map(|i| std::sync::Arc::new(wrap_stand_in(i, depth + 1))).collect() }
        }
        Content::Group { .. } => Content::Group { items: Vec::new() },
        other => other.clone(),
    };
    drop_layer_options(&mut c);
    c
}

/// A stand-in is never drawn, so its placed graphic carries no layer choice: the choice belongs
/// to the image that replaced the object, and the export reports that it was not applied.
fn drop_layer_options(c: &mut designcraft_doc::Item) {
    if let designcraft_doc::Content::Graphic(g) = &mut c.content {
        g.layer_options = None;
    }
}

/// A copy of `d` where placed PDFs with Object Layer Options hidden layers are 300 ppi images.
///
/// Parent-page and anchored placements count too, including anchors inside table-cell,
/// footnote and endnote text. Only the export copy is rewritten.
pub(super) fn rasterize_layered(d: &designcraft_doc::Document) -> Result<(Option<designcraft_doc::Document>, usize)> {
    let choices: Vec<_> = d
        .placed_items()
        .into_iter()
        .filter(|it| it.has_pdf_layer_override())
        .filter_map(|it| {
            let g = it.graphic()?;
            let a = d.assets.get(&g.asset).filter(|a| a.output_bytes().is_ok_and(|o| designcraft_render::is_pdf(&o.bytes)))?;
            Some((it.id, g.clone(), a.clone(), it.pdf_hidden_layers.clone()))
        })
        .collect();
    if choices.is_empty() {
        return Ok((None, 0));
    }
    let mut out = d.clone();
    let mut images = std::collections::HashMap::new();
    let mut n = 0;
    for (id, g, a, hidden) in choices {
        // The whole page at 300 ppi (the graphic may show only a box of it).
        let shown = designcraft_render::shown_box(&a);
        let [l, t, r, b] = shown.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let page_side = (g.size.0 / (r - l)).max(g.size.1 / (b - t));
        let side = (page_side * 300.0 / 72.0).clamp(64.0, 8000.0) as u32;
        let bytes = a.output_bytes().map_err(|e| EngineError::Other(format!("{}: {e}", a.name)))?.bytes;
        let png = designcraft_render::pdf_page_png_options_checked(&bytes, a.page as usize, side, Some(&hidden), shown)
            .map_err(|e| EngineError::Other(format!("{}: {e}", a.name)))?;
        let px = designcraft_render::image_size(&png);
        let aid = designcraft_doc::AssetId(out.alloc());
        out.assets.insert(
            aid,
            std::sync::Arc::new(designcraft_doc::Asset {
                id: aid,
                name: format!("{}.png", a.name),
                mime: "image/png".into(),
                data: designcraft_doc::AssetData::embedded(png),
                role: designcraft_doc::AssetRole::Rendered,
                pixels: px,
                ..Default::default()
            }),
        );
        images.insert(id, aid);
        n += 1;
    }
    out.update_placed_items(
        |it| images.contains_key(&it.id),
        |it| {
            if let designcraft_doc::Content::Graphic(gg) = &mut it.content
                && let Some(aid) = images.get(&it.id)
            {
                gg.asset = *aid;
            }
        },
    );
    Ok((Some(out), n))
}

#[cfg(test)]
mod size_tests {
    use designcraft_geom::Rect;
    use serde_json::json;

    use super::{Budget, Cut, flatten_within};
    use crate::Session;

    /// The images of a spread cover all of it, whatever its shape, and each is one the renderer draws and the PDF writer
    /// reads, after rounding too.
    #[test]
    fn the_image_of_any_spread_fits_the_renderer() {
        for (w, h) in [(14400.0, 14400.0), (14400.0, 0.5), (14400.3, 101.7), (1224.5, 792.25), (1198.6, 859.9), (1e-3, 14400.0)] {
            let area = Rect::new(-10.0, -10.0, w - 10.0, h - 10.0);
            for asked in [0.5, 1200.0 / 72.0] {
                let cut = Cut::new(area, asked, Budget::PDF).unwrap();
                let parts: Vec<Rect> = cut.parts(area).collect();
                let what = format!("{w} × {h} at {asked}: {cut:?}, {parts:?}");
                assert!(cut.scale == asked || parts.len() > 1 && w * h * asked * asked > 1e9, "{what}");
                assert!(parts.len() <= 8 && parts.iter().copied().reduce(|a, b| a.union(b)) == Some(area), "{what}");
                for part in &parts {
                    let [w, h] = [part.width(), part.height()].map(|side| (side * cut.scale).round().max(1.0));
                    assert!(w.max(h) <= f64::from(designcraft_render::MAX_SIDE), "{what}");
                    assert!(w * h <= designcraft_images::MAX_DECODED_PIXELS as f64, "{what}");
                }
            }
        }
    }

    /// A spread over the budget prints as one within it does: in several images with no seam, or at a lower resolution, and
    /// never as an empty page.
    #[test]
    fn a_spread_over_the_budget_is_cut_into_images_that_print() {
        let mut s = Session::new();
        s.execute("file.new", &json!({"pages": 3, "facingPages": true, "width": 120, "height": 160, "bleed": 9})).unwrap();
        for (rect, swatch, opacity) in
            [([-20, 20, 260, 70], "C=100 M=0 Y=0 K=0", 0.5), ([-20, 50, 260, 60], "[Black]", 1.0), ([40, -20, 200, 180], "C=0 M=0 Y=100 K=0", 0.4)]
        {
            let spread = json!({"kind": "parent", "index": 0});
            let id = s.execute("frame.create", &json!({"spread": spread, "rect": rect, "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
            s.execute("object.fill", &json!({"swatch": swatch})).unwrap();
            s.execute("object.opacity", &json!({"opacity": opacity, "blend": "multiply"})).unwrap();
            s.edit(|d, _| {
                let effects = &mut d.item_mut(designcraft_doc::ItemId(id)).unwrap().effects;
                (effects.drop_shadow.on, effects.gradient_feather.on) = (true, opacity < 0.45);
                Ok(json!(null))
            })
            .unwrap();
        }
        let d = s.active().unwrap().doc.clone();
        for spreads in [false, true] {
            let opts = designcraft_pdf::PdfOptions { pages: Some(vec![1, 2]), bleed: true, spreads, ..Default::default() };
            let sheets = designcraft_pdf::page_sheets(&d, &opts).unwrap();
            // 258 × 178 pt at 2 pixels a point: 183,696 pixels.
            let print = |pixels: f64, images: u32| {
                let flat = flatten_within(&d, &s.cache, 144.0, &sheets, Budget { pixels, images }).unwrap();
                let pictures = flat.doc.spreads[1].items.len();
                let report = designcraft_pdf::export_pdf_with_report(&flat.doc, &s.cache, &opts).unwrap();
                assert!(report.warnings.is_empty(), "{:?}", report.warnings);
                let pages: Vec<Vec<[u8; 3]>> = (0..sheets.len())
                    // Drawn smaller and larger than the images are.
                    .flat_map(|page| [150, 700].map(|side| designcraft_render::render_pdf_page(&report.bytes, page, side).unwrap()))
                    .map(|image| image.data().iter().map(|p| [255 - p.a + p.r, 255 - p.a + p.g, 255 - p.a + p.b]).collect())
                    .collect();
                (pages, pictures, flat.lowered)
            };
            let (whole, one, _) = print(1e6, 1);
            assert_eq!(one, 1);
            assert!(whole.iter().all(|page| page.iter().filter(|p| p.iter().any(|c| *c < 200)).count() > page.len() / 8), "the artwork shows");
            for (pixels, images, lower) in [(1e5, 8, false), (4e4, 8, false), (3e4, 9, false), (1e5, 1, true), (1e4, 4, true)] {
                let (cut, pictures, lowered) = print(pixels, images);
                let what = format!("spreads {spreads}, {images} images of {pixels}: {pictures} pictures, {lowered:?} ppi");
                assert_eq!((pictures > 1, lowered.is_some()), (images > 1, lower), "{what}");
                for (at, (whole, cut)) in whole.iter().zip(&cut).enumerate() {
                    // A page drawn smaller than the images takes the edges of the artwork from other pixels of them.
                    let near = if at % 2 == 0 { 32 } else { 12 };
                    let apart = |(a, b): (&[u8; 3], &[u8; 3])| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > near);
                    let far = whole.iter().zip(cut).filter(|pixels| apart(*pixels)).count();
                    let allowed = if lower { whole.len() / 10 } else { 0 };
                    assert!(far <= allowed, "{what}, drawing {at}: {far} pixels differ");
                }
            }
        }
        let none =
            flatten_within(&d, &s.cache, 144.0, &designcraft_pdf::page_sheets(&d, &Default::default()).unwrap(), Budget { pixels: 0.0, images: 1 });
        assert!(none.err().unwrap().to_string().contains("lower resolution"), "no picture is no silent empty page");
    }
}

#[cfg(test)]
mod placed_layer_tests {
    use std::sync::Arc;

    use designcraft_doc::{AnchoredObject, Document, Item, ItemId, SpreadRef, StoryId, Table};
    use designcraft_geom::Rect;
    use serde_json::json;

    use crate::Session;

    fn two_layer_pdf() -> Vec<u8> {
        let content = "/OC /a BDC 0 0 1 rg 0 0 50 100 re f EMC /OC /b BDC 1 0 0 rg 50 0 50 100 re f EMC";
        let objs = [
            "<</Type/Catalog/Lang(en-GB)/Pages 2 0 R/OCProperties<</OCGs[5 0 R 6 0 R]/D<</Order[5 0 R 6 0 R]/Name(Default)/Locked[5 0 R]>>>>>>"
                .to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Resources<</Properties<</a 5 0 R/b 6 0 R>>>>/Contents 4 0 R>>".to_string(),
            format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
            "<</Type/OCG/Name(Blue)>>".to_string(),
            "<</Type/OCG/Name(Red)>>".to_string(),
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
        }
        let x = out.len();
        let mut t = format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1);
        for o in offs {
            t.push_str(&format!("{o:010} 00000 n\r\n"));
        }
        t.push_str(&format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1));
        out.extend_from_slice(t.as_bytes());
        out
    }

    fn placement<'a>(d: &'a Document, location: &str, id: ItemId, sid: StoryId) -> &'a Item {
        match location {
            "cell" => &d.story(sid).unwrap().tables.values().next().unwrap().cells[0].text.objects[0].item,
            "footnote" => &d.story(sid).unwrap().notes[0].text.objects[0].item,
            "endnote" => &d.story(sid).unwrap().endnotes[0].text.objects[0].item,
            "anchor" => &d.story(sid).unwrap().objects[0].item,
            _ => d.item(id).unwrap(),
        }
    }

    #[test]
    fn stale_layer_fields_on_non_pdf_placements_do_not_block_pdf_a() {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let result = s
            .execute(
                "file.place",
                &json!({
                    "base64": crate::cmd::file::base64_encode(&two_layer_pdf()), "name": "layers.pdf",
                }),
            )
            .unwrap();
        let id = ItemId(result["id"].as_u64().unwrap());
        s.execute("object.layerOptions", &json!({"ids": [id.0], "hidden": ["Blue"]})).unwrap();
        // Relinking to an ordinary image can leave legacy fields on the placement.
        // They are not an actionable placed-PDF override and must not fail closed.
        let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
        let aid = d.item(id).unwrap().graphic().unwrap().asset;
        let asset = Arc::make_mut(d.assets.get_mut(&aid).unwrap());
        asset.mime = "image/png".into();
        asset.data = designcraft_doc::AssetData::embedded(designcraft_render::Rendered { width: 1, height: 1, pixels: vec![0, 0, 0, 0] }.to_png());
        let (copy, count) = super::rasterize_layered(d).unwrap();
        assert_eq!(count, 0);
        assert!(copy.is_none());
        s.execute("file.exportPdf", &json!({"standard": "a2b"})).unwrap();
    }

    fn check_placement(location: &str) {
        for all_on in [false, true] {
            check_choice(location, all_on);
        }
    }

    /// Verify PDF layer selection survives flattening for this placement.
    fn check_choice(location: &str, all_on: bool) {
        let mut s = Session::new();
        s.execute("file.new", &json!({"width": 100, "height": 100, "pages": 1})).unwrap();
        let placed = s
            .execute(
                "file.place",
                &json!({
                    "base64": crate::cmd::file::base64_encode(&two_layer_pdf()), "name": "layers.pdf",
                    "x": 0, "y": 0, "width": 100,
                    "spread": {"kind": if location == "parent" { "parent" } else { "doc" }, "index": 0}
                }),
            )
            .unwrap();
        let id = ItemId(placed["id"].as_u64().unwrap());
        let hidden = if all_on { vec![] } else { vec!["Blue"] };
        s.execute("object.layerOptions", &json!({"ids": [id.0], "hidden": hidden, "useDefaults": false})).unwrap();
        let sid = {
            let d = Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let layer = d.default_layer();
            let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 80.0, 80.0), layer, "Body", Default::default()).unwrap();
            if !matches!(location, "doc" | "parent") {
                let item = (**d.spreads[0].items.iter().find(|it| it.id == id).unwrap()).clone();
                Arc::make_mut(&mut d.spreads[0]).items.retain(|it| it.id != id);
                let object = AnchoredObject { item, position: Default::default(), caption_id: None };
                let story = d.story_mut(sid).unwrap();
                match location {
                    "cell" => {
                        let mut table = Table::new(1, 1, 1, 0, 0, 20.0);
                        table.cells[0].text.insert_object(0, object);
                        story.insert_table(0, table);
                    }
                    "footnote" => {
                        story.insert_note(0, "Note", Default::default()).unwrap();
                        Arc::make_mut(&mut story.notes[0]).text.insert_object(0, object);
                    }
                    "endnote" => {
                        story.insert_endnote(0, "Endnote", Default::default()).unwrap();
                        Arc::make_mut(&mut story.endnotes[0]).text.insert_object(0, object);
                    }
                    "anchor" => story.insert_object(0, object),
                    _ => assert!(matches!(location, "doc" | "parent")),
                }
            }
            sid
        };
        // Exercise the real export command for each location, not just the traversal helper.
        let result = s.execute("file.exportPdf", &json!({"standard": "a2b"})).unwrap();
        assert!(
            result["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("1 placed PDF(s)")),
            "{location}: {}",
            result["warnings"]
        );
        // Check the rewritten placement, including its pixels. Counting a placement without
        // updating the nested object would still export the file's default layer visibility.
        let source = &s.doc().unwrap().doc;
        let (copy, count) = super::rasterize_layered(source).unwrap();
        assert_eq!(count, 1, "{location}");
        let copy = copy.unwrap();
        let item = placement(&copy, location, id, sid);
        let asset = &copy.assets[&item.graphic().unwrap().asset];
        assert_eq!(asset.mime, "image/png", "{location}");
        let image = designcraft_render::images::decoded(&asset.data, 0);
        let image = image.unwrap();
        let pixel = image.data()[usize::from(image.height()) / 2 * usize::from(image.width()) + usize::from(image.width()) / 4];
        assert_eq!(pixel.a, if all_on { 255 } else { 0 }, "Blue visibility at {location}, all_on={all_on}");
        // Export preparation must not change the open document's placement or source asset.
        let original = placement(source, location, id, sid);
        assert_eq!(original.pdf_hidden_layers, hidden);
        assert!(original.pdf_layer_override);
        assert_eq!(source.assets[&original.graphic().unwrap().asset].mime, "application/pdf");
    }

    #[test]
    fn layered_pdf_a_document_placement() {
        check_placement("doc");
    }
    #[test]
    fn layered_pdf_a_parent_placement() {
        check_placement("parent");
    }
    #[test]
    fn layered_pdf_a_story_anchor() {
        check_placement("anchor");
    }
    #[test]
    fn layered_pdf_a_table_cell_anchor() {
        check_placement("cell");
    }
    #[test]
    fn layered_pdf_a_footnote_anchor() {
        check_placement("footnote");
    }
    #[test]
    fn layered_pdf_a_endnote_anchor() {
        check_placement("endnote");
    }
}
