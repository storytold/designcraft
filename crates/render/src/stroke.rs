use super::color::{
    HIDDEN_LAYERS, PLATE, color_of, effect_reach, image_effect_reach, overprints, plate_part, plate_pixmap, screen_color, set_fill_paint,
};
use super::pdf_raster::{is_pdf, shown_box_now};
use super::prepare::Prepared;
use super::types::{DisplayQuality, Frame};
use super::{
    Affine, BezPath, BlendMode, Compose, Item, Mix, Rect, RenderContext, Renderer, Shape, StrokeAlign, StrokeType, colorize, images, kurbo,
    pdf_layers, peniko, vello_cpu,
};

/// What a placed graphic takes from the image cache.
pub(crate) enum Source {
    /// The pixels of these bytes.
    Want(images::Want),
    /// The bytes to draw aren't known yet: a PDF layer variant is being made, or the crop of a
    /// placed PDF measured, in the background. What is cached under `cached` (an earlier copy of
    /// the variant) is drawn meanwhile, else a light box.
    Waiting { cached: Option<designcraft_doc::SourceKey>, page: u32, width_pt: f64, on_screen: f64 },
}

/// What drawing placed graphic `g` takes from the image cache, the page rectangle it covers in
/// graphic space and that page's height (points). `None` for video and sound, Fast display and a
/// PDF whose hidden layers can't be applied (none of these draw image pixels). A frame that
/// doesn't wait for images reads no file and rewrites none here.
pub(crate) fn image_want(f: &Frame, asset: &designcraft_doc::Asset, g: &designcraft_doc::Graphic, xf: Affine) -> Option<(Source, Rect, f64)> {
    if designcraft_doc::media_kind(&asset.mime).is_some() || f.opts.quality == DisplayQuality::Fast {
        return None;
    }
    let wait = !f.opts.defer_images;
    // Pick a mip level close to the on-screen size (Typical: a 72 ppi proxy).
    let on_screen = (f.view * xf * g.xf).determinant().abs().sqrt();
    let on_screen = if f.opts.quality == DisplayQuality::Typical { on_screen.min(1.0) } else { on_screen };
    // A placed PDF cropped to a box: the whole page, placed so that the box spans graphic space.
    let shown = match shown_box_now(asset, wait) {
        Prepared::Ready(b) => b,
        Prepared::Failed => None,
        Prepared::Pending => {
            let waiting = Source::Waiting { cached: None, page: asset.page, width_pt: g.size.0, on_screen };
            return Some((waiting, Rect::new(0.0, 0.0, g.size.0, g.size.1), g.size.1));
        }
    };
    let [l, t, r, b] = shown.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (page_w, page_h) = (g.size.0 / (r - l), g.size.1 / (b - t));
    let page = Rect::new(-l * page_w, -t * page_h, (1.0 - l) * page_w, (1.0 - t) * page_h);
    let hidden = HIDDEN_LAYERS.with(|h| h.borrow().clone());
    // Linked bytes not in memory aren't loaded to ask: their type says.
    let pdf = asset.data.resident().map_or(asset.mime == "application/pdf", |b| is_pdf(&b));
    let want = |bytes| Source::Want(images::Want { bytes, page: asset.page, width_pt: page_w, on_screen });
    let source = match hidden.as_deref().filter(|_| pdf) {
        // An explicit choice (including all-on) that cannot be rewritten fails closed:
        // stale persisted/relinked choices must not reveal hidden source content.
        Some(hidden) => {
            let covered = |id| images::cached(id, asset.page, page_w, on_screen).is_some_and(|(_, exact)| exact);
            match pdf_layers::layered(&asset.data, hidden, wait, covered) {
                pdf_layers::Layered::Ready(v) => want(v),
                pdf_layers::Layered::Making(cached) => Source::Waiting { cached, page: asset.page, width_pt: page_w, on_screen },
                pdf_layers::Layered::Failed => return None,
            }
        }
        // A proxy with the pixels this size needs stands in for the original, which isn't
        // decoded. Not under a fill: the proxy is in colour, so it would lose the swatch a
        // greyscale or 1-bit image is coloured with.
        None => match asset.proxy.as_ref().filter(|p| f.opts.proxies && g.fill.is_none() && f64::from(p.pixels.0) >= page_w * on_screen) {
            Some(p) => Source::Want(images::Want { bytes: p.data.clone(), page: 0, width_pt: page_w, on_screen }),
            None => want(asset.data.clone()),
        },
    };
    Some((source, page, page_h))
}

