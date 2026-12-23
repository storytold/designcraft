use super::color::{HIDDEN_LAYERS, blend_mode, color_of, overprints, rect_overlaps, screen_color, set_fill_paint, spread_blends};
use super::stroke::image_want;
use super::types::{DisplayQuality, Frame, RenderOptions};
use super::{
    Affine, Arc, BezPath, BlendMode, Compose, ComposedStory, Content, DcBlend, Document, Item, Mix, Rect, RenderContext, Renderer, Shape, ShownOn,
    SpreadRef, StoryId, Vec2, blendspace, fx, grid, images, kurbo, peniko,
};

/// An item's fill under its content; an overprinting fill multiplies into what is beneath.
fn draw_body_fill(ctx: &mut RenderContext, f: &Frame, it: &Item, bp: &BezPath, xf: Affine) {
    if it.fill.is_none() {
        return;
    }
    let doc = f.doc;
    ctx.set_transform(f.view * xf);
    let op = overprints(f, &it.fill.swatch, it.fill.tint, it.fill.overprint);
    if op {
        ctx.push_layer(None, Some(BlendMode::new(Mix::Multiply, Compose::SrcOver)), None, None, None);
    }
    if set_fill_paint(ctx, doc, &it.fill, bp.bounding_box()) {
        ctx.fill_path(bp);
    }
    ctx.reset_paint_transform();
    if op {
        ctx.pop_layer();
    }
}

/// Whether the render skips `it`: hidden itself, in the render options, or non-printing in a
/// printing render.
fn skipped(f: &Frame, it: &Item) -> bool {
    it.hidden || f.opts.hidden.contains(&it.id) || f.opts.printing_only && it.nonprinting
}

/// Visits `it` if it is in `only`, otherwise recurses into its children with accumulated spread
/// transforms and ancestor Paste Into clip paths. Hidden and (when `printing_only`) non-printing
/// subtrees are skipped.
fn visit_selected<'a>(
    it: &'a Item,
    parent: Affine,
    opts: &RenderOptions,
    only: &[designcraft_doc::ItemId],
    depth: usize,
    clips: &mut Vec<(BezPath, Affine)>,
    visit: &mut impl FnMut(&'a Item, Affine, ShownOn, &[(BezPath, Affine)]),
) {
    if depth >= 64 || it.hidden || opts.hidden.contains(&it.id) || (opts.printing_only && it.nonprinting) {
        return;
    }
    if only.contains(&it.id) {
        visit(it, parent, ShownOn::Own, clips);
        return;
    }
    let xf = parent * it.xf;
    let clipped = it.has_nested_items();
    if clipped {
        clips.push((crate::stroke::stroked_path(it), xf));
    }
    for c in it.shown_children() {
        visit_selected(c, xf, opts, only, depth + 1, clips, visit);
    }
    if clipped {
        clips.pop();
    }
}

