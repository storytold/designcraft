use super::caret;
use super::frames::{item_canvas_xf, layer_color, path_screen};
use super::render::{display_key, screen_options};
use super::{Affine, CanvasLayout, Color32, DesignApp, Document, Point, Pos2, Rect, Stroke, Xf, compose, pos2};
use crate::{ScreenMode, theme::Tokens};

pub(super) fn draw_text_selection(
    app: &DesignApp,
    painter: &egui::Painter,
    xf: &Xf,
    doc: &Document,
    layout: &CanvasLayout,
    ts: designcraft_doc::TextSel,
    cells: Option<designcraft_doc::TableSel>,
) {
    let cs = app.session.cache.get(doc, ts.story, None);
    let range = ts.range();
    let tint = Color32::from_rgba_unmultiplied(80, 140, 255, 110);
    // Selected table cells: tint every selected cell.
    if let Some(sel) = cells.filter(|c| c.story == ts.story) {
        let selected = doc.story(sel.story).and_then(|s| s.tables.get(&sel.table)).map(|t| t.selected_owners(sel.range)).unwrap_or_default();
        for ft in &cs.frames {
            let (Some((a, _)), Some(it)) = (item_canvas_xf(doc, layout, ft.frame), doc.item(ft.frame)) else { continue };
            let m = a * doc.text_xf(it);
            for t in ft.tables.iter().filter(|t| t.table == sel.table) {
                for c in t.cells.iter().filter(|c| selected.binary_search(&(c.row, c.col)).is_ok()) {
                    let q = [
                        xf.to_screen(m * Point::new(c.rect.x0, c.rect.y0)),
                        xf.to_screen(m * Point::new(c.rect.x1, c.rect.y0)),
                        xf.to_screen(m * Point::new(c.rect.x1, c.rect.y1)),
                        xf.to_screen(m * Point::new(c.rect.x0, c.rect.y1)),
                    ];
                    painter.add(egui::Shape::convex_polygon(q.to_vec(), Color32::from_rgba_unmultiplied(80, 140, 255, 90), Stroke::NONE));
                }
            }
        }
        return;
    }
    if let Some(cell) = ts.cell {
        draw_cell_selection(app, painter, xf, doc, layout, &cs, ts, cell);
        return;
    }
    let mut runs: Vec<(Affine, Vec<[Point; 4]>)> = Vec::new();
    for ft in &cs.frames {
        let Some((a, _)) = item_canvas_xf(doc, layout, ft.frame) else { continue };
        let Some(it) = doc.item(ft.frame) else { continue };
        let m = a * doc.text_xf(it);
        // Show the frame edge while typing.
        for poly in path_screen(it, xf, a) {
            painter.add(egui::Shape::line(poly, Stroke::new(1.0, layer_color(doc, it).gamma_multiply(0.6))));
        }
        if range.is_empty() {
            continue;
        }
        // Type on a path: the highlight bends with the text.
        if let Some(map) = compose::PathTextMap::new(it, ft) {
            for l in &ft.lines {
                let (s, e) = (range.start.max(l.range.start), range.end.min(l.range.end));
                if s >= e {
                    continue;
                }
                for q in compose::highlight_quads(l, s, e, false) {
                    let (x0, x1) = (q[0].x.min(q[1].x), q[0].x.max(q[1].x));
                    let (y0, y1) = (q[0].y.min(q[2].y), q[0].y.max(q[2].y));
                    // Short slices, each turned with the path.
                    let n = ((x1 - x0) / 2.0).ceil().clamp(1.0, 2000.0) as usize;
                    for k in 0..n {
                        let (a, b) = (x0 + (x1 - x0) * k as f64 / n as f64, x0 + (x1 - x0) * (k + 1) as f64 / n as f64);
                        let poly =
                            [Point::new(a, y0), Point::new(b, y0), Point::new(b, y1), Point::new(a, y1)].map(|p| xf.to_screen(m * map.to_path(p)));
                        painter.add(egui::Shape::convex_polygon(poly.to_vec(), tint, Stroke::NONE));
                    }
                }
            }
            continue;
        }
        let mut quads = Vec::new();
        for l in &ft.lines {
            let s = range.start.max(l.range.start);
            let e = range.end.min(l.range.end);
            if s > e || (s == e && !(l.range.end < range.end && e == l.range.end)) {
                continue;
            }
            let past = e == l.range.end && range.end > l.range.end;
            quads.extend(compose::highlight_quads(l, s, e, past));
            // A selected drop cap is highlighted down to its baseline.
            if let Some(dc) = l.drop_cap {
                let sel = l.glyphs.iter().filter(|g| g.len > 0 && g.byte < dc.end && g.byte >= s && g.byte < e);
                let (a, b) = sel.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), g| (a.min(g.x), b.max(g.x + g.adv)));
                if a < b {
                    let r = dc.rect;
                    quads.push([Point::new(a, r.y0), Point::new(b, r.y0), Point::new(b, r.y1), Point::new(a, r.y1)]);
                }
            }
        }
        if !quads.is_empty() {
            runs.push((m, quads));
        }
    }
    if !runs.is_empty() {
        draw_inverse_highlight(app, painter, xf, doc, layout, ts.story, &runs);
    }
    if ts.is_caret()
        && let Some((fi, x, bl, asc, desc)) = compose::caret(&cs, ts.focus)
        && let Some(ft) = cs.frames.get(fi)
        && let (Some((a, _)), Some(it)) = (item_canvas_xf(doc, layout, ft.frame), doc.item(ft.frame))
    {
        let m = a * doc.text_xf(it);
        // Type on a path: the caret stands across the path where it is along it.
        let on = |p: Point| compose::PathTextMap::new(it, ft).map_or(p, |map| map.to_path(p));
        let p0 = xf.to_screen(m * on(Point::new(x, bl - asc)));
        let p1 = xf.to_screen(m * on(Point::new(x, bl + desc)));
        if caret::visible(painter.ctx(), ts) {
            painter.line_segment([p0, p1], Stroke::new(1.0, Color32::BLACK));
        }
    }
}