/// What a placed graphic draws.
enum Drawn<'a> {
    /// Pixels decoded from these bytes (the graphic's, or its proxy's), and whether those bytes
    /// are a 1-bit (bitmap mode) raster.
    Pixels(std::sync::Arc<vello_cpu::Pixmap>, &'a designcraft_doc::AssetData, bool),
    /// Nothing decoded yet: a light box where it goes.
    Loading,
    Nothing,
}

/// The pixels to draw for `want`: its own, else (still loading or decoding, or its linked file
/// can't be had) those of `proxy`, the asset's preview, which spans the same page.
fn pixels<'a>(f: &Frame, want: &'a images::Want, proxy: Option<&'a designcraft_doc::AssetData>) -> Drawn<'a> {
    let (width_pt, on_screen) = (want.width_pt, want.on_screen);
    if !f.opts.defer_images {
        if let Some((pm, bitmap)) = images::mip_with_bitmap(&want.bytes, want.page, width_pt, on_screen) {
            return Drawn::Pixels(pm, &want.bytes, bitmap);
        }
        return proxy
            .and_then(|p| {
                let (pm, bitmap) = images::mip_with_bitmap(p, 0, width_pt, on_screen)?;
                Some(Drawn::Pixels(pm, p, bitmap))
            })
            .unwrap_or(Drawn::Nothing);
    }
    let loading = match images::mip_now_entry(&want.bytes, want.page, width_pt, on_screen) {
        images::MipEntry::Ready(pm, bitmap) | images::MipEntry::Pending(Some((pm, bitmap))) => return Drawn::Pixels(pm, &want.bytes, bitmap),
        images::MipEntry::Pending(None) => true,
        images::MipEntry::Failed => false,
    };
    match proxy.map(|p| (p, images::mip_now_entry(p, 0, width_pt, on_screen))) {
        Some((p, images::MipEntry::Ready(pm, bitmap) | images::MipEntry::Pending(Some((pm, bitmap))))) => Drawn::Pixels(pm, p, bitmap),
        Some((_, images::MipEntry::Pending(None))) => Drawn::Loading,
        _ if loading => Drawn::Loading,
        _ => Drawn::Nothing,
    }
}

