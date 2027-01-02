use super::color::{HIDDEN_LAYERS, blend_mode, color_of, overprints, rect_overlaps, screen_color, set_fill_paint, spread_blends};
use super::stroke::image_want;
use super::types::{DisplayQuality, Frame, RenderOptions};
use super::{
    Affine, Arc, BezPath, BlendMode, Compose, ComposedStory, Content, DcBlend, Document, Item, Mix, RenderContext, Renderer, Shape, ShownOn,
    SpreadRef, StoryId, Vec2, blendspace, fx, grid, images, kurbo, peniko,
};
use designcraft_doc::Level;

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

/// What stands in for a graphic left out ([`Document::with_placeholder_graphics`]), as PDF export
/// draws it: the outline of `frame` and the diagonals of its box, which show inside the frame and
/// inside `clip` (with its even-odd rule), the graphic's clipping path. `xf` maps both to the
/// spread, where the lines have their weight.
pub(crate) fn draw_crossed_frame(ctx: &mut RenderContext, f: &Frame, xf: Affine, frame: &BezPath, clip: Option<(BezPath, bool)>) {
    let black = f.doc.resolve_color(designcraft_color::swatch::BLACK, 1.0).unwrap_or(designcraft_color::Color::BLACK);
    let outline = xf * frame.clone();
    ctx.set_transform(f.view);
    ctx.push_clip_layer(&outline);
    if let Some((region, even_odd)) = &clip {
        ctx.set_fill_rule(if *even_odd { peniko::Fill::EvenOdd } else { peniko::Fill::NonZero });
        ctx.push_clip_layer(&(xf * region.clone()));
        ctx.set_fill_rule(peniko::Fill::NonZero);
    }
    ctx.set_paint(color_of(&black, 1.0));
    ctx.set_stroke(kurbo::Stroke::new(designcraft_doc::PLACEHOLDER_WEIGHT));
    ctx.stroke_path(&(xf * designcraft_doc::crossbar(frame.bounding_box())));
    if clip.is_some() {
        ctx.pop_layer();
    }
    ctx.pop_layer();
    ctx.stroke_path(&outline);
}

/// Whether the render skips `it`: hidden itself, in the render options, or non-printing in a
/// printing render.
fn skipped(f: &Frame, it: &Item) -> bool {
    it.hidden || f.opts.hidden.contains(&it.id) || f.opts.printing_only && it.nonprinting
}

/// Each item spread `sr` draws at the top level, in drawing order (layers back to front; within
/// each layer parent items first), with its transform to the spread and where it shows.
fn each_top_item(doc: &Document, sr: SpreadRef, opts: &RenderOptions, mut visit: impl FnMut(&Item, Affine, ShownOn)) {
    let Some(sp) = doc.spread(sr) else { return };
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
                visit(s.item, Affine::translate((s.dx, 0.0)), shown_on(pi));
            }
        }
        for it in &sp.items {
            if it.layer == layer.id {
                visit(it, Affine::IDENTITY, ShownOn::Own);
            }
        }
    }
}