/// Each item spread `sr` draws at the top level, in drawing order (layers back to front; within
/// each layer parent items first), with its transform to the spread, where it shows, and any
/// ancestor Paste Into clips that enclose a direct-selected descendant.
pub(crate) fn each_top_item<'a>(
    doc: &'a Document,
    sr: SpreadRef,
    opts: &RenderOptions,
    mut visit: impl FnMut(&'a Item, Affine, ShownOn, &[(BezPath, Affine)]),
) {
    let Some(sp) = doc.spread(sr) else { return };
    if let Some(only) = &opts.only {
        let mut clips = Vec::new();
        for layer in doc.layers.iter().rev() {
            if !layer.visible || opts.printing_only && !layer.printable {
                continue;
            }
            for it in &sp.items {
                if it.layer == layer.id {
                    visit_selected(it, Affine::IDENTITY, opts, only, 0, &mut clips, &mut visit);
                }
            }
        }
        return;
    }
    // Document pages show their parent and its bases; a parent spread shows its bases.
    let shown: Vec<_> = (0..sp.pages.len()).map(|pi| doc.shown_parent_items(sr, pi)).collect();
    let first = match sr {
        SpreadRef::Doc(si) => Some(doc.first_page_of_spread(si)),
        SpreadRef::Parent(_) => None,
    };
    // Base items compose for where they show: the document page, or this parent spread.
    let shown_on = |pi: usize| match (sr, first) {
        (SpreadRef::Parent(p), _) => ShownOn::Parent(p),
        (_, Some(a)) => ShownOn::Page(a + pi),
        (_, None) => ShownOn::Own,
    };
    for layer in doc.layers.iter().rev() {
        if !layer.visible || opts.printing_only && !layer.printable {
            continue;
        }
        for (pi, items) in shown.iter().enumerate() {
            for s in items.iter().filter(|s| s.item.layer == layer.id) {
                visit(s.item, Affine::translate((s.dx, 0.0)), shown_on(pi), &[]);
            }
        }
        for it in &sp.items {
            if it.layer == layer.id {
                visit(it, Affine::IDENTITY, ShownOn::Own, &[]);
            }
        }
    }
}

/// Exact transformed bounding box of `bp`, or `None` when empty or non-finite.
fn path_bounds(bp: &BezPath, xf: Affine) -> Option<Rect> {
    if bp.elements().is_empty() {
        return None;
    }
    let mut tp = bp.clone();
    tp.apply_affine(xf);
    let r = tp.bounding_box();
    (r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()).then_some(r)
}

/// Intersects `b` with each ancestor Paste Into clip path, returning `None` if clipped away.
fn clip_bounds(mut b: Rect, clips: &[(BezPath, Affine)]) -> Option<Rect> {
    for (bp, clip_xf) in clips {
        let cb = path_bounds(bp, *clip_xf)?;
        b = b.intersect(cb);
        if b.width() <= 0.0 || b.height() <= 0.0 {
            return None;
        }
    }
    Some(b)
}

/// Finds `sel` if it composes inside a visible, printable text frame on spread `sr`, returning the
/// anchored object, its parent transform in spread space, and any ancestor Paste Into clips.
fn find_anchored_on_spread(
    doc: &Document,
    cache: &crate::Cache,
    sr: SpreadRef,
    sel: designcraft_doc::AnchoredSel,
    opts: &RenderOptions,
) -> Option<(Arc<designcraft_doc::AnchoredObject>, Affine, Vec<(BezPath, Affine)>)> {
    type Found = (Arc<designcraft_doc::AnchoredObject>, Affine, Vec<(BezPath, Affine)>);
    struct Query<'a> {
        doc: &'a Document,
        cache: &'a crate::Cache,
        sel: designcraft_doc::AnchoredSel,
        opts: &'a RenderOptions,
    }
    fn walk_frame_text(
        q: &Query<'_>,
        story: StoryId,
        ft: &designcraft_compose::FrameText,
        text_xf: Affine,
        depth: usize,
        clips: &mut Vec<(BezPath, Affine)>,
    ) -> Option<Found> {
        if depth >= 64 {
            return None;
        }
        for o in &ft.objects {
            let obj_xf = text_xf * Affine::translate(o.origin.to_vec2());
            if story == q.sel.story && o.index == q.sel.index {
                let item = &o.object.item;
                if item.hidden || q.opts.hidden.contains(&item.id) || (q.opts.printing_only && item.nonprinting) {
                    return None;
                }
                return Some((o.object.clone(), obj_xf, clips.clone()));
            }
            if let Some(found) = walk_item(q, &o.object.item, obj_xf, depth + 1, clips) {
                return Some(found);
            }
        }
        for t in &ft.tables {
            for c in &t.cells {
                if let Some(cft) = c.text.frames.first()
                    && let Some(found) = walk_frame_text(q, c.text.story, cft, text_xf * Affine::translate(c.origin.to_vec2()), depth + 1, clips)
                {
                    return Some(found);
                }
            }
        }
        for n in &ft.notes {
            if let Some(nft) = n.text.frames.first()
                && let Some(found) = walk_frame_text(q, n.text.story, nft, text_xf * Affine::translate(n.origin.to_vec2()), depth + 1, clips)
            {
                return Some(found);
            }
        }
        None
    }
    fn walk_item(q: &Query<'_>, it: &Item, parent: Affine, depth: usize, clips: &mut Vec<(BezPath, Affine)>) -> Option<Found> {
        if depth >= 64 || it.hidden || q.opts.hidden.contains(&it.id) || (q.opts.printing_only && it.nonprinting) {
            return None;
        }
        let xf = parent * it.xf;
        if let Content::Text(tf) = &it.content
            && tf.options.path.is_none()
        {
            let cs = q.cache.get_on(q.doc, tf.story, ShownOn::Own);
            if let Some(ft) = cs.frame(it.id)
                && let Some(found) = walk_frame_text(q, tf.story, ft, xf * q.doc.text_local(it), depth + 1, clips)
            {
                return Some(found);
            }
        }
        let clipped = it.has_nested_items();
        if clipped {
            clips.push((crate::stroke::stroked_path(it), xf));
        }
        for c in it.shown_children() {
            if let Some(found) = walk_item(q, c, xf, depth + 1, clips) {
                return Some(found);
            }
        }
        if clipped {
            clips.pop();
        }
        None
    }

    let sp = doc.spread(sr)?;
    let q = Query { doc, cache, sel, opts };
    let mut clips = Vec::new();
    for layer in doc.layers.iter().rev() {
        if !layer.visible || opts.printing_only && !layer.printable {
            continue;
        }
        for it in &sp.items {
            if it.layer == layer.id
                && let Some(found) = walk_item(&q, it, Affine::IDENTITY, 0, &mut clips)
            {
                return Some(found);
            }
        }
    }
    None
}