/// Straight RGBA pixel of placed graphic `g` (in `it`, with spread transform `xf`) at
/// graphic-space point `gp`, using the same page box (`pdf_crop`), PDF layer visibility
/// (`it.pdf_hidden_layers`), mip level (`scale` pixels per spread point) and proxy fallback as
/// drawing. `None` outside the graphic or page, on a transparent pixel, or when no pixels decode.
pub fn sample_graphic_pixel(
    doc: &designcraft_doc::Document,
    it: &Item,
    g: &designcraft_doc::Graphic,
    xf: Affine,
    gp: designcraft_geom::Point,
    scale: f64,
) -> Option<[u8; 4]> {
    let (w, h) = g.size;
    // Written so that NaN (a degenerate transform) is outside too.
    if !(w > 0.0 && h > 0.0 && gp.x >= 0.0 && gp.y >= 0.0 && gp.x < w && gp.y < h) {
        return None;
    }
    let asset = doc.assets.get(&g.asset).filter(|a| a.is_graphic())?;
    let on_screen = (Affine::scale(scale) * xf * g.xf).determinant().abs().sqrt();
    if !(on_screen.is_finite() && on_screen > 0.0) {
        return None;
    }
    let [l, t, r, b] = super::pdf_raster::shown_box(asset).unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (page_w, page_h) = (w / (r - l), h / (b - t));
    let page = Rect::new(-l * page_w, -t * page_h, (1.0 - l) * page_w, (1.0 - t) * page_h);
    if !(page_w.is_finite()
        && page_h.is_finite()
        && page_w > 0.0
        && page_h > 0.0
        && gp.x >= page.x0
        && gp.y >= page.y0
        && gp.x < page.x1
        && gp.y < page.y1)
    {
        return None;
    }
    let pdf = asset.data.resident().map_or(asset.mime == "application/pdf", |bytes| is_pdf(&bytes));
    let (bytes, page_idx, proxy) = if pdf && it.has_pdf_layer_override() {
        match pdf_layers::layered(&asset.data, &it.pdf_hidden_layers, true, |_| false) {
            pdf_layers::Layered::Ready(v) => (v, asset.page, None),
            _ => return None,
        }
    } else {
        (asset.data.clone(), asset.page, asset.proxy.as_ref().map(|p| &p.data))
    };
    let pm = images::mip(&bytes, page_idx, page_w, on_screen).or_else(|| proxy.and_then(|p| images::mip(p, 0, page_w, on_screen)))?;
    let (pw, ph) = (u32::from(pm.width()), u32::from(pm.height()));
    let px = (((gp.x - page.x0) / page_w * f64::from(pw)) as u32).min(pw.checked_sub(1)?);
    let py = (((gp.y - page.y0) / page_h * f64::from(ph)) as u32).min(ph.checked_sub(1)?);
    let idx = (py as usize).checked_mul(pw as usize)?.checked_add(px as usize)?;
    let p = *pm.data().get(idx)?;
    if p.a == 0 {
        return None;
    }
    let unpremul = |c: u8| {
        if p.a == 255 { c } else { ((u32::from(c) * 255 + u32::from(p.a) / 2) / u32::from(p.a)).min(255) as u8 }
    };
    Some([unpremul(p.r), unpremul(p.g), unpremul(p.b), p.a])
}

/// `stroke` as round dots `weight` wide, one every `2 × weight`. Kurbo's stroker drops
/// zero-length dashes, so each dot is a dash a hair long, centred where the zero-length dash
/// would be (so the path's ends get dots too).
pub fn dotted(stroke: kurbo::Stroke, weight: f64) -> kurbo::Stroke {
    let dot = weight * 1e-3;
    stroke.with_dashes(dot / 2.0, [dot, weight * 2.0 - dot]).with_caps(kurbo::Cap::Round)
}

/// The kurbo geometry of `st`'s stroke: its caps, join and miter limit, and the dash pattern its type gives (round dots
/// for `Dotted`, `length` bounding where a pattern can be expanded).
pub fn stroke_geometry(st: &designcraft_doc::Stroke, kind: &designcraft_doc::StrokeType, length: f64) -> kurbo::Stroke {
    use designcraft_doc::{Cap, Join, StrokeType};
    let stroke = kurbo::Stroke::new(st.weight)
        .with_caps(match st.cap {
            Cap::Butt => kurbo::Cap::Butt,
            Cap::Round => kurbo::Cap::Round,
            Cap::Projecting => kurbo::Cap::Square,
        })
        .with_join(match st.join {
            Join::Miter => kurbo::Join::Miter,
            Join::Round => kurbo::Join::Round,
            Join::Bevel => kurbo::Join::Bevel,
        })
        .with_miter_limit(st.miter_limit);
    match kind {
        StrokeType::Dashed { .. } => match kind.dashes(st.weight).filter(|p| StrokeType::expandable_dashes(p, length)) {
            Some(p) => stroke.with_dashes(0.0, p),
            None => stroke,
        },
        StrokeType::Dotted if StrokeType::expandable_dashes(&[0.0, st.weight * 2.0], length) => dotted(stroke, st.weight),
        _ => stroke,
    }
}

