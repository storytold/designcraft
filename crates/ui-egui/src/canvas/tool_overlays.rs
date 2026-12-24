use super::frames::{item_canvas_xf, selection_color};
use super::marks::{LIVE_CORNER, MEASURE_BG, MEASURE_TEXT, SMART_GUIDE};
use super::page_decor::dashed;
use super::render::c32;
use super::{
    CanvasLayout, Color32, Content, DesignApp, Document, Overlay, OverlayRole, Point, Pos2, Rect, Stroke, StrokeKind, Tokens, Xf, pos2, vec2,
};

/// Width in screen pixels of the outline round the table cell the loaded place cursor places into,
/// wider than other previews so the target reads without its colour.
const PLACE_TARGET_WIDTH: f32 = 2.0;

/// The colour a tool's preview line or path is drawn in.
fn overlay_color(role: OverlayRole) -> Color32 {
    match role {
        OverlayRole::Selection | OverlayRole::PlaceTarget => super::marks::SELECTION,
        OverlayRole::Layer(rgb) => c32(rgb),
        OverlayRole::ObjectDefault => super::marks::OBJECT_PREVIEW,
        OverlayRole::StrokeDefault => super::marks::STROKE_PREVIEW,
        OverlayRole::Erase => super::marks::ERASE,
        OverlayRole::MarkedText | OverlayRole::GradientAxis => Color32::BLACK,
    }
}