/// Caret / text highlight inside a table cell (the cell's lines are offset by the cell origin).
#[allow(clippy::too_many_arguments)]
fn draw_cell_selection(
    _app: &DesignApp,
    painter: &egui::Painter,
    xf: &Xf,
    doc: &Document,
    layout: &CanvasLayout,
    cs: &compose::ComposedStory,
    ts: designcraft_doc::TextSel,
    cell: designcraft_doc::CellAddr,
) {
    // Footnote text or a cell: its composed story and where it sits in the frame.
    let found = match cell.footnote_id() {
        Some(id) => compose::find_note(cs, id).map(|(fi, n)| (fi, n.origin, n.text.clone())),
        None => compose::find_cell(cs, cell.table, cell.row, cell.col).map(|(fi, _, pc)| (fi, pc.origin, pc.text.clone())),
    };
    let Some((fi, origin, text)) = found else { return };
    let Some(ft) = cs.frames.get(fi) else { return };
    let (Some((a, _)), Some(it)) = (item_canvas_xf(doc, layout, ft.frame), doc.item(ft.frame)) else { return };
    let m = a * doc.text_xf(it) * designcraft_geom::Affine::translate(origin.to_vec2());
    let range = ts.range();
    if !range.is_empty()
        && let Some(cft) = text.frames.first()
    {
        for l in &cft.lines {
            let s = range.start.max(l.range.start);
            let e = range.end.min(l.range.end);
            if s > e || (s == e && !(l.range.end < range.end && e == l.range.end)) {
                continue;
            }
            let past = e == l.range.end && range.end > l.range.end;
            for q in compose::highlight_quads(l, s, e, past) {
                let poly = q.map(|p| xf.to_screen(m * p));
                painter.add(egui::Shape::convex_polygon(poly.to_vec(), Color32::from_rgba_unmultiplied(80, 140, 255, 110), Stroke::NONE));
            }
        }
    }
    if ts.is_caret()
        && let Some((_, x, bl, asc, desc)) = match cell.footnote_id() {
            Some(id) => compose::note_caret(cs, id, ts.focus),
            None => compose::cell_caret(cs, cell.table, cell.row, cell.col, ts.focus),
        }
    {
        let m = a * doc.text_xf(it);
        let (p0, p1) = (xf.to_screen(m * Point::new(x, bl - asc)), xf.to_screen(m * Point::new(x, bl + desc)));
        if caret::visible(painter.ctx(), ts) {
            painter.line_segment([p0, p1], Stroke::new(1.0, Color32::BLACK));
        }
    }
}