/// Whether the renderer paints a stroke's undashed gap band: a stroke type with a gap whose colour resolves, on a path it
/// does not cut to one side of the outline.
pub fn gap_band_painted(kind: &designcraft_doc::StrokeType, gap: bool, closed: bool, align: designcraft_doc::StrokeAlign) -> bool {
    use designcraft_doc::{StrokeAlign, StrokeType};
    gap && !matches!(kind, StrokeType::Solid) && !matches!(align, StrokeAlign::Inside | StrokeAlign::Outside if closed)
}

/// One region of a stroke's painted band, filled by the nonzero rule, kept to the inside (`Some(true)`) or outside
/// (`Some(false)`) of the path, or everywhere (`None`).
#[derive(Clone, Debug)]
pub struct StrokeBand {
    pub region: BezPath,
    pub side: Option<bool>,
}

/// The path the renderer strokes for `it`: its corner options applied, else the path itself.
pub fn stroked_path(it: &designcraft_doc::Item) -> BezPath {
    if it.corners.is_none() { it.path.to_bezpath() } else { designcraft_geom::corners::apply(&it.path, &it.corners) }
}

/// The regions `it`'s stroke paints: its corners applied, its path shortened under any arrowheads, the heads
/// themselves, and the band its type, gap colour and alignment give. A hit test asks for these; they mirror what
/// `draw_stroke_painted` paints (it has its own code for the gap, alignment and arrowheads), so a change to one needs
/// the same change in the other.
pub fn stroke_bands(doc: &designcraft_doc::Document, it: &designcraft_doc::Item) -> Vec<StrokeBand> {
    let st = &it.stroke;
    if st.is_none() || st.weight <= 0.0 {
        return Vec::new();
    }
    // The renderer paints nothing when the swatch resolves to neither a colour nor a gradient.
    if doc.resolve_color(&st.swatch, st.tint).is_none() && designcraft_color::swatch::resolve_gradient(&doc.swatches, &st.swatch).is_none() {
        return Vec::new();
    }
    let closed = it.path.is_closed();
    let path = stroked_path(it);
    // The renderer bounds the dash count by the path before arrowheads shorten it.
    let length = designcraft_doc::path_length_bound(&path);
    let gap = doc.resolve_color(&st.gap_swatch, st.gap_tint).is_some();
    let kind = doc.stroke_kind(&st.kind);
    // Arrowheads shorten the path under them; the heads are painted after it.
    let (path, heads) = match designcraft_doc::arrow::apply(&path, st, closed) {
        Some((shortened, heads)) => (shortened, heads),
        None => (path, Vec::new()),
    };
    let mut bands = bands_along(st, &kind, &path, length, closed, gap);
    for head in heads {
        let region = match head.outline {
            Some(width) => {
                kurbo::stroke(head.path.iter(), &kurbo::Stroke::new(width).with_join(kurbo::Join::Miter), &kurbo::StrokeOpts::default(), 0.05)
            }
            None => head.path,
        };
        bands.push(StrokeBand { region, side: None });
    }
    bands
}

/// The regions `st` paints along `bp`, for a stroke's type, gap and alignment alone.
fn bands_along(
    st: &designcraft_doc::Stroke,
    kind: &designcraft_doc::StrokeType,
    bp: &BezPath,
    length: f64,
    closed: bool,
    gap: bool,
) -> Vec<StrokeBand> {
    use designcraft_doc::StrokeAlign;
    let stroke = stroke_geometry(st, kind, length);
    let outline = |stroke: &kurbo::Stroke| kurbo::stroke(bp.iter(), stroke, &kurbo::StrokeOpts::default(), 0.05);
    let mut bands = Vec::new();
    if gap_band_painted(kind, gap, closed, st.align) {
        let undashed = kurbo::Stroke { dash_pattern: Default::default(), start_cap: kurbo::Cap::Butt, end_cap: kurbo::Cap::Butt, ..stroke.clone() };
        bands.push(StrokeBand { region: outline(&undashed), side: None });
    }
    if let Some(region) = kind.outline(bp, st.weight, 0.05) {
        bands.push(StrokeBand { region, side: None });
        return bands;
    }
    let (band, side) = match (st.align, closed) {
        (StrokeAlign::Inside, true) => (kurbo::Stroke { width: st.weight * 2.0, ..stroke }, Some(true)),
        (StrokeAlign::Outside, true) => (kurbo::Stroke { width: st.weight * 2.0, ..stroke }, Some(false)),
        _ => (stroke, None),
    };
    bands.push(StrokeBand { region: outline(&band), side });
    bands
}