/// Visual bounding box of `it` under `parent`, including visible strokes (with miter joins,
/// effective open-path alignment and arrowheads), composed text ink (ordinary text frames and type
/// on a path) and soft effects.
pub(crate) fn item_visual_bounds(
    doc: &Document,
    cache: &crate::Cache,
    it: &Item,
    parent: Affine,
    page: ShownOn,
    opts: &RenderOptions,
    depth: usize,
) -> Option<Rect> {
    if depth >= 64 || it.hidden || opts.hidden.contains(&it.id) || (opts.printing_only && it.nonprinting) {
        return None;
    }
    let xf = parent * it.xf;
    let scale = fx::max_scale(xf).unwrap_or(1.0);
    let fx_outset = if it.effects.any() && opts.quality != DisplayQuality::Fast { fx::outset_scaled(it, scale) } else { 0.0 };
    if !it.children().is_empty() && !it.has_nested_items() {
        let mut acc: Option<Rect> = None;
        for c in it.shown_children() {
            if let Some(b) = item_visual_bounds(doc, cache, c, xf, page, opts, depth + 1) {
                acc = Some(acc.map_or(b, |have| have.union(b)));
            }
        }
        return acc.map(|b| b.inflate(fx_outset, fx_outset));
    }
    let bp = crate::stroke::stroked_path(it);
    let mut acc = path_bounds(&bp, xf);
    for band in crate::stroke::stroke_bands(doc, it) {
        // Inside-aligned strokes on closed paths are clipped to the path itself.
        if band.side == Some(true) {
            continue;
        }
        if let Some(sb) = path_bounds(&band.region, xf) {
            acc = Some(acc.map_or(sb, |have| have.union(sb)));
        }
    }
    if let Content::Text(tf) = &it.content {
        let cs = cache.get_on(doc, tf.story, page);
        if let Some(ft) = cs.frame(it.id) {
            match &tf.options.path {
                Some(pt) => {
                    for (si, glyph_bp) in designcraft_compose::path_glyphs(&cs, ft, &bp, pt) {
                        if let Some(mut gb) = path_bounds(&glyph_bp, xf) {
                            let sw = cs
                                .styles
                                .get(si as usize)
                                .filter(|st| st.stroke != designcraft_color::swatch::NONE)
                                .map_or(0.0, |st| st.stroke_weight);
                            if sw > 0.0 {
                                gb = gb.inflate(sw * scale, sw * scale);
                            }
                            acc = Some(acc.map_or(gb, |have| have.union(gb)));
                        }
                    }
                }
                None => {
                    let text_xf = xf * doc.text_local(it);
                    if let Some(tb) = crate::text::frame_ink_bounds(doc, cache, &cs, ft, text_xf, opts, (depth, 0)) {
                        acc = Some(acc.map_or(tb, |have| have.union(tb)));
                    }
                }
            }
        }
    }
    acc.map(|b| b.inflate(fx_outset, fx_outset))
}