thread_local! {
    /// Renders what lies under a text highlight, apart from the canvas renderer and its worker.
    static HIGHLIGHT_RENDERER: std::cell::RefCell<Option<designcraft_render::Renderer>> = const { std::cell::RefCell::new(None) };
}

/// The `w` × `h` premultiplied pixels of `img` from (`x0`, `y0`), the pasteboard colour `back`
/// where that reaches past the image.
fn crop(img: &designcraft_render::Rendered, x0: i64, y0: i64, w: u32, h: u32, back: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..i64::from(h) {
        for x in 0..i64::from(w) {
            let (sx, sy) = (x0 + x, y0 + y);
            let inside = sx >= 0 && sy >= 0 && sx < i64::from(img.width) && sy < i64::from(img.height);
            let px = inside.then(|| (sy as usize * img.width as usize + sx as usize) * 4).and_then(|i| img.pixels.get(i..i + 4));
            match px {
                Some(p) => out.extend_from_slice(p),
                None => out.extend_from_slice(&[back[0], back[1], back[2], 255]),
            }
        }
    }
    out
}

/// InDesign draws selected text inverted: whatever lies under the highlight (paper, the frame's
/// fill, a placed image, the selected glyphs themselves) shows in its inverse colour. Black text
/// on white paper turns white on black, and white text on a dark fill turns dark on a light
/// highlight instead of vanishing into a black bar. The area under the selection is rendered from
/// the document into a small screen-space texture and inverted inside the highlight quads.
fn draw_inverse_highlight(
    app: &DesignApp,
    painter: &egui::Painter,
    xf: &Xf,
    doc: &Document,
    layout: &CanvasLayout,
    story: designcraft_doc::StoryId,
    runs: &[(Affine, Vec<[Point; 4]>)],
) {
    use designcraft_render::vello_cpu::{self, kurbo, peniko};
    let ctx = painter.ctx();
    let ppp = ctx.pixels_per_point();
    let to_screen = |m: Affine, p: Point| xf.to_screen(m * p);
    let mut bbox = Rect::NOTHING;
    for (m, quads) in runs {
        for q in quads {
            for p in q {
                bbox.extend_with(to_screen(*m, *p));
            }
        }
    }
    let bbox = bbox.intersect(painter.clip_rect());
    if !bbox.is_positive() {
        return;
    }
    // Snap to device pixels so the texture maps 1:1.
    let bbox = Rect::from_min_max(
        pos2((bbox.min.x * ppp).floor() / ppp, (bbox.min.y * ppp).floor() / ppp),
        pos2((bbox.max.x * ppp).ceil() / ppp, (bbox.max.y * ppp).ceil() / ppp),
    );
    let (w, h) = (((bbox.width() * ppp).round() as u32).clamp(1, 8192), ((bbox.height() * ppp).round() as u32).clamp(1, 8192));
    let Some(st) = app.session.active() else { return };
    let preview = app.ui.screen_mode != ScreenMode::Normal;
    let back = Tokens::get(ctx).pasteboard;
    // Everything that changes the colours the canvas shows changes the highlight too: the display
    // options the canvas texture is redrawn for (Rich Black, Overprint Preview, quality …) and
    // the proof setup and pasteboard behind them.
    let display = (format!("{:?}", display_key(app)), app.ui.proof_colors.then(|| format!("{:?}", app.ui.proof_setup)), back.to_array());
    // What the canvas shows under the highlight: cut from the canvas's own pixels when its texture
    // is at this zoom (no second render; Preview mode's clipping included), else rendered here.
    // The texture's pixel at the highlight's top left, kept in canvas space so scrolling (which
    // only shifts the texture) reuses the highlight.
    let from_canvas =
        app.canvas.shown.zip(app.canvas.pixels.clone()).filter(|(sh, _)| (sh.zoom - xf.zoom).abs() < 1e-9 && xf.rot == 0).map(|(sh, px)| {
            let c = xf.to_canvas(bbox.min);
            let k = sh.zoom * ppp as f64;
            (((c.x - sh.origin.x) * k).round() as i64, ((c.y - sh.origin.y) * k).round() as i64, px)
        });
    // Preview, Bleed, Slug: only where each spread shows its content, as the canvas.
    let clips: Vec<Rect> = if app.ui.screen_mode == crate::ScreenMode::Normal {
        vec![painter.clip_rect()]
    } else {
        layout.slots.iter().map(|slot| super::page_decor::shown_area(app, doc, xf, slot).intersect(painter.clip_rect())).collect()
    };
    // Without the canvas's pixels the area would be rendered here, on the UI thread. That is not
    // done on a frame of a zoom or right after text is selected, when the worker is already
    // bringing a texture with its pixels, nor in a turned view, whose texture never matches (every
    // zoom or selection change would render again): there, and with Separations Preview on (which
    // shows a plate, not the composite the canvas pixels hold), a plain highlight.
    let waiting = from_canvas.is_none() && app.canvas.pending.is_some();
    if app.ui.separations.is_some() || waiting || xf.rot != 0 {
        for clip in &clips {
            let painter = painter.with_clip_rect(*clip);
            for (m, quads) in runs {
                for q in quads {
                    let poly = q.map(|p| to_screen(*m, p));
                    painter.add(egui::Shape::convex_polygon(poly.to_vec(), PLAIN_HIGHLIGHT, Stroke::NONE));
                }
            }
        }
        return;
    }
    let at = from_canvas.as_ref().map(|(x, y, _)| (*x, *y));
    let key = egui::Id::unique(("inverse_sel", st.uid, st.revision, std::sync::Arc::as_ptr(&st.doc) as usize, story.0))
        .with(&display)
        .with((runs.iter().map(|r| r.1.len()).sum::<usize>(), w, h, preview))
        .with((at, app.canvas.pixels_generation, xf.zoom.to_bits(), xf.rot, st.selection.text.map(|t| (t.anchor, t.focus))))
        .with(at.is_none().then(|| (bbox.min.x.to_bits(), bbox.min.y.to_bits())));
    let cache_id = egui::Id::unique("inverse_sel_tex");
    let cached: Option<(egui::Id, egui::TextureHandle)> = ctx.data(|d| d.get_temp(cache_id));
    let tex = match cached {
        Some((k, t)) if k == key => t,
        _ => {
            let view = xf.affine(ppp as f64, bbox.min);
            // How much of each pixel the highlight covers.
            let mut rc = vello_cpu::RenderContext::new_with(w as u16, h as u16, vello_cpu::RenderSettings { num_threads: 0, ..Default::default() });
            rc.set_paint(peniko::Color::from_rgba8(255, 255, 255, 255));
            for (m, quads) in runs {
                rc.set_transform(view * *m);
                for q in quads {
                    let mut bp = kurbo::BezPath::new();
                    bp.move_to(q[0]);
                    for p in &q[1..] {
                        bp.line_to(*p);
                    }
                    bp.close_path();
                    rc.fill_path(&bp);
                }
            }
            rc.flush();
            let mut mask = vello_cpu::Pixmap::new(w as u16, h as u16);
            let mut res = vello_cpu::Resources::new();
            rc.render(&mut mask, &mut res);
            let under = match &from_canvas {
                Some((x0, y0, px)) => crop(px, *x0, *y0, w, h, [back.r(), back.g(), back.b()]),
                None => {
                    // Rendered with the canvas's own options and colours, on this thread only (a
                    // pool per frame of a drag would cost more than the render).
                    let placed: Vec<designcraft_render::Placed> =
                        layout.slots.iter().map(|s| designcraft_render::Placed { spread: s.spread, xf: s.xf }).collect();
                    let opts = screen_options(app, layout, preview, ppp as f64);
                    let mut under = HIGHLIGHT_RENDERER.with(|r| {
                        let mut r = r.borrow_mut();
                        r.get_or_insert_with(|| {
                            let mut r = designcraft_render::Renderer::new();
                            r.threads = 0;
                            r
                        })
                        .render(doc, &app.session.cache, &placed, (w, h), view, &opts)
                    });
                    if app.ui.proof_colors {
                        designcraft_render::proof_view(&mut under, &app.ui.proof_setup);
                    }
                    under.pixels
                }
            };
            let pixels = inverse_under(mask.data_as_u8_slice(), &under, [back.r(), back.g(), back.b()]);
            let ci = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &pixels);
            let t = crate::widgets::load_texture(ctx, "inverse_selection", ci, egui::TextureOptions::NEAREST);
            ctx.data_mut(|d| d.insert_temp(cache_id, (key, t.clone())));
            t
        }
    };
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    for clip in &clips {
        painter.with_clip_rect(*clip).image(tex.id(), bbox, uv, Color32::WHITE);
    }
}