impl Renderer {
    pub(crate) fn draw_stroke(&mut self, ctx: &mut RenderContext, f: &Frame, it: &Item, bp: &BezPath, xf: Affine) {
        self.draw_stroke_painted(ctx, f, it, bp, xf);
        ctx.reset_paint_transform();
    }

    /// The stroke, in its colour or gradient (a gradient runs across the path's box, as a fill's).
    fn draw_stroke_painted(&mut self, ctx: &mut RenderContext, f: &Frame, it: &Item, bp: &BezPath, xf: Affine) {
        let st = &it.stroke;
        let (paint, bounds) = (st.as_fill(), bp.bounding_box());
        if f.doc.resolve_color(&st.swatch, st.tint).is_none() && designcraft_color::swatch::resolve_gradient(&f.doc.swatches, &st.swatch).is_none() {
            return;
        }
        let kind = f.doc.stroke_kind(&st.kind);
        let length = designcraft_doc::path_length_bound(bp);
        let stroke = stroke_geometry(st, &kind, length);
        ctx.set_transform(f.view * xf);
        if !set_fill_paint(ctx, f.doc, &paint, bounds) {
            return;
        }
        let closed = it.path.is_closed();
        // Arrowheads: the path is shortened under them; they're drawn after it.
        let arrows = designcraft_doc::arrow::apply(bp, st, closed);
        let bp = arrows.as_ref().map_or(bp, |a| &a.0);
        // Gap colour under dashes and dots: the whole path, undashed.
        let gap = if matches!(kind, StrokeType::Solid) { None } else { f.doc.resolve_color(&st.gap_swatch, st.gap_tint) };
        if let Some(g) = gap
            && !matches!(st.align, StrokeAlign::Inside | StrokeAlign::Outside if closed)
        {
            let op = overprints(f, &st.gap_swatch, st.gap_tint, st.gap_overprint);
            if op {
                ctx.set_transform(Affine::IDENTITY);
                ctx.push_layer(None, Some(BlendMode::new(Mix::Multiply, Compose::SrcOver)), None, None, None);
                ctx.set_transform(f.view * xf);
            }
            ctx.set_paint(color_of(&g, 1.0));
            ctx.set_stroke(kurbo::Stroke {
                dash_pattern: Default::default(),
                start_cap: kurbo::Cap::Butt,
                end_cap: kurbo::Cap::Butt,
                ..stroke.clone()
            });
            ctx.stroke_path(bp);
            if op {
                ctx.pop_layer();
            }
            set_fill_paint(ctx, f.doc, &paint, bounds);
        }
        // Stripes, wavy and hash strokes are fills (along the path's centre line).
        if let Some(o) = kind.outline(bp, st.weight, 0.05 * f.px) {
            ctx.fill_path(&o);
            for h in arrows.iter().flat_map(|a| &a.1) {
                match h.outline {
                    Some(w) => {
                        ctx.set_stroke(kurbo::Stroke::new(w).with_join(kurbo::Join::Miter));
                        ctx.stroke_path(&h.path);
                    }
                    None => ctx.fill_path(&h.path),
                }
            }
            return;
        }
        match st.align {
            StrokeAlign::Inside if closed => {
                // Clip a double-width stroke to the path.
                ctx.push_clip_layer(bp);
                ctx.set_stroke(kurbo::Stroke { width: st.weight * 2.0, ..stroke });
                ctx.stroke_path(bp);
                ctx.pop_layer();
            }
            StrokeAlign::Outside if closed => {
                // Subtract the filled path from a double-width stroke. Combining a stroked
                // outline (already hollow) with the path using even-odd would paint its centre.
                // Isolate the stroke so the subtraction leaves the item's fill/content and
                // backdrop intact; the same nonzero fill rule also preserves compound holes.
                ctx.push_layer(None, None, None, None, None);
                ctx.set_stroke(kurbo::Stroke { width: st.weight * 2.0, ..stroke });
                ctx.stroke_path(bp);
                ctx.push_layer(None, Some(BlendMode::new(Mix::Normal, Compose::DestOut)), None, None, None);
                ctx.fill_path(bp);
                ctx.pop_layer();
                ctx.pop_layer();
            }
            _ => {
                ctx.set_stroke(stroke);
                ctx.stroke_path(bp);
            }
        }
        for h in arrows.iter().flat_map(|a| &a.1) {
            match h.outline {
                Some(w) => {
                    ctx.set_stroke(kurbo::Stroke::new(w).with_join(kurbo::Join::Miter));
                    ctx.stroke_path(&h.path);
                }
                None => ctx.fill_path(&h.path),
            }
        }
    }

