use super::color::{PLATE, RICH_BLACK, blend_space_view, rect_overlaps};
use super::decode::now;
use super::draw::wanted_images;
use super::types::{Frame, FrameStats, MAX_PAGE_PIXELS, MAX_SIDE, Placed, RenderOptions, Rendered, default_threads};
use super::{
    Affine, Cache, Document, HashMap, PageSide, Rect, RenderContext, Renderer, Resources, SpreadRef, Vec2, blendspace, images, kurbo, peniko, text,
    vello_cpu,
};

impl Renderer {
    pub fn new() -> Self {
        Self {
            ctx: None,
            resources: Resources::new(),
            glyphs: text::GlyphCache::default(),
            stories: HashMap::new(),
            drawing_items: Vec::new(),
            cmyk_view: None,
            cmyk_ran: false,
            images_pending: false,
            kept: Default::default(),
            bare: false,
            #[cfg(test)]
            cmyk_passes: 0,
            #[cfg(test)]
            cmyk_pass_pixels: 0,
            #[cfg(test)]
            cmyk_pass_items: 0,
            #[cfg(test)]
            cmyk_convert_bands: 0,
            threads: default_threads(),
            stats: FrameStats::default(),
        }
    }

    /// Drop cached glyph paths, effect images and the CMYK viewport (rebuilt on demand).
    pub fn clear_caches(&mut self) {
        self.cmyk_view = None;
        self.glyphs.clear();
        self.stories.clear();
        self.kept.clear();
    }

    /// Whether the last render drew an image still decoding in the background in its place
    /// ([`RenderOptions::defer_images`]): render again when [`images::generation`] advances.
    pub fn images_pending(&self) -> bool {
        self.images_pending
    }

    /// Number of text frames whose glyph paths are cached.
    pub fn cached_frames(&self) -> usize {
        self.glyphs.len()
    }

    /// Render the given spreads into a `width`×`height` image with `view` (canvas → pixels).
    pub fn render(&mut self, doc: &Document, cache: &Cache, spreads: &[Placed], size: (u32, u32), view: Affine, opts: &RenderOptions) -> Rendered {
        self.render_with(doc, cache, spreads, RenderView { size, view, cull_spreads: true }, opts)
    }

    fn render_with(&mut self, doc: &Document, cache: &Cache, spreads: &[Placed], target: RenderView, opts: &RenderOptions) -> Rendered {
        let start = now();
        let (width, height) = target.size;
        let view = target.view;
        // Capture before drawing: publication during a render must not tag earlier fallback
        // pixels as catalog-complete when the viewport is inserted below.
        let inputs = blendspace::ViewInputs { threads: self.threads, font_cataloged: designcraft_fonts::FontDb::global().system_fonts_cataloged() };
        RICH_BLACK.with(|r| r.set(opts.rich_black));
        PLATE.with(|p| p.set(opts.plate));
        self.kept.begin(doc);
        // A render that panicked inside a group's silhouette pass left this set.
        self.bare = false;
        // A kept view had every image drawn.
        self.images_pending = false;
        if target.cull_spreads
            && let Some(hit) = self.cmyk_view.as_ref().filter(|entry| entry.matches(doc, spreads, width, height, view, opts, inputs))
        {
            let image = hit.image();
            self.stats = hit.stats();
            self.stats.micros = now().saturating_sub(start);
            return image;
        }
        // Release the old snapshot before rendering an edited document or resized viewport.
        self.cmyk_view = None;
        self.cmyk_ran = false;
        images::take_deferred();
        let image = self.render_uncached(doc, cache, spreads, target, opts);
        // Kept only when the ink passes ran: other views render at their usual cost anyway. Not
        // with images still decoding: the next render must show them.
        let deferred = images::take_deferred();
        self.images_pending = deferred;
        if target.cull_spreads && self.cmyk_ran && !deferred && image.pixels.len() <= blendspace::CachedView::MAX_BYTES {
            self.cmyk_view = Some(blendspace::CachedView::new(doc, spreads, view, opts, &image, self.stats, inputs));
        }
        self.stats.micros = now().saturating_sub(start);
        image
    }