/// Visual bounding box (spread coordinates, in points) of the items in `only` that are visible and
/// printable on spread `sr` under `opts`, including transforms, strokes, composed text, soft
/// effects, and ancestor Paste Into clips.
pub fn items_visual_bounds(
    doc: &Document,
    cache: &crate::Cache,
    sr: SpreadRef,
    only: &[designcraft_doc::ItemId],
    opts: &RenderOptions,
) -> Option<Rect> {
    let filtered = RenderOptions { only: Some(only.to_vec()), ..opts.clone() };
    let mut acc: Option<Rect> = None;
    each_top_item(doc, sr, &filtered, |it, parent, page, clips| {
        if let Some(b) = item_visual_bounds(doc, cache, it, parent, page, &filtered, 0).and_then(|b| clip_bounds(b, clips)) {
            acc = Some(acc.map_or(b, |have| have.union(b)));
        }
    });
    acc.filter(|r| r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite() && r.width() > 0.0 && r.height() > 0.0)
}

/// Spread and visual bounding box (spread coordinates, in points) of the selected anchored object
/// `sel` if it composes inside a visible, printable text frame under `opts`.
pub fn anchored_visual_bounds(
    doc: &Document,
    cache: &crate::Cache,
    sel: designcraft_doc::AnchoredSel,
    opts: &RenderOptions,
) -> Option<(SpreadRef, Rect)> {
    let cs = cache.get_on(doc, sel.story, ShownOn::Own);
    let ft = cs.frames.iter().find(|ft| ft.objects.iter().any(|o| o.index == sel.index))?;
    let sr = doc.find(ft.frame).map(|loc| loc.spread).or_else(|| {
        designcraft_compose::frame_placement_with(doc, sel.story, ft.frame, &mut |host| cache.get_on(doc, host, ShownOn::Own)).map(|p| p.spread)
    })?;
    let (obj, parent_xf, clips) = find_anchored_on_spread(doc, cache, sr, sel, opts)?;
    let b = item_visual_bounds(doc, cache, &obj.item, parent_xf, ShownOn::Own, opts, 0)
        .and_then(|b| clip_bounds(b, &clips))
        .filter(|r| r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite() && r.width() > 0.0 && r.height() > 0.0)?;
    Some((sr, b))
}

/// The placed images drawing spread `sr` in frame `f` takes from the image cache (see
/// [`images::warm`]), with the culling [`Renderer::draw_item`] applies. Images inside text (inline
/// and anchored objects) are left to the render.
pub(crate) fn wanted_images(f: &Frame, sr: SpreadRef, out: &mut Vec<images::Want>) {
    // Fast display draws grey boxes for images.
    if f.opts.quality == DisplayQuality::Fast {
        return;
    }
    if let Some(sel) = f.opts.only_anchored {
        if let Some((obj, parent_xf, _)) = find_anchored_on_spread(f.doc, f.cache, sr, sel, f.opts) {
            wanted_in(f, &obj.item, parent_xf, 0, 0.0, out);
        }
        return;
    }
    each_top_item(f.doc, sr, f.opts, |it, parent, _, _| wanted_in(f, it, parent, 0, 0.0, out));
}