/// The highlight where the inverse of what lies under it isn't at hand.
pub(super) const PLAIN_HIGHLIGHT: Color32 = Color32::from_rgba_premultiplied(35, 60, 110, 110);

/// Premultiplied RGBA: the inverse of `under` (composited over `back` where it is transparent),
/// shown as far as `mask` (premultiplied white) covers each pixel.
pub(super) fn inverse_under(mask: &[u8], under: &[u8], back: [u8; 3]) -> Vec<u8> {
    let mut out = vec![0u8; mask.len()];
    let under = under.as_chunks::<4>().0.iter().chain(std::iter::repeat(&[0u8; 4]));
    for ((o, m), u) in out.as_chunks_mut::<4>().0.iter_mut().zip(mask.as_chunks::<4>().0).zip(under) {
        let cover = u32::from(m[3]);
        if cover == 0 {
            continue;
        }
        let a = u32::from(u[3]);
        for k in 0..3 {
            let shown = (u32::from(u[k]) + u32::from(back[k]) * (255 - a) / 255).min(255);
            o[k] = ((255 - shown) * cover / 255) as u8;
        }
        o[3] = cover as u8;
    }
    out
}

/// View › Grids & Guides › Show Frame Grids: the cells of each frame of a frame grid's story, in
/// the frame's layer colour (screen only). Cells too small to see draw as each column's outline.
pub(super) fn draw_frame_grids(painter: &egui::Painter, xf: &Xf, doc: &Document, layout: &CanvasLayout) {
    const MAX_CELLS: usize = 20_000;
    let mut budget = MAX_CELLS;
    for slot in &layout.slots {
        let Some(sp) = doc.spread(slot.spread) else { continue };
        let mut frames: Vec<&designcraft_doc::Item> = Vec::new();
        for top in &sp.items {
            top.walk(&mut |it: &designcraft_doc::Item| {
                if !it.hidden
                    && let Some(tf) = it.text_frame()
                    && tf.options.path.is_none()
                    && doc.story(tf.story).is_some_and(|st| st.frame_grid.is_some())
                {
                    frames.push(it);
                }
            });
        }
        for it in frames {
            if doc.layer(it.layer).is_some_and(|l| !l.visible) {
                continue;
            }
            let (Some((a, _)), Some(tf)) = (item_canvas_xf(doc, layout, it.id), it.text_frame()) else { continue };
            let Some(g) = doc.story(tf.story).and_then(|st| st.frame_grid.as_ref()).map(|g| g.sanitized()) else { continue };
            // Layout slots hold every spread: frames off screen make no cells.
            if !xf.rect(a.transform_rect_bbox(it.xf.transform_rect_bbox(it.inner_bounds()))).intersects(painter.clip_rect()) {
                continue;
            }
            let vertical = doc.frame_vertical(it);
            let m = a * doc.text_xf(it);
            let area = it.text_area();
            // Text space: the turned box of vertical text (see `vertical_text_xf`).
            let text_box = if vertical { designcraft_geom::Rect::new(0.0, 0.0, area.height(), area.width()) } else { area };
            let col = layer_color(doc, it).gamma_multiply(0.55);
            let stroke = Stroke::new(super::rulers::hair(painter), col);
            let quad = |r: designcraft_geom::Rect| -> Vec<Pos2> {
                [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].iter().map(|&(x, y)| xf.to_screen(m * Point::new(x, y))).collect()
            };
            let (along, across) = g.cell(vertical);
            let small = along.min(across) * xf.zoom < 3.0;
            for c in designcraft_doc::page::column_rects(text_box, tf.options.columns.max(1), tf.options.gutter) {
                if small || budget == 0 {
                    painter.add(egui::Shape::closed_line(quad(c), stroke));
                    continue;
                }
                let cells = g.cells(c, vertical, budget);
                budget -= cells.len();
                for r in cells {
                    painter.add(egui::Shape::closed_line(quad(r), stroke));
                }
            }
        }
    }
}