    fn render_uncached(&mut self, doc: &Document, cache: &Cache, spreads: &[Placed], target: RenderView, opts: &RenderOptions) -> Rendered {
        let start = now();
        let RenderView { size: (width, height), view, cull_spreads } = target;
        let w = width.clamp(1, MAX_SIDE) as u16;
        let h = height.clamp(1, MAX_SIDE) as u16;
        let mut ctx = match self.ctx.take() {
            Some(mut c) if c.width() == w && c.height() == h && c.render_settings().num_threads == self.threads => {
                c.reset();
                c
            }
            _ => RenderContext::new_with(w, h, vello_cpu::RenderSettings { num_threads: self.threads, ..Default::default() }),
        };
        let mt = ctx.render_settings().num_threads > 0;
        RICH_BLACK.with(|r| r.set(opts.rich_black));
        PLATE.with(|p| p.set(opts.plate));
        self.stats = FrameStats::default();
        self.stories.clear();
        self.glyphs.tick();
        if let Some(bg) = opts.background {
            ctx.set_transform(Affine::IDENTITY);
            ctx.set_paint(peniko::Color::from_rgba8(bg[0], bg[1], bg[2], bg[3]));
            ctx.fill_rect(&kurbo::Rect::new(0.0, 0.0, w as f64, h as f64));
        }
        let px = 1.0 / view.determinant().abs().sqrt().max(1e-12);
        let canvas_visible = view.inverse().transform_rect_bbox(Rect::new(0.0, 0.0, w as f64, h as f64));
        // Canvas bounds of each placed spread: a spread's items are clipped halfway to its neighbours.
        let placed_bounds: Vec<Option<Rect>> =
            spreads.iter().map(|pl| doc.spread(pl.spread).map(|sp| pl.xf.transform_rect_bbox(sp.bounds()))).collect();
        let frames: Vec<(Frame, SpreadRef, Option<Rect>)> = spreads
            .iter()
            .enumerate()
            .filter_map(|(i, pl)| {
                let sp = doc.spread(pl.spread)?;
                let visible = pl.xf.inverse().transform_rect_bbox(canvas_visible);
                // Cull spreads far outside the viewport (pasteboard items may extend; allow a margin).
                // Explicit export rectangles disable this cull so distant pasteboard items still render.
                (!cull_spreads || rect_overlaps(sp.bounds().inflate(2000.0, 2000.0), visible)).then_some((
                    Frame { doc, cache, view: view * pl.xf, visible, px, opts, mt },
                    pl.spread,
                    spread_band(&placed_bounds, i, canvas_visible),
                ))
            })
            .collect();
        // Decode the images in view that aren't cached yet together, before drawing them. The
        // canvas doesn't wait: it decodes them in the background ([`images::mip_now`]).
        if images::can_warm() && !opts.defer_images {
            let mut wanted = Vec::new();
            for (f, sr, _) in &frames {
                wanted_images(f, *sr, &mut wanted);
            }
            images::warm(wanted);
        }
        for (f, sr, band) in &frames {
            // Spreads are drawn top to bottom: without a clip, an item reaching above its page
            // would paint over the spread above, already drawn (#2406).
            if let Some(band) = band {
                ctx.set_transform(view);
                ctx.push_clip_layer(&kurbo::Shape::to_path(band, 0.1));
            }
            self.draw_spread(&mut ctx, f, *sr);
            if band.is_some() {
                ctx.pop_layer();
            }
        }
        ctx.flush();
        // Render straight into the returned buffer (no extra copy of the frame).
        let mut pixels = vec![0u8; w as usize * h as usize * 4];
        if let Some(pm) = vello_cpu::PixmapMut::new(w, h, &mut pixels) {
            ctx.render(pm, &mut self.resources);
        }
        if opts.blend_space_view && doc.settings.blend_space == designcraft_doc::BlendSpace::Cmyk && opts.plate.is_none() {
            let mut img = Rendered { width: w as u32, height: h as u32, pixels };
            for pl in spreads {
                let Some(sp) = doc.spread(pl.spread) else { continue };
                if blendspace::uses_rgb_proof(doc, pl.spread, opts) {
                    let r = (view * pl.xf).transform_rect_bbox(sp.bounds());
                    blend_space_view(&mut img, r);
                }
            }
            pixels = img.pixels;
        }
        self.ctx = Some(ctx);
        self.stories.clear();
        self.stats.micros = now().saturating_sub(start);
        Rendered { width: w as u32, height: h as u32, pixels }
    }