/// `reach`: how far (spread space) the shadows and glows of the groups around `it` extend what
/// shows of it, as their silhouette passes draw it with the visible area widened by that.
fn wanted_in(f: &Frame, it: &Item, parent: Affine, depth: usize, reach: f64, out: &mut Vec<images::Want>) {
    // As deep as draw_item draws.
    if depth >= 64 || it.hidden || f.opts.hidden.contains(&it.id) || f.opts.printing_only && it.nonprinting {
        return;
    }
    let xf = parent * it.xf;
    if !it.children().is_empty() && !it.has_nested_items() {
        let own =
            if it.effects.any() && f.opts.quality != DisplayQuality::Fast { fx::outset_scaled(it, fx::max_scale(xf).unwrap_or(1.0)) } else { 0.0 };
        for c in it.shown_children() {
            wanted_in(f, c, xf, depth + 1, reach + own, out);
        }
        return;
    }
    // As draw_item_inner culls: the stroke and the effects' growth stretch with `xf`.
    let scale = fx::max_scale(xf).unwrap_or(1.0);
    let stroke = it.stroke.extent() * scale;
    let vb = xf.transform_rect_bbox(it.inner_bounds()).inflate(stroke + 2.0, stroke + 2.0);
    let fx_outset = if it.effects.any() && f.opts.quality != DisplayQuality::Fast { fx::outset_scaled(it, scale) } else { 0.0 };
    let outset = fx_outset.max(reach);
    if !rect_overlaps(vb.inflate(outset, outset), f.visible) {
        return;
    }
    match &it.content {
        Content::Graphic(g) => {
            let g = &if it.media.is_some() { it.drawn_graphic(&f.doc.assets).unwrap_or_else(|| g.clone()) } else { g.clone() };
            let Some(asset) = f.doc.assets.get(&g.asset) else { return };
            let hidden = it.has_pdf_layer_override().then(|| it.pdf_hidden_layers.clone());
            let previous = HIDDEN_LAYERS.with(|h| h.replace(hidden));
            if let Some((crate::stroke::Source::Want(want), ..)) = image_want(f, asset, g, xf) {
                out.push(want);
            }
            HIDDEN_LAYERS.with(|h| h.replace(previous));
        }
        Content::Group { items } if it.has_nested_items() => {
            for c in items {
                wanted_in(f, c, xf, depth + 1, reach, out);
            }
        }
        _ => {}
    }
}