/// The active tool's overlays. `hovered`: the pointer is over this canvas; the place cursor's
/// target outline follows the pointer, so it shows only then (tools hear no pointer leaving).
pub(super) fn draw_tool_overlays(app: &mut DesignApp, painter: &egui::Painter, xf: &Xf, hovered: bool) {
    if let (Some((z, c)), Some(rect)) = (app.power_zoom, app.canvas_rect) {
        // The view that releasing returns to.
        let (w, h) = (rect.width() as f64 / z, rect.height() as f64 / z);
        let r = xf.rect(designcraft_geom::Rect::new(c.x - w / 2.0, c.y - h / 2.0, c.x + w / 2.0, c.y + h / 2.0));
        painter.rect_stroke(r, 0.0, egui::Stroke::new(1.5, super::marks::PAGE_TOOL), egui::StrokeKind::Middle);
    }
    let tok = Tokens::get(painter.ctx());
    let ov = app.session.overlays(app.view_info());
    let doc = app.session.active().map(|st| st.doc.clone());
    let layout = app.session.layout();
    let sel_color = selection_color(app);
    for o in ov {
        match o {
            Overlay::Marquee(r) => {
                let r = xf.rect(r);
                painter.rect_filled(r, 0.0, super::marks::MARQUEE_FILL);
                for (a, b) in [
                    (r.left_top(), r.right_top()),
                    (r.right_top(), r.right_bottom()),
                    (r.right_bottom(), r.left_bottom()),
                    (r.left_bottom(), r.left_top()),
                ] {
                    dashed(painter, a, b, Stroke::new(1.0, super::marks::MARQUEE_DASH), 3.0, 3.0);
                }
            }
            Overlay::Measure { p, text } => {
                let s = xf.to_screen(p) + vec2(14.0, 14.0);
                let g = painter.layout_no_wrap(text, egui::FontId::proportional(11.0), tok.readout_text);
                let r = Rect::from_min_size(s, g.size() + vec2(10.0, 6.0));
                painter.rect_filled(r, 3.0, tok.readout_bg);
                painter.galley(r.min + vec2(5.0, 3.0), g, tok.readout_text);
            }
            Overlay::Line { a, b, role, dashed: d } => {
                let st = Stroke::new(1.0, overlay_color(role));
                if d {
                    dashed(painter, xf.to_screen(a), xf.to_screen(b), st, 3.0, 3.0);
                } else {
                    painter.line_segment([xf.to_screen(a), xf.to_screen(b)], st);
                }
            }
            Overlay::Guide { a, b } => {
                painter.line_segment([xf.to_screen(a), xf.to_screen(b)], Stroke::new(1.0, SMART_GUIDE));
            }
            Overlay::Gap { a, b, label } => {
                let (a, b) = (xf.to_screen(a), xf.to_screen(b));
                painter.line_segment([a, b], Stroke::new(1.0, SMART_GUIDE));
                let s = a + (b - a) * 0.5;
                let g = painter.layout_no_wrap(label, egui::FontId::proportional(11.0), MEASURE_TEXT);
                let r = Rect::from_min_size(s, g.size() + vec2(10.0, 6.0));
                painter.rect_filled(r, 3.0, MEASURE_BG);
                painter.galley(r.min + vec2(5.0, 3.0), g, MEASURE_TEXT);
            }
            Overlay::GapArea { rect, vertical } => {
                if hovered || app.session.tool_busy() {
                    draw_gap_area(painter, xf, rect, vertical);
                }
            }
            Overlay::Path { role: OverlayRole::PlaceTarget, .. } if !hovered => {}
            Overlay::Path { path, role, dashed: d } => {
                let width = if role == OverlayRole::PlaceTarget { PLACE_TARGET_WIDTH } else { 1.0 };
                draw_path_overlay(painter, xf, &path, Stroke::new(width, overlay_color(role)), d);
            }
            Overlay::ContentGhost(id) => {
                if let Some(doc) = &doc {
                    draw_content_ghost(painter, xf, doc, &layout, id);
                }
            }
            Overlay::LiveCornerWidget(p) => {
                let r = Rect::from_center_size(xf.to_screen(p), vec2(6.0, 6.0));
                painter.rect_filled(r, 0.0, LIVE_CORNER);
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, sel_color), StrokeKind::Inside);
            }
            Overlay::LiveCornerDiamond(p) => {
                let c = xf.to_screen(p);
                let h = 4.5;
                let pts = vec![c + vec2(0.0, -h), c + vec2(h, 0.0), c + vec2(0.0, h), c + vec2(-h, 0.0)];
                painter.add(egui::Shape::convex_polygon(pts, LIVE_CORNER, Stroke::new(1.0, sel_color)));
            }
            Overlay::PageHandles(r) => {
                // The Page tool's selected page: outline and eight handles, as InDesign draws them.
                let r = xf.rect(r);
                let col = super::marks::SELECTION;
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, col), StrokeKind::Middle);
                for i in (0..9).filter(|i| *i != 4) {
                    let c = pos2(r.min.x + r.width() * (i % 3) as f32 / 2.0, r.min.y + r.height() * (i / 3) as f32 / 2.0);
                    let h = Rect::from_center_size(c, vec2(7.0, 7.0));
                    painter.rect_filled(h, 0.0, super::marks::HANDLE_FILL);
                    painter.rect_stroke(h, 0.0, Stroke::new(1.0, col), StrokeKind::Inside);
                }
            }
            Overlay::Tag { p, text } => {
                let text = crate::i18n::tr(&app.ui.language, &text).to_owned();
                let s = xf.to_screen(p);
                let g = painter.layout_no_wrap(text, egui::FontId::proportional(10.0), MEASURE_TEXT);
                let r = Rect::from_min_size(s - vec2(0.0, g.size().y + 4.0), g.size() + vec2(8.0, 4.0));
                painter.rect_filled(r, 2.0, MEASURE_BG);
                painter.rect_stroke(r, 2.0, Stroke::new(1.0, super::marks::SELECTION), StrokeKind::Inside);
                painter.galley(r.min + vec2(4.0, 2.0), g, MEASURE_TEXT);
            }
            Overlay::Tip { p, text } => {
                let text = crate::i18n::tr(&app.ui.language, &text).to_owned();
                let s = xf.to_screen(p) + vec2(14.0, 14.0);
                let g = painter.layout(text, egui::FontId::proportional(11.0), MEASURE_TEXT, 260.0);
                let r = Rect::from_min_size(s, g.size() + vec2(10.0, 6.0));
                painter.rect_filled(r, 3.0, MEASURE_BG);
                painter.galley(r.min + vec2(5.0, 3.0), g, MEASURE_TEXT);
            }
            Overlay::LiquidPins { object, page, pins, resize } => draw_liquid_pins(painter, xf.rect(object), xf.rect(page), pins, resize),
        }
    }
}