    /// Draw a placed graphic, inside its clipping path when it has one.
    pub(crate) fn draw_graphic(&mut self, ctx: &mut RenderContext, f: &Frame, g: &designcraft_doc::Graphic, xf: Affine) {
        let Some((region, even_odd)) = g.clip_region() else {
            self.draw_graphic_unclipped(ctx, f, g, xf);
            return;
        };
        ctx.set_transform(f.view * xf);
        if even_odd {
            ctx.set_fill_rule(peniko::Fill::EvenOdd);
        }
        ctx.push_clip_layer(&region);
        ctx.set_fill_rule(peniko::Fill::NonZero);
        self.draw_graphic_unclipped(ctx, f, g, xf);
        ctx.pop_layer();
    }

    fn draw_graphic_unclipped(&mut self, ctx: &mut RenderContext, f: &Frame, g: &designcraft_doc::Graphic, xf: Affine) {
        let Some(asset) = f.doc.assets.get(&g.asset) else { return };
        if designcraft_doc::media_kind(&asset.mime).is_some() {
            // Video / sound: a dark frame with a play mark (the poster, when set, is drawn by the item).
            ctx.set_transform(f.view * xf * g.xf);
            ctx.set_paint(screen_color([48, 48, 52], 255));
            ctx.fill_rect(&Rect::new(0.0, 0.0, g.size.0, g.size.1));
            let (cx, cy, r) = (g.size.0 / 2.0, g.size.1 / 2.0, g.size.0.min(g.size.1) * 0.18);
            let mut tri = BezPath::new();
            tri.move_to((cx - r * 0.6, cy - r));
            tri.line_to((cx + r, cy));
            tri.line_to((cx - r * 0.6, cy + r));
            tri.close_path();
            ctx.set_paint(screen_color([235, 235, 235], 255));
            ctx.fill_path(&tri);
            return;
        }
        if f.opts.quality == DisplayQuality::Fast {
            ctx.set_transform(f.view * xf * g.xf);
            ctx.set_paint(screen_color([178, 178, 178], 255));
            ctx.fill_rect(&Rect::new(0.0, 0.0, g.size.0, g.size.1));
            return;
        }
        let Some((source, page, page_h)) = image_want(f, asset, g, xf) else { return };
        let loading = |ctx: &mut RenderContext| {
            ctx.set_transform(f.view * xf * g.xf);
            ctx.set_paint(screen_color([222, 222, 222], 255));
            ctx.fill_rect(&Rect::new(0.0, 0.0, g.size.0, g.size.1).intersect(page));
        };
        let want = match source {
            Source::Want(want) => want,
            Source::Waiting { cached, page: pdf_page, width_pt, on_screen } => {
                // A layer variant: a PDF, which takes no swatch.
                match cached.and_then(|id| images::cached(id, pdf_page, width_pt, on_screen)) {
                    Some((pm, _)) => {
                        let pm = match PLATE.with(std::cell::Cell::get) {
                            Some(plate) => plate_pixmap(&pm, plate),
                            None => pm,
                        };
                        let to_image = image_space(page, width_pt, page_h, &pm);
                        paint_pixels(ctx, f, g, xf, page, to_image, pm);
                    }
                    None => loading(ctx),
                }
                return;
            }
        };
        let page_w = want.width_pt;
        // A layer variant has no proxy: the asset's shows the file's default layers.
        let proxy = asset.proxy.as_ref().map(|p| &p.data).filter(|_| want.bytes.key() == asset.data.key());
        let mut drawn = pixels(f, &want, proxy);
        // A proxy that can't be decoded (or was never stored) isn't the end of it: the file may be.
        let original = images::Want { bytes: asset.data.clone(), page: asset.page, width_pt: want.width_pt, on_screen: want.on_screen };
        if matches!(drawn, Drawn::Nothing)
            && want.bytes.key() != asset.data.key()
            && asset.proxy.as_ref().is_some_and(|p| want.bytes.key() == p.data.key())
        {
            drawn = pixels(f, &original, None);
        }
        let (pm, data, bitmap) = match drawn {
            Drawn::Pixels(pm, data, bitmap) => (pm, data, bitmap),
            Drawn::Loading => return loading(ctx),
            Drawn::Nothing => return,
        };
        // A coloured image is already in the plate's inks (its colours come from `color_of`).
        let coloured = match colorize::colorized(f.doc, &g.fill, data, &pm, bitmap, !f.opts.defer_images) {
            Prepared::Ready(coloured) => coloured,
            Prepared::Pending | Prepared::Failed => return loading(ctx),
        };
        // Where the whole image's pixels sit in graphic space (a plate part is placed inside it).
        let to_image = image_space(page, page_w, page_h, &pm);
        let (pm, at) = match (coloured, PLATE.with(std::cell::Cell::get)) {
            (Some(coloured), _) => (coloured, (0, 0)),
            (None, Some(plate)) => {
                // Spread space → the image's pixels.
                let to_pixels = (xf * g.xf * to_image).inverse();
                // The document is walked for effects only when a large image needs it.
                let area = || {
                    let reach = image_effect_reach(f.doc, g).unwrap_or_else(|| effect_reach(f.doc));
                    f.visible.inflate(reach, reach)
                };
                match plate_part(&pm, plate, to_pixels, area) {
                    Some(part) => part,
                    None => return,
                }
            }
            (None, None) => (pm, (0, 0)),
        };
        paint_pixels(ctx, f, g, xf, page, to_image * Affine::translate((f64::from(at.0), f64::from(at.1))), pm);
    }
}