/// View → Show Hidden Characters: ¶ paragraph ends, » tabs, · spaces, ¬ forced line breaks, # end of story.
/// As InDesign, every table cell shows its own marks (an empty cell its #), and a table's
/// paragraph return sits after the table's bottom right corner.
pub(super) fn draw_hidden_characters(app: &DesignApp, painter: &egui::Painter, xf: &Xf, doc: &Document, layout: &CanvasLayout) {
    for story in doc.stories.values() {
        let cs = app.session.cache.get(doc, story.id, None);
        for ft in &cs.frames {
            let Some((loc, it)) = hidden_characters_frame(doc, ft.frame) else { continue };
            // Parent editing and viewport culling can leave this spread off the canvas.
            let Some(slot) = layout.slot(loc.spread) else { continue };
            let a = slot.xf * doc.parent_xf(&loc);
            let m = a * doc.text_xf(it);
            let col = layer_color(doc, it);
            for (p, mark, centered, ascent) in frame_hidden_marks(&story.text, ft) {
                let size = (ascent * 0.75 * xf.zoom).clamp(6.0, 40.0) as f32;
                let align = if centered { egui::Align2::CENTER_BOTTOM } else { egui::Align2::LEFT_BOTTOM };
                painter.text(xf.to_screen(m * p), align, mark, egui::FontId::proportional(size), col);
            }
        }
    }
}