    /// Render one document page (absolute index) at `scale` px/pt, optionally including bleed, on
    /// a white canvas.
    pub fn render_page(&mut self, doc: &Document, cache: &Cache, abs: usize, scale: f64, bleed: bool, opts: &RenderOptions) -> Option<Rendered> {
        self.render_page_on(doc, cache, abs, scale, bleed, &RenderOptions { background: Some([255, 255, 255, 255]), ..opts.clone() })
    }

    /// Bounds (spread ref and spread-space rect, in points) of document page `abs`, optionally
    /// including document bleed.
    pub fn page_export_rect(doc: &Document, abs: usize, bleed: bool) -> Option<(SpreadRef, Rect)> {
        let (si, pi) = doc.page_loc(abs)?;
        let page = &doc.spreads[si].pages[pi];
        let mut r = page.bounds();
        if bleed {
            let b = doc.settings.bleed;
            let (l, rr) = if page.side == PageSide::Left { (b[3], b[2]) } else { (b[2], b[3]) };
            r = Rect::new(r.x0 - l, r.y0 - b[0], r.x1 + rr, r.y1 + b[1]);
        }
        Some((SpreadRef::Doc(si), r))
    }

    /// Bounds (spread ref and spread-space rect, in points) of document spread `si`, optionally
    /// including document bleed around the whole spread.
    pub fn spread_export_rect(doc: &Document, si: usize, bleed: bool) -> Option<(SpreadRef, Rect)> {
        let sp = doc.spreads.get(si)?;
        let (left, right) = sp.outer_page_indices()?;
        let mut r = sp.bounds();
        if bleed {
            let b = doc.settings.bleed;
            // The outside edge of each end page gets its outside bleed, as a single page does.
            let left_bleed = if sp.pages[left].side == PageSide::Left { b[3] } else { b[2] };
            let right_bleed = if sp.pages[right].side == PageSide::Left { b[2] } else { b[3] };
            r = Rect::new(r.x0 - left_bleed, r.y0 - b[0], r.x1 + right_bleed, r.y1 + b[1]);
        }
        Some((SpreadRef::Doc(si), r))
    }

    /// [`Self::render_page`] on the canvas `opts.background` says. `None` leaves the page
    /// transparent wherever nothing is drawn, which is what a PNG export with a transparent
    /// background needs (#1581); the paper fill is the caller's to turn off through
    /// [`RenderOptions::paper`], since paper is artwork and the canvas is not.
    pub fn render_page_on(&mut self, doc: &Document, cache: &Cache, abs: usize, scale: f64, bleed: bool, opts: &RenderOptions) -> Option<Rendered> {
        let (sr, r) = Self::page_export_rect(doc, abs, bleed)?;
        self.render_spread_rect_on(doc, cache, sr, r, scale, opts)
    }

    /// Render one document spread (0-based spread index) at `scale` px/pt on a white canvas: both
    /// pages of a facing spread side by side, optionally with the document bleed around the whole
    /// spread. `None` for a spread without pages or one too large to render.
    pub fn render_spread(&mut self, doc: &Document, cache: &Cache, si: usize, scale: f64, bleed: bool, opts: &RenderOptions) -> Option<Rendered> {
        self.render_spread_on(doc, cache, si, scale, bleed, &RenderOptions { background: Some([255, 255, 255, 255]), ..opts.clone() })
    }

    /// [`Self::render_spread`] on the canvas `opts.background` says, as [`Self::render_page_on`].
    pub fn render_spread_on(&mut self, doc: &Document, cache: &Cache, si: usize, scale: f64, bleed: bool, opts: &RenderOptions) -> Option<Rendered> {
        let (sr, r) = Self::spread_export_rect(doc, si, bleed)?;
        self.render_spread_rect_on(doc, cache, sr, r, scale, opts)
    }