/// Highlighted area of modification for the Gap tool: shaded bar across the whole gap, crisp
/// border, and double-headed arrows showing the movement axis when the bar is wide enough.
fn draw_gap_area(painter: &egui::Painter, xf: &Xf, rect: designcraft_geom::Rect, vertical: bool) {
    let mut r = xf.rect(rect);
    if !(r.min.x.is_finite() && r.min.y.is_finite() && r.max.x.is_finite() && r.max.y.is_finite()) {
        return;
    }
    let screen_vertical = vertical ^ (xf.rot % 2 == 1);
    // Keep hairline gaps visible on screen even when zoomed out.
    if screen_vertical && r.width() < 2.0 {
        let cx = r.center().x;
        r.min.x = cx - 1.0;
        r.max.x = cx + 1.0;
    } else if !screen_vertical && r.height() < 2.0 {
        let cy = r.center().y;
        r.min.y = cy - 1.0;
        r.max.y = cy + 1.0;
    }
    painter.rect_filled(r, 0.0, super::marks::GAP_HIGHLIGHT_FILL);
    // Dual-tone border (white outer halo + dark inner stroke) so the highlight keeps >= 3:1
    // contrast over white paper, dark backgrounds, mid-tones, and both themes.
    painter.rect_stroke(r, 0.0, Stroke::new(1.0, super::marks::GAP_HIGHLIGHT_HALO), StrokeKind::Outside);
    painter.rect_stroke(r, 0.0, Stroke::new(1.0, super::marks::GAP_HIGHLIGHT_STROKE), StrokeKind::Inside);
    // Non-colour directional cue inside the highlighted bar (horizontal arrows for a vertical
    // gap, vertical arrows for a horizontal gap).
    let span = if screen_vertical { r.width() } else { r.height() };
    let cross = if screen_vertical { r.height() } else { r.width() };
    if span >= 10.0 && cross >= 10.0 {
        let c = r.center();
        let half = (span * 0.35).clamp(4.0, 9.0);
        let head = (half * 0.5).clamp(2.5, 4.0);
        let (axis, perp) = if screen_vertical { (vec2(1.0, 0.0), vec2(0.0, 1.0)) } else { (vec2(0.0, 1.0), vec2(1.0, 0.0)) };
        let a = c - axis * half;
        let b = c + axis * half;
        let left_head = [a + axis * head - perp * head, a, a + axis * head + perp * head];
        let right_head = [b - axis * head - perp * head, b, b - axis * head + perp * head];
        for stroke in [Stroke::new(2.5, super::marks::GAP_HIGHLIGHT_HALO), Stroke::new(1.25, super::marks::GAP_HIGHLIGHT_INK)] {
            painter.line_segment([a, b], stroke);
            painter.add(egui::Shape::line(left_head.to_vec(), stroke));
            painter.add(egui::Shape::line(right_head.to_vec(), stroke));
        }
    }
}

/// A path overlay (canvas coordinates; the Pencil's stroke while drawing, the Smooth and Erase
/// drags) as screen polylines, its curves flattened to about a quarter of a screen pixel.
fn draw_path_overlay(painter: &egui::Painter, xf: &Xf, path: &designcraft_geom::BezPath, stroke: Stroke, dashed_line: bool) {
    use designcraft_geom::PathEl;
    let mut runs: Vec<Vec<Pos2>> = Vec::new();
    designcraft_geom::kurbo::flatten(path, 0.25 / xf.zoom.max(1e-9), |el| match el {
        PathEl::MoveTo(p) => runs.push(vec![xf.to_screen(p)]),
        PathEl::LineTo(p) => {
            if let Some(run) = runs.last_mut() {
                run.push(xf.to_screen(p));
            }
        }
        PathEl::ClosePath => {
            if let Some(run) = runs.last_mut()
                && let Some(&first) = run.first()
            {
                run.push(first);
            }
        }
        // Flattening yields only moves, lines and closes.
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
    });
    for run in runs.into_iter().filter(|r| r.len() >= 2) {
        if dashed_line {
            painter.extend(egui::Shape::dashed_line(&run, stroke, 3.0, 3.0));
        } else {
            painter.add(egui::Shape::line(run, stroke));
        }
    }
}