/// Resolve a visible frame once for both the visibility check and painting, including its groups.
fn hidden_characters_frame(doc: &Document, frame: designcraft_doc::ItemId) -> Option<(designcraft_doc::ItemLoc, &designcraft_doc::Item)> {
    let loc = doc.find(frame)?;
    let spread = doc.spread(loc.spread)?;
    let mut items = spread.items.as_slice();
    for &index in &loc.path {
        let item = items.get(index)?;
        if item.hidden || doc.layer(item.layer).is_some_and(|layer| !layer.visible) {
            return None;
        }
        items = item.children();
    }
    let item = doc.item_at(&loc)?;
    Some((loc, item))
}

/// A frame's hidden-character marks in frame space (position at the baseline, mark, centered,
/// the line's ascent): its lines' marks, then its tables' — each text cell's own marks (nested
/// tables included) with its # where its text ends, and a table paragraph's ¶ after the last
/// row's bottom right corner. A table's own glyph-less line has no marks: its ¶ is that one.
pub(super) fn frame_hidden_marks(text: &str, ft: &compose::FrameText) -> Vec<(Point, &'static str, bool, f64)> {
    let table_lines: Vec<usize> = ft.tables.iter().map(|t| t.line).collect();
    let mut out: Vec<_> = ft
        .lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !table_lines.contains(i))
        .flat_map(|(_, l)| hidden_marks(text, l).into_iter().map(move |(x, mark, c)| (Point::new(x, l.baseline), mark, c, l.ascent)))
        .collect();
    for t in &ft.tables {
        for c in t.cells.iter().filter(|c| c.graphic.is_none()) {
            if let Some(cf) = c.text.frames.first() {
                out.extend(frame_hidden_marks(&c.source, cf).into_iter().map(|(p, mark, centered, a)| (p + c.origin.to_vec2(), mark, centered, a)));
            }
        }
        if t.last {
            out.push((Point::new(t.rect.x1 + 1.0, t.rect.y1), "¶", false, 12.0));
        }
    }
    out
}