impl Renderer {
    /// Spread `sr`: paper, then layer by layer the parent items its pages show and its own items.
    pub(crate) fn draw_spread(&mut self, ctx: &mut RenderContext, f: &Frame, sr: SpreadRef) {
        let doc = f.doc;
        let Some(sp) = doc.spread(sr) else { return };
        // Paper.
        if f.opts.paper {
            let paper = doc.resolve_color(designcraft_color::swatch::PAPER, 1.0).unwrap_or(designcraft_color::Color::WHITE);
            if f.opts.page_shadow {
                ctx.set_transform(f.view);
                ctx.set_paint(peniko::Color::from_rgba8(0, 0, 0, 90));
                for p in &sp.pages {
                    let s = 3.0 * f.px;
                    ctx.fill_rect(&(p.bounds() + Vec2::new(s, s)));
                }
            }
            ctx.set_transform(f.view);
            ctx.set_paint(color_of(&paper, 1.0));
            // One rect for equal-height spreads avoids an anti-aliasing seam at the spine.
            if sp.pages.windows(2).all(|w| w[0].height == w[1].height) {
                ctx.fill_rect(&sp.bounds());
            } else {
                for p in &sp.pages {
                    ctx.fill_rect(&p.bounds());
                }
            }
        }
        let grid_area = f.opts.document_grid.iter().find(|(r, _)| *r == sr).map(|(_, a)| *a);
        let grid = &doc.settings.grid;
        if let Some(area) = grid_area.filter(|_| grid.in_back) {
            grid::draw(ctx, f, sp, grid, area);
        }
        if blendspace::uses_cmyk(doc, sr, f.opts) {
            self.draw_cmyk_spread(ctx, f, sr);
            if let Some(area) = grid_area.filter(|_| !grid.in_back) {
                grid::draw(ctx, f, sp, grid, area);
            }
            return;
        }
        // Blend modes blend with the objects below, not with the paper (as in InDesign and in PDF,
        // where the page's group starts transparent): a Color Dodge or Screen object over blank paper
        // shows as it is. So the items are drawn in their own group, laid over the paper once.
        let isolate = f.opts.paper && spread_blends(doc, sp);
        if isolate {
            ctx.push_layer(None, None, None, None, None);
        }
        if let Some(sel) = f.opts.only_anchored {
            if let Some((obj, parent_xf, clips)) = find_anchored_on_spread(doc, f.cache, sr, sel, f.opts) {
                for (bp, clip_xf) in &clips {
                    ctx.set_transform(f.view * *clip_xf);
                    ctx.push_clip_layer(bp);
                }
                self.draw_item(ctx, f, &obj.item, parent_xf, ShownOn::Own);
                for _ in &clips {
                    ctx.pop_layer();
                }
            }
        } else {
            each_top_item(doc, sr, f.opts, |it, parent, page, clips| {
                for (bp, clip_xf) in clips {
                    ctx.set_transform(f.view * *clip_xf);
                    ctx.push_clip_layer(bp);
                }
                self.draw_item(ctx, f, it, parent, page);
                for _ in clips {
                    ctx.pop_layer();
                }
            });
        }
        if isolate {
            ctx.pop_layer();
        }
        if let Some(area) = grid_area.filter(|_| !grid.in_back) {
            grid::draw(ctx, f, sp, grid, area);
        }
    }

    pub(crate) fn draw_item(&mut self, ctx: &mut RenderContext, f: &Frame, it: &Item, parent: Affine, page: ShownOn) {
        if self.drawing_items.len() >= 64 || self.drawing_items.contains(&it.id) {
            return;
        }
        self.drawing_items.push(it.id);
        self.draw_item_inner(ctx, f, it, parent, page);
        self.drawing_items.pop();
    }

    /// A group: children carry their own transforms relative to the group.
    fn draw_group(&mut self, ctx: &mut RenderContext, f: &Frame, it: &Item, xf: Affine, page: ShownOn) {
        // Opacity and blend mode: the group is one layer, shadow and glow included.
        let layered = it.opacity < 0.999 || it.blend != DcBlend::Normal;
        if layered {
            ctx.set_transform(Affine::IDENTITY);
            ctx.push_layer(None, Some(blend_mode(it.blend)), Some(it.opacity), None, None);
        }
        // Drop shadow and outer glow: cast by the group's objects together, unless they lie too far
        // outside the view to reach it. Not in a layer of their own: they blend with what is behind
        // the group, whether its objects are isolated or not.
        let e = &it.effects;
        let mut below = f.opts.quality != DisplayQuality::Fast && !self.bare && (e.drop_shadow.on || e.outer_glow.on);
        if below {
            let reach = fx::group_reach(it, xf);
            let outset = fx::outset_scaled(it, fx::max_scale(xf).unwrap_or(1.0));
            below = rect_overlaps(reach.inflate(outset, outset), f.visible);
            if below {
                let bp = it.path.to_bezpath();
                self.draw_below(ctx, f, fx::Caster { it, bp: &bp, xf, page }, reach);
            }
        }
        // Gradient feather: the group's objects drawn together, then faded as one.
        let feather = it.effects.gradient_feather.on && f.opts.quality != DisplayQuality::Fast;
        // Isolate Blending / Knockout: the group's objects are their own layer (blend modes stop at
        // it), above the group's shadow and glow. A knockout group's objects clear what is behind
        // them there, so only their siblings, not the effect.
        let isolated = it.isolate || it.knockout;
        let own_layer = feather || isolated && (below || !layered);
        if own_layer {
            ctx.set_transform(Affine::IDENTITY);
            ctx.push_layer(None, None, None, None, None);
        }
        self.draw_children(ctx, f, it, xf, page);
        if feather {
            fx::gradient_feather_mask(ctx, f, it, xf);
        }
        if own_layer {
            ctx.pop_layer();
        }
        if layered {
            ctx.pop_layer();
        }
    }

