use super::guides::MovingGuides;
use super::marks::FLATTENER_HIGHLIGHT;
use super::render::c32;
use super::rulers::hair;
use super::{
    CanvasLayout, Color32, DRect, DesignApp, Document, GuideSel, Point, Pos2, Rect, ScreenMode, SpreadRef, SpreadSlot, Stroke, StrokeKind, Tokens,
    Xf, in_view,
};

pub(super) fn dashed(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke, dash: f32, gap: f32) {
    if !(a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite()) {
        return;
    }
    let delta = b - a;
    let len = delta.length();
    if !(len.is_finite() && len > 0.0) {
        return;
    }
    let clip = painter.clip_rect().expand(stroke.width.max(1.0));
    if !clip.is_positive() {
        return;
    }
    // Slab-clip parametric t in [0, 1] against `clip` so huge pasteboards at high zoom only build
    // dashes in view, then snap the start down to a whole dash+gap period to preserve phase.
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (o, d, lo, hi) in [(a.x, delta.x, clip.min.x, clip.max.x), (a.y, delta.y, clip.min.y, clip.max.y)] {
        if d.abs() < 1e-6 {
            if o < lo || o > hi {
                return;
            }
        } else {
            let (mut s0, mut s1) = ((lo - o) / d, (hi - o) / d);
            if s0 > s1 {
                std::mem::swap(&mut s0, &mut s1);
            }
            t0 = t0.max(s0);
            t1 = t1.min(s1);
            if t0 > t1 {
                return;
            }
        }
    }
    let period = dash + gap;
    let start_dist = if period.is_finite() && period > 0.0 { ((t0 * len) / period).floor().max(0.0) * period } else { t0 * len };
    let end_dist = (t1 * len).min(len);
    if end_dist <= start_dist {
        return;
    }
    let dir = delta / len;
    painter.extend(egui::Shape::dashed_line(&[a + dir * start_dist, a + dir * end_dist], stroke, dash, gap));
}

/// The most baseline grid lines drawn on a page: one per point of the tallest page (216 in).
pub(super) const MAX_BASELINES: usize = 216 * 72;

/// Baseline grid lines inside a page, measured from its top: `start + n * increment` for n >= 0 (the bottom
/// edge is not a line), `start` from [`BaselineGrid::origin`](designcraft_doc::BaselineGrid::origin). Lines
/// above the page are skipped without walking them, however far up the start is.
pub(super) fn baseline_grid_lines(start: f64, increment: f64, height: f64) -> impl Iterator<Item = f64> {
    let step = increment.max(1.0);
    let first = if start < 0.0 { start.rem_euclid(step) } else { start };
    (0..MAX_BASELINES).map(move |n| first + n as f64 * step).take_while(move |y| *y < height)
}

/// What a screen mode shows of a spread, in screen coordinates: the trim, or out to the bleed or
/// the slug box. Slug shows every printing element, so the bleed as well — and a slug narrower
/// than the bleed does not pull the edge back in.
pub(super) fn shown_area(app: &DesignApp, doc: &Document, xf: &Xf, slot: &SpreadSlot) -> Rect {
    let trim = xf.rect(slot.bounds);
    let boxes: &[[f64; 4]] = match app.ui.screen_mode {
        ScreenMode::Bleed => &[doc.settings.bleed],
        ScreenMode::Slug => &[doc.settings.bleed, doc.settings.slug],
        _ => &[],
    };
    let Some(sp) = doc.spread(slot.spread) else { return trim };
    boxes.iter().filter_map(|o| sp.outset_rect(*o)).map(|r| xf.rect(slot.xf.transform_rect_bbox(r))).fold(trim, |a, b| a.union(b))
}

