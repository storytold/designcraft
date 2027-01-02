//! Which pages print nothing, for `printBlankPages: false`.
//!
//! What is drawn is exact: the items are the writer's own list ([`spread_items`]), culled as it
//! culls them ([`reaches`]), and text is read from the composed frame. Where it is drawn is an outer
//! bound: an item's fill and stroke count with one coarse box ([`outset`]), whatever the stroke's
//! type, joins and caps, and an item that becomes an image with its box and that of all in it. So a
//! page called blank has nothing on it, and a stroke that ends just short of a page may keep that page.

use super::text_marks::frame_marks;
use super::walk::{anchored_objects, common_box, hidden_by_cells, reaches, spread_items};
use super::*;
use designcraft_compose::ComposedStory;
use designcraft_doc::StoryId;

/// Finds the pages of a document that print nothing.
pub struct BlankCheck<'a> {
    doc: &'a Document,
    cache: &'a Cache,
    /// Each story as composed for the page it shows on, asked of the cache once.
    composed: HashMap<(StoryId, Option<usize>), Arc<ComposedStory>>,
}

impl<'a> BlankCheck<'a> {
    /// `doc` is the document that prints: with its layers and objects switched as the job does, and
    /// with placeholders where the job draws them.
    pub fn new(doc: &'a Document, cache: &'a Cache) -> Self {
        Self { doc, cache, composed: HashMap::new() }
    }

    /// Whether the writer, drawing spread `spread` inside `clip`, puts nothing in `counted` (both in
    /// spread space). `clip` is the area the writer clips the page to, bleed and slug included, or
    /// one that holds it; `counted` the areas whose content makes a page worth printing: the page,
    /// without its bleed.
    pub fn is_blank(&mut self, spread: usize, clip: Rect, counted: &[Rect]) -> bool {
        let shown = within(counted, clip);
        !spread_items(self.doc, spread).into_iter().any(|(xf, it, page)| self.paints(it, xf, page, clip, &shown, 0) || image_reaches(it, xf, &shown))
    }

    fn composed(&mut self, story: StoryId, page: Option<usize>) -> Arc<ComposedStory> {
        let (doc, cache) = (self.doc, self.cache);
        self.composed.entry((story, page)).or_insert_with(|| cache.get(doc, story, page)).clone()
    }

    /// Whether `it` under `parent`, or an item in it, paints in `shown`: what the clips around it
    /// leave of the counted areas. Follows `Exporter::item`.
    fn paints(&mut self, it: &Item, parent: Affine, page: Option<usize>, clip: Rect, shown: &[Rect], depth: usize) -> bool {
        if shown.is_empty() || depth >= 64 || !item_exported(it) || !reaches(it, parent, clip) {
            return false;
        }
        let xf = parent * it.xf;
        if it.mark.as_ref().is_some_and(|mark| self.paints(mark, xf, page, clip, shown, depth + 1)) {
            return true;
        }
        if !it.has_nested_items() && !it.children().is_empty() {
            return drawn_children(it).any(|child| self.paints(child, xf, page, clip, shown, depth + 1));
        }
        let bp = if it.corners.is_none() { it.path.to_bezpath() } else { corners::apply(&it.path, &it.corners) };
        let frame = bp.bounding_box();
        let place = xf.transform_rect_bbox(frame);
        // A form field's widget fills its frame, and a shadow is drawn even without a fill.
        if !it.fill.is_none() || !it.stroke.is_none() || it.form_field.is_some() || it.effects.drop_shadow.on {
            let grow = outset(it, xf);
            if meets(place.inflate(grow, grow), shown) {
                return true;
            }
        }
        match &it.content {
            Content::Text(t) => self.text_paints(it, t, xf, page, clip, shown, &bp, depth),
            // Clipped to its frame, whose outline a placeholder draws.
            Content::Graphic(g) => {
                let line = if self.doc.is_placeholder(g) { STROKE_REACH * designcraft_doc::PLACEHOLDER_WEIGHT } else { 0.0 };
                meets(place.inflate(line, line), shown)
            }
            // Items pasted into a frame show only inside it.
            Content::Group { .. } => {
                let inside = within(shown, place);
                drawn_children(it).any(|child| self.paints(child, xf, page, clip, &inside, depth + 1))
            }
            Content::Unassigned => false,
        }
    }

    /// [`Self::paints`] for the text of frame `it` and the objects anchored in it.
    #[allow(clippy::too_many_arguments)]
    fn text_paints(
        &mut self,
        it: &Item,
        text: &designcraft_doc::TextFrame,
        xf: Affine,
        page: Option<usize>,
        clip: Rect,
        shown: &[Rect],
        bp: &BezPath,
        depth: usize,
    ) -> bool {
        let cs = self.composed(text.story, page);
        // The writer draws no text without a composed frame either.
        let Some(ft) = cs.frame(it.id) else { return false };
        let text_xf = xf * self.doc.text_local(it);
        let marked = match &text.options.path {
            Some(path) => designcraft_compose::path_glyphs(&cs, ft, bp, path).into_iter().any(|(style, glyphs)| {
                let inked = cs.styles.get(style as usize).is_none_or(|st| inks(&st.fill));
                inked && meets(xf.transform_rect_bbox(glyphs.bounding_box()), shown)
            }),
            None => frame_marks(self.doc, &cs, ft, text_xf, shown, shown),
        };
        marked
            || anchored_objects(ft, text_xf).into_iter().filter(|(_, _, _, clips)| !hidden_by_cells(clips)).any(|(object, at, _, clips)| {
                let inside = common_box(&clips).map_or_else(|| shown.to_vec(), |cells| within(shown, cells));
                self.paints(object, at, page, clip, &inside, depth + 1)
            })
    }
}