/// The placed images drawing spread `sr` in frame `f` takes from the image cache (see
/// [`images::warm`]), with the culling [`Renderer::draw_item`] applies. Images inside text (inline
/// and anchored objects) are left to the render.
pub(crate) fn wanted_images(f: &Frame, sr: SpreadRef, out: &mut Vec<images::Want>) {
    // Fast display draws grey boxes for images.
    if f.opts.quality == DisplayQuality::Fast {
        return;
    }
    each_top_item(f.doc, sr, f.opts, |it, parent, _| wanted_in(f, it, parent, 0, 0.0, out));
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
            if it.any_effects() && f.opts.quality != DisplayQuality::Fast { fx::outset_scaled(it, fx::max_scale(xf).unwrap_or(1.0)) } else { 0.0 };
        for c in it.shown_children() {
            wanted_in(f, c, xf, depth + 1, reach + own, out);
        }
        return;
    }
    // As draw_item_inner culls: the stroke and the effects' growth stretch with `xf`.
    let scale = fx::max_scale(xf).unwrap_or(1.0);
    let stroke = if f.opts.anchored_preview.is_some() { super::types::preview_stroke_extent(f.doc, it) } else { it.stroke.extent() } * scale;
    let vb = xf.transform_rect_bbox(it.inner_bounds()).inflate(stroke + 2.0, stroke + 2.0);
    let fx_outset = if it.any_effects() && f.opts.quality != DisplayQuality::Fast { fx::outset_scaled(it, scale) } else { 0.0 };
    let outset = fx_outset.max(reach);
    if !rect_overlaps(vb.inflate(outset, outset), f.visible) {
        return;
    }
    match &it.content {
        Content::Graphic(g) if f.doc.is_placeholder(g) => {}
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
    /// Groups have no outline of their own; their shown descendants paint through the accumulated
    /// transforms. A placed text frame can itself hold objects outside its geometry.
    fn preview_item_intersects(&mut self, f: &Frame, it: &Item, parent: Affine, visible: designcraft_geom::Rect, depth: usize) -> bool {
        if depth >= 64 || skipped(f, it) || self.drawing_items.contains(&it.id) {
            return false;
        }
        let xf = parent * it.xf;
        let outset = fx::outset_scaled(it, fx::max_scale(xf).unwrap_or(1.0));
        if it.is_group() {
            // Group shadows and glows reach beyond descendants, including nested groups.
            let visible = visible.inflate(outset, outset);
            return it.shown_children().any(|c| self.preview_item_intersects(f, c, xf, visible, depth + 1));
        }
        if rect_overlaps(super::types::preview_item_bounds(f.doc, it, parent), visible) {
            return true;
        }
        self.preview_text_intersects(f, it, xf, ShownOn::Own, visible.inflate(2.0 + outset, 2.0 + outset), depth + 1)
    }

    /// Check composed placements in the same coordinate spaces as text drawing, including cells
    /// and notes. Their actual clipping is still applied by the renderer.
    fn placed_objects_intersect(
        &mut self,
        f: &Frame,
        ft: &designcraft_compose::FrameText,
        xf: Affine,
        visible: designcraft_geom::Rect,
        depth: usize,
    ) -> bool {
        if depth >= 64 {
            return false;
        }
        ft.objects.iter().any(|o| self.preview_item_intersects(f, &o.object.item, xf * Affine::translate(o.origin.to_vec2()), visible, depth))
            || ft.notes.iter().any(|n| {
                n.text
                    .frames
                    .first()
                    .is_some_and(|ft| self.placed_objects_intersect(f, ft, xf * Affine::translate(n.origin.to_vec2()), visible, depth + 1))
            })
            || ft.tables.iter().flat_map(|t| &t.cells).any(|c| {
                c.graphic.is_none()
                    && c.text.frames.first().is_some_and(|ft| self.placed_objects_intersect(f, ft, xf * c.text_xf(), visible, depth + 1))
            })
    }

    fn preview_text_intersects(&mut self, f: &Frame, it: &Item, xf: Affine, page: ShownOn, visible: designcraft_geom::Rect, depth: usize) -> bool {
        let Content::Text(tf) = &it.content else { return false };
        if tf.options.path.is_some() || depth >= 64 {
            return false;
        }
        let cs = self.story(f, tf.story, page);
        let text_xf = xf * f.doc.text_local(it);
        cs.frame(it.id).is_some_and(|ft| self.placed_objects_intersect(f, ft, text_xf, visible, depth))
    }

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
        each_top_item(doc, sr, f.opts, |it, parent, page| self.draw_item(ctx, f, it, parent, page));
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
        // An object drawn inside a level's proxy (anchored in its text) is itself again.
        let proxy = self.proxy.take();
        self.draw_item_inner(ctx, f, it, parent, page);
        self.proxy = proxy;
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
        let stroke = if f.opts.anchored_preview.is_some() { super::types::preview_stroke_extent(f.doc, it) } else { it.stroke.extent() } * scale;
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
        // The levels' effects reach out too.
        let any_effects = it.any_effects() && f.opts.quality != DisplayQuality::Fast && !self.bare;
        let fx_outset = if any_effects { fx::outset_scaled(it, scale) } else { 0.0 };
        if !rect_overlaps(vb.inflate(margin + fx_outset, margin + fx_outset), f.visible) && !self.preview_host_intersects(f, it, xf, page, fx_outset)
        {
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

    /// A preview replaces an opaque canvas patch. Keep other text hosts whose placed objects
    /// reach into that patch, even when the host frame itself is outside it.
    fn preview_host_intersects(&mut self, f: &Frame, it: &Item, xf: Affine, page: ShownOn, fx_outset: f64) -> bool {
        let Some((host, _)) = &f.opts.anchored_preview else { return false };
        if *host == it.id {
            return true;
        }
        let visible = f.visible.inflate(2.0 + fx_outset, 2.0 + fx_outset);
        self.preview_text_intersects(f, it, xf, page, visible, self.drawing_items.len())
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

    /// Fill, content and stroke of a leaf item, without the object level's opacity, blend or
    /// effects. Each part is drawn at its level ([`Renderer::draw_level`]).
    pub(crate) fn draw_body(&mut self, ctx: &mut RenderContext, f: &Frame, it: &Item, bp: &BezPath, xf: Affine, page: ShownOn) {
        let body = Body { it, bp, xf, page };
        // With no fill there is nothing for the Fill level's effects to apply to; they stay stored.
        if !it.fill.is_none() {
            self.draw_level(ctx, f, body, Level::Fill, |_, ctx| draw_body_fill(ctx, f, it, bp, xf));
        }
        if let Content::Graphic(g) = &it.content
            && f.doc.is_placeholder(g)
        {
            draw_crossed_frame(ctx, f, xf, bp, g.clip_region());
            return;
        }
        // Content.
        match &it.content {
            Content::Graphic(g) => {
                let g = &if it.media.is_some() { it.drawn_graphic(&f.doc.assets).unwrap_or_else(|| g.clone()) } else { g.clone() };
                ctx.set_transform(f.view * xf);
                ctx.push_clip_layer(bp);
                // The graphic level, its shadow included, stays inside the frame.
                self.draw_level(ctx, f, body, Level::Graphic, |me, ctx| {
                    let hidden = it.has_pdf_layer_override().then(|| it.pdf_hidden_layers.clone());
                    let previous = HIDDEN_LAYERS.with(|h| h.replace(hidden));
                    me.draw_graphic(ctx, f, g, xf);
                    HIDDEN_LAYERS.with(|h| h.replace(previous));
                });
                ctx.pop_layer();
            }
            // Items pasted into the frame, clipped by it.
            Content::Group { items } if it.has_nested_items() => {
                ctx.set_transform(f.view * xf);
                ctx.push_clip_layer(bp);
                // A frame that casts counts its pasted items' own silhouette passes one level deeper.
                let casts = !self.bare && counts_as_caster(f, it);
                self.casting_depth = self.casting_depth.saturating_add(u32::from(casts));
                for c in items {
                    self.draw_item(ctx, f, c, xf, page);
                }
                self.casting_depth = self.casting_depth.saturating_sub(u32::from(casts));
                ctx.pop_layer();
            }
            // The Text level takes in all the frame's text draws: glyphs, decorations, anchored objects.
            Content::Text(tf) => {
                let cs = self.story(f, tf.story, page);
                if let Some(ft) = cs.frame(it.id) {
                    // The objects anchored in the text (also in its tables and footnotes) are drawn
                    // inside this frame's silhouette passes like items pasted into a frame.
                    // A Text level's proxy with inner effects draws all of this again for each of them
                    // (`draw_coverage`): one more level.
                    let proxy_redraws = self.proxy == Some(Level::Text) && fx::redraws_body(f.doc, it);
                    let casts = u32::from(!self.bare && counts_as_caster(f, it)) + u32::from(!self.bare && proxy_redraws && counts_as_drawn(f));
                    self.casting_depth = self.casting_depth.saturating_add(casts);
                    self.draw_level(ctx, f, body, Level::Text, |me, ctx| match &tf.options.path {
                        Some(pt) => me.draw_path_text(ctx, f, &cs, ft, xf, bp, pt),
                        None => me.draw_text(ctx, f, &cs, ft, xf * f.doc.text_local(it)),
                    });
                    self.casting_depth = self.casting_depth.saturating_sub(casts);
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
        // Stroke, its gap colour and arrowheads.
        if !it.stroke.is_none() {
            self.draw_level(ctx, f, body, Level::Stroke, |me, ctx| {
                let op = overprints(f, &it.stroke.swatch, it.stroke.tint, it.stroke.overprint);
                if op {
                    ctx.set_transform(f.view * xf);
                    ctx.push_layer(None, Some(BlendMode::new(Mix::Multiply, Compose::SrcOver)), None, None, None);
                }
                me.draw_stroke(ctx, f, it, bp, xf);
                if op {
                    ctx.pop_layer();
                }
            });
        }
    }

    /// One part of `it`'s body (`part` draws it) at its `level`. A default level draws it as it
    /// is, with no layer. Otherwise it is a layer with the level's opacity and blend; a level with
    /// effects is drawn through the object's effect code on the level's proxy ([`fx::level_proxy`]),
    /// whose inner effects follow what it paints. In a group's silhouette, only the level's feathers
    /// apply, as for the object level.
    fn draw_level(&mut self, ctx: &mut RenderContext, f: &Frame, body: Body<'_>, level: Level, part: impl FnOnce(&mut Self, &mut RenderContext)) {
        let Body { it, bp, xf, page } = body;
        let Some(t) = fx::level_of(it, level).filter(|t| !t.is_default()) else {
            part(self, ctx);
            return;
        };
        let layered = t.opacity < 0.999 || t.blend != DcBlend::Normal;
        if layered {
            ctx.set_transform(Affine::IDENTITY);
            ctx.push_layer(None, Some(blend_mode(t.blend)), Some(t.opacity), None, None);
        }
        let proxy = (t.effects.any() && f.opts.quality != DisplayQuality::Fast).then(|| fx::level_proxy(it, level)).flatten();
        match proxy {
            Some(p) => {
                let was = self.proxy.replace(level);
                if self.bare {
                    self.draw_faded(ctx, f, &p, bp, xf, page);
                } else {
                    self.draw_item_fx(ctx, f, &p, bp, xf, page);
                }
                self.proxy = was;
            }
            None => part(self, ctx),
        }
        if layered {
            ctx.pop_layer();
        }
    }
}

/// Whether `it` raises the nesting depth of the silhouette passes ([`fx::MAX_NESTED_SILHOUETTE_DEPTH`])
/// for what is drawn inside it. The Fast display draws no shadows or glows, and neither does a
/// silhouette drawn bare (callers skip it then), so there is nothing to count.
fn counts_as_caster(f: &Frame, it: &Item) -> bool {
    counts_as_drawn(f) && fx::casts(f.doc, it)
}

/// Whether effects are drawn at all: not in the Fast display.
fn counts_as_drawn(f: &Frame) -> bool {
    f.opts.quality != DisplayQuality::Fast
}

/// The leaf item [`Renderer::draw_level`] draws a part of: the item, its outline, the transform
/// from its frame space and the page it is shown on.
#[derive(Clone, Copy)]
struct Body<'a> {
    it: &'a Item,
    bp: &'a BezPath,
    xf: Affine,
    page: ShownOn,
}