/// `moving`: guides being dragged, drawn where they would be dropped instead of where they are.
pub(super) fn draw_guides(
    app: &DesignApp,
    painter: &egui::Painter,
    xf: &Xf,
    doc: &Document,
    layout: &CanvasLayout,
    t: &Tokens,
    moving: Option<&MovingGuides>,
) {
    let selection: std::collections::HashSet<GuideSel> =
        app.session.active().map(|st| st.selection.guides.iter().copied().collect()).unwrap_or_default();
    // Only what reaches into the view is painted: a spread or a page out of view adds no shapes.
    let clip = painter.clip_rect();
    for slot in &layout.slots {
        let Some(sp) = doc.spread(slot.spread) else { continue };
        let slot_clip = xf.rect(slot.pasteboard).intersect(clip);
        if !slot_clip.is_positive() {
            continue;
        }
        let painter = painter.with_clip_rect(slot_clip);
        let shows = |r: DRect| in_view(xf, slot_clip, slot.xf.transform_rect_bbox(r), GUIDE_MARGIN);
        if app.ui.guides {
            draw_bleed_and_slug(&painter, xf, doc, slot, sp, slot_clip);
        }
        let pasteboard = slot.xf.inverse().transform_rect_bbox(slot.pasteboard);
        for (pi, p) in sp.pages.iter().enumerate() {
            let pr = p.bounds();
            draw_parent_overlay(&painter, xf, doc, slot, pi, p, pr);
            if !app.ui.guides {
                continue;
            }
            if shows(pr.union(p.margin_rect())) {
                draw_page_grids(&painter, xf, doc, slot, p, pr, app.ui.baseline_grid);
            }
            let cx = GuideCtx { painter: &painter, xf, doc, slot, pasteboard, clip: slot_clip };
            draw_page_guides(&cx, (pi, p, pr), moving, &selection);
        }
    }
    let _ = t;
}

/// How far, in screen points, a guide, margin or outline paints past its own rectangle: half of
/// a selected guide's 2 pt line, rounded up.
const GUIDE_MARGIN: f32 = 2.0;

/// The bleed and slug outlines of a spread, in their own colours.
fn draw_bleed_and_slug(painter: &egui::Painter, xf: &Xf, doc: &Document, slot: &SpreadSlot, sp: &designcraft_doc::Spread, clip: Rect) {
    let s = &doc.settings;
    let rect = |r: DRect| xf.rect(slot.xf.transform_rect_bbox(r));
    // Bleed, then slug: one rectangle each around the spread (the inside offset only applies
    // at the spread's outer edges).
    for (r, color) in [(sp.bleed_rect(s.bleed), s.bleed_color), (sp.slug_rect(s.slug), s.slug_color)] {
        if let Some(r) = r.filter(|r| in_view(xf, clip, slot.xf.transform_rect_bbox(*r), GUIDE_MARGIN)) {
            painter.rect_stroke(rect(r), 0.0, Stroke::new(hair(painter), c32(color)), StrokeKind::Middle);
        }
    }
}

/// The edges of a spread's paper, in canvas coordinates: those of the spread, or of each page where the pages differ in
/// size and leave a part of the spread's rectangle without paper.
fn paper_edges(doc: &Document, slot: &SpreadSlot) -> Vec<DRect> {
    let pages = doc.spread(slot.spread).map(|sp| sp.pages.as_slice()).unwrap_or_default();
    let pages: Vec<DRect> = pages.iter().map(|page| slot.xf.transform_rect_bbox(page.bounds())).collect();
    let paper: f64 = pages.iter().map(DRect::area).sum();
    if paper < slot.bounds.area() - 1.0 { pages } else { vec![slot.bounds] }
}

/// Page shadow: a hard 1.5 pt black offset on the right and bottom (InDesign 2026).
pub(super) fn draw_paper_shadow(painter: &egui::Painter, xf: &Xf, doc: &Document, slot: &SpreadSlot) {
    for edge in paper_edges(doc, slot) {
        painter.rect_filled(xf.rect(edge).translate(egui::vec2(1.5, 1.5)), 0.0, Color32::BLACK);
    }
}

/// The hairline around a spread's paper, and its spine.
pub(super) fn draw_paper_edges(painter: &egui::Painter, xf: &Xf, doc: &Document, slot: &SpreadSlot) {
    let edges = paper_edges(doc, slot);
    // Where each page has its own, those of two pages that meet are one line with the spine.
    let kind = if edges.len() == 1 { StrokeKind::Outside } else { StrokeKind::Middle };
    for edge in edges {
        painter.rect_stroke(xf.rect(edge), 0.0, Stroke::new(hair(painter), super::marks::PAGE_EDGE), kind);
    }
    if let Some(spread) = doc.spread(slot.spread) {
        draw_spine(painter, xf, slot, spread);
    }
}