/// A frame's whole content drawn faintly over the canvas, the part outside the frame included,
/// with its bounds outlined (while the content moves inside the frame).
fn draw_content_ghost(painter: &egui::Painter, xf: &Xf, doc: &Document, layout: &CanvasLayout, id: designcraft_doc::ItemId) {
    let Some(it) = doc.item(id) else { return };
    let Some((a, _)) = item_canvas_xf(doc, layout, id) else { return };
    let outline = Stroke::new(1.0, Color32::from_rgb(196, 111, 43));
    let Content::Graphic(g) = &it.content else {
        for c in it.children() {
            let r = xf.rect((a * it.xf).transform_rect_bbox(c.bounds()));
            painter.rect_stroke(r, 0.0, outline, StrokeKind::Middle);
        }
        return;
    };
    let m = a * it.xf * g.xf;
    let (w, h) = g.size;
    let corners = [Point::new(0.0, 0.0), Point::new(w, 0.0), Point::new(w, h), Point::new(0.0, h)].map(|p| xf.to_screen(m * p));
    if corners.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return;
    }
    if let Some(tex) = ghost_texture(painter.ctx(), doc, g) {
        let mut mesh = egui::Mesh::with_texture(tex.id());
        let tint = Color32::from_white_alpha(90);
        for (p, uv) in corners.iter().zip([pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)]) {
            mesh.vertices.push(egui::epaint::Vertex { pos: *p, uv, color: tint });
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3]);
        painter.add(egui::Shape::mesh(mesh));
    }
    painter.add(egui::Shape::closed_line(corners.to_vec(), outline));
}

/// A screen-resolution proxy of a placed graphic for the ghost, cached per asset.
fn ghost_texture(ctx: &egui::Context, doc: &Document, g: &designcraft_doc::Graphic) -> Option<egui::TextureHandle> {
    let asset = doc.assets.get(&g.asset)?;
    // A 72 ppi proxy is enough for a faint preview.
    super::proxy_texture(ctx, "content_ghost", &asset.data, asset.page, g.size.0, 1.0, 4096)
}