    /// A group's objects in order; in a knockout group each object first clears its area of those
    /// behind it, so it composites with the group's backdrop rather than with its siblings.
    pub(crate) fn draw_children(&mut self, ctx: &mut RenderContext, f: &Frame, it: &Item, xf: Affine, page: ShownOn) {
        for c in it.shown_children() {
            // An object the render skips clears nothing.
            if it.knockout && !skipped(f, c) {
                ctx.set_transform(Affine::IDENTITY);
                ctx.push_layer(None, Some(BlendMode::new(Mix::Normal, Compose::DestOut)), None, None, None);
                ctx.set_transform(f.view * xf * c.xf);
                ctx.set_paint(peniko::Color::BLACK);
                ctx.fill_path(&c.path.to_bezpath());
                ctx.pop_layer();
            }
            self.draw_item(ctx, f, c, xf, page);
        }
    }

    fn draw_item_inner(&mut self, ctx: &mut RenderContext, f: &Frame, it: &Item, parent: Affine, page: ShownOn) {
        if skipped(f, it) {
            return;
        }
        let xf = parent * it.xf;
        // The stroke is drawn through `xf`, which stretches it, and the effects' growth is measured
        // with its largest stretch.
        let scale = fx::max_scale(xf).unwrap_or(1.0);
        let stroke = it.stroke.extent() * scale;
        let vb = xf.transform_rect_bbox(it.inner_bounds()).inflate(stroke + 2.0, stroke + 2.0);
        // A frame with items pasted into it draws like any other object (draw_body: fill, the items
        // clipped to the frame, stroke), so its effects apply to all of it.
        if !it.children().is_empty() && !it.has_nested_items() {
            self.draw_group(ctx, f, it, xf, page);
            return;
        }
        // Composed text stays inside its frame apart from glyph overhang (italics, swashes, big
        // initials), so text frames get a margin rather than being exempt from culling.
        let margin = fx::text_margin(it, vb);
        let effects = it.effects.any() && f.opts.quality != DisplayQuality::Fast && !self.bare;
        let fx_outset = if effects { fx::outset_scaled(it, scale) } else { 0.0 };
        if !rect_overlaps(vb.inflate(margin + fx_outset, margin + fx_outset), f.visible) {
            return;
        }
        // A group's silhouette passes draw its objects again: they count once.
        if !self.bare {
            self.stats.items += 1;
        }
        let bp = crate::stroke::stroked_path(it);
        let layered = it.opacity < 0.999 || it.blend != DcBlend::Normal;
        if layered {
            ctx.set_transform(Affine::IDENTITY);
            ctx.push_layer(None, Some(blend_mode(it.blend)), Some(it.opacity), None, None);
        }
        if effects {
            self.draw_item_fx(ctx, f, it, &bp, xf, page);
        } else if self.bare {
            // In a group's silhouette its objects paint as they show: feathered, without the rest.
            self.draw_faded(ctx, f, it, &bp, xf, page);
        } else {
            self.draw_body(ctx, f, it, &bp, xf, page);
        }
        if layered {
            ctx.pop_layer();
        }
    }