/// The spine: a hairline at each edge where two pages of a spread meet
/// ([`designcraft_doc::Spread::page_seams`]), in the spread edge's colour ([`super::marks::PAGE_EDGE`]). Screen
/// only; the paper is one rectangle and exports never show a seam.
fn draw_spine(painter: &egui::Painter, xf: &Xf, slot: &SpreadSlot, sp: &designcraft_doc::Spread) {
    let pt = |p: Point| xf.to_screen(slot.xf * p);
    for (x, y0, y1) in sp.page_seams() {
        painter.line_segment([pt(Point::new(x, y0)), pt(Point::new(x, y1))], Stroke::new(hair(painter), super::marks::PAGE_EDGE));
    }
}

/// Page tool › Show Parent Page Overlay: the parent page's size over the page.
fn draw_parent_overlay(painter: &egui::Painter, xf: &Xf, doc: &Document, slot: &SpreadSlot, pi: usize, p: &designcraft_doc::Page, pr: DRect) {
    let rect = |r: DRect| xf.rect(slot.xf.transform_rect_bbox(r));
    if p.show_parent_overlay
        && let SpreadRef::Doc(si) = slot.spread
        && let Some((ppi, ppg)) = doc.parent_page_for(doc.first_page_of_spread(si) + pi)
        && let Some(pp) = doc.parents.get(ppi).and_then(|ps| ps.pages.get(ppg))
    {
        let r = rect(DRect::new(pr.x0, pr.y0, pr.x0 + pp.width, pr.y0 + pp.height));
        if r.is_finite() && !r.expand(GUIDE_MARGIN).intersects(painter.clip_rect()) {
            return;
        }
        painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(110, 110, 230, 28));
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_rgb(110, 110, 230)), StrokeKind::Middle);
    }
}

/// A page's baseline grid (when `baseline` is on and the view is zoomed in far enough), margins
/// and columns.
fn draw_page_grids(painter: &egui::Painter, xf: &Xf, doc: &Document, slot: &SpreadSlot, p: &designcraft_doc::Page, pr: DRect, baseline: bool) {
    let s = &doc.settings;
    let pt = |q: Point| xf.to_screen(slot.xf * q);
    let rect = |r: DRect| xf.rect(slot.xf.transform_rect_bbox(r));
    // Baseline grid.
    if baseline && xf.zoom >= s.baseline_grid.view_threshold {
        let g = &s.baseline_grid;
        for y in baseline_grid_lines(g.origin(p), g.increment, p.height) {
            painter.line_segment(
                [pt(Point::new(pr.x0, pr.y0 + y)), pt(Point::new(pr.x1, pr.y0 + y))],
                Stroke::new(hair(painter), c32(g.color).gamma_multiply(0.8)),
            );
        }
    }
    // Margins (magenta) and columns (violet).
    painter.rect_stroke(rect(p.margin_rect()), 0.0, Stroke::new(hair(painter), c32(s.margin_color)), StrokeKind::Middle);
    let cols = p.column_rects();
    if cols.len() > 1 {
        for (i, c) in cols.iter().enumerate() {
            let col = Stroke::new(hair(painter), c32(s.column_color));
            if i > 0 {
                painter.line_segment([pt(Point::new(c.x0, c.y0)), pt(Point::new(c.x0, c.y1))], col);
            }
            if i + 1 < cols.len() {
                painter.line_segment([pt(Point::new(c.x1, c.y0)), pt(Point::new(c.x1, c.y1))], col);
            }
        }
    }
}

/// What one page's guides are drawn against.
struct GuideCtx<'a> {
    painter: &'a egui::Painter,
    xf: &'a Xf,
    doc: &'a Document,
    slot: &'a SpreadSlot,
    pasteboard: DRect,
    /// The painter's clip rectangle: a guide outside it is not painted.
    clip: Rect,
}

/// The page's own guides, then those it shows from its parent page. `moving` draws dragged
/// guides where they would be dropped. `page`: its index in the spread, the page, and its bounds.
fn draw_page_guides(
    cx: &GuideCtx,
    page: (usize, &designcraft_doc::Page, DRect),
    moving: Option<&MovingGuides>,
    selection: &std::collections::HashSet<GuideSel>,
) {
    let GuideCtx { doc, slot, .. } = *cx;
    let (pi, p, pr) = page;
    let own = p.guides.len();
    for (gi, mut g) in p.guides.iter().cloned().chain(doc.parent_guides(p)).enumerate().filter(|(_, g)| g.visible_in(doc)) {
        let key = GuideSel { spread: slot.spread, page: pi, index: gi };
        // Selected guides are drawn thicker, in their layer's color.
        let selected = gi < own && selection.contains(&key);
        if gi < own
            && let Some(m) = moving
            && m.guides.contains(&key)
        {
            g.position += match g.orientation {
                designcraft_doc::Orientation::Vertical => m.dx,
                designcraft_doc::Orientation::Horizontal => m.dy,
            };
        }
        draw_guide(cx, pr, &g, selected);
    }
}