/// The hidden-character marks on line `l` of a story with text `text`: frame-space x, mark, and
/// whether the mark is centered on x (spaces) or starts at it.
pub(super) fn hidden_marks(text: &str, l: &compose::Line) -> Vec<(f64, &'static str, bool)> {
    let mut out = Vec::new();
    for g in &l.glyphs {
        if g.len == 0 {
            continue;
        }
        let Some(ch) = text.get(g.byte..).and_then(|t| t.chars().next()) else { continue };
        let mark = match ch {
            ' ' => "·",
            '\t' => "»",
            '\u{2028}' => "¬",
            '\u{A0}' => "°",
            _ => continue,
        };
        if ch == ' ' {
            out.push((g.x + g.adv / 2.0, mark, true));
        } else {
            out.push((g.x, mark, false));
        }
    }
    if l.last_in_para {
        // The spaces trimmed off the line's end sit past `end_x`; the paragraph mark follows them.
        let end = l.glyphs.iter().filter(|g| g.len > 0 && !g.visible && g.x >= l.end_x - 1e-9).map(|g| g.x + g.adv).fold(l.end_x, f64::max);
        let mark = if l.range.end >= text.len() { "#" } else { "¶" };
        out.push((end + 1.0, mark, false));
    }
    out
}

/// Edit › Spelling › Dynamic Spelling: red squiggles under misspelled words (checked once per
/// story version).
pub(super) fn draw_dynamic_spelling(app: &DesignApp, ctx: &egui::Context, painter: &egui::Painter, xf: &Xf, doc: &Document, layout: &CanvasLayout) {
    for story in doc.stories.values() {
        let key = egui::Id::unique(("dyn_spell", std::sync::Arc::as_ptr(story) as usize, doc.user_words.len()));
        let bad: std::sync::Arc<Vec<std::ops::Range<usize>>> = match ctx.data(|d| d.get_temp(key)) {
            Some(v) => v,
            None => {
                let v = std::sync::Arc::new(designcraft_engine::cmd::spelling::misspellings(doc, story, &doc.user_words));
                ctx.data_mut(|d| d.insert_temp(key, v.clone()));
                v
            }
        };
        if bad.is_empty() {
            continue;
        }
        let cs = app.session.cache.get(doc, story.id, None);
        let red = Stroke::new(1.0, Color32::from_rgb(230, 30, 30));
        for ft in &cs.frames {
            let (Some((a, _)), Some(it)) = (item_canvas_xf(doc, layout, ft.frame), doc.item(ft.frame)) else { continue };
            let m = a * doc.text_xf(it);
            for l in &ft.lines {
                for r in bad.iter().filter(|r| r.start < l.range.end && r.end > l.range.start) {
                    let gs: Vec<_> = l.glyphs.iter().filter(|g| g.len > 0 && g.byte >= r.start && g.byte < r.end).collect();
                    let (Some(x0), Some(x1)) = (gs.iter().map(|g| g.x).reduce(f64::min), gs.iter().map(|g| g.x + g.adv).reduce(f64::max)) else {
                        continue;
                    };
                    let y = l.baseline + l.descent * 0.5;
                    let (p0, p1) = (xf.to_screen(m * Point::new(x0, y)), xf.to_screen(m * Point::new(x1, y)));
                    // Screen direction of the text's own "down", so the wave hangs below the baseline in rotated, flipped and vertical frames.
                    let down = xf.to_screen(m * Point::new(x0, y + 1.0)) - p0;
                    painter.add(egui::Shape::line(squiggle_points(p0, p1, down), red));
                }
            }
        }
    }
}