/// The pixels of `pm`, the image of a page `page_w` × `page_h` points at `page`, → graphic space (the paint transform; its inverse maps back to the pixels).
fn image_space(page: Rect, page_w: f64, page_h: f64, pm: &vello_cpu::Pixmap) -> Affine {
    let sx = page_w / pm.width().max(1) as f64;
    let sy = page_h / pm.height().max(1) as f64;
    Affine::translate((page.x0, page.y0)) * Affine::scale_non_uniform(sx, sy)
}

/// Draw `pm` in graphic `g`'s space, its pixels placed by `to_image`, where the page at `page` is.
fn paint_pixels(
    ctx: &mut RenderContext,
    f: &Frame,
    g: &designcraft_doc::Graphic,
    xf: Affine,
    page: Rect,
    to_image: Affine,
    pm: std::sync::Arc<vello_cpu::Pixmap>,
) {
    // Only where the page is: a box reaching past it (a media box larger than the crop box)
    // shows nothing there.
    let rect = Rect::new(0.0, 0.0, g.size.0, g.size.1).intersect(page);
    ctx.set_transform(f.view * xf * g.xf);
    ctx.set_paint(vello_cpu::Image {
        image: vello_cpu::ImageSource::Pixmap(pm),
        sampler: peniko::ImageSampler::default().with_quality(peniko::ImageQuality::Medium),
    });
    ctx.set_paint_transform(to_image);
    ctx.fill_rect(&rect);
    ctx.reset_paint_transform();
}