/// One guide as a line: across its spread's pasteboard for a spread guide, across its page otherwise.
fn draw_guide(cx: &GuideCtx, pr: DRect, g: &designcraft_doc::Guide, selected: bool) {
    let GuideCtx { painter, xf, doc, slot, pasteboard, clip } = *cx;
    let pt = |q: Point| xf.to_screen(slot.xf * q);
    // Spread guides cross their spread's pasteboard; page guides their page.
    let span = if g.spread { pasteboard } else { pr };
    let (a, bb) = match g.orientation {
        designcraft_doc::Orientation::Horizontal => (Point::new(span.x0, g.position), Point::new(span.x1, g.position)),
        designcraft_doc::Orientation::Vertical => (Point::new(g.position, span.y0), Point::new(g.position, span.y1)),
    };
    if !in_view(xf, clip, slot.xf.transform_rect_bbox(DRect::from_points(a, bb)), GUIDE_MARGIN) {
        return;
    }
    let stroke = if selected {
        let color = g.layer.and_then(|l| doc.layer(l)).map_or(super::marks::SELECTION, |l| c32(l.color));
        Stroke::new(2.0, color)
    } else {
        Stroke::new(hair(painter), Color32::from_rgb(74, 227, 255))
    };
    if g.liquid {
        // Liquid guides are dashed (clipped to the visible rect inside `dashed`).
        dashed(painter, pt(a), pt(bb), stroke, 6.0, 3.0);
    } else {
        painter.line_segment([pt(a), pt(bb)], stroke);
    }
}

/// Flattener Preview (View menu and Window › Output): the highlight the panel picks over each
/// spread in view: objects that involve transparency, the objects export draws into the
/// flattener's images, or the areas it rasterises, at the panel's preset.
pub(super) fn draw_flattener_preview(app: &DesignApp, painter: &egui::Painter, xf: &Xf, doc: &std::sync::Arc<Document>, layout: &CanvasLayout) {
    use crate::state::FlattenerHighlight as H;
    let mode = app.ui.flattener_highlight;
    let ppi = crate::panels::flattener::ppi(app);
    let clip = painter.clip_rect();
    for slot in &layout.slots {
        let Some(sp) = doc.spread(slot.spread) else { continue };
        let slot_clip = xf.rect(slot.pasteboard).intersect(clip);
        if !slot_clip.is_positive() {
            continue;
        }
        let painter = painter.with_clip_rect(slot_clip);
        let reach = sp.items.iter().fold(sp.bounds(), |r, it| {
            let out = designcraft_render::effect_outset(it) + it.stroke.extent();
            r.union(it.bounds().inflate(out, out))
        });
        if !in_view(xf, slot_clip, slot.xf.transform_rect_bbox(reach), 0.0) {
            continue;
        }
        let rects: Vec<DRect> = match (mode, slot.spread) {
            (H::None, _) => return,
            (_, SpreadRef::Doc(si)) => {
                let p = crate::panels::flattener::spread_preview(painter.ctx(), doc, si, ppi);
                match mode {
                    H::Transparent => p.transparent.iter().map(|(_, r)| *r).collect(),
                    H::Affected => p.affected.iter().map(|(_, r)| *r).collect(),
                    _ => p.regions.clone(),
                }
            }
            // A parent spread isn't exported: only its objects that involve transparency.
            (H::Transparent, _) => sp
                .items
                .iter()
                .filter(|it| !it.hidden && it.involves_transparency())
                .map(|it| {
                    let out = designcraft_render::effect_outset(it) + it.stroke.extent();
                    it.bounds().inflate(out, out)
                })
                .collect(),
            _ => continue,
        };
        for r in rects {
            let r = slot.xf.transform_rect_bbox(r);
            if in_view(xf, slot_clip, r, 0.0) {
                painter.rect_filled(xf.rect(r), 0.0, FLATTENER_HIGHLIGHT);
            }
        }
    }
}