    /// Spread `sr` as seen through `r` (spread coordinates, in points), at `scale` px/pt rounded to
    /// whole pixels. `None` when `r` is empty/non-finite, `sr` does not exist, or the raster is too
    /// large to render.
    pub fn render_spread_rect_on(
        &mut self,
        doc: &Document,
        cache: &Cache,
        sr: SpreadRef,
        r: Rect,
        scale: f64,
        opts: &RenderOptions,
    ) -> Option<Rendered> {
        if !scale.is_finite() || scale <= 0.0 || !r.x0.is_finite() || !r.y0.is_finite() || !r.x1.is_finite() || !r.y1.is_finite() {
            return None;
        }
        let wf = (r.width() * scale).round().max(1.0);
        let hf = (r.height() * scale).round().max(1.0);
        if !wf.is_finite() || !hf.is_finite() || wf > MAX_SIDE as f64 || hf > MAX_SIDE as f64 {
            log::warn!("spread {sr:?} at {scale} px/pt would be {wf}×{hf} pixels: too large to render");
            return None;
        }
        self.render_spread_rect_size(doc, cache, sr, r, (wf as u32, hf as u32), opts)
    }

    /// Spread `sr` as seen through `r` (spread coordinates, in points), scaled to exact pixel
    /// dimensions `size = (w, h)`. `None` when `r` is empty/non-finite, `sr` does not exist, or
    /// `size` is zero or exceeds the renderer's pixel limits.
    pub fn render_spread_rect_size(
        &mut self,
        doc: &Document,
        cache: &Cache,
        sr: SpreadRef,
        r: Rect,
        size: (u32, u32),
        opts: &RenderOptions,
    ) -> Option<Rendered> {
        let (w, h) = size;
        if doc.spread(sr).is_none()
            || !r.x0.is_finite()
            || !r.y0.is_finite()
            || !r.x1.is_finite()
            || !r.y1.is_finite()
            || r.width() <= 0.0
            || r.height() <= 0.0
        {
            return None;
        }
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PAGE_PIXELS {
            log::warn!("spread {sr:?} at {w}×{h} pixels: invalid or too large to render");
            return None;
        }
        // Snap X/Y scale independently so the rectangle lands on integer pixel edges.
        // Using `scale` alone after `(width*scale).round()` leaves a sub-pixel gap or overhang;
        // AA then blends the last row/column into the transparent void (a light fringe on export).
        let sx = w as f64 / r.width().max(1e-12);
        let sy = h as f64 / r.height().max(1e-12);
        let view = Affine::scale_non_uniform(sx, sy) * Affine::translate(-r.origin().to_vec2());
        Some(self.render_with(
            doc,
            cache,
            &[Placed { spread: sr, xf: Affine::translate(Vec2::ZERO) }],
            RenderView { size: (w, h), view, cull_spreads: false },
            opts,
        ))
    }
}

/// Target size, transform, and spread-culling policy for one render pass.
#[derive(Clone, Copy)]
struct RenderView {
    size: (u32, u32),
    view: Affine,
    cull_spreads: bool,
}

/// The canvas band spread `i` may paint in: up to halfway to the spreads stacked above and below
/// it (the same boundary the canvas uses to pick a spread), across the visible canvas. `None` when
/// no other spread is stacked above or below.
fn spread_band(bounds: &[Option<Rect>], i: usize, visible: Rect) -> Option<Rect> {
    let own = (*bounds.get(i)?)?;
    let (mut top, mut bottom) = (f64::NEG_INFINITY, f64::INFINITY);
    for (j, other) in bounds.iter().enumerate() {
        let Some(o) = *other else { continue };
        if j == i {
            continue;
        }
        if o.y1 <= own.y0 {
            top = top.max((o.y1 + own.y0) * 0.5);
        } else if o.y0 >= own.y1 {
            bottom = bottom.min((own.y1 + o.y0) * 0.5);
        }
    }
    if top == f64::NEG_INFINITY && bottom == f64::INFINITY {
        return None;
    }
    let area = visible.inflate(1.0, 1.0);
    let y0 = top.max(area.y0);
    Some(Rect::new(area.x0, y0, area.x1, bottom.min(area.y1).max(y0)))
}