    /// The composed story for a frame (memoised for the current render: the cache lookup
    /// validates the whole thread each time).
    pub(crate) fn story(&mut self, f: &Frame, sid: StoryId, page: ShownOn) -> Arc<ComposedStory> {
        let key = (sid, page);
        if let Some(cs) = self.stories.get(&key) {
            return cs.clone();
        }
        let cs = f.cache.get_on(f.doc, sid, page);
        self.stories.insert(key, cs.clone());
        cs
    }

    /// Fill, content and stroke of a leaf item (no opacity, blend or effects).
    pub(crate) fn draw_body(&mut self, ctx: &mut RenderContext, f: &Frame, it: &Item, bp: &BezPath, xf: Affine, page: ShownOn) {
        draw_body_fill(ctx, f, it, bp, xf);
        // Content.
        match &it.content {
            Content::Graphic(g) => {
                let g = &if it.media.is_some() { it.drawn_graphic(&f.doc.assets).unwrap_or_else(|| g.clone()) } else { g.clone() };
                ctx.set_transform(f.view * xf);
                ctx.push_clip_layer(bp);
                let hidden = it.has_pdf_layer_override().then(|| it.pdf_hidden_layers.clone());
                let previous = HIDDEN_LAYERS.with(|h| h.replace(hidden));
                self.draw_graphic(ctx, f, g, xf);
                HIDDEN_LAYERS.with(|h| h.replace(previous));
                ctx.pop_layer();
            }
            // Items pasted into the frame, clipped by it.
            Content::Group { items } if it.has_nested_items() => {
                ctx.set_transform(f.view * xf);
                ctx.push_clip_layer(bp);
                for c in items {
                    self.draw_item(ctx, f, c, xf, page);
                }
                ctx.pop_layer();
            }
            Content::Text(tf) => {
                let cs = self.story(f, tf.story, page);
                if let Some(ft) = cs.frame(it.id) {
                    match &tf.options.path {
                        Some(pt) => self.draw_path_text(ctx, f, &cs, ft, xf, bp, pt),
                        None => self.draw_text(ctx, f, &cs, ft, xf * f.doc.text_local(it)),
                    }
                }
            }
            _ => {}
        }
        // Form fields (screen only; PDF viewers draw their own): a tint, a check mark.
        if let Some(ff) = &it.form_field
            && !f.opts.printing_only
        {
            let r = it.inner_bounds();
            ctx.set_transform(f.view * xf);
            ctx.set_paint(screen_color([80, 140, 255], 40));
            ctx.fill_rect(&r);
            ctx.set_paint(screen_color([60, 110, 220], 200));
            ctx.set_stroke(kurbo::Stroke::new(0.75));
            ctx.stroke_path(&r.to_path(0.1));
            if ff.kind == designcraft_doc::FieldKind::CheckBox && !ff.value.is_empty() && ff.value != "Off" {
                let (w, h) = (r.width(), r.height());
                let mut c = BezPath::new();
                c.move_to((r.x0 + w * 0.22, r.y0 + h * 0.48));
                c.line_to((r.x0 + w * 0.42, r.y0 + h * 0.72));
                c.line_to((r.x0 + w * 0.78, r.y0 + h * 0.24));
                ctx.set_paint(screen_color([0, 0, 0], 255));
                ctx.set_stroke(kurbo::Stroke::new((w.min(h) * 0.12).max(0.8)).with_caps(kurbo::Cap::Round).with_join(kurbo::Join::Round));
                ctx.stroke_path(&c);
            }
        }
        // Stroke.
        if !it.stroke.is_none() {
            let op = overprints(f, &it.stroke.swatch, it.stroke.tint, it.stroke.overprint);
            if op {
                ctx.set_transform(f.view * xf);
                ctx.push_layer(None, Some(BlendMode::new(Mix::Multiply, Compose::SrcOver)), None, None, None);
            }
            self.draw_stroke(ctx, f, it, bp, xf);
            if op {
                ctx.pop_layer();
            }
        }
    }
}