/// An object's liquid controls on an object-based page, as InDesign draws them in orange: a
/// dashed line across the object for width and height with a padlock (closed: locked), and a pin
/// outside each edge (pinned: a line to the page edge).
fn draw_liquid_pins(painter: &egui::Painter, o: Rect, page: Rect, pins: [bool; 4], resize: [bool; 2]) {
    let col = Color32::from_rgb(178, 88, 18);
    let st = Stroke::new(1.5, col);
    let c = o.center();
    let mids = [pos2(c.x, o.min.y), pos2(o.max.x, c.y), pos2(c.x, o.max.y), pos2(o.min.x, c.y)];
    // The width and height lines between the edges' middles.
    for (a, b) in [(mids[3], mids[1]), (mids[0], mids[2])] {
        dashed(painter, a, b, Stroke::new(1.0, col), 3.0, 3.0);
    }
    for m in mids {
        painter.circle_filled(m, 3.5, col);
    }
    let (po, lo) = (designcraft_tools::PIN_OFFSET_PX as f32, designcraft_tools::LOCK_OFFSET_PX as f32);
    let outward = [vec2(0.0, -1.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(-1.0, 0.0)];
    let edge = [pos2(c.x, page.min.y), pos2(page.max.x, c.y), pos2(c.x, page.max.y), pos2(page.min.x, c.y)];
    for i in 0..4 {
        if pins[i] {
            painter.line_segment([mids[i], edge[i]], st);
            painter.circle_filled(edge[i], 4.0, col);
        } else {
            painter.circle_stroke(mids[i] + outward[i] * po, 4.0, st);
        }
    }
    // Padlocks: the width lock right of the centre, the height lock above it.
    for (at, locked) in [(c + vec2(lo, 0.0), !resize[0]), (c + vec2(0.0, -lo), !resize[1])] {
        let body = Rect::from_center_size(at + vec2(0.0, 2.0), vec2(8.0, 6.0));
        painter.rect_filled(body.expand(1.0), 1.0, super::marks::HANDLE_FILL);
        painter.rect_filled(body, 1.0, col);
        // The shackle: over the body when locked, swung open when not.
        let base = if locked { body.center().x } else { body.center().x + 3.0 };
        let pts: Vec<_> = (0..=8)
            .map(|k| {
                let a = std::f32::consts::PI * k as f32 / 8.0;
                pos2(base - 2.6 * a.cos(), body.min.y - 3.0 * a.sin())
            })
            .collect();
        painter.add(egui::Shape::line(pts, Stroke::new(1.3, col)));
    }
}

#[cfg(test)]
mod pencil_preview_tests {
    use egui::{Pos2, pos2, vec2};

    /// Lines painted in `color` (egui paths) and the points they pass through.
    fn lines_in(h: &egui_kittest::Harness<'static, crate::test_window::Window>, color: egui::Color32) -> Vec<Vec<Pos2>> {
        fn walk(s: &egui::Shape, color: egui::Color32, out: &mut Vec<Vec<Pos2>>) {
            match s {
                egui::Shape::Path(p) if p.stroke.color == egui::epaint::ColorMode::Solid(color) && p.points.len() >= 2 => out.push(p.points.clone()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, color, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        h.output().shapes.iter().for_each(|s| walk(&s.shape, color, &mut out));
        out
    }

    #[test]
    fn the_pencil_stroke_shows_while_drawing() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({})).unwrap();
        app.run("tool.select", serde_json::json!({"tool": "pencil"})).unwrap();
        let mut h = crate::test_window::open(app, vec2(1400.0, 900.0));
        let doc = &h.state().app.session.doc().unwrap().doc;
        let layer = doc.layers[0].color;
        let color = egui::Color32::from_rgb(layer[0], layer[1], layer[2]);
        let items = |h: &egui_kittest::Harness<'static, crate::test_window::Window>| h.state().app.session.doc().unwrap().doc.spreads[0].items.len();
        let before = items(&h);
        // Press on the page and drag, without letting go.
        let start = pos2(520.0, 380.0);
        h.hover_at(start);
        h.drag_at(start);
        h.run_steps(2);
        let path: Vec<Pos2> = (1..=12).map(|i| start + vec2(i as f32 * 12.0, (i as f32 * 0.6).sin() * 30.0)).collect();
        for p in &path {
            h.hover_at(*p);
            h.run_steps(1);
        }
        let drawn = lines_in(&h, color);
        let stroke = drawn.iter().max_by_key(|l| l.len()).expect("the stroke is painted while the button is down");
        let near = |a: Pos2, b: Pos2| (a - b).length() < 2.0;
        assert!(near(stroke[0], start), "it starts where the press was: {:?}", stroke[0]);
        assert!(path.iter().all(|p| stroke.iter().any(|q| near(*p, *q))), "it follows the pointer: {stroke:?}");
        assert_eq!(items(&h), before, "nothing is made before the release");
        // Letting go makes the path and ends the preview.
        h.drop_at(*path.last().unwrap());
        h.run_steps(3);
        assert_eq!(items(&h), before + 1);
        let app = &mut h.state_mut().app;
        let view = app.view_info();
        assert!(app.session.overlays(view).is_empty(), "the preview is gone");
    }

    fn filled_rects_in(h: &egui_kittest::Harness<'static, crate::test_window::Window>, color: egui::Color32) -> Vec<egui::Rect> {
        fn walk(s: &egui::Shape, color: egui::Color32, out: &mut Vec<egui::Rect>) {
            match s {
                egui::Shape::Rect(r) if r.fill == color => out.push(r.rect),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, color, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        h.output().shapes.iter().for_each(|s| walk(&s.shape, color, &mut out));
        out
    }

    fn stroked_rects_in(h: &egui_kittest::Harness<'static, crate::test_window::Window>, color: egui::Color32) -> Vec<egui::Rect> {
        fn walk(s: &egui::Shape, color: egui::Color32, out: &mut Vec<egui::Rect>) {
            match s {
                egui::Shape::Rect(r) if r.stroke.color == color => out.push(r.rect),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, color, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        h.output().shapes.iter().for_each(|s| walk(&s.shape, color, &mut out));
        out
    }

    fn contrast(a: egui::Color32, b: egui::Color32) -> f64 {
        let lum = |c: egui::Color32| {
            let ch = |u: u8| {
                let s = f64::from(u) / 255.0;
                if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
        };
        let (l1, l2) = (lum(a), lum(b));
        (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
    }

    #[test]
    fn gap_tool_hover_paints_highlighted_area_and_clears_off_gap() {
        let stroke = super::super::marks::GAP_HIGHLIGHT_STROKE;
        let ink = super::super::marks::GAP_HIGHLIGHT_INK;
        let halo = super::super::marks::GAP_HIGHLIGHT_HALO;
        assert!(contrast(stroke, halo) >= 4.5);
        assert!(contrast(ink, halo) >= 4.5);
        for bg in [egui::Color32::WHITE, egui::Color32::BLACK, egui::Color32::from_gray(40), egui::Color32::from_gray(128)] {
            assert!(contrast(stroke, bg).max(contrast(halo, bg)) >= 3.0, "dual-tone border contrast >= 3:1 over {bg:?}");
        }

        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({})).unwrap();
        let bg_id = app.run("frame.create", serde_json::json!({"rect": [0, 0, 500, 500]})).unwrap()["id"].as_u64().unwrap();
        app.run("object.fill", serde_json::json!({"swatch": "[Black]", "ids": [bg_id]})).unwrap();
        app.run("object.lock", serde_json::json!({"ids": [bg_id]})).unwrap();
        for rect in [[100, 100, 200, 200], [220, 100, 320, 200], [100, 220, 200, 320], [220, 220, 320, 320]] {
            app.run("frame.create", serde_json::json!({"rect": rect})).unwrap();
        }
        app.run("tool.select", serde_json::json!({"tool": "gap"})).unwrap();
        let mut h = crate::test_window::open(app, vec2(1400.0, 900.0));
        h.run_steps(2);
        let screen_pt = |h: &mut egui_kittest::Harness<'static, crate::test_window::Window>, x: f64, y: f64| {
            let app = &h.state().app;
            let rect = app.canvas_rect.expect("canvas rect");
            let v = app.view().expect("view");
            let xf = super::Xf::new(rect, v);
            let p = app.session.layout().to_canvas(designcraft_doc::SpreadRef::Doc(0), designcraft_geom::Point::new(x, y));
            xf.to_screen(p)
        };

        for mode in ["light", "dark"] {
            h.state_mut().app.run("window.appearanceMode", serde_json::json!({"mode": mode})).unwrap();
            h.run_steps(2);
            let pasteboard = super::Tokens::get(&h.ctx).pasteboard;
            assert!(contrast(stroke, pasteboard).max(contrast(halo, pasteboard)) >= 3.0, "contrast over {mode} pasteboard {pasteboard:?}");

            // Hovering over the vertical gap on a dark background paints the fill and dual-tone border spanning both rows.
            let gap_pt = screen_pt(&mut h, 210.0, 150.0);
            h.hover_at(gap_pt);
            h.run_steps(2);
            let rects = filled_rects_in(&h, super::super::marks::GAP_HIGHLIGHT_FILL);
            assert_eq!(rects.len(), 1, "expected one gap highlight rect in {mode} mode: {rects:?}");
            assert_eq!(stroked_rects_in(&h, halo).len(), 1, "expected white halo border in {mode} mode");
            assert_eq!(stroked_rects_in(&h, stroke).len(), 1, "expected dark stroke border in {mode} mode");
            let top_row_h = (screen_pt(&mut h, 210.0, 200.0).y - screen_pt(&mut h, 210.0, 100.0).y).abs();
            assert!(rects[0].height() > top_row_h * 1.5, "highlight should span both rows: {:?} vs single row {top_row_h}", rects[0]);
            assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal);
        }

        // Quarter-turn view rotation flips the resize cursor axis to match the rotated highlight.
        h.state_mut().app.view_mut().expect("view").rotation = 1;
        h.run_steps(1);
        let rot_gap_pt = screen_pt(&mut h, 210.0, 150.0);
        h.hover_at(rot_gap_pt);
        h.run_steps(2);
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeVertical);

        // Moving onto a frame removes the highlight.
        h.state_mut().app.view_mut().expect("view").rotation = 0;
        h.run_steps(1);
        let inside_pt = screen_pt(&mut h, 150.0, 150.0);
        h.hover_at(inside_pt);
        h.run_steps(2);
        assert!(filled_rects_in(&h, super::super::marks::GAP_HIGHLIGHT_FILL).is_empty());
    }
}