/// Whether painting with this swatch leaves anything: every swatch does but [None].
pub(super) fn inks(swatch: &str) -> bool {
    swatch != designcraft_color::swatch::NONE
}

/// Whether `r` shares more than an edge with one of `areas`. A line, which has no area, can.
pub(super) fn meets(r: Rect, areas: &[Rect]) -> bool {
    areas.iter().any(|a| r.x0 < a.x1 && a.x0 < r.x1 && r.y0 < a.y1 && a.y0 < r.y1)
}

/// The parts of `areas` inside `clip`.
pub(super) fn within(areas: &[Rect], clip: Rect) -> Vec<Rect> {
    areas.iter().map(|a| a.intersect(clip)).filter(|a| a.width() > 0.0 && a.height() > 0.0).collect()
}

/// How many times its weight a stroke can reach past its path's box: a miter at the PDF writer's
/// default limit, on a stroke drawn at twice its weight along one side of the path. Everything else
/// (caps, stripes, waves, gap colours) stays within that.
const STROKE_REACH: f64 = 10.0;

/// What an effects image takes around everything in it, 2 pt, and up to a pixel of rounding.
const IMAGE_EDGE: f64 = 3.0;

/// The most `xf` stretches a length.
fn stretch(xf: Affine) -> f64 {
    let [a, b, c, d, ..] = xf.as_coeffs();
    let (sum, det) = (a * a + b * b + c * c + d * d, a * d - b * c);
    let most = ((sum + (sum * sum - 4.0 * det * det).max(0.0).sqrt()) / 2.0).sqrt();
    if most.is_finite() { most } else { 1.0 }
}

/// How far `it`'s stroke can reach past its path's box, drawn through `xf`: one bound for every type
/// of stroke.
fn stroke_reach(it: &Item, xf: Affine) -> f64 {
    if it.stroke.is_none() {
        return 0.0;
    }
    let st = &it.stroke;
    // `extent` holds the arrowheads, whose outline may be stroked too.
    let reach = (st.weight * STROKE_REACH.max(st.miter_limit)).max(st.weight * st.miter_limit.max(4.0) / 2.0 + 2.0 * st.extent());
    reach * stretch(xf)
}

/// How far `it`'s own effects, on it and on its levels, reach past what they are drawn on. Shadows
/// and glows offset and blur in spread space; what they grow by stretches with the object.
fn effects_reach(it: &Item, xf: Affine) -> f64 {
    if !it.any_effects() {
        return 0.0;
    }
    let stretch = stretch(xf).max(1.0);
    let one = |e: &designcraft_doc::Effects| {
        let (shadow, glow) = (&e.drop_shadow, &e.outer_glow);
        let shadow = if shadow.on { shadow.distance.abs() + 2.0 * stretch * shadow.size.abs() + 1.0 } else { 0.0 };
        shadow.max(if glow.on { 2.0 * stretch * glow.size.abs() + 1.0 } else { 0.0 })
    };
    let levels = [&it.levels.fill, &it.levels.stroke, &it.levels.text].map(|level| one(&level.effects)).into_iter().fold(0.0, f64::max);
    one(&it.effects) + levels.max(it.graphic().map_or(0.0, |g| one(&g.transparency.effects))) + IMAGE_EDGE
}

/// How far what `it` itself paints, not the items in it, can reach past its path's box.
fn outset(it: &Item, xf: Affine) -> f64 {
    stroke_reach(it, xf) + effects_reach(it, xf)
}

/// Whether the top-level item `it` becomes an image that may cover part of `shown`. File › Print and
/// Export PDF replace an item with soft effects, on it or on an item in it, by one image of the
/// whole, larger than the item and placed by its own box, so the item's box doesn't say where it is
/// culled. The image counts with its whole box, see-through parts included.
fn image_reaches(it: &Item, parent: Affine, shown: &[Rect]) -> bool {
    /// Of the printing items in an item, itself included.
    struct Extent {
        /// The boxes of all paths together.
        place: Option<Rect>,
        /// The farthest a stroke reaches.
        stroke: f64,
        /// The farthest the effects reach: each item's on top of those of the items in it.
        effects: f64,
        soft: bool,
    }
    fn extent(it: &Item, parent: Affine, depth: usize) -> Extent {
        let xf = parent * it.xf;
        let own = (!it.is_group()).then(|| xf.transform_rect_bbox(it.local_bounds()));
        let mut all = Extent { place: own, stroke: stroke_reach(it, xf), effects: 0.0, soft: it.any_effects() };
        for child in drawn_children(it).filter(|child| depth < 64 && item_exported(child)) {
            let inside = extent(child, xf, depth + 1);
            all.place = all.place.into_iter().chain(inside.place).reduce(|a, b| a.union(b));
            all.stroke = all.stroke.max(inside.stroke);
            all.effects = all.effects.max(inside.effects);
            all.soft |= inside.soft;
        }
        // The image's edge is added at every level, with effects or without.
        all.effects += effects_reach(it, xf).max(IMAGE_EDGE);
        all
    }
    if !item_exported(it) {
        return false;
    }
    let all = extent(it, parent, 0);
    let grow = all.stroke + all.effects;
    // A group that prints nothing leaves an image of its place alone.
    let place = all.place.unwrap_or_else(|| (parent * it.xf).transform_rect_bbox(Rect::ZERO));
    all.soft && meets(place.inflate(grow, grow), shown)
}