/// Zigzag points for a spelling squiggle from `p0` to `p1` (screen space): 2 px high, 4 px per wave,
/// offset along `down` (the screen direction of the text's own "down") so it follows the text frame's
/// rotation and flips.
pub(super) fn squiggle_points(p0: Pos2, p1: Pos2, down: egui::Vec2) -> Vec<Pos2> {
    let d = p1 - p0;
    let n = (d.length() / 2.0).max(1.0) as usize;
    let len = down.length();
    let off = if len > 1e-6 { down / len } else { egui::vec2(0.0, 1.0) };
    (0..=n)
        .map(|k| {
            let wave = if k % 2 == 0 { 0.0 } else { 2.0 };
            p0 + d * (k as f32 / n as f32) + off * wave
        })
        .collect()
}

/// Plain text of the current text selection (story markers resolved to readable characters).
pub fn selected_text(app: &DesignApp) -> Option<String> {
    let st = app.session.active()?;
    let t = st.selection.text?;
    let story = st.doc.text_story(t.story, t.cell)?;
    let s = story.slice(t.range());
    if s.is_empty() {
        return None;
    }
    Some(s.replace(designcraft_doc::story::FORCED_LINE_BREAK, "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squiggle_horizontal_offsets_down() {
        let pts = squiggle_points(pos2(0.0, 10.0), pos2(20.0, 10.0), egui::vec2(0.0, 1.0));
        assert_eq!(pts.len(), 11);
        assert!((pts[0].y - 10.0).abs() < 1e-4);
        assert!((pts[1].y - 12.0).abs() < 1e-4);
        assert!((pts[1].x - 2.0).abs() < 1e-4);
    }

    #[test]
    fn squiggle_follows_rotation() {
        // Frame rotated 90 degrees: the line runs down the screen and the text's "down" points left,
        // so the wave must move sideways, not along y.
        let pts = squiggle_points(pos2(10.0, 0.0), pos2(10.0, 20.0), egui::vec2(-3.0, 0.0));
        assert_eq!(pts.len(), 11);
        assert!((pts[1].y - 2.0).abs() < 1e-4);
        assert!((pts[1].x - 8.0).abs() < 1e-4);
        assert!((pts[0].x - 10.0).abs() < 1e-4);
    }

    #[test]
    fn squiggle_follows_horizontal_flip() {
        // A horizontally flipped frame runs the word right to left; the wave still hangs below it.
        let pts = squiggle_points(pos2(20.0, 10.0), pos2(0.0, 10.0), egui::vec2(0.0, 1.0));
        assert_eq!(pts.len(), 11);
        assert!((pts[1].x - 18.0).abs() < 1e-4);
        assert!((pts[1].y - 12.0).abs() < 1e-4);
        assert!(pts[10].x.abs() < 1e-4);
    }
}
