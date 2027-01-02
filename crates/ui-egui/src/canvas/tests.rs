use designcraft_doc::{MAX_BASELINES, baseline_grid_lines};
use designcraft_geom::Unit;
use egui_kittest::{Harness, kittest::Queryable};

use super::rulers::{RULER_UNITS, ruler_units};
use super::text_overlay::{ProofScope, dynamic_misspellings, inverse_under};
use super::*;
use crate::test_clipboard::{copy_elsewhere, fake_clipboard};

/// H (歯) joins the ruler menus with Show CJK Features only, as in InDesign's Japanese ruler
/// list; 級 (Q) is a text-size unit and never a ruler unit. #1074's English lists stay.
#[test]
fn ruler_menus_offer_h_with_show_cjk_features() {
    assert_eq!(ruler_units(false, None), RULER_UNITS.to_vec());
    assert!(!ruler_units(false, None).contains(&Unit::Q));
    let units = ruler_units(true, None);
    assert_eq!(units.len(), RULER_UNITS.len() + 1);
    assert_eq!(&units[..RULER_UNITS.len()], &RULER_UNITS[..]);
    assert_eq!(&units[RULER_UNITS.len()..], &[Unit::Ha][..]);
    assert!(!units.contains(&Unit::Q), "InDesign's Japanese ruler list has 歯, not 級: {units:?}");
    // A document already in Q or H keeps its unit, and the menu never repeats one.
    for cjk in [false, true] {
        let units = ruler_units(cjk, Some(Unit::Q));
        assert_eq!(units.iter().filter(|u| **u == Unit::Q).count(), 1);
        assert_eq!(*units.last().unwrap(), Unit::Q, "a document's Q stays at the end of the list");
        assert_eq!(units.len(), RULER_UNITS.len() + 1 + usize::from(cjk), "Q is never one of the ruler's own units");
        let units = ruler_units(cjk, Some(Unit::Ha));
        assert_eq!(units.iter().filter(|u| **u == Unit::Ha).count(), 1);
        assert_eq!(*units.last().unwrap(), Unit::Ha, "the CJK list keeps its InDesign order");
        assert_eq!(units.len(), RULER_UNITS.len() + 1, "H is in the CJK list and appended for English menus");
        let units = ruler_units(cjk, Some(Unit::Points));
        assert_eq!(units.len(), if cjk { RULER_UNITS.len() + 1 } else { RULER_UNITS.len() });
    }
    // The gate follows the Japanese interface, as every other CJK-only feature does.
    let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    assert!(!crate::cjk_features(&app));
    assert_eq!(ruler_units(crate::cjk_features(&app), None), RULER_UNITS.to_vec());
    app.ui.language = "ja".into();
    assert!(crate::cjk_features(&app));
    let units = ruler_units(crate::cjk_features(&app), None);
    assert!(units.contains(&Unit::Ha) && !units.contains(&Unit::Q), "{units:?}");
    app.session.prefs.cjk_features = Some(false);
    assert!(!crate::cjk_features(&app), "the explicit preference wins over the interface language");
    assert_eq!(ruler_units(crate::cjk_features(&app), None), RULER_UNITS.to_vec());
}

/// A place-cursor drag past its 3-point threshold but short of egui's drag distance previews
/// a frame, and the release places that frame: what's shown is what lands.
#[test]
fn a_short_place_cursor_drag_places_the_frame_it_previews() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    app.run("place.load", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "a.png"})).unwrap();
    let mut h = crate::test_window::builder().with_size(vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(6);
    let (from, slot) = {
        let app = h.state();
        let layout = CanvasLayout::new(&app.session.doc().unwrap().doc, false);
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        (xf.to_screen(layout.slots[0].xf * Point::new(200.0, 200.0)), layout.slots[0].xf)
    };
    // About 5.4 points: past the place cursor's 3, short of egui's 6.
    let to = from + vec2(4.5, 3.0);
    assert!((to - from).length() < h.ctx.options(|o| o.input_options.max_click_dist));
    h.hover_at(from);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    let vi = h.state().view_info();
    let preview = h
        .state_mut()
        .session
        .overlays(vi)
        .into_iter()
        .find_map(|o| match o {
            designcraft_tools::Overlay::Marquee(r) => Some(r),
            _ => None,
        })
        .expect("the frame is previewed");
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    let placed = h.state().session.doc().unwrap().doc.spreads[0].items.last().expect("placed").bounds();
    let shown = slot.inverse().transform_rect_bbox(preview);
    for (a, b) in [(placed.x0, shown.x0), (placed.y0, shown.y0), (placed.x1, shown.x1), (placed.y1, shown.y1)] {
        assert!((a - b).abs() < 0.01, "placed {placed:?}, previewed {shown:?}");
    }
}

/// Dragging with several images loaded lets arrow keys add rows and columns and Cmd/Ctrl+arrow
/// keys adjust column and row gaps; the previewed grid matches the placed frames on release.
#[test]
fn place_cursor_grid_drag_adjusts_rows_columns_and_spacing_in_canvas() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let files: Vec<_> = (0..4)
        .map(|i| {
            let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![50 + i * 40; 40 * 20 * 4] }.to_png();
            json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": format!("{i}.png")})
        })
        .collect();
    app.run("place.load", json!({"files": files})).unwrap();
    let mut h = crate::test_window::builder().with_size(vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(6);
    let (from, to, slot) = {
        let app = h.state();
        let layout = CanvasLayout::new(&app.session.doc().unwrap().doc, false);
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        (xf.to_screen(layout.slots[0].xf * Point::new(100.0, 100.0)), xf.to_screen(layout.slots[0].xf * Point::new(300.0, 300.0)), layout.slots[0].xf)
    };
    let send_key = |h: &mut egui_kittest::Harness<'_, DesignApp>, key: egui::Key, modifiers: egui::Modifiers| {
        h.event(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
        h.event(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
        h.run_steps(1);
    };
    h.hover_at(from);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    // Add one column and one row (2x2 grid), then widen column gap and narrow row gap with Cmd/Ctrl.
    send_key(&mut h, egui::Key::ArrowRight, egui::Modifiers::NONE);
    send_key(&mut h, egui::Key::ArrowUp, egui::Modifiers::NONE);
    for _ in 0..4 {
        send_key(&mut h, egui::Key::ArrowRight, egui::Modifiers::COMMAND);
    }
    for _ in 0..2 {
        send_key(&mut h, egui::Key::ArrowDown, egui::Modifiers::COMMAND);
    }
    let vi = h.state().view_info();
    let preview: Vec<_> = h
        .state_mut()
        .session
        .overlays(vi)
        .into_iter()
        .filter_map(|o| match o {
            designcraft_tools::Overlay::Marquee(r) => Some(slot.inverse().transform_rect_bbox(r)),
            _ => None,
        })
        .collect();
    assert_eq!(preview.len(), 4, "expected 2x2 grid preview");
    assert!(preview[1].x0 - preview[0].x1 > preview[2].y0 - preview[0].y1, "column gap widened beyond row gap");

    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    let items = &h.state().session.doc().unwrap().doc.spreads[0].items;
    assert_eq!(items.len(), 4);
    for (item, shown) in items.iter().zip(&preview) {
        let placed = item.bounds();
        for (a, b) in [(placed.x0, shown.x0), (placed.y0, shown.y0), (placed.x1, shown.x1), (placed.y1, shown.y1)] {
            assert!((a - b).abs() < 0.01, "placed {placed:?}, previewed {shown:?}");
        }
    }
}

#[test]
fn a_press_after_a_drag_is_not_a_double_click() {
    let (delay, dist) = (0.3, 6.0);
    let press = |last, x: f32, now| press_count(last, pos2(x, 0.0), now, delay, dist);
    // Click, click: a double click.
    let n = press(None, 0.0, 0.0);
    let up = release_clicks(Clicks { at: f64::NEG_INFINITY, pos: pos2(0.0, 0.0), n }, pos2(0.0, 0.0), 0.1, dist);
    assert_eq!(press(Some(up), 1.0, 0.2), 2);
    // A drag from 0 to 100, then a fast press where it started or where it ended: a single click.
    let up = release_clicks(Clicks { at: f64::NEG_INFINITY, pos: pos2(0.0, 0.0), n: 1 }, pos2(100.0, 0.0), 0.1, dist);
    assert_eq!(press(Some(up), 0.0, 0.2), 1);
    assert_eq!(press(Some(up), 100.0, 0.2), 1);
    // Too slow: a single click.
    let up = release_clicks(Clicks { at: f64::NEG_INFINITY, pos: pos2(0.0, 0.0), n: 1 }, pos2(0.0, 0.0), 0.1, dist);
    assert_eq!(press(Some(up), 0.0, 1.0), 1);
}

/// The shapes the canvas paints for a new document with every spread in view, after two frames
/// (the first lays out).
fn canvas_shapes(app: &mut DesignApp) -> Vec<egui::epaint::ClippedShape> {
    let ctx = crate::test_window::context();
    let mut shapes = Vec::new();
    for _ in 0..2 {
        shapes = canvas_frame_shapes(app, &ctx);
        if let Some(rect) = app.canvas_rect {
            fit(app, rect, "all");
        }
    }
    shapes
}

/// One frame of the canvas alone in a 1440 by 900 window: the shapes it paints.
fn canvas_frame_shapes(app: &mut DesignApp, ctx: &egui::Context) -> Vec<egui::epaint::ClippedShape> {
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() };
    let mut out = ctx.run_ui(raw, |ui| show(app, ui));
    out.textures_delta.clear();
    out.shapes
}

/// The spine-coloured vertical hairlines at screen x `x` that run the full height of `page`
/// (the spine of one spread shares its x with the pages of the spreads above and below it).
fn vertical_lines_at(shapes: &[egui::epaint::ClippedShape], x: f32, page: Rect) -> usize {
    let spine = super::marks::PAGE_EDGE;
    shapes
        .iter()
        .filter(|c| match &c.shape {
            egui::Shape::LineSegment { points: [a, b], stroke } => {
                stroke.color == spine
                    && (a.x - x).abs() < 0.01
                    && (b.x - x).abs() < 0.01
                    && a.y.min(b.y) <= page.min.y + 0.01
                    && a.y.max(b.y) >= page.max.y - 0.01
            }
            _ => false,
        })
        .count()
}

#[test]
fn a_spread_shows_a_spine_line_between_its_pages() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({"pages": 3, "facingPages": true})).unwrap();
    let shapes = canvas_shapes(&mut app);
    let st = app.session.active().unwrap();
    let layout = CanvasLayout::new(&st.doc, false);
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    // One spine at each edge two pages of a spread share, the full page height, and none
    // at the outer edges of a spread or around a page on a spread of its own.
    let mut pairs = 0;
    for (si, sp) in st.doc.spreads.iter().enumerate() {
        let first = st.doc.first_page_of_spread(si);
        let rects: Vec<Rect> = (0..sp.pages.len()).map(|pi| xf.rect(layout.page_rect(&st.doc, first + pi).unwrap())).collect();
        for w in rects.windows(2) {
            assert!((w[0].max.x - w[1].min.x).abs() < 0.01, "pages of a spread meet");
            assert_eq!(vertical_lines_at(&shapes, w[0].max.x, w[0]), 1, "spine in spread {si}");
            pairs += 1;
        }
        let (left, right) = (rects[0], rects[rects.len() - 1]);
        assert_eq!(vertical_lines_at(&shapes, left.min.x, left), 0, "outer left edge of spread {si}");
        assert_eq!(vertical_lines_at(&shapes, right.max.x, right), 0, "outer right edge of spread {si}");
    }
    assert!(pairs > 0, "the document has a spread with two pages");
}

#[test]
fn the_spine_sits_where_the_pages_of_a_right_to_left_spread_meet() {
    // Bound right to left, the spread lists its right page first. With pages of different
    // sizes, the line must be at their shared edge, not halfway between the outer ones, and
    // run the height of the taller page, not stop at the shorter one listed first.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({"pages": 3, "facingPages": true})).unwrap();
    app.run("layout.documentSetup", serde_json::json!({"binding": "rightToLeft"})).unwrap();
    let settings = &app.session.active().unwrap().doc.settings;
    let (w, h) = (settings.page_width, settings.page_height);
    app.run("layout.pageSize", serde_json::json!({"pages": [2], "width": w * 0.6, "height": h * 0.6})).unwrap();
    let shapes = canvas_shapes(&mut app);
    let st = app.session.active().unwrap();
    let layout = CanvasLayout::new(&st.doc, false);
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let (right, left) = (xf.rect(layout.page_rect(&st.doc, 1).unwrap()), xf.rect(layout.page_rect(&st.doc, 2).unwrap()));
    assert!((left.max.x - right.min.x).abs() < 0.01, "page 3 is the left page, page 2 the right");
    assert!((left.width() - right.width()).abs() > 1.0, "the pages differ in width");
    assert!(left.height() - right.height() > 1.0, "page 3 is the taller page");
    assert_eq!(vertical_lines_at(&shapes, left.max.x, left), 1);
}

#[test]
fn the_spine_line_remains_visible_in_preview_modes() {
    for mode in [ScreenMode::Preview, ScreenMode::Presentation] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({"pages": 4, "facingPages": true})).unwrap();
        canvas_shapes(&mut app);
        app.run("view.goToPage", serde_json::json!({"page": 2})).unwrap();
        app.ui.guides = true;
        app.ui.screen_mode = mode;
        let shapes = canvas_shapes(&mut app);
        let spine_lines =
            shapes.iter().filter(|c| matches!(&c.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == super::marks::PAGE_EDGE)).count();
        assert_eq!(spine_lines, 1, "mode={mode:?}");
    }
}

/// While a page's render is on its way the page shows paper, not the black of its shadow.
#[test]
fn pages_show_paper_under_their_render() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({"pages": 3, "facingPages": true})).unwrap();
    let shapes = canvas_shapes(&mut app);
    let st = app.session.active().unwrap();
    let layout = CanvasLayout::new(&st.doc, false);
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    // The paper swatch on screen (white, as the colour settings show it).
    let [r, g, b, _] = st.doc.resolve_color(designcraft_color::swatch::PAPER, 1.0).unwrap().to_rgba8(1.0);
    let paper: Vec<Rect> = shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(s) if s.fill == Color32::from_rgb(r, g, b) => Some(s.rect),
            _ => None,
        })
        .collect();
    // Each page on its own (a spread's pages may differ in size).
    assert_eq!(paper.len(), st.doc.page_count());
    for abs in 0..st.doc.page_count() {
        let want = xf.rect(layout.page_rect(&st.doc, abs).unwrap());
        assert!(paper.iter().any(|r| (r.min - want.min).length() < 0.01 && (r.max - want.max).length() < 0.01), "page {abs}");
    }
}

/// Bleed and Slug are preview modes: like Preview they hide the guides, and what the page
/// shows widens to the bleed or the slug box. The slug guide is drawn in Normal, in its own
/// colour, beside the bleed guide.
#[test]
fn bleed_and_slug_are_preview_modes_that_show_their_area() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({"bleed": 9, "slug": 18})).unwrap();
    let strokes = |app: &mut DesignApp, want: [u8; 3]| -> usize {
        let ctx = crate::test_window::context();
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| show(app, ui));
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        let want = c32(want);
        shapes.iter().filter(|c| matches!(&c.shape, egui::Shape::Rect(s) if s.stroke.color == want)).count()
    };
    let s = app.session.active().unwrap().doc.settings.clone();
    // Normal draws every guide, the slug's among them.
    app.ui.screen_mode = ScreenMode::Normal;
    assert!(strokes(&mut app, s.margin_color) > 0, "Normal draws the margin guide");
    assert!(strokes(&mut app, s.bleed_color) > 0, "Normal draws the bleed guide");
    assert!(strokes(&mut app, s.slug_color) > 0, "Normal draws the slug guide");
    // Every preview mode hides them.
    for mode in [ScreenMode::Preview, ScreenMode::Bleed, ScreenMode::Slug, ScreenMode::Presentation] {
        app.ui.screen_mode = mode;
        assert_eq!(strokes(&mut app, s.margin_color), 0, "{mode:?} hides the margin guide");
        assert_eq!(strokes(&mut app, s.slug_color), 0, "{mode:?} hides the slug guide");
    }
}

/// A picture placed from a file carries the link badge on its frame's top edge, near the left
/// corner, as in the tutorial's chapter 10; an embedded picture has none, a missing file shows
/// the stop instead, and View › Extras hides the badges.
#[test]
fn linked_pictures_carry_the_link_badge() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snowflake.png");
    std::fs::write(&path, &png).unwrap();
    let linked = app.run("frame.create", json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
    app.run("file.place", json!({"path": path.to_string_lossy(), "frame": linked})).unwrap();
    let embedded = app.run("frame.create", json!({"rect": [72, 300, 272, 400]})).unwrap()["id"].as_u64().unwrap();
    app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "e.png", "frame": embedded})).unwrap();
    let ctx = egui::Context::default();
    let xf = Xf::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0)), &View::default());
    // The check runs off the UI thread: ask until the result for this document state is in.
    let badges = |app: &mut DesignApp, expected: &str| {
        let doc = app.session.active().unwrap().doc.clone();
        for _ in 0..1000 {
            let status = link_statuses(app, &ctx, &doc);
            if !status.is_empty() && status.values().all(|s| s == expected) {
                return link_badges(&doc, &CanvasLayout::new(&doc, false), &xf, &status);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("the link check didn't finish");
    };
    let b = badges(&mut app, "ok");
    assert_eq!(b.len(), 1, "only the linked picture: {b:?}");
    assert_eq!(b[0].1, LinkBadge::Linked);
    let doc = app.session.active().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let (a, _) = item_canvas_xf(&doc, &layout, designcraft_doc::ItemId(linked)).unwrap();
    let r = doc.item(designcraft_doc::ItemId(linked)).unwrap().bounds();
    let corner = xf.to_screen(a * Point::new(r.x0, r.y0));
    let d = b[0].0 - corner;
    assert!(d.y.abs() < 0.5 && d.x > 0.0 && d.x <= 16.5, "on the top edge near the left corner: {d:?}");
    // Rotated, the badge stays on the frame's own top edge, 16 px from its corner along it.
    app.run("transform.set", json!({"ids": [linked], "rotation": 30})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let it = doc.item(designcraft_doc::ItemId(linked)).unwrap().clone();
    let (a, _) = item_canvas_xf(&doc, &CanvasLayout::new(&doc, false), designcraft_doc::ItemId(linked)).unwrap();
    let ib = it.inner_bounds();
    let (tl, tr) = (xf.to_screen(a * it.xf * Point::new(ib.x0, ib.y0)), xf.to_screen(a * it.xf * Point::new(ib.x1, ib.y0)));
    let c = badges(&mut app, "ok")[0].0;
    let along = (tr - tl).normalized();
    let off = c - tl;
    assert!((off.dot(along) - 16.0).abs() < 0.5 && (off.x * along.y - off.y * along.x).abs() < 0.5, "on the rotated top edge: {off:?}");
    app.run("edit.undo", json!({})).unwrap();
    // A linked picture on the parent page shows its badge on the document page that shows it
    // (the first page is a right-hand one: the parent's right page).
    let px = app.session.active().unwrap().doc.parents[0].pages[1].x;
    let pf = app.run("frame.create", json!({"rect": [px + 300.0, 500, px + 400.0, 600], "spread": {"kind": "parent", "index": 0}})).unwrap()["id"]
        .as_u64()
        .unwrap();
    app.run("file.place", json!({"path": path.to_string_lossy(), "frame": pf})).unwrap();
    assert_eq!(badges(&mut app, "ok").len(), 2, "the parent page's picture too");
    // The file gone: the badge says so (the check runs again once the document changes).
    std::fs::remove_file(&path).unwrap();
    app.run("frame.create", json!({"rect": [400, 400, 420, 420]})).unwrap();
    assert_eq!(badges(&mut app, "missing")[0].1, LinkBadge::Missing);
    // View › Extras › Hide Link Badge.
    assert_eq!(crate::menus::checked(&app, "view.linkBadge", &json!({})), Some(true));
    app.run("view.linkBadge", json!({})).unwrap();
    assert!(!app.ui.link_badge);
    assert_eq!(crate::menus::checked(&app, "view.linkBadge", &json!({})), Some(false));
    // Check the drawing entry point, not just the toggle's stored value.
    let doc = app.session.active().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let paint = |app: &mut DesignApp| {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            draw_link_badges(app, ui.ctx(), ui.painter(), &doc, &layout, &xf);
        });
        output.textures_delta.clear();
        output.shapes.iter().filter(|shape| matches!(shape.shape, egui::Shape::Circle(_))).count()
    };
    assert_eq!(paint(&mut app), 0, "hidden badges draw no missing-file circles");
    app.run("view.linkBadge", json!({})).unwrap();
    assert!(paint(&mut app) > 0, "shown badges draw the missing-file circles");
}

/// The badge is editing chrome for visible artwork, so inactive object states do not show it.
#[test]
fn link_badges_follow_the_active_object_state() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.png");
    std::fs::write(&file, designcraft_render::Rendered { width: 10, height: 10, pixels: vec![200; 400] }.to_png()).unwrap();
    let mut ids = Vec::new();
    for x in [72, 300] {
        let id = app.run("frame.create", json!({"rect": [x, 72, x + 100, 172]})).unwrap()["id"].as_u64().unwrap();
        app.run("file.place", json!({"path": file, "frame": id})).unwrap();
        ids.push(id);
    }
    let group = app.run("object.group", json!({"ids": ids})).unwrap()["id"].as_u64().unwrap();
    let xf = Xf::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0)), &View::default());
    let badges = |app: &DesignApp| {
        let doc = &app.session.active().unwrap().doc;
        link_badges(doc, &CanvasLayout::new(doc, false), &xf, &std::collections::HashMap::new())
    };
    let all = badges(&app);
    assert_eq!(all.len(), 2, "ordinary groups show all linked children");
    for (active, expected) in all.iter().enumerate() {
        app.session
            .edit(|d, _| {
                let group = d.item_mut(designcraft_doc::ItemId(group)).unwrap();
                group.states = vec!["First".into(), "Second".into()];
                group.active_state = active;
                Ok(())
            })
            .unwrap();
        let shown = badges(&app);
        assert_eq!(shown.len(), 1, "only the active state has a badge");
        assert_eq!(shown[0], *expected);
    }
}

/// An empty graphic frame's X joins its corners: a rectangle's, and a frame slanted by
/// moving its top points, as in the Zero2Graphic tutorial's row of parallelograms.
#[test]
fn an_empty_frames_x_follows_its_corners() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [100, 100, 200, 160]})).unwrap()["id"].as_u64().unwrap();
    let x = |app: &DesignApp| {
        let it = app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone();
        let m = it.xf;
        frame_x(&it).map(|(a, b)| {
            let (a, b) = (m * a, m * b);
            [(a.x.round(), a.y.round()), (b.x.round(), b.y.round())]
        })
    };
    let mut lines = x(&app).to_vec();
    lines.iter_mut().for_each(|l| l.sort_by(|a, b| a.partial_cmp(b).unwrap()));
    lines.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(lines, vec![[(100.0, 100.0), (200.0, 160.0)], [(100.0, 160.0), (200.0, 100.0)]], "corner to corner");
    // Slant it: the two top points move 30 pt right.
    let it = app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone();
    let top: Vec<Value> =
        it.path.subpaths[0].anchors.iter().enumerate().filter(|(_, a)| (it.xf * a.p).y < 130.0).map(|(k, _)| json!([0, k])).collect();
    assert_eq!(top.len(), 2);
    app.run("path.moveAnchors", json!({"id": id, "anchors": top, "dx": 30, "dy": 0})).unwrap();
    let mut lines = x(&app).to_vec();
    lines.iter_mut().for_each(|l| l.sort_by(|a, b| a.partial_cmp(b).unwrap()));
    lines.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(lines, vec![[(100.0, 160.0), (230.0, 100.0)], [(130.0, 100.0), (200.0, 160.0)]], "the slanted corners");
    // An ellipse frame (four smooth anchors) keeps the X across its bounds, not a plus.
    let e = app.run("frame.create", json!({"rect": [300, 100, 400, 160], "shape": "ellipse"})).unwrap()["id"].as_u64().unwrap();
    let it = app.session.active().unwrap().doc.item(designcraft_doc::ItemId(e)).unwrap().clone();
    let mut lines: Vec<[(f64, f64); 2]> = frame_x(&it)
        .map(|(a, b)| {
            let (a, b) = (it.xf * a, it.xf * b);
            [(a.x.round(), a.y.round()), (b.x.round(), b.y.round())]
        })
        .to_vec();
    lines.iter_mut().for_each(|l| l.sort_by(|a, b| a.partial_cmp(b).unwrap()));
    lines.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(lines, vec![[(300.0, 100.0), (400.0, 160.0)], [(300.0, 160.0), (400.0, 100.0)]], "the ellipse's bounds");
    // So does a four-sided polygon frame (a diamond): its corners would cross as a plus.
    let mut diamond = it.clone();
    diamond.shape = designcraft_doc::Shape::Polygon;
    for a in &mut diamond.path.subpaths[0].anchors {
        (a.h_in, a.h_out) = (a.p, a.p);
    }
    let lines: Vec<_> = frame_x(&diamond).to_vec();
    assert!(lines.iter().all(|(a, b)| (a.x - b.x).abs() > 1e-6 && (a.y - b.y).abs() > 1e-6), "diagonals, not a plus: {lines:?}");
    // Still after one of its points moves (which makes it a path).
    let p = app.run("frame.create", json!({"rect": [300, 200, 400, 260], "shape": "polygon", "sides": 4, "starInset": 0})).unwrap()["id"]
        .as_u64()
        .unwrap();
    app.run("path.moveAnchors", json!({"id": p, "anchors": [[0, 0]], "dx": 5, "dy": 0})).unwrap();
    let it = app.session.active().unwrap().doc.item(designcraft_doc::ItemId(p)).unwrap().clone();
    assert_eq!(it.shape, designcraft_doc::Shape::Path);
    let lines: Vec<_> = frame_x(&it).to_vec();
    assert!(lines.iter().all(|(a, b)| (a.x - b.x).abs() > 1e-6 && (a.y - b.y).abs() > 1e-6), "an edited diamond: {lines:?}");
}

/// A graphic pasted into a smaller Pen-drawn shape (Edit › Paste Into) is clipped to it, and so
/// are the frame edges: the shape shows its own edge, not the whole graphic's past it (#2345).
#[test]
fn a_frame_with_pasted_in_content_shows_its_own_edge_only() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("photo.png");
    std::fs::write(&png, designcraft_render::Rendered { width: 300, height: 300, pixels: vec![90; 300 * 300 * 4] }.to_png()).unwrap();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let big = app.run("frame.create", json!({"rect": [60, 60, 360, 360]})).unwrap()["id"].as_u64().unwrap();
    app.run("file.place", json!({"path": png.to_string_lossy(), "frame": big})).unwrap();
    let pts: Vec<Value> = [[160, 160], [260, 170], [240, 260], [170, 250]].iter().map(|p| json!({"p": p})).collect();
    let shape = app.run("path.create", json!({"anchors": pts, "closed": true})).unwrap()["id"].as_u64().unwrap();
    app.run("selection.set", json!({"ids": [big]})).unwrap();
    app.run("edit.cut", json!({})).unwrap();
    app.run("selection.set", json!({"ids": [shape]})).unwrap();
    app.run("edit.pasteInto", json!({})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    assert!(app.ui.frame_edges);
    let ctx = crate::test_window::context();
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| show(&mut app, ui));
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let st = app.session.active().unwrap();
    let doc = &st.doc;
    let it = doc.item(designcraft_doc::ItemId(shape)).unwrap();
    assert!(it.has_nested_items(), "the graphic is inside the shape");
    let layout = CanvasLayout::new(doc, false);
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let (a, _) = item_canvas_xf(doc, &layout, it.id).unwrap();
    let frame = xf.rect(a.transform_rect_bbox(it.bounds()));
    let edge = frames::layer_color(doc, it).gamma_multiply(0.75);
    let edges: Vec<Rect> = shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Path(p) if p.stroke.color == egui::epaint::ColorMode::Solid(edge) => Some(Rect::from_points(&p.points)),
            _ => None,
        })
        .collect();
    for r in &edges {
        assert!(frame.expand(0.5).contains_rect(*r), "an edge line at {r:?} runs outside the frame at {frame:?}");
    }
    assert!(
        edges.iter().any(|r| (r.min - frame.min).length() < 0.5 && (r.max - frame.max).length() < 0.5),
        "the frame's own edge is drawn: {edges:?} vs {frame:?}"
    );
}

/// A rectangular frame slanted by about its own width has a nearly vertical diagonal. Its top
/// and bottom edges still lie along the bounds, so the X stays corner to corner during the drag
/// (#2280).
#[test]
fn a_frame_slanted_by_its_own_width_keeps_its_x_corner_to_corner() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    // 60 pt wide, 100 pt tall, as in the issue.
    let id = app.run("frame.create", json!({"rect": [100, 100, 160, 200]})).unwrap()["id"].as_u64().unwrap();
    let item = |app: &DesignApp| app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone();
    let it = item(&app);
    let top: Vec<Value> =
        it.path.subpaths[0].anchors.iter().enumerate().filter(|(_, a)| (it.xf * a.p).y < 150.0).map(|(k, _)| json!([0, k])).collect();
    assert_eq!(top.len(), 2);
    // Drag the top points right in 6 pt steps, to 150 pt: the 42-78 pt range the issue names,
    // where a diagonal is within the vertical tolerance, is crossed on the way.
    for step in 0..=25 {
        if step > 0 {
            app.run("path.moveAnchors", json!({"id": id, "anchors": top, "dx": 6, "dy": 0})).unwrap();
        }
        let it = item(&app);
        let corners: Vec<Point> = it.path.subpaths[0].anchors.iter().map(|a| a.p).collect();
        let at_corner = |p: Point| corners.iter().any(|c| (*c - p).hypot() < 1e-9);
        for (a, b) in frame_x(&it) {
            assert!(at_corner(a) && at_corner(b), "slanted {} pt: the X runs {a:?}-{b:?}, not between the corners {corners:?}", step * 6);
        }
    }
    let corner_x = |app: &DesignApp, id: u64| {
        let it = app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone();
        let corners: Vec<Point> = it.path.subpaths[0].anchors.iter().map(|a| a.p).collect();
        frame_x(&it).iter().all(|(a, b)| [a, b].iter().all(|p| corners.iter().any(|c| (*c - **p).hypot() < 1e-9)))
    };
    // A wide frame slanted further than its height, and one corner moved alone (a trapezoid).
    let wide = app.run("frame.create", json!({"rect": [300, 100, 400, 160]})).unwrap()["id"].as_u64().unwrap();
    let it = item_of(&app, wide);
    let top: Vec<Value> =
        it.path.subpaths[0].anchors.iter().enumerate().filter(|(_, a)| (it.xf * a.p).y < 130.0).map(|(k, _)| json!([0, k])).collect();
    app.run("path.moveAnchors", json!({"id": wide, "anchors": top, "dx": 90, "dy": 0})).unwrap();
    assert!(corner_x(&app, wide), "a 100x60 frame slanted 90 pt");
    let trap = app.run("frame.create", json!({"rect": [500, 100, 560, 200]})).unwrap()["id"].as_u64().unwrap();
    let it = item_of(&app, trap);
    let corner: Vec<Value> = it.path.subpaths[0]
        .anchors
        .iter()
        .enumerate()
        .filter(|(_, a)| (it.xf * a.p).y < 150.0 && (it.xf * a.p).x < 530.0)
        .map(|(k, _)| json!([0, k]))
        .collect();
    app.run("path.moveAnchors", json!({"id": trap, "anchors": corner, "dx": 50, "dy": 0})).unwrap();
    assert!(corner_x(&app, trap), "a trapezoid");
    // Moving one corner by (50, 1) leaves two adjacent edges along the bounds.
    let nudged = app.run("frame.create", json!({"rect": [900, 100, 960, 200]})).unwrap()["id"].as_u64().unwrap();
    let it = item_of(&app, nudged);
    let corner: Vec<Value> = it.path.subpaths[0]
        .anchors
        .iter()
        .enumerate()
        .filter(|(_, a)| (it.xf * a.p).y < 150.0 && (it.xf * a.p).x < 930.0)
        .map(|(k, _)| json!([0, k]))
        .collect();
    app.run("path.moveAnchors", json!({"id": nudged, "anchors": corner, "dx": 50, "dy": 1})).unwrap();
    assert!(corner_x(&app, nudged), "a frame with one corner moved (50, 1)");
    // Slanted the other way: the right edge moved down by the frame's height.
    let down = app.run("frame.create", json!({"rect": [700, 100, 760, 200]})).unwrap()["id"].as_u64().unwrap();
    let it = item_of(&app, down);
    let right: Vec<Value> =
        it.path.subpaths[0].anchors.iter().enumerate().filter(|(_, a)| (it.xf * a.p).x > 730.0).map(|(k, _)| json!([0, k])).collect();
    app.run("path.moveAnchors", json!({"id": down, "anchors": right, "dx": 0, "dy": 100})).unwrap();
    assert!(corner_x(&app, down), "a frame whose right edge moved down 100 pt");
    // The boundary-edge check accepts adjacent or opposite pairs. These single-point moves
    // leave at most one qualifying edge, so the diamond keeps the bounds X.
    for dx in [15, 30, 50] {
        let p = app.run("frame.create", json!({"rect": [300, 300, 400, 360], "shape": "polygon", "sides": 4, "starInset": 0})).unwrap()["id"]
            .as_u64()
            .unwrap();
        app.run("path.moveAnchors", json!({"id": p, "anchors": [[0, 0]], "dx": dx, "dy": 0})).unwrap();
        assert!(!corner_x(&app, p), "a diamond with a point moved {dx} pt");
    }
    // Moving both opposite points to the right side puts their diagonal along the bounds.
    // The boundary-edge check returns zero for this collinear case, so the X spans the bounds.
    let p = app.run("frame.create", json!({"rect": [300, 300, 400, 360], "shape": "polygon", "sides": 4, "starInset": 0})).unwrap()["id"]
        .as_u64()
        .unwrap();
    app.run("path.moveAnchors", json!({"id": p, "anchors": [[0, 0], [0, 2]], "dx": 50, "dy": 0})).unwrap();
    assert!(!corner_x(&app, p), "a diamond whose top and bottom points were moved onto its right side");
}

fn item_of(app: &DesignApp, id: u64) -> designcraft_doc::Item {
    app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone()
}

/// Each preview mode's shown area: Preview stops at the trim, Bleed reaches the bleed box and
/// Slug the slug box. A slug narrower than the bleed never pulls the edge back in.
#[test]
fn shown_area_widens_to_the_bleed_and_slug_boxes() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({"bleed": 9, "slug": 18})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let xf = Xf::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0)), &View::default());
    let slot = &layout.slots[0];
    let area = |app: &mut DesignApp, mode| {
        app.ui.screen_mode = mode;
        shown_area(app, &doc, &xf, slot)
    };
    let trim = xf.rect(slot.bounds);
    assert_eq!(area(&mut app, ScreenMode::Preview), trim, "Preview stops at the trim");
    assert_eq!(area(&mut app, ScreenMode::Presentation), trim, "Presentation stops at the trim");
    let bleed = area(&mut app, ScreenMode::Bleed);
    let slug = area(&mut app, ScreenMode::Slug);
    assert!(bleed.contains_rect(trim) && bleed != trim, "Bleed reaches past the trim");
    assert!(slug.contains_rect(bleed) && slug != bleed, "Slug reaches past the bleed");
    // 9 pt of bleed and 18 pt of slug at this zoom, on every edge.
    let grew = |r: Rect, pt: f64| {
        let d = (pt * xf.zoom) as f32;
        (r.min - trim.min + vec2(d, d)).length() < 0.01 && (r.max - trim.max - vec2(d, d)).length() < 0.01
    };
    assert!(grew(bleed, 9.0), "Bleed grows by the bleed: {bleed:?}");
    assert!(grew(slug, 18.0), "Slug grows by the slug: {slug:?}");
    // A slug inside the bleed: Slug still shows every printing element, so the bleed too.
    app.run("file.new", serde_json::json!({"bleed": 18, "slug": 9})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    app.ui.screen_mode = ScreenMode::Slug;
    assert!(grew(shown_area(&app, &doc, &xf, slot), 18.0), "the wider of the two boxes wins");
    // No bleed and no slug: nothing to widen to.
    app.run("file.new", serde_json::json!({})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    for mode in [ScreenMode::Bleed, ScreenMode::Slug] {
        app.ui.screen_mode = mode;
        assert_eq!(shown_area(&app, &doc, &xf, slot), trim, "{mode:?} without a bleed or slug");
    }
}

/// Build the four-fps app harness used by canvas tests.
fn harness(app: DesignApp) -> Harness<'static, DesignApp> {
    harness_with_step(app, 1.0 / 4.0)
}

/// A window whose frames last `step_dt` seconds. Wheel motion is tested at a realistic frame
/// rate: egui ends a scroll action after 150 ms without wheel events, so quarter-second
/// frames would split every motion into separate actions.
fn harness_with_step(app: DesignApp, step_dt: f32) -> Harness<'static, DesignApp> {
    let mut h = crate::test_window::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(step_dt).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// Background decodes finishing one after another are taken up in batches, and not while a
/// render is in flight (a newer request would drop it before it is shown).
#[test]
fn finished_image_decodes_rerender_the_canvas_in_batches() {
    use render::{IMAGE_BATCH_MS, image_generation};
    let mut seen = (0, f64::NEG_INFINITY);
    assert_eq!(image_generation(&mut seen, 1, 1000.0, false), (1, None), "the first is taken at once");
    assert_eq!(image_generation(&mut seen, 2, 1010.0, false), (1, Some(IMAGE_BATCH_MS - 10.0)));
    assert_eq!(image_generation(&mut seen, 9, 1100.0, false).0, 1, "more finish meanwhile");
    assert_eq!(image_generation(&mut seen, 9, 1000.0 + IMAGE_BATCH_MS, true), (1, None), "a render is in flight");
    assert_eq!(image_generation(&mut seen, 9, 1000.0 + IMAGE_BATCH_MS, false), (9, None), "all taken by one render");
}

/// The canvas renders again for the images it drew while they decoded, and only for those: a
/// decode for another view (a Pages panel thumbnail of a page out of view) leaves it alone.
#[test]
fn only_decodes_the_canvas_drew_as_pending_render_it_again() {
    // Bytes of this test's own, so no other test has them decoded, and larger than the canvas
    // draws them, so the level it draws isn't the one placing decoded.
    let png = |seed: u8| {
        let pixels = (0..2400 * 1600).flat_map(|i: u32| [seed, (i % 251) as u8, (i % 241) as u8, 255]).collect();
        designcraft_render::Rendered { width: 2400, height: 1600, pixels }.to_png()
    };
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({})).unwrap();
    let mut h = crate::test_window::open(app, vec2(900.0, 600.0));
    let settled = |h: &Harness<'_, crate::test_window::Window>| {
        let canvas = &h.state().app.canvas;
        canvas.pending.is_none() && canvas.shown.is_some_and(|s| !s.images_pending)
    };
    let drew_pending = |h: &Harness<'_, crate::test_window::Window>| h.state().app.canvas.shown.is_some_and(|s| s.images_pending);
    // Placed into the open window, so the frames that draw it while it decodes can be seen.
    let b64 = designcraft_engine::cmd::base64_encode(&png(31));
    h.state_mut().app.run("file.place", serde_json::json!({"base64": b64, "name": "in-view.png", "x": 72, "y": 72, "width": 300})).unwrap();
    let mut seen_pending = false;
    for _ in 0..1000 {
        h.run_steps(1);
        seen_pending |= drew_pending(&h);
        if settled(&h) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(seen_pending, "the first render drew the image still decoding");
    assert!(settled(&h), "the canvas renders the placed image again once it has decoded");

    // A link check in a test running beside this one renders the canvas again, rightly (the link
    // generation is process-wide). Measure again, with the canvas settled, until the link
    // generation held still over the whole window.
    for attempt in 0..20u8 {
        for _ in 0..1000 {
            if settled(&h) {
                break;
            }
            h.run_steps(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(settled(&h), "the canvas settles before the measurement");
        let token = h.state().app.canvas.token;
        let links = h.state().app.canvas.shown.map(|s| s.links);
        let before = designcraft_render::images::generation();
        let elsewhere = designcraft_doc::AssetData::embedded(png(97 + attempt));
        let _ = designcraft_render::images::mip_now(&elsewhere, 0, 100.0, 1.0);
        for _ in 0..1000 {
            if designcraft_render::images::generation() != before {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_ne!(designcraft_render::images::generation(), before, "the other image decoded");
        // Past the batching delay, so a canvas following every decode would have rendered by now.
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(render::IMAGE_BATCH_MS as u64 / 5));
            h.run_steps(1);
        }
        if Some(designcraft_doc::asset_data::link_generation()) == links {
            assert_eq!(h.state().app.canvas.token, token, "no render for an image the canvas doesn't show");
            return;
        }
    }
    panic!("the link generation kept moving, so the canvas was never measured");
}

#[test]
fn display_option_change_drops_the_render_in_flight() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let shown = crate::Shown {
        doc: (1, 2, 3, false),
        origin: Point::new(0.0, 0.0),
        zoom: 1.0,
        size: (10.0, 10.0),
        editing_parents: false,
        pasteboard_revision: 0,
        left_out: 0,
        images: 0,
        images_pending: false,
        links: 0,
    };
    invalidate_on_display_change(&mut app);
    app.canvas.shown = Some(shown);
    app.canvas.pending = Some((7, shown));
    // Nothing changed: the texture and the request stay.
    invalidate_on_display_change(&mut app);
    assert!(app.canvas.shown.is_some() && app.canvas.pending.is_some());
    // A display option changed while the render ran: its result must not be accepted.
    app.ui.display_quality = designcraft_render::DisplayQuality::Fast;
    invalidate_on_display_change(&mut app);
    assert!(app.canvas.shown.is_none() && app.canvas.pending.is_none() && app.canvas.pending_doc.is_none());
    // The document grid is drawn into the texture too.
    app.canvas.shown = Some(shown);
    app.ui.document_grid = !app.ui.document_grid;
    invalidate_on_display_change(&mut app);
    assert!(app.canvas.shown.is_none());
}

/// A primary-button drag from `a` to `b` over a few frames.
fn drag(h: &mut Harness<'_, DesignApp>, a: Pos2, b: Pos2) {
    h.hover_at(a);
    h.step();
    h.event(egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    for k in 1..=4 {
        h.hover_at(a + (b - a) * (k as f32 / 4.0));
        h.step();
    }
    h.event(egui::Event::PointerButton { pos: b, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    h.run_steps(3);
}

#[test]
fn the_page_tool_draws_liquid_guides_from_the_rulers() {
    // Chris Cicchino's Page Tool and Liquid Layout video (11:00): with the Page tool, a guide
    // dragged from the ruler is a liquid guide (dashed).
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.session.set_tool("page");
    let mut h = harness(app);
    let r = h.state().canvas_rect.unwrap();
    let guides = |h: &Harness<'_, DesignApp>| h.state().session.doc().unwrap().doc.spreads[0].pages[0].guides.clone();
    drag(&mut h, pos2(r.center().x, r.min.y - 8.0), r.center());
    let g = guides(&h);
    assert_eq!(g.len(), 1, "{g:?}");
    assert!(g[0].liquid && g[0].orientation == designcraft_doc::Orientation::Horizontal);
    // With the Selection tool it's a ruler guide.
    h.state_mut().session.set_tool("selection");
    drag(&mut h, pos2(r.center().x, r.min.y - 8.0), r.center() + vec2(0.0, 40.0));
    let g = guides(&h);
    assert_eq!(g.len(), 2);
    assert!(!g[1].liquid);
}

/// Dragging a column guide with the Selection tool moves its gutter (one undo step); with
/// column guides locked the same drag leaves the columns alone.
#[test]
fn the_selection_tool_drags_a_column_guide() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    // Two columns across the 540 pt margin box: the gutter's left edge is at x = 300.
    app.run("layout.marginsAndColumns", json!({"parent": "A", "columns": 2, "gutter": 12})).unwrap();
    let mut h = harness(app);
    let page = |h: &Harness<'_, DesignApp>| h.state().session.doc().unwrap().doc.spreads[0].pages[0].clone();
    let screen = |h: &Harness<'_, DesignApp>, x: f64| {
        let app = h.state();
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        let layout = CanvasLayout::new(&app.session.active().unwrap().doc, false);
        let slot = layout.slots.iter().find(|s| s.spread == SpreadRef::Doc(0)).unwrap();
        (xf.to_screen(slot.xf * Point::new(x, 400.0)), xf.zoom as f32)
    };
    let (at, zoom) = screen(&h, 300.0);
    drag(&mut h, at, at + vec2(72.0 * zoom, 0.0));
    assert_eq!(page(&h).columns.positions, None, "column guides are locked in a new document");
    h.hover_at(at);
    h.run_steps(2);
    assert_ne!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal);

    h.state_mut().run("view.lockColumnGuides", json!({"on": false})).unwrap();
    h.run_steps(2);
    let (at, zoom) = screen(&h, 300.0);
    drag(&mut h, at, at + vec2(72.0 * zoom, 0.0));
    let pg = page(&h);
    let cols = pg.column_rects();
    assert!((cols[0].x1 - 372.0).abs() < 1.0 && (cols[1].x0 - cols[0].x1 - 12.0).abs() < 1e-9, "{cols:?}");
    assert!(pg.local_margins, "the dragged page's columns are its own");
    // Over the moved guide: a resize cursor.
    h.hover_at(screen(&h, 372.0).0);
    h.run_steps(2);
    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(page(&h).columns.positions, None, "one undo step");

    // Escape during the drag puts the gutter back.
    h.hover_at(at);
    h.step();
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    h.hover_at(at + vec2(40.0, 0.0));
    h.step();
    assert!(page(&h).columns.positions.is_some(), "the drag previews");
    h.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() });
    h.step();
    h.event(egui::Event::PointerButton {
        pos: at + vec2(40.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    h.run_steps(3);
    assert_eq!(page(&h).columns.positions, None);
    assert!(!page(&h).local_margins);

    // Space pressed during the drag and the button released under it: the drag ends with the
    // release and the gutter stops following the pointer.
    let key = |pressed| egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    h.hover_at(at);
    h.step();
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    h.hover_at(at + vec2(40.0, 0.0));
    h.step();
    h.event(key(true));
    h.step();
    h.event(egui::Event::PointerButton {
        pos: at + vec2(40.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    h.step();
    h.event(key(false));
    h.run_steps(2);
    let moved = page(&h).columns.positions;
    assert!(moved.is_some());
    h.hover_at(at + vec2(120.0, 0.0));
    h.run_steps(3);
    assert_eq!(page(&h).columns.positions, moved, "the gutter stays where the drag ended");
    assert!(h.state().session.active().unwrap().interaction.is_none());
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(page(&h).columns.positions, None, "the drag was one undo step");
}

/// A column guide is not picked where the screen mode hides guides, where an object on the
/// parent being edited lies over it, or where its columns cannot move.
#[test]
fn column_guides_are_picked_only_where_a_drag_can_move_them() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 1})).unwrap();
    app.run("layout.marginsAndColumns", json!({"parent": "A", "columns": 2, "gutter": 12})).unwrap();
    app.run("view.lockColumnGuides", json!({"on": false})).unwrap();
    let mut h = harness(app);
    let hit = |h: &Harness<'_, DesignApp>, r: SpreadRef, x: f64| {
        let app = h.state();
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        let slot = layout.slots.iter().find(|s| s.spread == r).unwrap();
        column_guide_at(app, &xf, xf.to_screen(slot.xf * Point::new(x, 400.0)))
    };
    assert!(hit(&h, SpreadRef::Doc(0), 300.0).is_some());
    h.state_mut().ui.screen_mode = ScreenMode::Preview;
    assert!(hit(&h, SpreadRef::Doc(0), 300.0).is_none(), "Preview hides the guides");
    h.state_mut().ui.screen_mode = ScreenMode::Normal;

    // Editing parent A: its right page (the one page 0 follows) and a frame over its gutter.
    h.state_mut().run("layout.parents.edit", json!({"on": true, "parent": "A-Parent"})).unwrap();
    h.run_steps(2);
    let parent = SpreadRef::Parent(0);
    let x = h.state().session.active().unwrap().doc.parents[0].pages[1].column_rects()[0].x1;
    assert!(hit(&h, parent, x).is_some());
    h.state_mut()
        .run("frame.create", json!({"spread": {"kind": "parent", "index": 0}, "rect": [x - 20.0, 300.0, x + 20.0, 500.0], "content": "text"}))
        .unwrap();
    h.run_steps(2);
    assert!(hit(&h, parent, x).is_none(), "the parent's frame takes the press");
    h.state_mut().run("layout.parents.edit", json!({"on": false})).unwrap();
    h.run_steps(2);

    // Gutters wider than the margin box: the even split cannot be moved.
    h.state_mut().run("layout.marginsAndColumns", json!({"pages": [0], "columns": 2, "gutter": 1000})).unwrap();
    h.run_steps(2);
    let x = h.state().session.active().unwrap().doc.spreads[0].pages[0].column_rects()[0].x1;
    assert!(hit(&h, SpreadRef::Doc(0), x).is_none());
}

fn right_click(h: &mut Harness<'_, DesignApp>, p: Pos2) {
    h.hover_at(p);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() });
    }
    h.run_steps(3);
}

#[test]
fn presentation_click_shows_the_next_spread_and_right_click_the_previous() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 3, "facingPages": false})).unwrap();
    app.run("view.screenMode", json!({"mode": "presentation"})).unwrap();
    let mut h = harness(app);
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Doc(0)));
    let middle = h.state().canvas_rect.unwrap().center();
    click(&mut h, middle);
    h.run_steps(2);
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Doc(1)), "a click shows the next spread");
    right_click(&mut h, middle);
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Doc(0)), "a right-click shows the previous spread");
    assert!(!crate::canvas::context_menu_open(&h.ctx), "Presentation opens no context menu");
}

fn new_document() -> Harness<'static, DesignApp> {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    harness(app)
}

/// [`new_document`] at 60 frames a second, the cadence a wheel motion really arrives at.
fn new_document_60fps() -> Harness<'static, DesignApp> {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    harness_with_step(app, 1.0 / 60.0)
}

fn held(modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::ModifiersChanged(modifiers)
}

/// Construct a point-unit vertical mouse-wheel event with an unknown source.
fn wheel(phase: egui::TouchPhase, up: f32, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, up), phase, modifiers, source: egui::MouseWheelSource::Unknown }
}

// Plays `events` with the pointer at `at`, a frame each, and lets the motion settle.
fn play(h: &mut Harness<'_, DesignApp>, at: Pos2, events: &[egui::Event]) -> View {
    h.hover_at(at);
    for event in events {
        h.event(event.clone());
        h.step();
    }
    h.run_steps(30);
    *h.state().view().unwrap()
}

/// Alt + wheel scrolled the view like the plain wheel; it zooms at the pointer (#470).
#[test]
fn alt_wheel_zooms_at_the_pointer() {
    use egui::{Modifiers, TouchPhase::Move};
    let mut h = new_document();
    let rect = h.state().canvas_rect.unwrap();
    let at = rect.center() + vec2(150.0, 90.0);
    let before = *h.state().view().unwrap();
    let under = Xf::new(rect, &before).to_canvas(at);
    let zoomed = play(&mut h, at, &[held(Modifiers::ALT), wheel(Move, 100.0, Modifiers::ALT)]);
    assert!(zoomed.zoom > before.zoom * 1.2, "wheel up zooms in: {} -> {}", before.zoom, zoomed.zoom);
    let still = Xf::new(rect, &zoomed).to_canvas(at);
    assert!((still.x - under.x).abs() < 0.01 && (still.y - under.y).abs() < 0.01, "the point under the pointer stays: {under:?} -> {still:?}");
    let back = play(&mut h, at, &[held(Modifiers::ALT), wheel(Move, -100.0, Modifiers::ALT)]);
    assert!((back.zoom - before.zoom).abs() < 1e-6, "wheel down zooms out: {} -> {}", zoomed.zoom, back.zoom);
    // The plain wheel still scrolls.
    let scrolled = play(&mut h, at, &[held(Modifiers::NONE), wheel(Move, 100.0, Modifiers::NONE)]);
    assert!(scrolled.zoom == back.zoom && scrolled.origin.y < back.origin.y, "{back:?} -> {scrolled:?}");
}

/// Alt zooms exactly as Ctrl/Cmd does, also when the key is let go while the wheel's motion is
/// still arriving: the rest of it zooms too and does not scroll the page.
#[test]
fn alt_wheel_zooms_like_ctrl_wheel_to_the_end_of_the_motion() {
    use egui::{
        Modifiers,
        TouchPhase::{End, Move, Start},
    };
    const NONE: Modifiers = Modifiers::NONE;
    // Each motion in steps; the views are compared after every step.
    let motions: [fn(Modifiers) -> Vec<Vec<egui::Event>>; 4] = [
        |key| vec![vec![held(key), wheel(Move, 100.0, key)]],
        // A wheel turned fast, the key let go a frame later.
        |key| vec![vec![held(key), wheel(Move, 400.0, key), held(NONE)]],
        // A trackpad swipe that coasts on after the key is let go; once it has ended, the wheel scrolls.
        |key| {
            vec![
                vec![held(key), wheel(Start, 0.0, key), wheel(Move, 50.0, key), held(NONE), wheel(Move, 200.0, NONE)],
                vec![wheel(End, 0.0, NONE), wheel(Move, 100.0, NONE)],
            ]
        },
        |key| vec![vec![held(key | Modifiers::SHIFT), wheel(Move, 100.0, key | Modifiers::SHIFT)]],
    ];
    for (i, motion) in motions.iter().enumerate() {
        let (mut with_alt, mut with_command) = (new_document_60fps(), new_document_60fps());
        let at = with_alt.state().canvas_rect.unwrap().center() + vec2(150.0, 90.0);
        let start = *with_alt.state().view().unwrap();
        for (alt, command) in motion(Modifiers::ALT).iter().zip(motion(Modifiers::COMMAND)) {
            let (alt, command) = (play(&mut with_alt, at, alt), play(&mut with_command, at, &command));
            assert!(command.zoom > start.zoom, "motion {i} zooms");
            assert_eq!(alt, command, "motion {i}");
        }
    }
}

fn units(h: &Harness<'_, DesignApp>) -> (Unit, Unit) {
    let s = &h.state().session.doc().unwrap().doc.settings;
    (s.horizontal_units, s.vertical_units)
}

fn zoom_app(tool: &str) -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.select_tool(tool);
    app.ui.rulers = false;
    app
}

/// Run one app frame with the supplied modifiers, install fonts, draw the canvas when ready and return the cursor icon.
fn canvas_frame(app: &mut DesignApp, ctx: &egui::Context, m: egui::Modifiers, mut events: Vec<egui::Event>) -> egui::CursorIcon {
    events.insert(0, egui::Event::ModifiersChanged(m));
    let mut output =
        ctx.run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), events, ..Default::default() }, |ui| {
            app.logic(ui.ctx());
            // Fonts are installed by the first real UI pass, just as in the full application.
            app.ui_setup(ui.ctx());
            if app.fonts_ready {
                show(app, ui);
            }
        });
    output.textures_delta.clear();
    output.platform_output.cursor_icon
}

/// The cursor icon the canvas sets for `c` on this platform (bitmap and painted cursors
/// report their own icon), in a window with the focus as [`canvas_frame`]'s.
fn shown(c: Cursor) -> egui::CursorIcon {
    let ctx = crate::test_window::context();
    let mut icon = egui::CursorIcon::Default;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        icon = crate::cursors::show(ui.ctx(), &mut crate::cursors::Images::default(), c, Pos2::ZERO);
    });
    output.textures_delta.clear();
    icon
}

fn space_key(pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers }
}

fn press(pos: Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers }
}

fn hover(app: &mut DesignApp, ctx: &egui::Context, p: Pos2) {
    for _ in 0..3 {
        canvas_frame(app, ctx, egui::Modifiers::NONE, vec![egui::Event::PointerMoved(p)]);
    }
}

const CMD: egui::Modifiers = egui::Modifiers { command: true, mac_cmd: true, ..egui::Modifiers::NONE };

#[test]
fn spring_zoom_click_is_anchored_view_only_and_release_restores_previous_tool() {
    for tool in ["rectangleFrame", "directSelection", "type", "hand", "zoom"] {
        let mut app = zoom_app(tool);
        if tool == "rectangleFrame" {
            let frame = app.run("frame.create", json!({"rect":[36,36,300,200],"content":"text","text":"Hello"})).unwrap();
            app.run("text.select", json!({"story":frame["story"],"anchor":5})).unwrap();
        }
        let ctx = crate::test_window::context();
        let p = pos2(300.0, 250.0);
        hover(&mut app, &ctx, p);
        let before = *app.view().unwrap();
        let doc = app.session.doc().unwrap().doc.clone();
        let selection = app.session.doc().unwrap().selection.clone();
        let history = app.run("document.history", json!({})).unwrap();
        let cursor = canvas_frame(&mut app, &ctx, CMD, vec![space_key(true, CMD)]);
        assert_eq!(cursor, shown(Cursor::ZoomIn), "{tool}");
        canvas_frame(&mut app, &ctx, CMD, vec![press(p, true, CMD)]);
        canvas_frame(&mut app, &ctx, CMD, vec![press(p, false, CMD)]);
        let after = *app.view().unwrap();
        assert_eq!(after.zoom, before.zoom * 2.0, "{tool}");
        let anchor = Xf::new(app.canvas_rect.unwrap(), &before).to_canvas(p);
        assert!((Xf::new(app.canvas_rect.unwrap(), &after).to_canvas(p) - anchor).hypot() < 1e-9);
        let cursor = canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![space_key(false, egui::Modifiers::NONE)]);
        assert_eq!(app.session.tool_id(), tool);
        let expected = app.session.cursor(anchor, Mods::default(), app.view_info());
        assert_eq!(cursor, shown(expected), "{tool}");
        assert!(std::sync::Arc::ptr_eq(&doc, &app.session.doc().unwrap().doc));
        assert_eq!(selection, app.session.doc().unwrap().selection);
        assert_eq!(history, app.run("document.history", json!({})).unwrap());
    }
}

#[test]
fn spring_zoom_alt_clicks_out_and_modifier_release_switches_back_to_hand() {
    let mut app = zoom_app("rectangleFrame");
    let ctx = crate::test_window::context();
    let p = pos2(300.0, 250.0);
    hover(&mut app, &ctx, p);
    let z = app.view().unwrap().zoom;
    let alt = egui::Modifiers { alt: true, ..CMD };
    assert_eq!(canvas_frame(&mut app, &ctx, CMD, vec![space_key(true, CMD)]), shown(Cursor::ZoomIn));
    assert_eq!(canvas_frame(&mut app, &ctx, alt, vec![]), shown(Cursor::ZoomOut));
    canvas_frame(&mut app, &ctx, alt, vec![press(p, true, alt)]);
    canvas_frame(&mut app, &ctx, alt, vec![press(p, false, alt)]);
    assert_eq!(app.view().unwrap().zoom, z * 0.5);
    assert_eq!(canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![]), shown(Cursor::Hand));
    let before = *app.view().unwrap();
    canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![press(p, true, egui::Modifiers::NONE)]);
    canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![egui::Event::PointerMoved(p + vec2(80.0, 0.0))]);
    canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![press(p + vec2(80.0, 0.0), false, egui::Modifiers::NONE)]);
    assert_eq!(app.view().unwrap().zoom, before.zoom);
    assert!(app.view().unwrap().origin.x < before.origin.x);
    assert_eq!(app.session.tool_id(), "rectangleFrame");
}

#[test]
fn spring_zoom_scrubs_and_owns_pointer_release_after_shortcut_release() {
    let mut app = zoom_app("rectangleFrame");
    let ctx = crate::test_window::context();
    let p = pos2(300.0, 250.0);
    hover(&mut app, &ctx, p);
    let z = app.view().unwrap().zoom;
    let doc = app.session.doc().unwrap().doc.clone();
    // Ctrl is the platform command modifier on Windows/Linux, using the same input path.
    let cmd = egui::Modifiers { command: true, ctrl: true, ..egui::Modifiers::NONE };
    canvas_frame(&mut app, &ctx, cmd, vec![space_key(true, cmd), press(p, true, cmd)]);
    let end = p + vec2(150.0, 0.0);
    canvas_frame(&mut app, &ctx, cmd, vec![egui::Event::PointerMoved(end)]);
    assert!((app.view().unwrap().zoom - z * std::f64::consts::E).abs() < 1e-9);
    let scrubbed = app.view().unwrap().zoom;
    assert_eq!(canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![space_key(false, egui::Modifiers::NONE)]), shown(Cursor::Crosshair));
    canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![press(end, false, egui::Modifiers::NONE)]);
    assert_eq!(app.view().unwrap().zoom, scrubbed, "no extra click zoom at the end of a scrub");
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.doc().unwrap().doc));
    // The original tool still draws after the temporary gesture.
    canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![press(p, true, egui::Modifiers::NONE)]);
    canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![egui::Event::PointerMoved(p + vec2(50.0, 50.0))]);
    canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![press(p + vec2(50.0, 50.0), false, egui::Modifiers::NONE)]);
    assert!(!std::sync::Arc::ptr_eq(&doc, &app.session.doc().unwrap().doc));
    assert_eq!(app.session.tool_id(), "rectangleFrame");
}

#[test]
fn spring_zoom_is_suppressed_while_typing_in_a_text_frame() {
    let mut app = zoom_app("type");
    let frame = app.run("frame.create", json!({"rect":[36,36,300,200],"content":"text","text":"Hello"})).unwrap();
    app.run("text.select", json!({"story":frame["story"],"anchor":5})).unwrap();
    assert!(app.session.wants_text());
    let ctx = crate::test_window::context();
    let p = pos2(300.0, 250.0);
    hover(&mut app, &ctx, p);
    let before = *app.view().unwrap();
    let alt = egui::Modifiers { alt: true, ..CMD };
    for m in [CMD, alt] {
        app.run("text.select", json!({"story":frame["story"],"anchor":5})).unwrap();
        assert!(app.session.wants_text());
        assert!(!matches!(canvas_frame(&mut app, &ctx, m, vec![space_key(true, m)]), egui::CursorIcon::ZoomIn | egui::CursorIcon::ZoomOut));
        canvas_frame(&mut app, &ctx, m, vec![press(p, true, m)]);
        canvas_frame(&mut app, &ctx, m, vec![press(p, false, m)]);
        assert_eq!(app.view().unwrap().zoom, before.zoom);
        assert_eq!(app.view().unwrap().origin, before.origin);
        canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![space_key(false, egui::Modifiers::NONE)]);
    }
}

#[test]
fn spring_zoom_is_suppressed_while_a_text_field_has_focus() {
    let mut app = zoom_app("rectangleFrame");
    let ctx = crate::test_window::context();
    let mut text = String::new();
    let p = pos2(300.0, 250.0);
    hover(&mut app, &ctx, p);
    let before = *app.view().unwrap();
    for m in [egui::Modifiers::NONE, CMD, egui::Modifiers { alt: true, ..CMD }] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                events: vec![egui::Event::ModifiersChanged(m), space_key(true, m), egui::Event::Text("x".into()), egui::Event::PointerMoved(p)],
                ..Default::default()
            },
            |ui| {
                ui.text_edit_singleline(&mut text).request_focus();
                show(&mut app, ui);
            },
        );
        output.textures_delta.clear();
        assert!(ctx.text_edit_focused());
        assert!(!matches!(output.platform_output.cursor_icon, egui::CursorIcon::ZoomIn | egui::CursorIcon::ZoomOut | egui::CursorIcon::Grab));
        assert_eq!(app.view().unwrap().zoom, before.zoom);
        assert_eq!(app.session.tool_id(), "rectangleFrame");
    }
    assert!(!text.is_empty(), "typing still reaches the field");
}

#[test]
fn spring_zoom_does_not_interrupt_an_existing_tool_drag() {
    let mut app = zoom_app("rectangleFrame");
    let ctx = crate::test_window::context();
    let p = pos2(300.0, 250.0);
    hover(&mut app, &ctx, p);
    let before = *app.view().unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    canvas_frame(&mut app, &ctx, egui::Modifiers::NONE, vec![press(p, true, egui::Modifiers::NONE)]);
    let end = p + vec2(100.0, 100.0);
    canvas_frame(&mut app, &ctx, CMD, vec![space_key(true, CMD), egui::Event::PointerMoved(end)]);
    canvas_frame(&mut app, &ctx, CMD, vec![press(end, false, CMD)]);
    assert_eq!(app.view().unwrap().zoom, before.zoom);
    assert_eq!(app.view().unwrap().origin, before.origin);
    assert!(!std::sync::Arc::ptr_eq(&doc, &app.session.doc().unwrap().doc));
}

#[test]
fn spring_zoom_does_not_zoom_on_the_rulers() {
    let mut app = zoom_app("rectangleFrame");
    app.ui.rulers = true;
    let ctx = crate::test_window::context();
    hover(&mut app, &ctx, pos2(300.0, 250.0));
    let rect = app.canvas_rect.unwrap();
    let p = pos2(rect.min.x - RULER / 2.0, rect.center().y);
    hover(&mut app, &ctx, p);
    let before = *app.view().unwrap();
    canvas_frame(&mut app, &ctx, CMD, vec![space_key(true, CMD)]);
    canvas_frame(&mut app, &ctx, CMD, vec![press(p, true, CMD)]);
    canvas_frame(&mut app, &ctx, CMD, vec![press(p, false, CMD)]);
    assert_eq!(app.view().unwrap().zoom, before.zoom);
    assert_eq!(app.view().unwrap().origin, before.origin);
}

#[test]
fn parent_guides_on_a_page_are_not_picked_there() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    // 100 pt into A's right page, which page 1 (a right page at x = 0) shows.
    let parent_guide = json!({"spread": {"kind": "parent", "index": 0}, "page": 1, "orientation": "vertical", "position": 712});
    app.run("guide.add", parent_guide).unwrap();
    let mut h = harness(app);
    let at = |app: &DesignApp| {
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        let layout = CanvasLayout::new(&app.session.active().unwrap().doc, false);
        let slot = layout.slots.iter().find(|s| s.spread == SpreadRef::Doc(0)).unwrap();
        guide_at(app, &xf, xf.to_screen(slot.xf * Point::new(100.0, 300.0)))
    };
    assert_eq!(at(h.state()), None, "the parent's guide is edited on the parent");
    h.state_mut().run("guide.add", json!({"orientation": "vertical", "position": 100})).unwrap();
    h.run_steps(2);
    assert!(matches!(at(h.state()), Some((SpreadRef::Doc(0), 0, 0, _))), "the page's own guide is");
}

/// A new document with a guide added by `guide` (JSON for `guide.add`) on the base layer.
fn app_with_guide(guide: serde_json::Value) -> (DesignApp, u64) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("guide.add", guide).unwrap();
    let layer = app.session.doc().unwrap().doc.layers[0].id.0;
    (app, layer)
}

/// What stops the guides found at `at` (spread coordinates on spread 0) from being grabbed.
fn blocks_at(app: &DesignApp, at: Point) -> Vec<Option<guides::GuideBlock>> {
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let layout = CanvasLayout::new(&app.session.active().unwrap().doc, false);
    let slot = layout.slots.iter().find(|s| s.spread == SpreadRef::Doc(0)).unwrap();
    guides::guides_near(app, &xf, xf.to_screen(slot.xf * at)).into_iter().map(|g| g.block).collect()
}

#[test]
fn a_guide_on_a_layer_that_locks_guides_says_so_apart_from_a_locked_layer() {
    let (mut app, layer) = app_with_guide(json!({"orientation": "vertical", "position": 100}));
    app.run("layer.set", json!({"id": layer, "lockGuides": true})).unwrap();
    let mut h = harness(app);
    let blocks = blocks_at(h.state(), Point::new(100.0, 300.0));
    assert_eq!(blocks, vec![Some(guides::GuideBlock::LayerGuides)]);
    h.state_mut().run("layer.set", json!({"id": layer, "locked": true})).unwrap();
    h.run_steps(2);
    assert_eq!(blocks_at(h.state(), Point::new(100.0, 300.0)), vec![Some(guides::GuideBlock::Layer)]);
    assert_ne!(guides::GuideBlock::Layer.message(), guides::GuideBlock::LayerGuides.message());
}

#[test]
fn a_spread_guide_from_a_parent_page_is_found_across_the_pasteboard() {
    let (app, _) = app_with_guide(
        json!({"spread": {"kind": "parent", "index": 0}, "page": 1, "orientation": "horizontal", "position": 300, "spreadGuide": true}),
    );
    let h = harness(app);
    let page = h.state().session.active().unwrap().doc.spread(SpreadRef::Doc(0)).unwrap().pages[0].bounds();
    let beyond_page = Point::new(page.x0 - 30.0, 300.0);
    let blocks = blocks_at(h.state(), beyond_page);
    assert_eq!(blocks, vec![Some(guides::GuideBlock::Parent)], "pasteboard part of the inherited guide");
}

#[test]
fn a_vertical_spread_guide_is_found_only_where_it_is_drawn() {
    let (app, _) = app_with_guide(json!({"orientation": "vertical", "position": 100, "spreadGuide": true}));
    let h = harness(app);
    let sp = h.state().session.active().unwrap().doc.spread(SpreadRef::Doc(0)).unwrap().bounds();
    let slot = h.state().session.layout().slots[0];
    let pb = slot.xf.inverse().transform_rect_bbox(slot.pasteboard);
    let found = |y: f64| !blocks_at(h.state(), Point::new(100.0, y)).is_empty();
    assert!(found(sp.y1 + 20.0), "drawn inside the spread's pasteboard");
    assert!(found(pb.y1 - 10.0), "drawn to the edge of the spread's pasteboard");
    assert!(!found(pb.y1 + 20.0), "beyond the spread's pasteboard");
    assert!(!found(pb.y0 - 20.0), "above the spread's pasteboard");
}

#[test]
fn pressing_a_guide_in_a_preview_mode_explains_nothing() {
    let (mut app, layer) = app_with_guide(json!({"orientation": "vertical", "position": 100}));
    app.run("layer.set", json!({"id": layer, "locked": true})).unwrap();
    let mut h = harness(app);
    let xf = Xf::new(h.state().canvas_rect.unwrap(), h.state().view().unwrap());
    let layout = CanvasLayout::new(&h.state().session.active().unwrap().doc, false);
    let slot = layout.slots.iter().find(|s| s.spread == SpreadRef::Doc(0)).unwrap();
    let p = xf.to_screen(slot.xf * Point::new(100.0, 300.0));
    let press_guide = |h: &mut Harness<'static, DesignApp>, mode| {
        h.state_mut().ui.screen_mode = mode;
        h.state_mut().ui.status.clear();
        h.hover_at(p);
        h.step();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            h.step();
        }
        h.state().ui.status.clone()
    };
    assert!(!press_guide(&mut h, ScreenMode::Normal).is_empty(), "explained in the normal view");
    assert!(press_guide(&mut h, ScreenMode::Preview).is_empty(), "guides are not drawn in Preview");
}

/// A ruler guide is grabbed only in the normal view, where it is drawn (#4263).
#[test]
fn a_ruler_guide_is_not_grabbed_in_preview_modes() {
    let (app, _) = app_with_guide(json!({"orientation": "vertical", "position": 100}));
    let mut h = harness(app);
    let xf = Xf::new(h.state().canvas_rect.unwrap(), h.state().view().unwrap());
    let layout = CanvasLayout::new(&h.state().session.active().unwrap().doc, false);
    let slot = layout.slots.iter().find(|s| s.spread == SpreadRef::Doc(0)).unwrap();
    let p = xf.to_screen(slot.xf * Point::new(100.0, 300.0));
    let drag = |h: &mut Harness<'static, DesignApp>, mode| {
        h.state_mut().ui.screen_mode = mode;
        h.state_mut().run("guide.deselect", json!({})).unwrap();
        h.hover_at(p);
        h.step();
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.step();
        for k in 1..=4 {
            h.hover_at(p + vec2(30.0 * k as f32 / 4.0, 0.0));
            h.step();
        }
        let end = p + vec2(30.0, 0.0);
        h.event(egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
        h.run_steps(2);
        let doc = h.state().session.doc().unwrap();
        (doc.selection.guides.len(), doc.doc.spreads[0].pages[0].guides[0].position)
    };
    for mode in [ScreenMode::Preview, ScreenMode::Bleed, ScreenMode::Slug] {
        let (selected, pos) = drag(&mut h, mode);
        assert_eq!(selected, 0, "{mode:?}: an invisible guide is not selected");
        assert_eq!(pos, 100.0, "{mode:?}: an invisible guide does not move");
    }
    let (selected, pos) = drag(&mut h, ScreenMode::Normal);
    assert_eq!(selected, 1, "the normal view selects the grabbed guide");
    assert!(pos > 110.0, "the normal view moves the grabbed guide: {pos}");
}

/// With snapping on, a frame dragged past a ruler guide is attracted to it only in the normal
/// view, where the guide is drawn (#4263).
#[test]
fn an_object_snaps_to_a_ruler_guide_only_in_the_normal_view() {
    let (mut app, _) = app_with_guide(json!({"orientation": "vertical", "position": 100}));
    let id = designcraft_doc::ItemId(app.run("frame.create", json!({"rect": [140, 100, 240, 160]})).unwrap()["id"].as_u64().unwrap());
    app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    let mut h = harness(app);
    assert!(h.state().ui.snap_to_guides && h.state().ui.guides, "snapping to shown guides is on");
    let xf = Xf::new(h.state().canvas_rect.unwrap(), h.state().view().unwrap());
    let layout = CanvasLayout::new(&h.state().session.active().unwrap().doc, false);
    let slot = layout.slots.iter().find(|s| s.spread == SpreadRef::Doc(0)).unwrap();
    // Drag the frame so its left edge lands 3 pt right of the guide at x = 100 (inside the
    // 4-screen-pixel snap zone).
    let (a, b) = (xf.to_screen(slot.xf * Point::new(190.0, 130.0)), xf.to_screen(slot.xf * Point::new(153.0, 130.0)));
    let left = |h: &Harness<'_, DesignApp>| h.state().session.doc().unwrap().doc.item(id).unwrap().bounds().x0;
    let dragged_left = |h: &mut Harness<'static, DesignApp>, mode| {
        h.state_mut().ui.screen_mode = mode;
        h.state_mut().run("selection.set", json!({"ids": [id.0]})).unwrap();
        h.run_steps(2);
        drag(h, a, b);
        let x0 = left(h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(2);
        assert!((left(h) - 140.0).abs() < 0.01, "undo restores the frame: {}", left(h));
        x0
    };
    let preview = dragged_left(&mut h, ScreenMode::Preview);
    assert!(preview > 101.0, "Preview hides the guide, so it does not attract the frame: left {preview}");
    let normal = dragged_left(&mut h, ScreenMode::Normal);
    assert!((normal - 100.0).abs() < 0.01, "the normal view snaps the frame to the guide: left {normal}");
}

#[test]
fn mouse_double_clicking_a_frame_handle_fits_with_one_undo_step() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = designcraft_doc::ItemId(
        app.run("frame.create", json!({"rect": [100, 100, 400, 300], "content": "text", "text": "Fit this text"})).unwrap()["id"].as_u64().unwrap(),
    );
    app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    let original = app.session.doc().unwrap().doc.item(id).unwrap().bounds();
    // 60 frames a second: the default 0.25 s step puts two clicks past egui's double-click delay.
    let mut h = crate::test_window::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    let app = h.state();
    let st = app.session.doc().unwrap();
    let layout = CanvasLayout::new(&st.doc, false);
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let p = xf.to_screen(layout.xf(SpreadRef::Doc(0)) * Point::new(original.x1, original.y1));
    h.hover_at(p);
    h.step();
    // Separate frames model the actual mouse, including egui's release-time double click.
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            h.step();
        }
    }
    h.run_steps(2);
    let fitted = h.state().session.doc().unwrap().doc.item(id).unwrap().bounds();
    assert!(fitted.width() < original.width() && fitted.height() < original.height(), "{fitted:?}");
    assert_eq!(h.state().session.tool_id(), "selection");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state().session.doc().unwrap().doc.item(id).unwrap().bounds(), original);
}

const ART: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50" width="100pt" height="50pt"><path d="M0,0 C30,0 70,50 100,50" fill="none" stroke="#000" stroke-width="2"/></svg>"##;

#[test]
fn pasting_svg_from_another_app_places_editable_paths_in_the_middle_of_the_view() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let mut h = harness(app);
    h.run_steps(2);
    let undo = h.state().session.doc().unwrap().history.undo.len();
    h.event(egui::Event::Paste(ART.into()));
    h.run_steps(2);
    let app = h.state();
    let st = app.session.doc().unwrap();
    assert_eq!(st.history.undo.len(), undo + 1, "one undo step");
    let id = *st.selection.items.first().expect("the pasted path is selected");
    let it = st.doc.item(id).unwrap();
    assert_eq!(it.shape, designcraft_doc::Shape::Path);
    assert_eq!(it.path.subpaths[0].anchors.len(), 2);
    assert!((it.stroke.weight - 2.0).abs() < 1e-9);
    // Centred where text from another app would go: the middle of the view.
    let (_, centre) = view_centre(app).unwrap();
    assert!((it.bounds().center() - centre).hypot() < 0.01, "{:?} vs {centre:?}", it.bounds());
}

#[test]
fn the_paste_in_place_shortcut_pastes_in_place_and_plain_paste_offsets() {
    let (_clip, services) = fake_clipboard(Some("older text"), None);
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let original = app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
    app.run("edit.copy", json!({})).unwrap();
    // The system clipboard holds the copy: the text a paste event brings is not pasted.
    let clip = "older text".to_string();
    let mut h = harness(app);
    let paste = |h: &mut Harness<'static, DesignApp>, modifiers: egui::Modifiers| {
        // As egui-winit delivers Ctrl+Alt+Shift+V (Cmd on macOS): the chord's paste and the V release, no V press; here the
        // modifiers are released within the same frame.
        let release = egui::Event::Key { key: egui::Key::V, physical_key: None, pressed: false, repeat: false, modifiers };
        let none = egui::Event::ModifiersChanged(egui::Modifiers::NONE);
        h.input_mut().events.extend([egui::Event::ModifiersChanged(modifiers), egui::Event::Paste(clip.clone()), release, none]);
        h.run_steps(2);
        let st = h.state().session.doc().unwrap();
        let pasted = *st.selection.items.first().expect("the copy is selected");
        assert_ne!(pasted.0, id);
        st.doc.item(pasted).unwrap().bounds()
    };
    let command = if cfg!(target_os = "macos") {
        egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND
    } else {
        egui::Modifiers::CTRL | egui::Modifiers::COMMAND
    };
    let in_place = command | egui::Modifiers::ALT | egui::Modifiers::SHIFT;
    assert_eq!(paste(&mut h, in_place), original, "Paste in Place");
    let moved = paste(&mut h, command);
    assert!((moved.x0 - original.x0 - 12.0).abs() < 1e-9 && (moved.y0 - original.y0 - 12.0).abs() < 1e-9, "{moved:?}");
    // The modifiers went down in an earlier frame than the paste.
    h.event_modifiers(egui::Event::Paste(clip.clone()), in_place);
    h.run_steps(2);
    let st = h.state().session.doc().unwrap();
    let pasted = *st.selection.items.first().expect("the copy is selected");
    assert_eq!(st.doc.item(pasted).unwrap().bounds(), original);
}

#[test]
fn the_paste_in_place_shortcut_keeps_formatting_at_a_caret() {
    let (_clip, services) = fake_clipboard(None, None);
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.run("file.new", json!({})).unwrap();
    let source = app.run("frame.create", json!({"rect": [72, 72, 300, 160], "content": "text", "text": "Copied"})).unwrap();
    let target = app.run("frame.create", json!({"rect": [72, 200, 300, 300], "content": "text", "text": "Target"})).unwrap();
    let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
    app.run("tool.select", json!({"tool": "type"})).unwrap();
    app.run("text.select", json!({"story": source["story"], "anchor": 0, "focus": 6})).unwrap();
    app.run("type.char", json!({"attrs": {"fontStyle": "Bold"}})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    app.finish_copy();
    app.run("text.select", json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();

    let mut h = harness(app);
    let command = if cfg!(target_os = "macos") {
        egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND
    } else {
        egui::Modifiers::CTRL | egui::Modifiers::COMMAND
    };
    let in_place = command | egui::Modifiers::ALT | egui::Modifiers::SHIFT;
    h.event_modifiers(egui::Event::Paste("Copied".into()), in_place);
    h.run_steps(2);
    let story = h.state().session.doc().unwrap().doc.story(target).unwrap();
    assert_eq!(story.text, "CopiedTarget");
    assert_eq!(story.char_format_at(0).over.font_style.as_deref(), Some("Bold"));
}

#[test]
fn edit_paste_from_the_menu_pastes_svg_on_the_system_clipboard_as_paths() {
    let services = crate::Services { clipboard_text: Some(Box::new(|| Some(ART.to_string()))), ..Default::default() };
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.native_menu = true;
    app.run("file.new", json!({})).unwrap();
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    let st = app.session.doc().unwrap();
    let id = *st.selection.items.first().expect("the pasted path is selected");
    assert_eq!(st.doc.item(id).unwrap().shape, designcraft_doc::Shape::Path);
    assert!(st.selection.text.is_none(), "paths, not a text frame of markup");
    // With an insertion point, the markup is text like any other.
    let story = app.run("frame.create", json!({"rect": [10, 10, 300, 300], "content": "text"})).unwrap()["story"].clone();
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    let items = app.session.doc().unwrap().doc.spreads[0].items.len();
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(app.session.doc().unwrap().doc.spreads[0].items.len(), items, "no paths added");
}

/// The embedded image the selected frame shows: its pixel size and the asset's name.
fn pasted_image(app: &DesignApp) -> Option<((u32, u32), String)> {
    let st = app.session.doc().unwrap();
    let id = *st.selection.items.first()?;
    let designcraft_doc::Content::Graphic(g) = &st.doc.item(id)?.content else { return None };
    let asset = &st.doc.assets[&g.asset];
    assert_eq!(asset.link, None, "embedded");
    Some((asset.pixels?, asset.name.clone()))
}

#[test]
fn edit_paste_from_the_menu_places_the_clipboard_image() {
    let (clip, services) = fake_clipboard(None, Some((40, 30)));
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.native_menu = true;
    app.run("file.new", json!({})).unwrap();
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(pasted_image(&app), Some(((40, 30), designcraft_engine::cmd::PASTED_IMAGE_NAME.to_string())));
    // A browser puts the image's address beside it: the image wins.
    copy_elsewhere(&clip, Some("https://example.com/cat.png"), Some((8, 6)));
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(pasted_image(&app).map(|(px, _)| px), Some((8, 6)));
    // Empty text beside the image counts as no text.
    copy_elsewhere(&clip, Some(""), Some((12, 9)));
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(pasted_image(&app).map(|(px, _)| px), Some((12, 9)));
    // Other text wins over a picture of it.
    copy_elsewhere(&clip, Some("Some words"), Some((8, 6)));
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(pasted_image(&app), None);
    assert!(app.session.doc().unwrap().selection.text.is_none(), "a text frame, selected as an object");
    // Too many pixels: refused with a message, and nothing is added.
    copy_elsewhere(&clip, None, Some((9000, 8000)));
    let items = app.session.doc().unwrap().doc.spreads[0].items.len();
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(app.session.doc().unwrap().doc.spreads[0].items.len(), items);
    assert!(app.ui.status.contains("64 million"), "{}", app.ui.status);
}

#[test]
fn objects_copied_here_still_paste_as_objects_until_another_image_is_copied() {
    let (clip, services) = fake_clipboard(None, Some((40, 30)));
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.native_menu = true;
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [100, 100, 200, 200], "content": "text"})).unwrap()["id"].clone();
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    crate::menus::activate(&mut app, "edit.copy", &Value::Null);
    // The copy's formats are still being made: it counts as on the clipboard already.
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(pasted_image(&app), None, "the copied text frame");
    assert_ne!(app.session.doc().unwrap().selection.items.first().map(|i| i.0), id.as_u64());
    app.finish_copy();
    assert_eq!(clip.borrow().written.len(), 2, "the copy at once, then its rendered formats");
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(pasted_image(&app), None, "the copied text frame again, not its PDF");
    // An image copied in another application since then pastes.
    copy_elsewhere(&clip, None, Some((40, 30)));
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(pasted_image(&app).map(|(px, _)| px), Some((40, 30)), "an image copied since then");
}

/// The path or graphic the last paste selected: its shape and whether it holds a graphic.
fn selected_shape(app: &DesignApp) -> (designcraft_doc::Shape, bool) {
    let st = app.session.doc().unwrap();
    let item = st.doc.item(*st.selection.items.first().expect("something is selected")).unwrap();
    (item.shape, matches!(item.content, designcraft_doc::Content::Graphic(_)))
}

/// A one-page PDF of a `w × h` pt page.
fn page_pdf(w: u32, h: u32) -> Vec<u8> {
    let mut s = designcraft_engine::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("layout.pageSize", &json!({"pages": [1], "width": w, "height": h})).unwrap();
    designcraft_engine::cmd::base64_decode(s.execute("file.exportPdf", &json!({})).unwrap()["base64"].as_str().unwrap())
}

#[test]
fn paste_takes_svg_under_its_own_type_before_the_text_and_the_bitmap_beside_it() {
    let (clip, services) = fake_clipboard(Some("Some words"), Some((40, 30)));
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.native_menu = true;
    app.run("file.new", json!({})).unwrap();
    clip.borrow_mut().svg = Some(ART.to_string());
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(selected_shape(&app), (designcraft_doc::Shape::Path, false));
    assert_eq!(pasted_image(&app), None);
    // The SVG comes before a PDF on the same clipboard.
    clip.borrow_mut().graphic = Some(("Pasted graphic.pdf".into(), page_pdf(144, 72)));
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(selected_shape(&app), (designcraft_doc::Shape::Path, false));
    // While text is edited the clipboard's SVG is not pasted: the text is.
    let story = app.run("frame.create", json!({"rect": [10, 400, 300, 600], "content": "text"})).unwrap()["story"].clone();
    app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    let items = app.session.doc().unwrap().doc.spreads[0].items.len();
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(app.session.doc().unwrap().doc.spreads[0].items.len(), items, "no path added while typing");
}

#[test]
fn paste_places_a_pdf_on_the_clipboard_unless_text_is_beside_it() {
    let (clip, services) = fake_clipboard(None, Some((40, 30)));
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.native_menu = true;
    app.run("file.new", json!({})).unwrap();
    clip.borrow_mut().graphic = Some(("Pasted graphic.pdf".into(), page_pdf(144, 72)));
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    let st = app.session.doc().unwrap();
    let b = st.doc.item(*st.selection.items.first().unwrap()).unwrap().bounds();
    assert!(selected_shape(&app).1 && (b.width() - 144.0).abs() < 1e-6 && (b.height() - 72.0).abs() < 1e-6, "{b:?}");
    // A bare address beside it counts as no text; words are text, and a word processor's PDF of them is not pasted.
    for (text, graphic) in [("https://example.com/a.pdf", true), ("Some words", false)] {
        app.run("selection.set", json!({"ids": []})).unwrap();
        let items = app.session.doc().unwrap().doc.spreads[0].items.len();
        copy_elsewhere(&clip, Some(text), None);
        clip.borrow_mut().graphic = Some(("Pasted graphic.pdf".into(), page_pdf(144, 72)));
        crate::menus::activate(&mut app, "edit.paste", &Value::Null);
        assert_eq!(app.session.doc().unwrap().doc.spreads[0].items.len(), items + 1, "{text}");
        assert_eq!(selected_shape(&app).1, graphic, "{text}");
    }
}

#[test]
fn objects_copied_here_win_over_the_svg_and_pdf_on_the_clipboard() {
    // The clipboard held another app's SVG and PDF before the copy.
    let (clip, services) = fake_clipboard(None, None);
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.native_menu = true;
    app.run("file.new", json!({})).unwrap();
    clip.borrow_mut().svg = Some(ART.to_string());
    clip.borrow_mut().graphic = Some(("Pasted graphic.pdf".into(), page_pdf(144, 72)));
    let id = app.run("frame.create", json!({"rect": [100, 100, 200, 200], "content": "text"})).unwrap()["id"].clone();
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    crate::menus::activate(&mut app, "edit.copy", &Value::Null);
    let items = app.session.doc().unwrap().doc.spreads[0].items.len();
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    assert_eq!(app.session.doc().unwrap().doc.spreads[0].items.len(), items + 1, "the copied frame, once");
    assert_ne!(selected_shape(&app).0, designcraft_doc::Shape::Path, "not the SVG's path");
    assert!(!selected_shape(&app).1, "not the PDF");
}

#[test]
fn copying_objects_writes_pdf_and_png_and_the_paste_keys_paste_the_objects_back() {
    // No native menu: the copy and paste keys arrive as egui events. A copy without text puts no
    // text on the clipboard, so the paste key brings its picture.
    let (clip, services) = fake_clipboard(Some("older text"), Some((40, 30)));
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [100, 100, 200, 200]})).unwrap()["id"].clone();
    app.run("object.fill", json!({"ids": [id], "swatch": "[Black]"})).unwrap();
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    let mut h = harness(app);
    h.run_steps(2);
    h.event(egui::Event::Copy);
    h.run_steps(1);
    h.state_mut().finish_copy();
    {
        let c = clip.borrow();
        let [at_once, formats] = c.written.as_slice() else { panic!("the copy at once, then its rendered formats: {}", c.written.len()) };
        assert!(at_once.private.is_some() && at_once.pdf.is_none(), "DesignCraft's own flavour first, unrendered");
        assert!(formats.pdf.as_ref().is_some_and(|pdf| pdf.starts_with(b"%PDF")), "a PDF");
        assert!(formats.png.as_ref().is_some_and(|png| png.starts_with(b"\x89PNG")), "a PNG");
        assert_eq!(formats.text, None, "a rectangle has no text");
    }
    h.state_mut().run("selection.set", json!({"ids": []})).unwrap();
    let image = |w, h| egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([w, h], egui::Color32::RED)));
    let items = h.state().session.doc().unwrap().doc.spreads[0].items.len();
    h.input_mut().events.push(image(417, 417));
    h.run_steps(2);
    assert_eq!(h.state().session.doc().unwrap().doc.spreads[0].items.len(), items + 1, "pasted once");
    assert_eq!(pasted_image(h.state()), None, "the rectangle, not its picture");
    // An image copied in another app since then pastes as an image.
    copy_elsewhere(&clip, None, Some((20, 10)));
    h.input_mut().events.push(image(20, 10));
    h.run_steps(2);
    assert_eq!(pasted_image(h.state()).map(|(px, _)| px), Some((20, 10)));
}

#[test]
fn native_menu_copy_writes_the_formats_and_text_copies_paste_as_text() {
    let (clip, services) = fake_clipboard(None, None);
    let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
    app.native_menu = true;
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [100, 100, 300, 160], "content": "text", "text": "Hello"})).unwrap();
    app.run("selection.set", json!({"ids": [r["id"]]})).unwrap();
    crate::menus::activate(&mut app, "edit.copy", &Value::Null);
    app.finish_copy();
    {
        let c = clip.borrow();
        let formats = c.written.last().expect("the copy was written");
        assert!(formats.pdf.is_some() && formats.png.is_some());
        assert_eq!(formats.text.as_deref(), Some("Hello"), "the frame's story");
    }
    // Text selected in a story: a text-only write, and Paste pastes text.
    app.run("text.select", json!({"story": r["story"], "anchor": 0, "focus": 4})).unwrap();
    crate::menus::activate(&mut app, "edit.copy", &Value::Null);
    assert_eq!(
        clip.borrow().written.last().cloned(),
        Some(designcraft_engine::cmd::ClipboardFormats { text: Some("Hell".into()), ..Default::default() })
    );
    app.run("edit.deselectAll", json!({})).unwrap();
    crate::menus::activate(&mut app, "edit.paste", &Value::Null);
    let st = app.session.doc().unwrap();
    let pasted = st.doc.item(*st.selection.items.first().unwrap()).unwrap();
    let story = pasted.text_frame().expect("a new text frame").story;
    assert_eq!(st.doc.story(story).unwrap().text, "Hell");
}

#[test]
fn the_paste_keys_place_an_image_in_the_selected_empty_frame_but_not_in_text() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [100, 100, 300, 250]})).unwrap()["id"].as_u64().unwrap();
    app.run("selection.set", json!({"ids": [frame]})).unwrap();
    let mut h = harness(app);
    let image = || egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([20, 10], egui::Color32::RED)));
    h.input_mut().events.push(image());
    h.run_steps(2);
    assert_eq!(h.state().session.doc().unwrap().selection.items.first().map(|i| i.0), Some(frame), "the frame took it");
    assert_eq!(pasted_image(h.state()).map(|(px, _)| px), Some((20, 10)));
    // While text is edited, the image is not pasted and the status bar says why.
    let story = h.state_mut().run("frame.create", json!({"rect": [10, 400, 300, 600], "content": "text"})).unwrap()["story"].clone();
    h.state_mut().run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    let items = h.state().session.doc().unwrap().doc.spreads[0].items.len();
    h.input_mut().events.push(image());
    h.run_steps(2);
    assert_eq!(h.state().session.doc().unwrap().doc.spreads[0].items.len(), items);
    assert!(h.state().ui.status.contains("stop editing the text"), "{}", h.state().ui.status);
}

#[test]
fn a_paste_keys_image_past_the_size_limit_is_refused_without_copying_its_pixels() {
    // The size says 72 million pixels; the four pixels it holds are not copied.
    let big = egui::ColorImage { size: [9000, 8000], source_size: egui::vec2(9000.0, 8000.0), pixels: vec![egui::Color32::RED; 4] };
    let image = crate::ClipboardImage::from_color_image(&big);
    let crate::ClipboardImage::Pixels { width, height, rgba } = &image else { panic!("a bitmap") };
    assert_eq!((*width, *height, rgba.len()), (9000, 8000, 0));
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let items = app.session.doc().unwrap().doc.spreads[0].items.len();
    assert!(app.paste_clipboard_image(image).is_err());
    assert_eq!(app.session.doc().unwrap().doc.spreads[0].items.len(), items);
    assert!(app.ui.status.contains("64 million"), "{}", app.ui.status);
    // An image within the limit keeps its pixels.
    let small = crate::ClipboardImage::from_color_image(&egui::ColorImage::filled([3, 2], egui::Color32::RED));
    let crate::ClipboardImage::Pixels { width, height, rgba } = small else { panic!("a bitmap") };
    assert_eq!((width, height), (3, 2));
    assert_eq!(rgba, [255, 0, 0, 255].repeat(6));
}

#[test]
fn selected_merged_owners_paint_the_same_row_and_column_targets() {
    for column in [true, false] {
        for merged in [false, true] {
            let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"pages": 1})).unwrap();
            app.run("frame.create", json!({"rect": [36, 36, 300, 300], "content": "text"})).unwrap();
            app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
            if merged {
                let range = if column { json!({"rows": [0, 0], "cols": [0, 1]}) } else { json!({"rows": [0, 1], "cols": [0, 0]}) };
                app.run("table.select", range).unwrap();
                app.run("table.merge", json!({})).unwrap();
            }
            app.run("table.select", json!({"rows": [1, 1], "cols": [1, 1]})).unwrap();
            app.run(if column { "table.selectColumn" } else { "table.selectRow" }, json!({})).unwrap();
            let st = app.session.doc().unwrap();
            let selection = st.selection.clone();
            let ts = selection.text.unwrap();
            let selected = selection.cells.unwrap();
            assert_eq!(
                selected.range,
                if column { designcraft_doc::CellRange::new(0, 1, 1, 1) } else { designcraft_doc::CellRange::new(1, 0, 1, 1) }
            );
            let layout = CanvasLayout::new(&st.doc, st.editing_parents);
            let cs = app.session.cache.get(&st.doc, ts.story, None);
            let ft = &cs.frames[0];
            let table = ft.tables.iter().find(|t| t.table == selected.table).unwrap();
            let (a, _) = item_canvas_xf(&st.doc, &layout, ft.frame).unwrap();
            let m = a * st.doc.text_xf(st.doc.item(ft.frame).unwrap());
            let xf = Xf { min: pos2(0.0, 0.0), origin: Point::new(0.0, 0.0), zoom: 1.0, rot: 0, pivot: pos2(0.0, 0.0) };
            let owners = if merged {
                [(0, 0), (1, 1)]
            } else if column {
                [(0, 1), (1, 1)]
            } else {
                [(1, 0), (1, 1)]
            };
            let expected: Vec<_> = owners
                .into_iter()
                .map(|(r, c)| {
                    let rect = table.cells.iter().find(|cell| cell.row == r && cell.col == c).unwrap().rect;
                    vec![
                        xf.to_screen(m * Point::new(rect.x0, rect.y0)),
                        xf.to_screen(m * Point::new(rect.x1, rect.y0)),
                        xf.to_screen(m * Point::new(rect.x1, rect.y1)),
                        xf.to_screen(m * Point::new(rect.x0, rect.y1)),
                    ]
                })
                .collect();
            let ctx = crate::test_window::context();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                draw_text_selection(&app, ui.painter(), &xf, &st.doc, &layout, ts, Some(selected));
            });
            output.textures_delta.clear();
            let tint = Color32::from_rgba_unmultiplied(80, 140, 255, 90);
            let painted: Vec<_> = output
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    egui::Shape::Path(path) if path.fill == tint => {
                        assert!(path.closed);
                        assert_eq!(path.stroke, egui::epaint::PathStroke::NONE);
                        Some(path.points)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(painted, expected, "only the two touched owners are tinted; column={column}, merged={merged}");
            assert_eq!(app.session.doc().unwrap().selection, selection);
        }
    }
}

/// A selected group lists the text frames inside it for ports.
#[test]
fn grouped_text_frames_get_ports() {
    let mut s = designcraft_engine::Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let a = s.execute("frame.create", &json!({"rect": [10, 10, 110, 60], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [10, 80, 110, 130]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
    let g = s.execute("object.group", &json!({})).unwrap()["id"].as_u64().unwrap();
    let doc = &s.doc().unwrap().doc;
    let group = doc.item(designcraft_doc::ItemId(g)).unwrap();
    let mut out = Vec::new();
    text_frames_in(group, 0, &mut out);
    assert_eq!(out.iter().map(|(it, _)| it.id.0).collect::<Vec<_>>(), vec![a], "one text frame in the group");
    // A plain text frame lists itself.
    out.clear();
    text_frames_in(out_frame(doc, a), 0, &mut out);
    assert_eq!(out.len(), 1);
}

/// A selected group paints both ports of the overset text frame inside it, on top of the
/// group's own selection marks.
#[test]
fn a_selected_group_paints_both_ports_of_its_text_frame() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let s = &mut app.session;
    let text = "far too much text for a frame this small, over and over again ".repeat(8);
    let a = s.execute("frame.create", &json!({"rect": [100, 100, 200, 140], "content": "text", "text": text})).unwrap()["id"].as_u64().unwrap();
    let b = s.execute("frame.create", &json!({"rect": [100, 200, 200, 260]})).unwrap()["id"].as_u64().unwrap();
    s.execute("selection.set", &json!({"ids": [a, b]})).unwrap();
    let g = s.execute("object.group", &json!({})).unwrap()["id"].as_u64().unwrap();
    s.execute("transform.rotate", &json!({"angle": 30, "ids": [g]})).unwrap();
    s.execute("selection.set", &json!({"ids": [g]})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let xf = Xf { min: pos2(0.0, 0.0), origin: Point::new(0.0, 0.0), zoom: 1.0, rot: 0, pivot: pos2(0.0, 0.0) };
    let ctx = crate::test_window::context();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        draw_selection(&app, ui.painter(), &xf, &doc, &layout);
    });
    output.textures_delta.clear();
    let white: Vec<Rect> = output
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            egui::Shape::Rect(r) if r.fill == Color32::WHITE => Some(r.rect),
            _ => None,
        })
        .collect();
    for out in [false, true] {
        let c = xf.to_screen(designcraft_tools::thread::port_center(&doc, &layout, designcraft_doc::ItemId(a), out, xf.zoom).unwrap());
        let port = white.iter().position(|r| (r.center() - c).length() < 0.01).unwrap_or_else(|| panic!("port (out: {out}) at {c:?}"));
        assert!(!white[port + 1..].iter().any(|r| r.contains(c)), "nothing painted later covers the port (out: {out})");
    }
}

fn out_frame(doc: &Document, id: u64) -> &Item {
    doc.item(designcraft_doc::ItemId(id)).unwrap()
}

/// An overset frame inside a group is listed for the red mark even when nothing is
/// selected; a frame with room, or a hidden one, is not.
#[test]
fn overset_frames_are_found_inside_groups() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let s = &mut app.session;
    let frame_with = |s: &mut designcraft_engine::Session, rect: [f64; 4], text: &str| {
        s.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text})).unwrap()["id"].as_u64().unwrap()
    };
    let tiny = frame_with(s, [10.0, 10.0, 40.0, 16.0], "far too much text for a frame this small, over and over again");
    let roomy = frame_with(s, [10.0, 100.0, 300.0, 300.0], "fits");
    s.execute("selection.set", &json!({"ids": [tiny, roomy]})).unwrap();
    s.execute("object.group", &json!({})).unwrap();
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let mut out = Vec::new();
    overset_frames(&app, &doc, &doc.spreads[0].items, 0, &mut out);
    assert_eq!(out.iter().map(|it| it.id.0).collect::<Vec<_>>(), vec![tiny]);
    // Hidden: no mark.
    app.session.execute("object.hide", &json!({"ids": [tiny]})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    out.clear();
    overset_frames(&app, &doc, &doc.spreads[0].items, 0, &mut out);
    assert!(out.is_empty());
}

/// While parents are edited, a document page's frames have no place on the canvas (they fell back
/// to the identity transform and their ¶ marks and other overlays piled onto the right parent
/// page), and the reverse.
#[test]
fn document_pages_have_no_place_on_the_parent_canvas() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2})).unwrap();
    let s = &mut app.session;
    let body =
        s.execute("frame.create", &json!({"rect": [36, 36, 300, 300], "content": "text", "text": "one\ntwo"})).unwrap()["id"].as_u64().unwrap();
    let head = s
        .execute("frame.create", &json!({"spread": {"kind": "parent", "index": 0}, "rect": [36, 10, 300, 30], "content": "text", "text": "head"}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let (body, head) = (designcraft_doc::ItemId(body), designcraft_doc::ItemId(head));
    let pages = CanvasLayout::new(&doc, false);
    assert!(item_canvas_xf(&doc, &pages, body).is_some());
    assert!(item_canvas_xf(&doc, &pages, head).is_none());
    let parents = CanvasLayout::new(&doc, true);
    assert!(item_canvas_xf(&doc, &parents, body).is_none(), "a page frame is not drawn over the parent");
    assert!(item_canvas_xf(&doc, &parents, head).is_some());
}

/// The always-on overset mark sits at the frame's out port, a step along its own right edge
/// (so a rotated frame gets it inside its edge, not straight up from the corner), and a
/// selected overset frame gets only the mark its ports draw.
#[test]
fn overset_mark_sits_on_the_out_port_once() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let s = &mut app.session;
    let id = s
        .execute("frame.create", &json!({"rect": [100, 100, 200, 160], "content": "text", "text": "far too much text for a frame this small, over and over again ".repeat(8)}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.execute("transform.rotate", &json!({"angle": 90, "ids": [id]})).unwrap();
    s.execute("selection.set", &json!({"ids": []})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let zoom = 1.0;
    let marks = overset_marks(&app, &doc, &layout, &doc.spreads[0].items, zoom, &ported_frames(&app, &doc));
    assert_eq!(marks.len(), 1);
    let it = out_frame(&doc, id);
    let (a, _) = item_canvas_xf(&doc, &layout, it.id).unwrap();
    let m = a * it.xf;
    let r = it.inner_bounds();
    let corner = m * Point::new(r.x1, r.y1);
    let edge = (m * Point::new(r.x1, r.y0)) - corner;
    let d = marks[0].1 - corner;
    assert!((d.x * edge.y - d.y * edge.x).abs() < 1e-6, "the mark lies on the frame's right edge: {d:?} along {edge:?}");
    assert!((d.hypot() - 12.0 / zoom).abs() < 1e-6, "12 screen px from the corner: {d:?}");
    // Selected: the ports draw the mark, so no always-on mark is added.
    app.session.execute("selection.set", &json!({"ids": [id]})).unwrap();
    let marks = overset_marks(&app, &doc, &layout, &doc.spreads[0].items, zoom, &ported_frames(&app, &doc));
    assert!(marks.is_empty());
}

/// An idle frame of the canvas paints the spreads in view and looks up their stories: a document
/// ten times as long adds no shape and no story lookup, and the view shows the same shapes.
#[test]
fn an_idle_canvas_frame_does_the_same_work_for_a_longer_document() {
    // Every page holds an empty frame and an overset text frame with a story of its own.
    let work = |pages: usize| {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"pages": pages, "facingPages": false})).unwrap();
        let text = "far too much text for a frame this small, over and over again ".repeat(8);
        for page in 0..pages {
            app.run("frame.create", json!({"spread": page, "rect": [36, 36, 300, 200]})).unwrap();
            app.run("frame.create", json!({"spread": page, "rect": [36, 300, 200, 340], "content": "text", "text": text})).unwrap();
        }
        app.run("edit.deselectAll", json!({})).unwrap();
        let ctx = crate::test_window::context();
        canvas_frame_shapes(&mut app, &ctx);
        go_to_page(&mut app, 0);
        canvas_frame_shapes(&mut app, &ctx);
        assert_eq!(current_page(&app), Some(0));
        // With nothing composed, the stories composed after one more frame are the ones it looked up.
        app.session.cache.clear();
        let shapes = canvas_frame_shapes(&mut app, &ctx);
        let showing = shapes.iter().filter(|s| s.clip_rect.intersects(s.shape.visual_bounding_rect())).count();
        let doc = &app.session.active().unwrap().doc;
        let composed = doc.stories.keys().filter(|id| app.session.cache.composed_for(doc, **id).is_some()).count();
        (shapes.len(), showing, composed)
    };
    let (short, long) = (work(4), work(40));
    assert_eq!(long.1, short.1, "shapes in view");
    assert_eq!(long.0, short.0, "shapes painted");
    assert_eq!(long.2, short.2, "stories looked up");
    assert!((1..4).contains(&long.2), "the stories in view, not all 40: {}", long.2);
}

/// A frame on the pasteboard keeps its edges while its page is out of view, in a rotated view
/// too, and a view that shows none of it paints none of them.
#[test]
fn frame_edges_are_painted_for_the_frames_in_view() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [-300, 100, -200, 200], "content": "text", "text": "a"})).unwrap()["id"].as_u64().unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let it = out_frame(&doc, id);
    let (a, _) = item_canvas_xf(&doc, &layout, it.id).unwrap();
    let frame = a.transform_rect_bbox(it.bounds());
    assert!(frame.x1 < layout.slots[0].bounds.x0 - 150.0, "the frame is on the pasteboard, left of the page");
    let window = Rect::from_min_size(Pos2::ZERO, vec2(200.0, 200.0));
    let edges = |xf: Xf| {
        let ctx = crate::test_window::context();
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
            draw_frames(&app, &ui.painter_at(window), &xf, &doc, &layout);
        });
        out.textures_delta.clear();
        out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Path(_))).count()
    };
    // The frame 20 points inside a window too small to reach the page.
    let near = Xf { min: Pos2::ZERO, origin: Point::new(frame.x0 - 20.0, frame.y0 - 20.0), zoom: 1.0, rot: 0, pivot: window.center() };
    assert_eq!(edges(near), 1);
    assert_eq!(edges(Xf { rot: 1, ..near }), 1);
    // The same window over the page: the frame is out of view.
    assert_eq!(edges(Xf { origin: Point::new(layout.slots[0].bounds.x0, frame.y0 - 20.0), ..near }), 0);
}

/// A text frame of several columns shows both edges of each gutter, selected or not, inside the
/// frame and where its text sets the columns; a frame with an inset shows the box its text is set
/// in; one column and no inset shows only the frame's edge (#2398).
#[test]
fn text_frames_show_their_column_guides() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [100, 100, 400, 300], "content": "text", "text": "a"})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textFrameOptions", json!({"ids": [id], "columns": 3, "gutter": 12})).unwrap();
    let single = app.run("frame.create", json!({"rect": [100, 400, 400, 500], "content": "text", "text": "b"})).unwrap()["id"].as_u64().unwrap();
    let inset = app.run("frame.create", json!({"rect": [100, 550, 400, 650], "content": "text", "text": "c"})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textFrameOptions", json!({"ids": [inset], "inset": [12, 12, 12, 12]})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let cache = &app.session.cache;
    let it = out_frame(&doc, id);
    let guides = super::frames::column_guides(&doc, cache, it);
    // Two gutters, two edges each; each gutter's edges are 12 pt apart, inside the frame.
    assert_eq!(guides.len(), 4, "{guides:?}");
    let inner = it.inner_bounds();
    for (p0, p1) in &guides {
        assert!(p0.x == p1.x && p0.y < p1.y, "an upright line: {p0:?} {p1:?}");
        assert!(inner.x0 < p0.x && p0.x < inner.x1 && inner.y0 <= p0.y && p1.y <= inner.y1, "inside the frame: {p0:?} {p1:?}");
    }
    for g in guides.chunks(2) {
        assert!((g[1].0.x - g[0].0.x - 12.0).abs() < 1e-6, "a gutter's two edges: {g:?}");
    }
    assert!(super::frames::column_guides(&doc, cache, out_frame(&doc, single)).is_empty());
    // The inset box: four sides, inside the frame by the inset.
    let boxed = out_frame(&doc, inset);
    let sides = super::frames::column_guides(&doc, cache, boxed);
    assert_eq!(sides.len(), 4, "{sides:?}");
    let b = boxed.inner_bounds();
    for (p, q) in &sides {
        for pt in [p, q] {
            assert!(b.x0 < pt.x && pt.x < b.x1 && b.y0 < pt.y && pt.y < b.y1, "inside the frame: {pt:?}");
        }
    }
    // On the canvas: the gutters and the inset box are painted with the frames' edges, though
    // nothing is selected.
    let layout = CanvasLayout::new(&doc, false);
    let window = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 800.0));
    let (a, _) = item_canvas_xf(&doc, &layout, it.id).unwrap();
    let frame = a.transform_rect_bbox(it.bounds());
    let xf = Xf { min: Pos2::ZERO, origin: Point::new(frame.x0 - 20.0, frame.y0 - 20.0), zoom: 1.0, rot: 0, pivot: window.center() };
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
        draw_frames(&app, &ui.painter_at(window), &xf, &doc, &layout);
    });
    out.textures_delta.clear();
    assert_eq!(out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::LineSegment { .. })).count(), guides.len() + sides.len());
}

/// A 40-line story and a short window onto the top of its page, at 100%: the app, the story's id
/// and length, and the window.
fn long_story_in_a_short_view() -> (DesignApp, u64, usize, Rect) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let text = (1..=40).map(|i| format!("Line {i}")).collect::<Vec<_>>().join("\n");
    let id = app.run("frame.create", json!({"rect": [36, 36, 400, 750], "content": "text", "text": text})).unwrap()["id"].as_u64().unwrap();
    let story = out_frame(&app.session.doc().unwrap().doc, id).text_frame().unwrap().story.0;
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 300.0));
    app.canvas_rect = Some(rect);
    let top = {
        let doc = &app.session.doc().unwrap().doc;
        CanvasLayout::new(doc, false).slot(SpreadRef::Doc(0)).unwrap().to_canvas(Point::new(0.0, 0.0))
    };
    *app.view_mut().unwrap() = crate::state::View { zoom: 1.0, origin: Point::new(top.x - 20.0, top.y - 20.0), fitted: true, rotation: 0 };
    (app, story, text.len(), rect)
}

/// The view follows the caret as InDesign's does: when the caret moves to where its line isn't in
/// view (here to the end of a long story, back to its start, and into a new footnote at the foot
/// of the frame), the view scrolls just enough to show the whole line, keeping zoom. Scrolling
/// away by hand doesn't pull it back, nor does Select All, which moves only the anchor.
#[test]
fn the_view_scrolls_just_enough_to_keep_the_caret_in_sight() {
    let (mut app, story, len, rect) = long_story_in_a_short_view();
    let ctx = egui::Context::default();
    let caret_on_screen = |app: &mut DesignApp| {
        let (a, b) = app.session.text_caret(app.view_info()).unwrap();
        let xf = Xf::new(rect, app.view().unwrap());
        (xf.to_screen(a), xf.to_screen(b))
    };
    let select = |app: &mut DesignApp, at: usize| {
        app.run("text.select", json!({"story": story, "anchor": at, "focus": at})).unwrap();
        super::view::follow_caret(app, &ctx, rect);
    };
    select(&mut app, 0);
    let start = app.view().unwrap().origin;
    // To the end of the story, far below the window: the view scrolls down, no further than to
    // show the line at the bottom, and keeps its zoom and its place across.
    select(&mut app, len);
    let v = *app.view().unwrap();
    assert!(v.origin.y > start.y && v.origin.x == start.x && v.zoom == 1.0, "{v:?}");
    let (a, b) = caret_on_screen(&mut app);
    assert!(rect.contains(a) && rect.contains(b), "the whole caret line shows: {a:?} {b:?}");
    assert!(b.y > rect.center().y, "just enough, so the line is near the bottom: {b:?}");
    // Scrolled back up by hand, with the caret where it was: the view stays put.
    app.view_mut().unwrap().origin = start;
    super::view::follow_caret(&mut app, &ctx, rect);
    assert_eq!(app.view().unwrap().origin, start);
    // Select All moves only the anchor: the caret stays at the end, and the view stays put.
    app.run("edit.selectAll", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().selection.text.map(|t| (t.anchor, t.focus)), Some((0, len)));
    super::view::follow_caret(&mut app, &ctx, rect);
    assert_eq!(app.view().unwrap().origin, start, "a caret that did not move doesn't pull the view back");
    // The caret back at the start shows without scrolling; moved down again, the view follows.
    select(&mut app, 0);
    assert_eq!(app.view().unwrap().origin, start);
    select(&mut app, len);
    assert!(app.view().unwrap().origin.y > start.y);
    // Back to the start: the view scrolls up, no further than to show the first line.
    select(&mut app, 0);
    let (a, _) = caret_on_screen(&mut app);
    assert!(rect.contains(a) && a.y < rect.center().y, "{a:?}");
    // Insert Footnote takes the caret to the note at the foot of the frame: the view goes there.
    app.view_mut().unwrap().origin = start;
    super::view::follow_caret(&mut app, &ctx, rect);
    app.run("footnote.insert", json!({})).unwrap();
    super::view::follow_caret(&mut app, &ctx, rect);
    assert!(app.view().unwrap().origin.y > start.y + 300.0);
    let (a, b) = caret_on_screen(&mut app);
    assert!(rect.contains(a) && rect.contains(b), "the footnote's caret shows: {a:?} {b:?}");
}

/// In a split, only the pane with the keyboard follows the caret: the other keeps its place, also
/// when it then takes the keyboard.
#[test]
fn only_the_pane_with_the_keyboard_follows_the_caret() {
    let (mut app, story, len, rect) = long_story_in_a_short_view();
    let ctx = egui::Context::default();
    let start = app.view().unwrap().origin;
    // Both panes drawn each frame, as `canvas_area` does: pane 0, then pane 1, then the focused one.
    let frame = |app: &mut DesignApp| {
        for pane in [0, 1] {
            app.switch_pane(pane);
            super::view::follow_caret(app, &ctx, rect);
        }
        app.switch_pane(app.focus_pane);
    };
    let origin = |app: &mut DesignApp, pane| {
        app.switch_pane(pane);
        let o = app.view().unwrap().origin;
        app.switch_pane(app.focus_pane);
        o
    };
    let select = |app: &mut DesignApp, at: usize| {
        app.run("text.select", json!({"story": story, "anchor": at, "focus": at})).unwrap();
    };
    app.focus_pane = 0;
    app.switch_pane(1);
    *app.view_mut().unwrap() = crate::state::View { zoom: 1.0, origin: start, fitted: true, rotation: 0 };
    app.switch_pane(0);
    select(&mut app, 0);
    frame(&mut app);
    // Pane 1 scrolled away by hand; the caret moves to the end in pane 0, which follows it.
    app.switch_pane(1);
    let away = Point::new(start.x, start.y + 150.0);
    app.view_mut().unwrap().origin = away;
    app.switch_pane(0);
    select(&mut app, len);
    frame(&mut app);
    assert!(origin(&mut app, 0).y > start.y, "the pane with the keyboard follows");
    assert_eq!(origin(&mut app, 1), away, "the other pane keeps its place");
    // Pane 1 takes the keyboard: it stays where it is, and so does pane 0.
    let first = origin(&mut app, 0);
    app.focus_pane = 1;
    frame(&mut app);
    assert_eq!((origin(&mut app, 0), origin(&mut app, 1)), (first, away));
    // Now the caret moves in pane 1: pane 1 follows, pane 0 stays.
    select(&mut app, 0);
    frame(&mut app);
    assert!(origin(&mut app, 1).y < away.y, "the pane with the keyboard follows");
    assert_eq!(origin(&mut app, 0), first, "the other pane keeps its place");
}

#[test]
fn right_clicking_a_ruler_sets_that_rulers_units() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::NodeT;

    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let mut h = harness(app);
    let rect = h.state().canvas_rect.unwrap();
    assert_eq!(units(&h), (Unit::Picas, Unit::Picas));
    // Vertical ruler: the current unit is checked; picking one sets only the vertical units.
    right_click(&mut h, pos2(rect.min.x - RULER / 2.0, rect.center().y));
    assert_eq!(h.get_by_role_and_label(Role::MenuItemCheckBox, "Picas").accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_role_and_label(Role::MenuItemCheckBox, "Millimeters").click();
    h.run_steps(3);
    assert_eq!(units(&h), (Unit::Picas, Unit::Millimeters));
    // Horizontal ruler.
    right_click(&mut h, pos2(rect.center().x, rect.min.y - RULER / 2.0));
    assert_eq!(h.get_by_role_and_label(Role::MenuItemCheckBox, "Picas").accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_role_and_label(Role::MenuItemCheckBox, "Inches").click();
    h.run_steps(3);
    assert_eq!(units(&h), (Unit::Inches, Unit::Millimeters));
    // The corner where the rulers meet sets both, as InDesign's: nothing is checked while
    // they differ.
    let corner = rect.min - vec2(RULER / 2.0, RULER / 2.0);
    right_click(&mut h, corner);
    for unit in ["Inches", "Millimeters"] {
        assert_eq!(h.get_by_role_and_label(Role::MenuItemCheckBox, unit).accesskit_node().toggled(), Some(Toggled::False));
    }
    let _ = h.get_by_role_and_label(Role::MenuItem, "Hide Rulers");
    let _ = h.get_by_role_and_label(Role::MenuItem, "Lock Zero Point");
    assert!(h.query_by_role_and_label(Role::MenuItem, "Delete All Guides on Spread").is_none(), "only on the horizontal ruler");
    h.get_by_role_and_label(Role::MenuItemCheckBox, "Points").click();
    h.run_steps(3);
    assert_eq!(units(&h), (Unit::Points, Unit::Points));
    // InDesign's list: no Q or Ha.
    right_click(&mut h, corner);
    assert_eq!(h.get_by_role_and_label(Role::MenuItemCheckBox, "Points").accesskit_node().toggled(), Some(Toggled::True));
    assert!(h.query_by_role_and_label(Role::MenuItemCheckBox, "Q").is_none() && h.query_by_role_and_label(Role::MenuItemCheckBox, "H").is_none());
    assert!(h.query_by_role_and_label(Role::MenuItemCheckBox, "Ha").is_none());
    let _ = h.get_by_role_and_label(Role::MenuItemCheckBox, "Inches Decimal");
    // The horizontal ruler's menu also deletes the spread's guides; Hide Rulers hides them.
    right_click(&mut h, pos2(rect.center().x, rect.min.y - RULER / 2.0));
    let _ = h.get_by_role_and_label(Role::MenuItem, "Delete All Guides on Spread");
    h.get_by_role_and_label(Role::MenuItem, "Hide Rulers").click();
    h.run_steps(3);
    assert!(!h.state().ui.rulers);
    // The page opens no units menu.
    right_click(&mut h, rect.center());
    assert!(h.query_by_role_and_label(Role::MenuItemCheckBox, "Points").is_none());
}

/// The live-corner widget draws on a selected rectangle frame; clicking it draws the diamonds.
#[test]
fn live_corner_widget_and_diamonds_draw() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [100, 100, 300, 250], "content": "graphic"})).unwrap();
    let id = app.session.doc().unwrap().doc.spreads[0].items[0].id;
    app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    let setup = egui_kittest::wgpu::default_wgpu_setup();
    let instance = pollster::block_on(setup.new_instance());
    let config = egui_wgpu::WgpuConfiguration { wgpu_setup: setup, ..Default::default() };
    let renderer = match pollster::block_on(egui_wgpu::RenderState::create(&config, &instance, None, egui_wgpu::RendererOptions::PREDICTABLE)) {
        Ok(state) => egui_kittest::wgpu::WgpuTestRenderer::from_render_state(state),
        Err(egui_wgpu::WgpuError::CustomNativeAdapterSelectionError(reason))
            if reason == "No adapter found" && (cfg!(target_os = "freebsd") || std::env::var_os("CI").is_none()) =>
        {
            eprintln!("skipped: no offscreen GPU adapter");
            return;
        }
        Err(error) => panic!("failed to initialize offscreen renderer: {error}"),
    };
    let mut h = crate::test_window::builder().with_size(vec2(1440.0, 900.0)).with_pixels_per_point(1.0).renderer(renderer).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    let screen = |h: &Harness<'_, DesignApp>, x: f64, y: f64| {
        let app = h.state();
        let layout = CanvasLayout::new(&app.session.doc().unwrap().doc, false);
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        xf.to_screen(layout.to_canvas(SpreadRef::Doc(0), Point::new(x, y)))
    };
    let widget = screen(&h, 300.0, 100.0) + vec2(0.0, 11.5);
    let diamond = screen(&h, 100.0, 100.0) + vec2(12.0, 0.0);
    let yellow = |h: &mut Harness<'_, DesignApp>, p: Pos2| -> bool {
        let img = h.render().expect("render UI screenshot");
        let px = img.get_pixel(p.x.round() as u32, p.y.round() as u32).0;
        px[0] > 200 && px[1] > 180 && px[2] < 100
    };
    assert!(yellow(&mut h, widget), "no widget at {widget:?}");
    assert!(!yellow(&mut h, diamond));
    h.hover_at(widget);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: widget, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.step();
    }
    h.run_steps(3);
    assert!(yellow(&mut h, diamond), "no diamond at {diamond:?}");
    assert!(!yellow(&mut h, widget));
}

/// A harness whose frames are 1 ms apart, so two clicks make a double-click.
fn fast_harness(app: DesignApp) -> Harness<'static, DesignApp> {
    let mut h = crate::test_window::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(0.001).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn primary(h: &mut Harness<'_, DesignApp>, pos: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
    h.run_steps(2);
}

fn corner_drag(h: &mut Harness<'_, DesignApp>, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.step();
    primary(h, from, true);
    h.event(egui::Event::PointerMoved(from + (to - from) / 2.0));
    h.run_steps(2);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    primary(h, to, false);
}

fn corner_click(h: &mut Harness<'_, DesignApp>, p: Pos2) {
    h.hover_at(p);
    h.step();
    primary(h, p, true);
    primary(h, p, false);
}

/// Where the rulers measure from (canvas coordinates): the document's zero point on the
/// spread in view (its first page, for a page origin).
fn ruler_zero(app: &DesignApp, doc: &Document, layout: &CanvasLayout) -> Option<Point> {
    ruler_pieces(app, doc, layout, doc.zero_point()).first().map(|p| p.2)
}

fn zero_point(h: &Harness<'_, DesignApp>) -> [f64; 2] {
    h.state().session.doc().unwrap().doc.settings.zero_point
}

#[test]
fn the_ruler_corner_drags_resets_and_locks_the_zero_point() {
    use egui::accesskit::Role;

    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 3})).unwrap();
    let mut h = fast_harness(app);
    let rect = h.state().canvas_rect.unwrap();
    let corner = rect.min - vec2(RULER / 2.0, RULER / 2.0);
    // A click that stays in the corner leaves the zero point.
    corner_click(&mut h, corner);
    assert_eq!(zero_point(&h), [0.0, 0.0]);
    // Dragged out, it lands where released, measured from the spread in view.
    let dest = rect.min + vec2(80.0, 50.0);
    let expected = {
        let app = h.state();
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, false);
        let slot = layout.slots[current_slot(app, &layout).unwrap()];
        let sp = slot.to_spread(Xf::new(rect, app.view().unwrap()).to_canvas(dest));
        let b = st.doc.spread(slot.spread).unwrap().bounds();
        [sp.x - b.x0, sp.y - b.y0]
    };
    corner_drag(&mut h, corner, dest);
    let zp = zero_point(&h);
    assert!((zp[0] - expected[0]).abs() < 0.5 && (zp[1] - expected[1]).abs() < 0.5, "{zp:?} vs {expected:?}");
    assert!(zp[0].abs() > 1.0 && zp[1].abs() > 1.0, "moved: {zp:?}");
    // The rulers measure from the point it was dropped on.
    {
        let app = h.state();
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, false);
        let o = ruler_zero(app, &st.doc, &layout).unwrap();
        let on_screen = Xf::new(rect, app.view().unwrap()).to_screen(o);
        assert!((on_screen - dest).length() < 0.5, "{on_screen:?} vs {dest:?}");
    }
    // A double-click resets it.
    corner_click(&mut h, corner);
    corner_click(&mut h, corner);
    assert_eq!(zero_point(&h), [0.0, 0.0]);
    // Locked from the corner's context menu, the corner ignores drags and double-clicks.
    right_click(&mut h, corner);
    h.get_by_role_and_label(Role::MenuItem, "Lock Zero Point").click();
    h.run_steps(3);
    assert!(h.state().session.doc().unwrap().doc.settings.zero_point_locked);
    corner_drag(&mut h, corner, dest);
    assert_eq!(zero_point(&h), [0.0, 0.0]);
    // Unlocked again from the same menu.
    right_click(&mut h, corner);
    h.get_by_role_and_label(Role::MenuItem, "Unlock Zero Point").click();
    h.run_steps(3);
    corner_drag(&mut h, corner, dest);
    assert_ne!(zero_point(&h), [0.0, 0.0]);
    h.state_mut().run("view.lockZeroPoint", json!({"on": true})).unwrap();
    corner_click(&mut h, corner);
    corner_click(&mut h, corner);
    assert_ne!(zero_point(&h), [0.0, 0.0], "a locked zero point isn't reset");
}

/// Dragging the zero point snaps to ruler guides, as a dragged ruler guide does (#2635):
/// dropped 3 screen px off the crossing of a vertical guide at x 200 and a horizontal
/// guide at y 400, it lands on the crossing, not where the pointer is.
#[test]
fn dragging_the_zero_point_snaps_to_a_ruler_guide() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    for (orientation, position) in [("vertical", 200.0), ("horizontal", 400.0)] {
        app.run("guide.add", json!({"orientation": orientation, "position": position})).unwrap();
    }
    let mut h = fast_harness(app);
    let rect = h.state().canvas_rect.unwrap();
    let corner = rect.min - vec2(RULER / 2.0, RULER / 2.0);
    let (dest, expected) = {
        let app = h.state();
        let xf = Xf::new(rect, app.view().unwrap());
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, false);
        let slot = layout.slots[current_slot(app, &layout).unwrap()];
        // 3 screen px off the crossing on both axes: inside the 4 px snap zone.
        let off = 3.0 / xf.zoom;
        let dest = xf.to_screen(slot.xf * Point::new(200.0 + off, 400.0 + off));
        let b = st.doc.spread(slot.spread).unwrap().bounds();
        (dest, [200.0 - b.x0, 400.0 - b.y0])
    };
    corner_drag(&mut h, corner, dest);
    let zp = zero_point(&h);
    assert!((zp[0] - expected[0]).abs() < 0.5 && (zp[1] - expected[1]).abs() < 0.5, "{zp:?} vs {expected:?}");
}

/// Facing pages, page ruler origin: the zero point snaps across the spine to a guide on the
/// facing page, and the drop is measured from that page, not the one under the pointer
/// (#2635). The pointer sits 3 screen px left of the spine, on the left page; the vertical
/// guide is half a screen px right of the spine, on the right page. Measured from the left
/// page, the landing spot would be a page width off, so a single-page test can't catch that
/// offset coming back.
#[test]
fn dragging_the_zero_point_snaps_across_the_spine_with_a_page_ruler_origin() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    // Spread 1: pages 2 and 3, facing. Page origin: each page restarts the rulers.
    app.run("file.new", json!({"pages": 3, "facingPages": true})).unwrap();
    app.run("document.preferences", json!({"rulerOrigin": "page"})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.settings.ruler_origin, designcraft_doc::RulerOrigin::Page, "the test needs a page ruler origin");
    let mut h = fast_harness(app);
    let rect = h.state().canvas_rect.unwrap();
    // Bring the facing spread into view, as rulers_and_xy_fields_measure_from_the_zero_point_on_every_spread does.
    let facing = designcraft_doc::SpreadRef::Doc(1);
    let slot = {
        let app = h.state_mut();
        let layout = CanvasLayout::new(&app.session.active().unwrap().doc, false);
        let slot = layout.slots.iter().position(|s| s.spread == facing).expect("a facing spread");
        let v = app.view_mut().unwrap();
        let zoom = v.zoom;
        let c = layout.slots[slot].bounds.center();
        v.origin = Point::new(c.x - rect.width() as f64 / 2.0 / zoom, c.y - rect.height() as f64 / 2.0 / zoom);
        slot
    };
    h.run_steps(2);
    let (dest, expected) = {
        let app = h.state();
        let xf = Xf::new(rect, app.view().unwrap());
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, false);
        assert_eq!(current_slot(app, &layout), Some(slot), "the facing spread is in view");
        let slot = &layout.slots[slot];
        let sp = st.doc.spread(facing).unwrap();
        let spine = sp.spine_x();
        let off = 3.0 / xf.zoom;
        // The vertical guide, half a screen px right of the spine: 3.5 screen px from the
        // pointer, inside the 4 px snap zone.
        let guide_x = spine + 0.5 / xf.zoom;
        let guide_page = sp.pages.get(sp.page_at_x(guide_x).expect("the guide is on a page")).unwrap();
        assert!(guide_page.x > spine - off, "the guide is on the facing page, not the pointer's");
        let b = sp.bounds();
        // 3 screen px off the crossing on both axes: the pointer is on the left page, the
        // crossing on the right one.
        let dest = xf.to_screen(slot.xf * Point::new(spine - off, 400.0 + off));
        (dest, [guide_x - guide_page.x, 400.0 - b.y0])
    };
    // The guides go on the facing spread: the vertical one where the pointer will snap to,
    // the horizontal one on the left page, whose x range the pointer sits in.
    let guide_x = {
        let app = h.state();
        let st = app.session.active().unwrap();
        st.doc.spread(facing).unwrap().spine_x() + 0.5 / Xf::new(rect, app.view().unwrap()).zoom
    };
    h.state_mut().run("guide.add", json!({"spread": 1, "orientation": "vertical", "position": guide_x})).unwrap();
    h.state_mut().run("guide.add", json!({"spread": 1, "orientation": "horizontal", "position": 400.0, "at": 0.0})).unwrap();
    let corner = rect.min - vec2(RULER / 2.0, RULER / 2.0);
    corner_drag(&mut h, corner, dest);
    let zp = zero_point(&h);
    assert!((zp[0] - expected[0]).abs() < 0.5 && (zp[1] - expected[1]).abs() < 0.5, "{zp:?} vs {expected:?}");
}

/// Shift-dragging the zero point snaps to the ruler's ticks, as a Shift-dragged guide does
/// (#2635): dropped 0.4 of a tick off the nearest tick on both axes, it lands on the ticks.
#[test]
fn shift_dragging_the_zero_point_snaps_to_a_ruler_tick() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let mut h = fast_harness(app);
    let rect = h.state().canvas_rect.unwrap();
    let corner = rect.min - vec2(RULER / 2.0, RULER / 2.0);
    let (dest, expected) = {
        let app = h.state();
        let xf = Xf::new(rect, app.view().unwrap());
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, false);
        let slot = layout.slots[current_slot(app, &layout).unwrap()];
        let pieces = ruler_pieces(app, &st.doc, &layout, st.doc.zero_point());
        let first = pieces.first().unwrap();
        // 0.4 of a tick off the nearest tick on both axes, in canvas coordinates.
        let (major_x, sub_x) = st.doc.settings.horizontal_units.ruler_ticks(xf.zoom);
        let (major_y, sub_y) = st.doc.settings.vertical_units.ruler_ticks(xf.zoom);
        let step_x = major_x / f64::from(sub_x.max(1));
        let step_y = major_y / f64::from(sub_y.max(1));
        let c = Point::new(first.2.x + 3.4 * step_x, first.2.y + 2.4 * step_y);
        // The horizontal ruler restarts at each page: the piece under the point measures x,
        // the first piece measures y.
        let piece = pieces.iter().find(|(from, to, _)| *from <= c.x && c.x < *to).unwrap_or(first);
        let tick = |v: f64, origin: f64, step: f64| origin + ((v - origin) / step).round() * step;
        let t = Point::new(tick(c.x, piece.2.x, step_x), tick(c.y, first.2.y, step_y));
        let b = st.doc.spread(slot.spread).unwrap().bounds();
        let esp = slot.to_spread(t);
        (xf.to_screen(c), [esp.x - b.x0, esp.y - b.y0])
    };
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    h.step();
    corner_drag(&mut h, corner, dest);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.step();
    let zp = zero_point(&h);
    assert!((zp[0] - expected[0]).abs() < 0.5 && (zp[1] - expected[1]).abs() < 0.5, "{zp:?} vs {expected:?}");
}

/// Command held, the zero point lands where the pointer is: snapping is suspended (#2635).
/// Command-dragging from the corner makes guides instead, so this calls the shared spot
/// directly, 3 screen px off the crossing of a vertical guide at 200 and a horizontal at 400.
#[test]
fn command_dragging_the_zero_point_does_not_snap() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    for (orientation, position) in [("vertical", 200.0), ("horizontal", 400.0)] {
        app.run("guide.add", json!({"orientation": orientation, "position": position})).unwrap();
    }
    let h = fast_harness(app);
    let rect = h.state().canvas_rect.unwrap();
    let (dest, expected) = {
        let app = h.state();
        let xf = Xf::new(rect, app.view().unwrap());
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, false);
        let slot = layout.slots[current_slot(app, &layout).unwrap()];
        let off = 3.0 / xf.zoom;
        let dest = xf.to_screen(slot.xf * Point::new(200.0 + off, 400.0 + off));
        let b = st.doc.spread(slot.spread).unwrap().bounds();
        let sp = slot.to_spread(xf.to_canvas(dest));
        (dest, [sp.x - b.x0, sp.y - b.y0])
    };
    let app = h.state();
    let xf = Xf::new(rect, app.view().unwrap());
    let (zp, _) = zero_point_at(app, &xf, dest, egui::Modifiers::COMMAND).unwrap();
    assert!((zp[0] - expected[0]).abs() < 0.5 && (zp[1] - expected[1]).abs() < 0.5, "{zp:?} vs {expected:?}");
}

/// Snap to Guides and Smart Guides off: the zero point goes where the pointer is (#2635).
#[test]
fn with_snapping_off_dragging_the_zero_point_stays_at_the_pointer() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    for (orientation, position) in [("vertical", 200.0), ("horizontal", 400.0)] {
        app.run("guide.add", json!({"orientation": orientation, "position": position})).unwrap();
    }
    let mut h = fast_harness(app);
    h.state_mut().ui.snap_to_guides = false;
    h.state_mut().ui.smart_guides = false;
    let rect = h.state().canvas_rect.unwrap();
    let corner = rect.min - vec2(RULER / 2.0, RULER / 2.0);
    let (dest, raw, crossing) = {
        let app = h.state();
        let xf = Xf::new(rect, app.view().unwrap());
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, false);
        let slot = layout.slots[current_slot(app, &layout).unwrap()];
        let off = 3.0 / xf.zoom;
        let dest = xf.to_screen(slot.xf * Point::new(200.0 + off, 400.0 + off));
        let b = st.doc.spread(slot.spread).unwrap().bounds();
        (dest, [200.0 + off - b.x0, 400.0 + off - b.y0], [200.0 - b.x0, 400.0 - b.y0])
    };
    corner_drag(&mut h, corner, dest);
    let zp = zero_point(&h);
    assert!((zp[0] - raw[0]).abs() < 0.5 && (zp[1] - raw[1]).abs() < 0.5, "{zp:?} vs raw {raw:?}");
    assert!((zp[0] - crossing[0]).abs() > 1.0 && (zp[1] - crossing[1]).abs() > 1.0, "{zp:?} snapped to {crossing:?}");
}

/// The baseline grid does not pull the zero point: like a dragged guide, it passes the
/// baseline lines a moved object would meet (#2635). The default grid starts at 36 with a
/// 12-point increment, so the line below is a baseline line; dropped 3 screen px off it, the
/// zero point stays where the pointer is.
#[test]
fn dragging_the_zero_point_passes_the_baseline_grid() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let mut h = fast_harness(app);
    let rect = h.state().canvas_rect.unwrap();
    let corner = rect.min - vec2(RULER / 2.0, RULER / 2.0);
    let (dest, expected) = {
        let app = h.state();
        let xf = Xf::new(rect, app.view().unwrap());
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, false);
        let slot = layout.slots[current_slot(app, &layout).unwrap()];
        let grid = &st.doc.settings.baseline_grid;
        assert!(grid.increment.is_finite() && grid.increment > 0.0, "the test needs a baseline grid");
        let page_y0 = st.doc.spread(slot.spread).unwrap().pages[0].bounds().y0;
        let line = page_y0 + grid.start + grid.increment * 22.0;
        // 3 screen px off the line: inside the 4 px snap zone.
        let off = 3.0 / xf.zoom;
        let dest = xf.to_screen(slot.xf * Point::new(100.0, line + off));
        let b = st.doc.spread(slot.spread).unwrap().bounds();
        (dest, [100.0 - b.x0, line + off - b.y0])
    };
    corner_drag(&mut h, corner, dest);
    let zp = zero_point(&h);
    assert!((zp[0] - expected[0]).abs() < 0.5 && (zp[1] - expected[1]).abs() < 0.5, "{zp:?} vs {expected:?}");
}

#[test]
fn cmd_dragging_the_ruler_corner_makes_a_guide_each_way() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let mut h = harness(app);
    let rect = h.state().canvas_rect.unwrap();
    let corner = rect.min - vec2(RULER / 2.0, RULER / 2.0);
    let dest = rect.min + vec2(120.0, 90.0);
    let (r, at) = {
        let app = h.state();
        let st = app.session.active().unwrap();
        CanvasLayout::new(&st.doc, false).spread_at(Xf::new(rect, app.view().unwrap()).to_canvas(dest)).unwrap()
    };
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
    h.step();
    corner_drag(&mut h, corner, dest);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.step();
    let doc = h.state().session.doc().unwrap().doc.clone();
    let guides: Vec<_> = doc.spread(r).unwrap().pages.iter().flat_map(|p| p.guides.clone()).collect();
    assert_eq!(guides.len(), 2, "{guides:?}");
    let pos = |o: designcraft_doc::Orientation| guides.iter().find(|g| g.orientation == o).map(|g| g.position).unwrap();
    assert!((pos(designcraft_doc::Orientation::Horizontal) - at.y).abs() < 0.5);
    assert!((pos(designcraft_doc::Orientation::Vertical) - at.x).abs() < 0.5);
    assert!(guides.iter().all(|g| g.spread));
    assert_eq!(doc.settings.zero_point, [0.0, 0.0], "the zero point stays");
}

/// A guide being dragged out of a ruler says where it is, as the rulers measure it (#1282):
/// from the zero point, in the ruler units, and the label follows the pointer while it moves.
#[test]
fn a_dragged_guide_shows_where_it_is() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("view.zeroPoint", json!({"at": [100, 50]})).unwrap();
    let mut h = harness(app);
    let rect = h.state().canvas_rect.unwrap();
    let dest = rect.min + vec2(160.0, 110.0);
    let (xf, at) = {
        let app = h.state();
        let xf = Xf::new(rect, app.view().unwrap());
        let st = app.session.active().unwrap();
        (xf, CanvasLayout::new(&st.doc, false).spread_at(xf.to_canvas(dest)).unwrap().1)
    };
    let units = h.state().session.doc().unwrap().doc.settings.horizontal_units;
    for (orientation, label, want) in
        [(designcraft_doc::Orientation::Vertical, "X", at.x - 100.0), (designcraft_doc::Orientation::Horizontal, "Y", at.y - 50.0)]
    {
        let g = GuideDrag { orientation, from: None, at: Some(dest), mods: egui::Modifiers::NONE };
        let (l, v, _) = guide_measure(h.state(), &xf, &g).unwrap();
        assert_eq!(l, label);
        assert!((v - want).abs() < 1e-6, "{label}: {v} vs {want}");
        let text = guide_readout(h.state(), &xf, &g).unwrap();
        assert_eq!(text, format!("{label}: {}", designcraft_geom::units::format_measure(v, units)));
    }
    // While a guide is actually being dragged out of the top ruler, the readout is there.
    let ruler = pos2(rect.min.x + 200.0, rect.min.y - RULER / 2.0);
    h.hover_at(ruler);
    h.step();
    primary(&mut h, ruler, true);
    h.event(egui::Event::PointerMoved(dest));
    h.run_steps(2);
    let g = h.ctx.data(|d| d.get_temp::<GuideDrag>(egui::Id::unique(GUIDE_DRAG))).expect("dragging");
    assert_eq!(g.orientation, designcraft_doc::Orientation::Horizontal);
    assert!(guide_readout(h.state(), &xf, &g).is_some_and(|t| t.starts_with("Y: ")));
    primary(&mut h, dest, false);
}

/// Over a spread other than the one in the middle of the view, the readout measures that
/// spread, the one the guide is dropped on: it reads the position the guide gets.
#[test]
fn the_guide_readout_measures_the_spread_under_the_pointer() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 5})).unwrap();
    app.run("view.zeroPoint", json!({"at": [100, 50]})).unwrap();
    let h = harness(app);
    let rect = h.state().canvas_rect.unwrap();
    let xf = Xf::new(rect, h.state().view().unwrap());
    let st = h.state().session.active().unwrap();
    let layout = CanvasLayout::new(&st.doc, false);
    let current = current_slot(h.state(), &layout).unwrap();
    // A point inside the last spread, well away from the one in view.
    let last = layout.slots.last().unwrap();
    assert_ne!(layout.slots.iter().position(|s| s.spread == last.spread), Some(current), "the last spread isn't the one in view");
    let inside = Point::new(last.bounds.center().x, last.bounds.y0 + (last.bounds.y1 - last.bounds.y0) * 0.3);
    let (r, sp) = layout.spread_at(inside).unwrap();
    assert_eq!(r, last.spread);
    let g =
        GuideDrag { orientation: designcraft_doc::Orientation::Horizontal, from: None, at: Some(xf.to_screen(inside)), mods: egui::Modifiers::NONE };
    let (label, v, _) = guide_measure(h.state(), &xf, &g).unwrap();
    assert_eq!(label, "Y");
    // The guide would be stored at `sp.y` on that spread, which its ruler reads from the zero point.
    // (To screen and back in f32: a few hundred-thousandths of a point.)
    assert!((v - (sp.y - 50.0)).abs() < 1e-3, "{v} vs {}", sp.y - 50.0);
    // An existing guide of another spread can't be dropped there (it only moves on its own
    // spread): no readout over this one, a readout over its own.
    let first = layout.slots[current].spread;
    let moving = GuideDrag {
        orientation: designcraft_doc::Orientation::Horizontal,
        from: Some((first, 0, 0)),
        at: Some(xf.to_screen(inside)),
        mods: egui::Modifiers::NONE,
    };
    assert!(guide_measure(h.state(), &xf, &moving).is_none(), "an existing guide over another spread");
    let own = layout.slots[current].bounds;
    let over_own = Point::new(own.center().x, own.y0 + (own.y1 - own.y0) * 0.3);
    let moving_here = GuideDrag { at: Some(xf.to_screen(over_own)), ..moving };
    assert!(guide_measure(h.state(), &xf, &moving_here).is_some(), "over its own spread");
}

/// The guide readout stays on the canvas: below right of the pointer in the open, flipped
/// left or up near the right or bottom edge, and inside the canvas in every corner.
#[test]
fn the_guide_readout_stays_inside_the_canvas() {
    let area = Rect::from_min_max(pos2(50.0, 40.0), pos2(850.0, 640.0));
    let size = vec2(80.0, 14.0);
    let inside = |at: Pos2| {
        let r = Rect::from_min_size(at, size).expand(3.0);
        r.min.x >= area.min.x - 1e-3 && r.min.y >= area.min.y - 1e-3 && r.max.x <= area.max.x + 1e-3 && r.max.y <= area.max.y + 1e-3
    };
    assert_eq!(readout_at(pos2(400.0, 300.0), size, area), pos2(412.0, 312.0), "in the open: below right");
    let right = readout_at(pos2(845.0, 300.0), size, area);
    assert!(right.x + size.x < 845.0 && inside(right), "near the right edge: left of the pointer, {right:?}");
    let bottom = readout_at(pos2(400.0, 636.0), size, area);
    assert!(bottom.y + size.y < 636.0 && inside(bottom), "near the bottom: above it, {bottom:?}");
    for p in [area.min, pos2(area.max.x, area.min.y), area.max, pos2(area.min.x, area.max.y), pos2(-500.0, 2000.0)] {
        assert!(inside(readout_at(p, size, area)), "{p:?}");
    }
    // A canvas narrower than the label: pinned to its top left, not past it.
    let tiny = Rect::from_min_max(pos2(0.0, 0.0), pos2(40.0, 10.0));
    assert_eq!(readout_at(pos2(20.0, 5.0), size, tiny), pos2(3.0, 3.0));
}

#[test]
fn rulers_and_xy_fields_measure_from_the_zero_point_on_every_spread() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    // Spread 0: page 1; spread 1: pages 2 and 3.
    app.run("file.new", json!({"pages": 3})).unwrap();
    app.run("view.zeroPoint", json!({"at": [100, 50]})).unwrap();
    app.session.prefs.dimensions_include_stroke = false;
    let mut h = harness(app);
    let rect = h.state().canvas_rect.unwrap();
    for (spread, x0) in [(0usize, 136.0), (1, 736.0)] {
        let app = h.state_mut();
        let id = app.run("frame.create", json!({"spread": spread, "rect": [x0, 70, x0 + 50.0, 120]})).unwrap()["id"].clone();
        app.run("selection.set", json!({"ids": [id]})).unwrap();
        // X/Y (Control, Properties and Info panels).
        let r = crate::panels::sel_info(app).unwrap().page_rect;
        assert!((r.x0 - (x0 - 100.0)).abs() < 1e-6 && (r.y0 - 20.0).abs() < 1e-6, "spread {spread}: {r:?}");
        // The rulers, with that spread in view.
        let layout = CanvasLayout::new(&app.session.active().unwrap().doc, false);
        let slot = layout.slots[spread];
        let v = app.view_mut().unwrap();
        let zoom = v.zoom;
        let c = slot.bounds.center();
        v.origin = Point::new(c.x - rect.width() as f64 / 2.0 / zoom, c.y - rect.height() as f64 / 2.0 / zoom);
        h.run_steps(2);
        let app = h.state();
        let doc = app.session.active().unwrap().doc.clone();
        assert_eq!(current_slot(app, &layout), Some(spread));
        let o = ruler_zero(app, &doc, &layout).unwrap();
        assert!((o.x - slot.bounds.x0 - 100.0).abs() < 1e-6 && (o.y - slot.bounds.y0 - 50.0).abs() < 1e-6, "spread {spread}: {o:?}");
    }
}

/// Screen position of spread 0's point (x, y).
fn screen_of(h: &Harness<'_, DesignApp>, x: f64, y: f64) -> Pos2 {
    let app = h.state();
    let st = app.session.active().unwrap();
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    xf.to_screen(CanvasLayout::new(&st.doc, st.editing_parents).xf(SpreadRef::Doc(0)) * Point::new(x, y))
}

fn spread_items(h: &Harness<'_, DesignApp>) -> Vec<u64> {
    h.state().session.doc().unwrap().doc.spreads[0].items.iter().map(|i| i.id.0).collect()
}

fn selected(h: &Harness<'_, DesignApp>) -> Vec<u64> {
    h.state().session.doc().unwrap().selection.items.iter().map(|i| i.0).collect()
}

#[test]
fn a_secondary_drag_neither_moves_marquees_nor_draws() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let a = app.run("frame.create", json!({"rect": [36, 36, 200, 200]})).unwrap()["id"].as_u64().unwrap();
    let mut h = harness(app);
    // A secondary-button drag between spread points.
    let drag = |h: &mut Harness<'_, DesignApp>, from: (f64, f64), to: (f64, f64)| {
        let (from, to) = (screen_of(h, from.0, from.1), screen_of(h, to.0, to.1));
        h.hover_at(from);
        h.step();
        h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Secondary, pressed: true, modifiers: Default::default() });
        h.step();
        for t in [0.25, 0.5, 0.75, 1.0] {
            h.event(egui::Event::PointerMoved(from + (to - from) * t));
            h.step();
        }
        h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Secondary, pressed: false, modifiers: Default::default() });
        h.run_steps(3);
    };
    let xf = |h: &Harness<'_, DesignApp>| h.state().session.doc().unwrap().doc.item(designcraft_doc::ItemId(a)).unwrap().xf;
    let before = xf(&h);
    // Selection tool: on the object (no move), and from empty page across it (no marquee).
    drag(&mut h, (100.0, 100.0), (300.0, 300.0));
    assert_eq!(xf(&h), before);
    h.state_mut().run("edit.deselectAll", json!({})).unwrap();
    drag(&mut h, (400.0, 400.0), (20.0, 20.0));
    assert!(selected(&h).is_empty());
    // Rectangle Frame tool: no frame.
    h.state_mut().select_tool("rectangleFrame");
    drag(&mut h, (300.0, 300.0), (500.0, 500.0));
    assert_eq!(spread_items(&h), [a]);
}

/// A text frame holding `text`, the Type tool, and a harness stepping at 60 fps (clicks in a
/// row must land within the double-click delay).
fn typing(text: &str) -> (Harness<'static, DesignApp>, u64) {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let r = app.run("frame.create", json!({"rect": [72, 72, 400, 400], "content": "text", "text": text})).unwrap();
    let id = r["id"].as_u64().unwrap();
    app.run("tool.select", json!({"tool": "type"})).unwrap();
    let mut h = crate::test_window::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    (h, id)
}

/// The screen point over the first line of frame `id` where a click puts the caret at a byte
/// in `bytes`.
fn screen_at(h: &mut Harness<'_, DesignApp>, id: u64, bytes: std::ops::Range<usize>) -> Pos2 {
    let mut x = 74.0;
    let p = loop {
        assert!(x < 400.0, "no point on the first line hits {bytes:?}");
        h.state_mut().run("text.placeCaret", json!({"frame": id, "point": [x, 80.0]})).unwrap();
        if h.state().session.doc().unwrap().selection.text.is_some_and(|t| bytes.contains(&t.focus)) {
            break Point::new(x, 80.0);
        }
        x += 1.0;
    };
    h.state_mut().run("edit.deselectAll", json!({})).unwrap();
    let app = h.state();
    let c = app.session.layout().to_canvas(SpreadRef::Doc(0), p);
    Xf::new(app.canvas_rect.unwrap(), app.view().unwrap()).to_screen(c)
}

fn click(h: &mut Harness<'_, DesignApp>, p: Pos2) {
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.step();
    }
}

fn selected_range(h: &Harness<'_, DesignApp>) -> std::ops::Range<usize> {
    h.state().session.doc().unwrap().selection.text.map(|t| t.range()).unwrap_or_default()
}

#[test]
fn clicks_in_a_row_select_word_line_paragraph_with_return_and_story() {
    let text = "One two. Three four! Five six.\nSecond para here.";
    let (mut h, id) = typing(text);
    // Inside "Three": double-click selects the word, then line and paragraph with return.
    let p = screen_at(&mut h, id, 10..14);
    h.hover_at(p);
    h.step();
    let mut got = vec![];
    for _ in 0..5 {
        click(&mut h, p);
        let r = selected_range(&h);
        got.push(text[r].to_string());
    }
    assert_eq!(got[1..], ["Three", "One two. Three four! Five six.", "One two. Three four! Five six.\n", text], "{got:?}");
    assert!(got[0].is_empty(), "one click places the caret: {got:?}");
}

#[test]
fn esc_that_closes_a_dialog_keeps_the_type_tool_and_its_text_selection() {
    let (mut h, id) = typing("One two three");
    // A click in the text gives the canvas the keyboard focus, as when typing.
    let p = screen_at(&mut h, id, 5..6);
    h.hover_at(p);
    h.step();
    for _ in 0..2 {
        click(&mut h, p);
    }
    h.run_steps(4);
    let words = selected_range(&h);
    assert_eq!(words, 4..7, "the double-click selects \"two\"");
    let app = h.state_mut();
    let name = app.run("style.character.create", json!({"name": "Key Term"})).unwrap()["name"].as_str().unwrap().to_string();
    app.ui.dialog = Some(crate::dialogs::Dialog::new("characterStyleOptions", json!({"name": name})));
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().ui.dialog.is_none(), "Esc closes the dialog");
    assert_eq!((h.state().session.tool_id(), selected_range(&h)), ("type", words));
    // With no dialog open, Esc in the text still leaves it for the Selection tool.
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().session.tool_id(), "selection");
}

#[test]
fn slow_clicks_do_not_add_up() {
    let (mut h, id) = typing("One two. Three four!");
    let p = screen_at(&mut h, id, 10..14);
    h.hover_at(p);
    h.step();
    for _ in 0..3 {
        click(&mut h, p);
        h.run_steps(30);
    }
    assert!(selected_range(&h).is_empty(), "three clicks half a second apart leave a caret: {:?}", selected_range(&h));
}

/// A viewport wider than the GPU's largest texture: the canvas texture is sampled down, and an
/// edit repaints it whole. A region repainted in view pixels would land in the wrong place,
/// or outside the texture (a wgpu validation error). A view that fits is still patched.
#[test]
fn an_edit_repaints_a_canvas_texture_sampled_down_to_the_gpu_limit_whole() {
    for (width, sampled_down) in [(1440.0, false), (2600.0, true)] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let frame = app.run("frame.create", json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Text"})).unwrap();
        let mut h = crate::test_window::builder().with_size(vec2(width, 900.0)).build_ui_state(
            |ui, app: &mut DesignApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
        h.run_steps(6);
        // The window's bars settle over the first frames, and a texture rendered for a taller canvas still covers the
        // settled one, so it is kept: render once more at the settled canvas, which the edit below renders at too.
        h.state_mut().canvas.shown = None;
        h.run_steps(2);
        let limit = h.ctx.input(|i| i.max_texture_side);
        let size = h.state().canvas.texture.as_ref().map(|t| t.size()).unwrap();
        assert!(size[0] <= limit && size[1] <= limit, "{size:?}");
        let shown = h.state().canvas.shown.unwrap().size;
        assert_eq!(shown.0 > limit as f32, sampled_down, "view {shown:?}, limit {limit}");
        let patches = h.state().canvas.patches;
        let rect = h.state().canvas_rect;
        // A small edit: one more character in the frame.
        h.state_mut().run("text.insert", json!({"story": frame["story"], "at": 4, "text": "s"})).unwrap();
        h.run_steps(6);
        assert_eq!(h.state().canvas.patches == patches, sampled_down, "width {width}");
        // The canvas keeps its rect through the edit, so the texture keeps its size.
        assert_eq!(
            h.state().canvas.texture.as_ref().map(|t| t.size()),
            Some(size),
            "width {width}: canvas {rect:?} before the edit, {:?} after",
            h.state().canvas_rect
        );
    }
}

/// ⌥E then I types "í" on a Mac: the input method composes the dead key's accent, which
/// it does only for a window that turned it on. The canvas never did, so ⌥E typed "e".
#[test]
fn dead_keys_compose_through_the_input_method() {
    let (mut h, id) = typing("T");
    h.state_mut().run("text.placeCaret", json!({"frame": id, "point": [390.0, 80.0]})).unwrap();
    h.run_steps(2);
    assert!(h.output().platform_output.ime.is_some(), "a text caret turns the input method on");
    h.event(egui::Event::Ime(egui::ImeEvent::Preedit { text: "´".into(), active_range_chars: None }));
    h.run_steps(2);
    let text = |h: &Harness<'_, DesignApp>| h.state().session.doc().unwrap().doc.stories.values().map(|s| s.text.clone()).collect::<String>();
    assert_eq!(text(&h), "T´", "the accent being composed shows in the story");
    assert!(h.state().session.tool_composing(), "and is marked as composed, not typed");
    h.event(egui::Event::Ime(egui::ImeEvent::Preedit { text: String::new(), active_range_chars: None }));
    h.event(egui::Event::Ime(egui::ImeEvent::Commit("í".into())));
    h.run_steps(2);
    assert_eq!(text(&h), "Tí");
    assert!(!h.state().session.tool_composing());
    // Moving the caret mid-composition keeps the accent as typed and tells the input method
    // to drop its copy.
    h.event(egui::Event::Ime(egui::ImeEvent::Preedit { text: "˜".into(), active_range_chars: None }));
    h.run_steps(2);
    h.state_mut().run("text.move", json!({"dir": "left"})).unwrap();
    h.step();
    assert_eq!(text(&h), "Tí˜");
    assert!(!h.state().session.tool_composing());
    assert!(h.output().platform_output.ime.as_ref().is_some_and(|i| i.should_interrupt_composition));
    assert!(h.state_mut().take_ime_discard());
    // Another tool takes no text: the input method is off.
    h.state_mut().run("tool.select", json!({"tool": "selection"})).unwrap();
    h.run_steps(2);
    assert!(h.output().platform_output.ime.is_none());
}

#[test]
fn tools_show_their_own_cursors_over_the_page() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let mut h = harness(app);
    let p = h.state().canvas_rect.unwrap().center();
    let mut shown = |tool: &str| {
        h.state_mut().run("tool.select", json!({"tool": tool})).unwrap();
        h.hover_at(p);
        h.run_steps(2);
        let out = &h.output().platform_output;
        (out.cursor_icon, out.cursor_image.clone())
    };
    let (pen, direct, text, selection) = (shown("pen"), shown("directSelection"), shown("type"), shown("selection"));
    let ppp = h.ctx.pixels_per_point();
    let images = &mut h.state_mut().cursors;
    match crate::cursors::mode() {
        crate::cursors::Mode::Os => {
            assert_eq!(pen.1, images.get(Cursor::Pen, ppp), "Pen");
            assert_eq!(direct.1, images.get(Cursor::ArrowHollow, ppp), "Direct Selection");
            assert_eq!(selection.1, images.get(Cursor::Arrow, ppp), "Selection");
            assert_eq!(text, (egui::CursorIcon::Text, None), "the I-beam stays a system cursor");
        }
        crate::cursors::Mode::Painted => {
            assert_eq!((pen.0, direct.0, selection.0), (egui::CursorIcon::None, egui::CursorIcon::None, egui::CursorIcon::None));
        }
        crate::cursors::Mode::System => assert_eq!(pen, (egui::CursorIcon::Crosshair, None)),
    }
}

#[test]
fn document_grid_is_drawn_where_points_snap_to_it() {
    use designcraft_tools::{SnapView, ToolContext};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let sr = SpreadRef::Doc(0);
    // Where the grid snaps a point in the first page (72 pt / 8 subdivisions = 9 pt).
    let page = doc.spreads[0].pages[0].bounds();
    let sel = Selection::default();
    let cx = ToolContext {
        doc: &doc,
        selection: &sel,
        cache: &app.session.cache,
        layout: &layout,
        zoom: 1.0,
        layer: doc.layers[0].id,
        snap: SnapView { snap_to_document_grid: true, zone_px: 20.0, ..SnapView::OFF },
        unit: Unit::Points,
        stroke_in_front: false,
        loaded: None,
    };
    let (snapped, _) = designcraft_tools::snap::snap_point(&cx, sr, Point::new(page.x0 + 31.3, page.y0 + 47.9));
    assert_eq!((snapped.x - page.x0, snapped.y - page.y0), (27.0, 45.0));
    // Render 40 × 40 pt around it at 4 px/pt.
    let scale = 4.0;
    let corner = layout.xf(sr) * Point::new(snapped.x - 20.0, snapped.y - 20.0);
    let view = Affine::scale(scale) * Affine::translate((-corner.x, -corner.y));
    let placed: Vec<_> = layout.slots.iter().map(|s| designcraft_render::Placed { spread: s.spread, xf: s.xf }).collect();
    let render = |app: &DesignApp| {
        let opts = screen_options(app, &layout, false, 1.0);
        designcraft_render::Renderer::new().render(&doc, &app.session.cache, &placed, (160, 160), view, &opts)
    };
    // The snapped point is at pixel (80, 80); halfway to the next line is 18 px further.
    let darkest = |img: &designcraft_render::Rendered, xs: [u32; 2], ys: [u32; 2]| {
        (xs[0]..xs[1]).flat_map(|x| (ys[0]..ys[1]).map(move |y| (x, y))).map(|(x, y)| img.pixel(x, y)[0]).min().unwrap()
    };
    let off = render(&app);
    assert_eq!(darkest(&off, [78, 82], [60, 64]), 255, "no grid while it is hidden");
    app.run("view.documentGrid", json!({})).unwrap();
    let on = render(&app);
    assert!(darkest(&on, [79, 81], [60, 64]) < 250, "a vertical line at the snapped x");
    assert!(darkest(&on, [60, 64], [79, 81]) < 250, "a horizontal line at the snapped y");
    assert_eq!(darkest(&on, [96, 100], [96, 100]), 255, "nothing between lines");
    // Preview hides it.
    app.ui.screen_mode = ScreenMode::Preview;
    assert!(screen_options(&app, &layout, true, 1.0).document_grid.is_empty());
}

/// egui moves keyboard focus on a plain arrow key or Tab, and Space/Return then clicks the
/// focused widget (e.g. the status bar's spread buttons) while typing still reaches the text.
#[test]
fn arrow_keys_and_tab_keep_keyboard_focus_on_the_canvas() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 3})).unwrap();
    let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "Hello"})).unwrap();
    app.select_tool("type");
    let mut h = harness(app);
    let p = {
        let app = h.state();
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        xf.to_screen(layout.xf(SpreadRef::Doc(0)) * Point::new(100.0, 60.0))
    };
    h.hover_at(p);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.step();
    }
    h.run_steps(2);
    let focus = h.ctx.memory(|m| m.focused());
    assert!(focus.is_some(), "a click on the canvas takes keyboard focus");
    let view = *h.state().view().unwrap();
    for key in [egui::Key::ArrowDown, egui::Key::Space, egui::Key::ArrowRight, egui::Key::Enter, egui::Key::Tab, egui::Key::Escape] {
        h.key_press(key);
        if key == egui::Key::Space {
            h.event(egui::Event::Text(" ".into()));
        }
        h.run_steps(2);
        assert_eq!(h.ctx.memory(|m| m.focused()), focus, "{key:?} keeps keyboard focus on the canvas");
    }
    let v = *h.state().view().unwrap();
    assert_eq!((v.origin, v.zoom), (view.origin, view.zoom), "the view stays where it was");
    let text = h.state_mut().session.execute("story.get", &json!({"story": f["story"]})).unwrap()["text"].clone();
    assert_eq!(text, "Hello \n\t", "Space, Return and Tab reach the text");
}

#[test]
fn rulers_open_no_units_menu_without_a_document() {
    let mut h = harness(DesignApp::new(designcraft_engine::Session::new(), crate::Services::default()));
    let Some(rect) = h.state().canvas_rect else { return };
    right_click(&mut h, pos2(rect.center().x, rect.min.y - RULER / 2.0));
    assert!(h.query_by_role_and_label(egui::accesskit::Role::MenuItemCheckBox, "Points").is_none());
}

/// One frame of the whole app with `events`; returns what it asks of the system IME.
fn ime_frame(app: &mut DesignApp, ctx: &egui::Context, events: Vec<egui::Event>) -> Option<egui::output::IMEOutput> {
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
    out.platform_output.ime
}

/// An edit patches the canvas texture in place only while that texture is at full resolution:
/// past the GPU's texture limit `upload` shrinks it, and a full-resolution patch written into
/// it is a renderer validation error.
#[test]
fn edits_patch_the_canvas_only_at_full_resolution() {
    for (max_side, patches) in [(None, true), (Some(1024), false)] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let ctx = crate::test_window::context();
        let frame = |app: &mut DesignApp| {
            // Wider than the limit (egui's font atlas needs at least 1024).
            let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1900.0, 900.0))), ..Default::default() };
            if let Some(m) = max_side {
                raw.max_texture_side = Some(m);
            }
            let mut out = ctx.run_ui(raw, |ui| {
                app.logic(ui.ctx());
                app.ui(ui);
            });
            out.textures_delta.clear();
        };
        app.run("file.new", json!({})).unwrap();
        for _ in 0..3 {
            frame(&mut app);
        }
        app.run("frame.create", json!({"rect": [36, 36, 60, 60]})).unwrap();
        frame(&mut app);
        let size = app.canvas.texture.as_ref().unwrap().size();
        assert!(max_side.is_none_or(|m| size[0] <= m && size[1] <= m), "{size:?}");
        assert_eq!(app.canvas.patches > 0, patches, "limit {max_side:?}");
    }
}

/// Moving a frame with a drop shadow repaints the regions the frame and its shadow cover, as
/// moving one without a shadow does, instead of rendering the whole canvas again on every step.
#[test]
fn moving_a_frame_with_a_drop_shadow_patches_the_canvas() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let frame = |app: &mut DesignApp| {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    };
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [72, 72, 200, 180], "content": "unassigned"})).unwrap();
    app.run("object.fill", json!({"swatch": "[Black]"})).unwrap();
    app.run("object.dropShadow", json!({"on": true})).unwrap();
    for _ in 0..3 {
        frame(&mut app);
    }
    for step in 1..=3 {
        app.run("transform.move", json!({"dx": 4, "dy": 2})).unwrap();
        frame(&mut app);
        assert_eq!(app.canvas.patches, step, "drag step {step} repaints only what changed");
    }
}

/// The Type tool's caret at the end of a new text frame holding `text`, the app's first frames
/// drawn; returns the story id.
fn typing_app(app: &mut DesignApp, ctx: &egui::Context, text: &str) -> Value {
    app.run("file.new", json!({})).unwrap();
    let f = app.session.execute("frame.create", &json!({"rect": [36, 36, 300, 200], "content": "text", "text": text})).unwrap();
    let sid = f["story"].clone();
    app.session.execute("text.select", &json!({"story": sid, "anchor": text.len(), "focus": text.len()})).unwrap();
    app.select_tool("type");
    for _ in 0..4 {
        ime_frame(app, ctx, vec![]);
    }
    sid
}

fn story_text(app: &mut DesignApp, sid: &Value) -> String {
    app.session.execute("story.get", &json!({"story": sid})).unwrap()["text"].as_str().unwrap().to_string()
}

/// Spread point `p` on screen.
fn on_screen(app: &DesignApp, p: Point) -> Pos2 {
    let st = app.session.active().unwrap();
    let c = CanvasLayout::new(&st.doc, st.editing_parents).to_canvas(SpreadRef::Doc(0), p);
    Xf::new(app.canvas_rect.unwrap(), app.view().unwrap()).to_screen(c)
}

fn preedit(t: &str, c: usize) -> egui::Event {
    egui::Event::Ime(egui::ImeEvent::Preedit { text: t.into(), active_range_chars: Some(c..c) })
}

/// Extract `(surrounding text, cursor, anchor)` from an IME output.
fn ime_payload(ime: &egui::output::IMEOutput) -> Option<(&str, usize, usize)> {
    ime.surrounding_text.available().map(|p| (p.text.as_str(), p.cursor, p.anchor))
}

/// Set an engine text selection for a test fixture.
fn text_selection(app: &mut DesignApp, sid: &Value, anchor: usize, focus: usize) {
    app.session.execute("text.select", &json!({"story": sid, "anchor": anchor, "focus": focus})).unwrap();
}

struct NativeClickFixture {
    app: DesignApp,
    ctx: egui::Context,
    target: Value,
    old: Value,
    at: Pos2,
    focus: usize,
}

/// Build the old and target stories, measure an interior target caret, and leave the old story selected before the click.
fn native_gui_click_fixture() -> NativeClickFixture {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let old = typing_app(&mut app, &ctx, "Old story");
    let frame = app.run("frame.create", json!({"rect": [36, 280, 300, 400], "content": "text", "text": "Target story"})).unwrap();
    let target = frame["story"].clone();
    // Measure an interior first-word caret through the engine, rather than guessing a
    // font-dependent screen pixel or clicking the frame's resize border.
    let (point, focus) = (50..180)
        .find_map(|x| {
            app.run("text.placeCaret", json!({"frame": frame["id"], "point": [x, 290]})).unwrap();
            let sel = app.session.doc().unwrap().selection.text.unwrap();
            assert_eq!(sel.story.0, target.as_u64().unwrap());
            (1..5).contains(&sel.focus).then_some((Point::new(f64::from(x), 290.0), sel.focus))
        })
        .expect("an interior point in the target's first word");
    text_selection(&mut app, &old, "Old story".len(), "Old story".len());
    for _ in 0..4 {
        ime_frame(&mut app, &ctx, vec![]);
    }
    let at = on_screen(&app, point);
    assert!(app.canvas_rect.unwrap().contains(at));
    ime_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    assert_eq!(app.session.doc().unwrap().selection.text.unwrap().story.0, old.as_u64().unwrap());
    NativeClickFixture { app, ctx, target, old, at, focus }
}

/// Build a primary pointer press or release event at a position.
fn native_gui_button(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
}

/// The 37-byte Devanagari line the native run had in the previous story.
const NATIVE_GUI_OLD_DEVANAGARI: &str = "नमस्ते दुनिया";

/// The click fixture with the non-empty selection in the previous story that the native
/// Windows run had (37-byte Devanagari, 0..37). A non-empty selection shows the contextual
/// task bar; keep it present but clear of the target click.
fn native_gui_selected_old_click_fixture() -> NativeClickFixture {
    let mut f = native_gui_click_fixture();
    text_selection(&mut f.app, &f.old, 0, "Old story".len());
    f.app.run("text.insert", json!({"text": NATIVE_GUI_OLD_DEVANAGARI})).unwrap();
    text_selection(&mut f.app, &f.old, 0, NATIVE_GUI_OLD_DEVANAGARI.len());
    for _ in 0..4 {
        ime_frame(&mut f.app, &f.ctx, vec![]);
    }
    let sel = f.app.session.doc().unwrap().selection.text.unwrap();
    assert_eq!((sel.story.0, sel.anchor, sel.focus), (f.old.as_u64().unwrap(), 0, NATIVE_GUI_OLD_DEVANAGARI.len()));
    assert_eq!(NATIVE_GUI_OLD_DEVANAGARI.len(), 37, "the native fixture's Devanagari line was 37 UTF-8 bytes");
    assert!(!sel.is_caret(), "the previous story's selection is non-empty");
    assert!(!context_menu_open(&f.ctx), "no context menu owns this frame's keys");
    assert!(f.app.ui.dialog.is_none() && f.app.ui.palette.is_none(), "no modal owns the keyboard");
    assert!(!f.ctx.text_edit_focused(), "no text field owns the keyboard");
    assert_eq!(f.app.pane, f.app.focus_pane, "the canvas pane takes the keyboard");
    let task_bar = egui::Id::unique(("task_bar", f.ctx.viewport_id(), f.app.pane));
    let bar = f.ctx.memory(|m| m.area_rect(task_bar)).expect("the old selection shows the floating task bar");
    assert!(!bar.contains(f.at), "the floating task bar does not cover the target click at {bar:?}");
    f
}

/// Run one raw event batch as the host does, optionally force a discarded pass, and return the pointer edges observed by
/// each pass. The craft UI runtime gives a frame at most one pointer press, as its last pointer event (its one-press
/// rule): the events after it wait for the next frame, which the runtime asks for at once. So the batch takes one frame,
/// and one more for each press that other events follow, as the shipping host runs them. Only the first frame's first
/// pass is discarded.
fn native_gui_input(f: &mut NativeClickFixture, events: Vec<egui::Event>, discard: bool) -> Vec<(bool, bool, bool)> {
    let frames = 1 + events
        .iter()
        .enumerate()
        .filter(|(at, event)| matches!(event, egui::Event::PointerButton { pressed: true, .. }) && at + 1 < events.len())
        .count();
    let mut events = Some(events);
    let mut edges = Vec::new();
    for frame in 0..frames {
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
            events: events.take().unwrap_or_default(),
            ..Default::default()
        };
        // The host runs the app's input hook before every frame, as eframe does.
        f.app.raw_input_hook(&f.ctx, &mut raw);
        let mut passes = 0;
        let mut out = f.ctx.run_ui(raw, |ui| {
            passes += 1;
            edges.push(ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.press_origin().is_some())));
            f.app.logic(ui.ctx());
            f.app.ui(ui);
            if discard && frame == 0 && passes == 1 {
                ui.ctx().request_discard("native same-batch click exactly-once regression");
            }
        });
        if discard && frame == 0 {
            assert_eq!(out.platform_output.num_completed_passes, 2, "the requested discarded pass actually ran");
        }
        out.textures_delta.clear();
    }
    edges
}

/// What a batch's passes saw of the primary button, together: whether one saw it pressed, whether one saw it released,
/// and whether a press origin was still held after the last of them.
fn batch_edges(edges: &[(bool, bool, bool)]) -> (bool, bool, bool) {
    (edges.iter().any(|e| e.0), edges.iter().any(|e| e.1), edges.last().is_some_and(|e| e.2))
}

/// Assert that the primary button, canvas press state and tool gesture are all released.
fn native_gui_released(f: &NativeClickFixture) {
    assert!(!f.ctx.input(|i| i.pointer.primary_down()), "the native primary button is up");
    let down = f.ctx.data(|d| d.get_temp::<bool>(egui::Id::unique(("canvas_pointer_down", f.app.pane)))).unwrap_or(false);
    assert!(!down, "the canvas retained a released pointer");
    assert!(!f.app.session.tool_busy(), "a released click must not leave a tool gesture");
}

/// Create an independently measured second-story caret farther apart than the double-click distance.
fn native_gui_second_click_target(f: &mut NativeClickFixture) -> (Value, Pos2, usize) {
    let frame = f.app.run("frame.create", json!({"rect": [330, 280, 575, 400], "content": "text", "text": "Second story"})).unwrap();
    let story = frame["story"].clone();
    let (point, focus) = (345..465)
        .find_map(|x| {
            f.app.run("text.placeCaret", json!({"frame": frame["id"], "point": [x, 290]})).unwrap();
            let sel = f.app.session.doc().unwrap().selection.text.unwrap();
            assert_eq!(sel.story.0, story.as_u64().unwrap());
            (1..5).contains(&sel.focus).then_some((Point::new(f64::from(x), 290.0), sel.focus))
        })
        .expect("an independently measured interior caret in the second story");
    text_selection(&mut f.app, &f.old, "Old story".len(), "Old story".len());
    for _ in 0..4 {
        ime_frame(&mut f.app, &f.ctx, vec![]);
    }
    let at = on_screen(&f.app, point);
    assert!(f.app.canvas_rect.unwrap().contains(f.at));
    assert!(f.app.canvas_rect.unwrap().contains(at));
    let max_click_dist = f.ctx.options(|o| o.input_options.max_click_dist);
    assert!((at - f.at).length() > max_click_dist, "the two target presses must not form a double click");
    (story, at, focus)
}

/// Two completed clicks in one OS batch each count once, in order: two caret/release pairs, no history, no word
/// selection, and typing goes to the second click's caret.
///
/// The craft UI runtime's one-press rule (H0) gives a frame at most one pointer press, as its last pointer event, and
/// holds the events after it for the next frame. So the batch reaches the canvas as two clicks in successive frames,
/// the first press, then its release with the second press, then the second release, and each click is handled on its
/// own (before the runtime, egui coalesced the batch into one pass, and the canvas used its last press once). A
/// discarded pass replays neither press.
#[test]
fn native_gui_two_completed_clicks_count_once_each_in_order() {
    for reverse in [false, true] {
        for discard in [false, true] {
            let mut f = native_gui_click_fixture();
            let (second, second_at, second_focus) = native_gui_second_click_target(&mut f);
            let (first_at, last_at, final_story, final_focus) =
                if reverse { (second_at, f.at, f.target.clone(), f.focus) } else { (f.at, second_at, second.clone(), second_focus) };
            let initial = f.app.session.doc().unwrap().selection.text.unwrap();
            assert_eq!((initial.story.0, initial.anchor, initial.focus), (f.old.as_u64().unwrap(), "Old story".len(), "Old story".len()));
            let undo = f.app.session.doc().unwrap().history.undo.len();
            let journal = f.app.session.journal.len();
            let edges = native_gui_input(
                &mut f,
                vec![
                    egui::Event::PointerMoved(first_at),
                    native_gui_button(first_at, true),
                    native_gui_button(first_at, false),
                    egui::Event::PointerMoved(last_at),
                    native_gui_button(last_at, true),
                    native_gui_button(last_at, false),
                ],
                discard,
            );
            assert_eq!(batch_edges(&edges), (true, true, false), "both completed clicks leave no held origin");
            assert_eq!(edges.iter().filter(|e| e.0).count(), 2, "each press is seen once; discard replays neither");
            assert_eq!(edges.iter().filter(|e| e.1).count(), 2, "each release is seen once");
            let sel = f.app.session.doc().unwrap().selection.text.unwrap();
            assert_eq!(
                (sel.story.0, sel.anchor, sel.focus),
                (final_story.as_u64().unwrap(), final_focus, final_focus),
                "the second click's caret, reverse={reverse}, discard={discard}"
            );
            let pointer: Vec<&str> = f.app.session.journal[journal..]
                .iter()
                .map(|(id, _)| id.as_str())
                .filter(|id| matches!(*id, "text.placeCaret" | "text.release"))
                .collect();
            assert_eq!(
                pointer,
                ["text.placeCaret", "text.release", "text.placeCaret", "text.release"],
                "one caret and one release for each click, in order, reverse={reverse}, discard={discard}"
            );
            let clicks = f.ctx.data(|d| d.get_temp::<Clicks>(egui::Id::unique(("canvas_clicks", f.app.pane)))).expect("the canvas's clicks");
            assert_eq!(clicks.n, 1, "separated clicks and discarded passes must not select a word");
            assert_eq!(f.app.session.doc().unwrap().history.undo.len(), undo, "pointer selection adds no document history");
            native_gui_released(&f);
            native_gui_input(&mut f, vec![egui::Event::Text("!".into())], false);
            let mut target_text = "Target story".to_owned();
            let mut second_text = "Second story".to_owned();
            if reverse {
                target_text.insert(final_focus, '!');
            } else {
                second_text.insert(final_focus, '!');
            }
            assert_eq!(story_text(&mut f.app, &f.target), target_text);
            assert_eq!(story_text(&mut f.app, &second), second_text);
            assert_eq!(story_text(&mut f.app, &f.old), "Old story");
            assert_eq!(f.app.session.doc().unwrap().history.undo.len(), undo + 1, "typing at the final caret is one edit");
            native_gui_released(&f);
        }
    }
}

/// A malformed (non-finite) final press cannot revive the earlier click or make one of its own, and later motion
/// cannot drag.
///
/// The craft UI runtime's one-press rule (H0) gives a frame at most one pointer press, as its last pointer event, and
/// holds the events after it for the next frame. So the valid click completes first (its release arrives in the frame
/// that also carries the malformed press) and counts once, as a click: its caret and release. The malformed press is
/// then rejected (the app's input hook turns it into `PointerGone`, so no pass sees it as a press): no second caret
/// or release, no history, no drag from it. A discarded pass replays neither press.
#[test]
fn native_gui_nonfinite_final_press_cannot_reuse_an_earlier_click() {
    for discard in [false, true] {
        let mut f = native_gui_click_fixture();
        let at = f.at;
        let undo = f.app.session.doc().unwrap().history.undo.len();
        let journal = f.app.session.journal.len();
        let edges = native_gui_input(
            &mut f,
            vec![
                egui::Event::PointerMoved(at),
                native_gui_button(at, true),
                native_gui_button(at, false),
                native_gui_button(pos2(f32::NAN, at.y), true),
                egui::Event::PointerMoved(at),
                native_gui_button(at, false),
            ],
            discard,
        );
        assert_eq!(batch_edges(&edges), (true, true, false));
        // The app's input hook turns the malformed press into `PointerGone`, so only the valid press reaches a pass.
        assert_eq!(edges.iter().filter(|e| e.0).count(), 1, "the valid press is seen once; discard must not replay malformed input");
        let clicked = f.app.session.doc().unwrap().selection.text.map(|t| (t.story.0, t.anchor, t.focus));
        assert_eq!(clicked, Some((f.target.as_u64().unwrap(), f.focus, f.focus)), "discard={discard}: the completed click's caret");
        let pointer: Vec<&str> = f.app.session.journal[journal..]
            .iter()
            .map(|(id, _)| id.as_str())
            .filter(|id| matches!(*id, "text.placeCaret" | "text.release"))
            .collect();
        assert_eq!(pointer, ["text.placeCaret", "text.release"], "discard={discard}: the malformed press neither revives the click nor makes one");
        assert_eq!(f.app.session.doc().unwrap().history.undo.len(), undo);
        assert_eq!(story_text(&mut f.app, &f.target), "Target story");
        assert_eq!(story_text(&mut f.app, &f.old), "Old story");
        native_gui_released(&f);
        let after = f.app.session.doc().unwrap().selection.text;
        native_gui_input(&mut f, vec![egui::Event::PointerMoved(at + vec2(90.0, 0.0))], false);
        assert_eq!(f.app.session.doc().unwrap().selection.text, after, "motion after the invalid released press cannot drag");
        native_gui_released(&f);
    }
}

/// A same-batch click switches story exactly once; typing, undo and redo affect only the target story, including discarded-pass runs.
#[test]
fn native_gui_same_batch_click_switches_story_once_before_typing() {
    for discard in [false, true] {
        let mut f = native_gui_click_fixture();
        let undo = f.app.session.doc().unwrap().history.undo.len();
        let at = f.at;
        let edges = native_gui_input(&mut f, vec![egui::Event::PointerMoved(at), native_gui_button(at, true), native_gui_button(at, false)], discard);
        assert_eq!(batch_edges(&edges), (true, true, false), "the real input consumed both edges and cleared the origin");
        assert_eq!(edges.iter().filter(|e| e.0).count(), 1, "a discarded pass must not replay the press");
        let selection = f.app.session.doc().unwrap().selection.text.unwrap();
        assert_eq!((selection.story.0, selection.anchor, selection.focus), (f.target.as_u64().unwrap(), f.focus, f.focus), "discard={discard}");
        let clicks = f.ctx.data(|d| d.get_temp::<Clicks>(egui::Id::unique(("canvas_clicks", f.app.pane)))).expect("one actual canvas click");
        assert_eq!(clicks.n, 1, "discard={discard}: replay must not turn a caret into word selection");
        native_gui_released(&f);
        assert_eq!(f.app.session.doc().unwrap().history.undo.len(), undo, "a click is not a document edit");
        let end = |pressed| egui::Event::Key { key: egui::Key::End, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        native_gui_input(&mut f, vec![end(true), end(false)], false);
        let caret = f.app.session.doc().unwrap().selection.text.unwrap();
        assert_eq!((caret.story.0, caret.focus), (f.target.as_u64().unwrap(), "Target story".len()));
        native_gui_input(&mut f, vec![egui::Event::Text("!".into())], false);
        assert_eq!(story_text(&mut f.app, &f.target), "Target story!");
        assert_eq!(story_text(&mut f.app, &f.old), "Old story");
        assert_eq!(f.app.session.doc().unwrap().history.undo.len(), undo + 1, "one typed edit, including discarded-pass control");
        f.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(story_text(&mut f.app, &f.target), "Target story");
        assert_eq!(story_text(&mut f.app, &f.old), "Old story");
        f.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(story_text(&mut f.app, &f.target), "Target story!");
        assert_eq!(story_text(&mut f.app, &f.old), "Old story");
        native_gui_released(&f);
    }
}

/// The native Windows failure: with a non-empty selection in another story, a click that
/// switches stories followed by End in the same job left the new story's caret at the click
/// point. End in a later job worked. Drive the actual app UI and actual pointer/key events in
/// one batch, in split batches, and with End while the press is still held; discard a pass to
/// cover replay. The End press must reach the type tool once and win over the click, wherever
/// the pointer release falls, and typing must go there once.
#[test]
fn native_gui_click_then_end_in_one_batch_keeps_the_target_caret_at_the_story_end() {
    let names = ["same batch, click events first", "click batch then End batch", "End while the press is held"];
    for (layout, name) in names.into_iter().enumerate() {
        for discard in [false, true] {
            let mut f = native_gui_selected_old_click_fixture();
            let (at, target, old) = (f.at, f.target.clone(), f.old.clone());
            let undo = f.app.session.doc().unwrap().history.undo.len();
            let journal = f.app.session.journal.len();
            let moved = || egui::Event::PointerMoved(at);
            let down = || native_gui_button(at, true);
            let up = || native_gui_button(at, false);
            let end = |pressed| egui::Event::Key { key: egui::Key::End, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
            let batches: Vec<Vec<egui::Event>> = match layout {
                0 => vec![vec![moved(), down(), up(), end(true), end(false)]],
                1 => vec![vec![moved(), down(), up()], vec![end(true), end(false)]],
                _ => vec![vec![moved(), down()], vec![end(true)], vec![up(), end(false)]],
            };
            for events in batches {
                native_gui_input(&mut f, events, discard);
            }
            let selection = f.app.session.doc().unwrap().selection.text.unwrap();
            assert_eq!(
                (selection.story.0, selection.anchor, selection.focus),
                (target.as_u64().unwrap(), "Target story".len(), "Target story".len()),
                "{name}, discard={discard}: End must win after the click, wherever the release falls"
            );
            let commands = &f.app.session.journal[journal..];
            assert_eq!(
                commands.iter().filter(|(id, _)| id == "text.move").count(),
                1,
                "{name}, discard={discard}: the End press reached the type tool once"
            );
            let clicks = f.ctx.data(|d| d.get_temp::<Clicks>(egui::Id::unique(("canvas_clicks", f.app.pane)))).expect("one actual canvas click");
            assert_eq!(clicks.n, 1, "{name}, discard={discard}: a discarded pass must not replay the press as a word selection");
            native_gui_released(&f);
            native_gui_input(&mut f, vec![egui::Event::Text("!".into())], discard);
            assert_eq!(story_text(&mut f.app, &target), "Target story!", "{name}, discard={discard}: typing lands at the End caret once");
            assert_eq!(story_text(&mut f.app, &old), NATIVE_GUI_OLD_DEVANAGARI);
            assert_eq!(
                f.app.session.journal[journal..].iter().filter(|(id, _)| id == "text.insert").count(),
                1,
                "{name}, discard={discard}: the text event is not replayed"
            );
            assert_eq!(f.app.session.doc().unwrap().history.undo.len(), undo + 1, "{name}, discard={discard}: one edit");
        }
    }
}

/// Pointer ownership survives a split press/move/release; a real drag selects, release ends it, and later motion cannot continue it.
#[test]
fn native_gui_split_click_and_drag_release_keep_pointer_ownership() {
    for drag in [false, true] {
        let mut f = native_gui_click_fixture();
        let at = f.at;
        native_gui_input(&mut f, vec![native_gui_button(at, true)], false);
        let sel = f.app.session.doc().unwrap().selection.text.unwrap();
        assert_eq!((sel.story.0, sel.focus), (f.target.as_u64().unwrap(), f.focus));
        assert!(f.ctx.input(|i| i.pointer.primary_down()));
        assert!(f.ctx.data(|d| d.get_temp::<bool>(egui::Id::unique(("canvas_pointer_down", f.app.pane)))).unwrap());
        if drag {
            let moved = at + vec2(60.0, 0.0);
            native_gui_input(&mut f, vec![egui::Event::PointerMoved(moved)], false);
            let sel = f.app.session.doc().unwrap().selection.text.unwrap();
            assert_eq!(sel.story.0, f.target.as_u64().unwrap());
            assert!(!sel.is_caret(), "a real held drag selects text");
        }
        let release = if drag { pos2(-20.0, at.y) } else { at };
        native_gui_input(&mut f, vec![egui::Event::PointerMoved(release), native_gui_button(release, false)], false);
        native_gui_released(&f);
        let selection = f.app.session.doc().unwrap().selection.text;
        native_gui_input(&mut f, vec![egui::Event::PointerMoved(at + vec2(90.0, 0.0))], false);
        assert_eq!(f.app.session.doc().unwrap().selection.text, selection, "motion after release cannot continue the old drag");
        assert_eq!(story_text(&mut f.app, &f.target), "Target story");
        assert_eq!(story_text(&mut f.app, &f.old), "Old story");
    }
}

/// An unowned outside press, and a press that dismisses an open menu, cannot move the selection or edit either story.
#[test]
fn native_gui_outside_press_and_open_menu_do_not_click_through() {
    for menu in [false, true] {
        let mut f = native_gui_click_fixture();
        let at = f.at;
        let selection = f.app.session.doc().unwrap().selection.text;
        if menu {
            let blank = f.app.canvas_rect.unwrap().max - vec2(30.0, 30.0);
            for pressed in [true, false] {
                let event = egui::Event::PointerButton { pos: blank, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
                native_gui_input(&mut f, vec![egui::Event::PointerMoved(blank), event], false);
            }
            assert!(context_menu_open(&f.ctx), "the actual secondary click opened the canvas menu");
            assert_eq!(f.app.session.doc().unwrap().selection.text, selection);
            native_gui_input(&mut f, vec![egui::Event::PointerMoved(at), native_gui_button(at, true), native_gui_button(at, false)], false);
        } else {
            let outside = pos2(-20.0, -20.0);
            assert!(!f.app.canvas_rect.unwrap().contains(outside));
            native_gui_input(
                &mut f,
                vec![
                    egui::Event::PointerMoved(outside),
                    native_gui_button(outside, true),
                    egui::Event::PointerMoved(at),
                    native_gui_button(at, false),
                ],
                false,
            );
        }
        assert_eq!(f.app.session.doc().unwrap().selection.text, selection, "menu={menu}: an unowned press cannot move the old caret");
        assert_eq!(story_text(&mut f.app, &f.target), "Target story");
        assert_eq!(story_text(&mut f.app, &f.old), "Old story");
        native_gui_released(&f);
    }
}

/// Font inventory distinguishes exact bundled faces, missing styles and missing families without accepting installed or injected substitutes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_gui_font_inventory_keeps_exact_regular_and_missing_style_diagnostics() {
    if designcraft_fonts::CRAFT_FONTS.is_empty() {
        assert!(std::env::var_os("CRAFT_FONTS_REQUIRED").is_none(), "required canonical fonts were not embedded");
        return; // The supported optional-input build has no central document fonts.
    }
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    for (family, text) in [("Noto Sans Hebrew", "שלום"), ("Noto Sans Devanagari", "नमस्ते")] {
        assert!(designcraft_fonts::CRAFT_FONTS.iter().any(|f| f.family == family && f.style == "Regular"), "canonical {family} Regular absent");
        for style in ["Regular", "Unavailable Native GUI Style"] {
            let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": text})).unwrap();
            app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": text.len()})).unwrap();
            app.run("type.char", json!({"fontFamily": family, "fontStyle": style})).unwrap();
        }
    }
    let frame = app.run("frame.create", json!({"rect": [36, 36, 300, 120], "content": "text", "text": "Missing"})).unwrap();
    app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 7})).unwrap();
    app.run("type.char", json!({"fontFamily": "Unavailable Native GUI Family", "fontStyle": "Regular"})).unwrap();
    let inventory = app.run("font.list", json!({})).unwrap();
    let rows = inventory.as_array().unwrap();
    assert_eq!(rows.len(), 5, "{inventory}");
    for family in ["Noto Sans Hebrew", "Noto Sans Devanagari"] {
        for style in ["Regular", "Unavailable Native GUI Style"] {
            let row = rows.iter().find(|r| r["family"] == family && r["style"] == style).unwrap();
            assert_eq!(row["missing"], false, "{row}");
            assert_eq!(row["styleMissing"], style != "Regular", "{row}");
            assert_eq!(row["matchStatus"], if style == "Regular" { "exact" } else { "styleSubstitute" }, "{row}");
            assert_eq!(row["resolvedFamily"], family, "{row}");
            assert_eq!(row["resolvedStyle"], "Regular", "{row}");
            assert_eq!(row["source"], "bundled", "an installed or injected face cannot satisfy this production contract: {row}");
        }
    }
    let missing = rows.iter().find(|r| r["family"] == "Unavailable Native GUI Family").unwrap();
    assert_eq!(missing["missing"], true, "{missing}");
    assert_eq!(missing["matchStatus"], "missing", "{missing}");
    assert!(missing["source"].is_null(), "{missing}");
}

/// Both panes of a split window see the same keyboard events: only the pane last clicked
/// types them.
#[test]
fn a_split_window_types_once() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let sid = typing_app(&mut app, &ctx, "ab");
    app.run("window.split", json!({"on": true})).unwrap();
    for _ in 0..3 {
        ime_frame(&mut app, &ctx, vec![]);
    }
    assert!(app.other_pane.as_ref().and_then(|o| o.1).is_some(), "both panes are drawn");
    ime_frame(&mut app, &ctx, vec![egui::Event::Text("c".into())]);
    assert_eq!(story_text(&mut app, &sid), "abc");
    let key = |pressed| egui::Event::Key { key: egui::Key::Backspace, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    ime_frame(&mut app, &ctx, vec![key(true), key(false)]);
    assert_eq!(story_text(&mut app, &sid), "ab");
    ime_frame(&mut app, &ctx, vec![egui::Event::Paste("de".into())]);
    assert_eq!(story_text(&mut app, &sid), "abde");
    ime_frame(&mut app, &ctx, vec![preedit("に", 1)]);
    assert_eq!(story_text(&mut app, &sid), "abdeに");
    ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::Commit("日".into()))]);
    assert_eq!(story_text(&mut app, &sid), "abde日");
}

/// Surrounding text is committed text only, preserves reversed selection direction, and a commit keeps owner/generation while reporting `InputMethod`.
#[test]
fn ime_reports_the_committed_story_and_excludes_the_pre_edit() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let sid = typing_app(&mut app, &ctx, "a😀b");
    let len = "a😀b".len();
    text_selection(&mut app, &sid, 0, len);
    let ime = ime_frame(&mut app, &ctx, vec![]).expect("a text caret");
    assert_eq!(ime_payload(&ime), Some(("a😀b", len, 0)), "reversed selection keeps its direction");
    let owner = (ime.owner, ime.context_generation);
    // Marked text previews in the document but is not committed surrounding text.
    let ime = ime_frame(&mut app, &ctx, vec![preedit("に", 1)]).expect("a text caret");
    assert_eq!(ime_payload(&ime), Some(("a😀b", len, 0)));
    assert_eq!(ime.owner, owner.0);
    let ime = ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::Commit("日".into()))]).expect("a text caret");
    assert_eq!(ime_payload(&ime), Some(("日", 3, 3)));
    assert_eq!(ime.change_cause, egui::output::ImeChangeCause::InputMethod);
    assert_eq!(story_text(&mut app, &sid), "日");
    assert_eq!(ime.owner, owner.0);
    assert_eq!(ime.context_generation, owner.1, "a commit is not a new context");
    let ime = ime_frame(&mut app, &ctx, vec![]).expect("a text caret");
    assert_eq!(ime_payload(&ime), Some(("日", 3, 3)), "a later pass reports the same committed text");
    assert_eq!((ime.owner, ime.context_generation), owner, "an unchanged pass keeps the context");
}

/// An empty story provides `("",0,0)`; long text is bounded and an out-of-window selection is explicitly unavailable.
#[test]
fn ime_empty_story_is_available_and_wide_text_is_bounded() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    typing_app(&mut app, &ctx, "");
    let ime = ime_frame(&mut app, &ctx, vec![]).expect("a text caret");
    assert_eq!(ime_payload(&ime), Some(("", 0, 0)), "an empty document is available, not unavailable");
    assert!(!app.session.tool_composing());

    let long = "a".repeat(5000);
    let sid = typing_app(&mut app, &ctx, &long);
    let ime = ime_frame(&mut app, &ctx, vec![]).expect("a text caret");
    let (text, _, _) = ime_payload(&ime).expect("a long document still has surrounding text");
    assert!(text.len() <= egui::output::MAX_IME_SURROUNDING_TEXT_BYTES, "{}", text.len());
    text_selection(&mut app, &sid, 0, 5000);
    let ime = ime_frame(&mut app, &ctx, vec![]).expect("a text caret");
    assert!(ime.surrounding_text.available().is_none(), "a selection beyond the bound is explicitly unavailable");
}

/// Caret movement preserves owner; changing story or document changes owner and generation.
#[test]
fn ime_owner_follows_the_story_and_the_document() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    typing_app(&mut app, &ctx, "ab");
    let first = ime_frame(&mut app, &ctx, vec![]).expect("a text caret");
    app.session.execute("text.move", &json!({"dir": "left"})).unwrap();
    let moved = ime_frame(&mut app, &ctx, vec![]).expect("a text caret");
    assert_eq!((moved.owner, moved.context_generation), (first.owner, first.context_generation), "a caret move keeps the context");

    let other = app.run("frame.create", json!({"rect": [400, 36, 200, 100], "content": "text", "text": "xy"})).unwrap();
    let other_sid = other["story"].clone();
    text_selection(&mut app, &other_sid, 2, 2);
    let second = ime_frame(&mut app, &ctx, vec![]).expect("a text caret");
    assert_ne!(second.owner, first.owner, "another story is another owner");
    assert_ne!(second.context_generation, first.context_generation);

    app.run("file.new", json!({})).unwrap();
    let doc = app.run("frame.create", json!({"rect": [36, 36, 200, 100], "content": "text", "text": "z"})).unwrap();
    text_selection(&mut app, &doc["story"], 1, 1);
    let replaced = ime_frame(&mut app, &ctx, vec![]).expect("a text caret");
    assert_ne!(replaced.owner, second.owner, "a new document is another owner");
    assert_eq!(ime_payload(&replaced), Some(("z", 1, 1)));
}

/// Pure commits report `InputMethod`; typing before or after a commit in one pass makes the cause `Other`.
#[test]
fn ime_cause_distinguishes_commits_from_application_edits() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    typing_app(&mut app, &ctx, "a");
    let committed = ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::Commit("日".into()))]).expect("a text caret");
    assert_eq!(committed.change_cause, egui::output::ImeChangeCause::InputMethod);
    let typed = ime_frame(&mut app, &ctx, vec![egui::Event::Text("!".into())]).expect("a text caret");
    assert_eq!(typed.change_cause, egui::output::ImeChangeCause::Other, "ordinary typing is an application edit");
    assert_eq!(ime_payload(&typed), Some(("a日!", 5, 5)));

    // An application edit before the commit in one pass breaks the receipt chain.
    let mut before = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    typing_app(&mut before, &ctx, "a");
    let mixed = ime_frame(&mut before, &ctx, vec![egui::Event::Text("x".into()), egui::Event::Ime(egui::ImeEvent::Commit("日".into()))])
        .expect("a text caret");
    assert_eq!(mixed.change_cause, egui::output::ImeChangeCause::Other);
    assert_eq!(ime_payload(&mixed), Some(("ax日", 5, 5)));

    // An application edit after the commit in one pass also dominates.
    let mut after = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    typing_app(&mut after, &ctx, "a");
    let mixed = ime_frame(&mut after, &ctx, vec![egui::Event::Ime(egui::ImeEvent::Commit("日".into())), egui::Event::Text("!".into())])
        .expect("a text caret");
    assert_eq!(mixed.change_cause, egui::output::ImeChangeCause::Other);
    assert_eq!(ime_payload(&mixed), Some(("a日!", 5, 5)));
}

/// The settled multipass result rebuilds the current surrounding text while retaining the accepted commit cause.
#[test]
fn ime_cause_and_context_survive_a_discarded_pass() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    typing_app(&mut app, &ctx, "a");
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
        events: vec![egui::Event::Ime(egui::ImeEvent::Commit("日".into()))],
        ..Default::default()
    };
    let mut passes = 0;
    let mut out = ctx.run_ui(raw, |ui| {
        passes += 1;
        if passes == 1 {
            ui.ctx().request_discard("IME multipass regression");
        }
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
    assert_eq!(out.platform_output.num_completed_passes, 2, "the frame really was multipass");
    let ime = out.platform_output.ime.expect("a text caret");
    assert_eq!(ime_payload(&ime), Some(("a日", 4, 4)), "the second pass rebuilds the current text");
    assert_eq!(ime.change_cause, egui::output::ImeChangeCause::InputMethod, "the discarded pass keeps the accepted commit's cause");
}

/// Autocorrected commit text is an application edit with cause `Other`.
#[test]
fn ime_autocorrect_is_not_an_input_method_cause() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    app.session.prefs.autocorrect = true;
    let sid = typing_app(&mut app, &ctx, "teh");
    let ime = ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::Commit(" ".into()))]).expect("a text caret");
    assert_eq!(story_text(&mut app, &sid), "the ");
    assert_eq!(ime.change_cause, egui::output::ImeChangeCause::Other);
}

/// The selection stays selected and directed; byte partials leave whole characters; the deletion is one undo step.
#[test]
fn ime_delete_surrounding_excludes_the_selection_and_rounds_bytes_inward() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let sid = typing_app(&mut app, &ctx, "aé😀b");
    // Select é, which keeps its bytes and direction; 'a' before and 😀 after go.
    text_selection(&mut app, &sid, 1, 3);
    ime_frame(&mut app, &ctx, vec![]);
    let steps = app.session.doc().unwrap().history.undo.len();
    let ime = ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::DeleteSurroundingBytes { before_bytes: 2, after_bytes: 4 })])
        .expect("a text caret");
    assert_eq!(story_text(&mut app, &sid), "éb");
    let sel = app.session.doc().unwrap().selection.text.unwrap();
    assert_eq!((sel.anchor, sel.focus), (0, 2), "the selected text stays selected and directed");
    assert_eq!(ime_payload(&ime), Some(("éb", 2, 0)));
    assert_eq!(ime.change_cause, egui::output::ImeChangeCause::InputMethod);
    assert_eq!(app.session.doc().unwrap().history.undo.len(), steps + 1, "one deletion is one undo step");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(story_text(&mut app, &sid), "aé😀b");
    ime_frame(&mut app, &ctx, vec![]);
    // The same deletion with a reversed selection keeps anchor > focus.
    text_selection(&mut app, &sid, 3, 1);
    ime_frame(&mut app, &ctx, vec![]);
    let ime = ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::DeleteSurroundingBytes { before_bytes: 2, after_bytes: 4 })])
        .expect("a text caret");
    assert_eq!(ime.change_cause, egui::output::ImeChangeCause::InputMethod);
    let sel = app.session.doc().unwrap().selection.text.unwrap();
    assert_eq!(story_text(&mut app, &sid), "éb");
    assert_eq!((sel.anchor, sel.focus), (2, 0), "reversed selection stays reversed");

    // One byte of a two-byte character leaves the whole character.
    let partial = typing_app(&mut app, &ctx, "aé");
    text_selection(&mut app, &partial, 1, 1);
    ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::DeleteSurroundingBytes { before_bytes: 0, after_bytes: 1 })]);
    assert_eq!(story_text(&mut app, &partial), "aé");
    // A preceding count that lands inside the four-byte emoji leaves it whole too.
    let partial = typing_app(&mut app, &ctx, "a😀");
    ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::DeleteSurroundingBytes { before_bytes: 2, after_bytes: 0 })]);
    assert_eq!(story_text(&mut app, &partial), "a😀");
}

/// A 200-character request deletes the whole 100-character story.
#[test]
fn ime_delete_surrounding_has_no_sixty_four_character_cap() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let sid = typing_app(&mut app, &ctx, &"x".repeat(100));
    ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: 200, after_chars: 0 })]);
    assert_eq!(story_text(&mut app, &sid), "");
}

/// Delete plus commit in one IME batch produces one undoable edit and reports the final surrounding text.
#[test]
fn ime_delete_and_commit_are_one_undo_step() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let sid = typing_app(&mut app, &ctx, "ab");
    text_selection(&mut app, &sid, 1, 2);
    ime_frame(&mut app, &ctx, vec![]);
    let steps = app.session.doc().unwrap().history.undo.len();
    let ime = ime_frame(
        &mut app,
        &ctx,
        vec![
            egui::Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: 1, after_chars: 0 }),
            egui::Event::Ime(egui::ImeEvent::Commit("X".into())),
        ],
    )
    .expect("a text caret");
    assert_eq!(story_text(&mut app, &sid), "X");
    assert_eq!(ime_payload(&ime), Some(("X", 1, 1)));
    assert_eq!(ime.change_cause, egui::output::ImeChangeCause::InputMethod);
    assert_eq!(app.session.doc().unwrap().history.undo.len(), steps + 1, "the IME batch is one undo step");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(story_text(&mut app, &sid), "ab");
}

/// The input method's Commit for a composition a click ended earlier in the same event batch
/// must not type the marked text again at the clicked caret.
#[test]
fn a_commit_after_a_click_in_the_same_batch_is_not_typed_twice() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let sid = typing_app(&mut app, &ctx, "ab");
    ime_frame(&mut app, &ctx, vec![preedit("い", 1)]);
    assert_eq!(story_text(&mut app, &sid), "abい");
    let p = on_screen(&app, Point::new(150.0, 120.0));
    let press = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    ime_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(p), press(true), egui::Event::Ime(egui::ImeEvent::Commit("い".into()))])
        .expect("still at a text caret");
    let typed = story_text(&mut app, &sid);
    assert_eq!(typed.matches('い').count(), 1, "the click typed the marked text once: {typed:?}");
    assert!(typed.starts_with("ab"), "{typed:?}");
    assert!(!app.session.tool_composing());
    assert!(app.take_ime_discard(), "the system IME is told to drop its copy");
    ime_frame(&mut app, &ctx, vec![press(false)]);
}

/// A delete-surrounding and its commit from the same ended composition must not edit the
/// clicked caret's text either.
#[test]
fn a_delete_and_commit_after_a_click_in_the_same_batch_are_dropped() {
    for delete in [
        egui::ImeEvent::DeleteSurrounding { before_chars: 1, after_chars: 0 },
        egui::ImeEvent::DeleteSurroundingBytes { before_bytes: 1, after_bytes: 0 },
    ] {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let ctx = crate::test_window::context();
        let sid = typing_app(&mut app, &ctx, "ab");
        ime_frame(&mut app, &ctx, vec![preedit("い", 1)]);
        let p = on_screen(&app, Point::new(150.0, 120.0));
        let press = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        ime_frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(p), press(true), egui::Event::Ime(delete), egui::Event::Ime(egui::ImeEvent::Commit("い".into()))],
        )
        .expect("still at a text caret");
        let typed = story_text(&mut app, &sid);
        assert_eq!(typed.matches('い').count(), 1, "the late commit is dropped: {typed:?}");
        assert!(typed.contains("ab"), "the click's text was not deleted: {typed:?}");
        assert!(app.take_ime_discard());
        ime_frame(&mut app, &ctx, vec![press(false)]);
    }
}

/// A byte-count delete that reaches past the bounded IME window is still exactly the requested
/// input method mutation: the engine reports the ranges from the whole story.
#[test]
fn a_delete_beyond_the_surrounding_window_is_still_an_input_method_cause() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let sid = typing_app(&mut app, &ctx, &"x".repeat(5000));
    let ime = ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::DeleteSurroundingBytes { before_bytes: 4500, after_bytes: 0 })])
        .expect("a text caret");
    assert_eq!(story_text(&mut app, &sid).len(), 500);
    assert_eq!(ime.change_cause, egui::output::ImeChangeCause::InputMethod);
    assert_eq!(ime_payload(&ime).map(|(text, cursor, anchor)| (text.len(), cursor, anchor)), Some((500, 500, 500)));
}

/// The pass's IME observation comes after the later UI sections: a click into the Story
/// Editor's field takes the keyboard from the canvas in the same pass, so the composition
/// ends there and the canvas reports no IME.
#[test]
fn a_later_field_taking_the_keyboard_ends_the_composition_in_that_pass() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let f = app.run("frame.create", json!({"rect": [36, 36, 300, 200], "content": "text", "text": "ab"})).unwrap();
    let sid = f["story"].clone();
    app.select_tool("type");
    app.run("text.select", json!({"story": sid, "anchor": 2, "focus": 2})).unwrap();
    app.run("app.storyEditor", json!({"story": sid})).unwrap();
    let mut h = crate::test_window::open(app, egui::vec2(1440.0, 900.0));
    h.event(preedit("い", 1));
    h.run_steps(2);
    assert!(h.state().app.session.tool_composing());
    let canvas_owner = h.output().platform_output.ime.as_ref().expect("the canvas owns the composition").owner;
    let at = h.get_all_by_role(egui::accesskit::Role::MultilineTextInput).next().expect("the Story Editor's text field").rect().center();
    // The click is three frames, one per event: kittest's `Node::click` queues them and `step` runs a frame for each,
    // keeping only the last frame's output, so the press frame's IME output would never be seen or answered. Each
    // frame runs here on its own, and the harness answers what each one publishes, as egui-winit does: a request egui
    // dropped is retired, a published one completes (before the next IME input, below).
    let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let click = [("click: move", Some(egui::Event::PointerMoved(at))), ("click: press", Some(press(true))), ("click: release", Some(press(false)))];
    let idle = (0..4).map(|_| ("after the click", None));
    let mut reset = None;
    // What each frame published and who had the keyboard, for a failure to show.
    let mut trail = Vec::new();
    for (step, (label, event)) in click.into_iter().chain(idle).enumerate() {
        if let Some(event) = event {
            h.event(event);
        }
        h.step();
        let output = &h.output().platform_output;
        let retired = output.retired_ime_resets.clone();
        let request = output.ime.as_ref().and_then(|ime| ime.reset_request);
        let ime = output.ime.as_ref().map(|ime| (ime.owner, ime.context_generation, ime.should_interrupt_composition, ime.reset_request));
        let field_focused = h.get_all_by_role(egui::accesskit::Role::MultilineTextInput).next().is_some_and(|field| field.is_focused());
        let canvas_composing = h.state().app.session.tool_composing();
        let text_edit = h.ctx.text_edit_focused();
        trail.push(format!(
            "frame {step} ({label}): ime (owner, generation, interrupt, reset) {ime:?}, retired {retired:?}, field focused \
             {field_focused}, egui text edit focused {text_edit}, canvas composing {canvas_composing}"
        ));
        // The answers go into the next frame's input, with its own event.
        h.input_mut().events.extend(retired.into_iter().map(|request_id| egui::Event::ImeResetRetired { request_id }));
        // The fence waits for the latest request.
        reset = request.or(reset);
    }
    // A handover may publish no reset at all (the composition can end in the field's own pass); the commit check below
    // reports what each step published either way.
    let trail = format!("canvas owner {canvas_owner:?}, reset asked {reset:?}:\n{}", trail.join("\n"));
    assert!(!h.state().app.session.tool_composing(), "the composition ended where the field took the keyboard");
    assert!(h.state_mut().app.take_ime_discard());
    assert!(h.get_all_by_role(egui::accesskit::Role::MultilineTextInput).next().unwrap().is_focused(), "the field has the keyboard");
    let ime = h.output().platform_output.ime.as_ref().expect("the focused Story Editor publishes its IME context");
    assert_ne!(ime.owner, canvas_owner, "the field owns the IME, not the canvas");
    let typed = story_text(&mut h.state_mut().app, &sid);
    assert!(typed.contains('い'), "the marked text stays as typed: {typed:?}");
    if let Some(request_id) = reset {
        h.event(egui::Event::ImeResetCompleted { request_id });
    }
    h.event(egui::Event::Ime(egui::ImeEvent::Commit("X".into())));
    h.run_steps(2);
    let edited = story_text(&mut h.state_mut().app, &sid);
    let field_value = h.get_all_by_role(egui::accesskit::Role::MultilineTextInput).next().and_then(|field| field.value());
    assert_eq!(edited.matches('X').count(), 1, "the field's next commit is applied once: {edited:?}; the field shows {field_value:?}; {trail}");
    assert_eq!(edited.matches('い').count(), 1, "the old canvas composition is not replayed: {edited:?}");
}

#[test]
fn clicking_away_mid_composition_keeps_the_text_and_interrupts_the_ime() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = crate::test_window::context();
    let sid = typing_app(&mut app, &ctx, "");
    ime_frame(&mut app, &ctx, vec![preedit("しょうこ", 4)]);
    assert!(app.session.tool_composing());
    // A click in the frame (macOS and Windows send nothing for it): the marked text stays as
    // typed and the IME is told to drop its composition, once.
    let p = on_screen(&app, Point::new(150.0, 120.0));
    let press = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let ime = ime_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(p), press(true)]).expect("still at a text caret");
    assert!(ime.should_interrupt_composition);
    // The platform resets its composition and reports it done, as the integration does; until then the IME's events
    // wait behind the fence.
    let reset = ime.reset_request.expect("the interrupt asks the platform for a reset");
    ime_frame(&mut app, &ctx, vec![egui::Event::ImeResetCompleted { request_id: reset }, press(false)]);
    assert!(!app.session.tool_composing());
    assert_eq!(story_text(&mut app, &sid), "しょうこ");
    assert!(app.take_ime_discard(), "the host tells the system IME to drop its marked text");
    assert!(!ime_frame(&mut app, &ctx, vec![]).expect("still at a text caret").should_interrupt_composition);
    assert!(!app.take_ime_discard());
    // A bare line break from the IME confirms a composition: the marked text, no new paragraph.
    ime_frame(&mut app, &ctx, vec![preedit("がく", 2)]);
    ime_frame(&mut app, &ctx, vec![egui::Event::Ime(egui::ImeEvent::Commit("\n".into()))]);
    assert!(!app.session.tool_composing());
    let typed = story_text(&mut app, &sid);
    assert!(typed.contains("がく") && typed.contains("しょうこ") && !typed.contains('\n'), "{typed:?}");
}

#[test]
fn baseline_grid_lines_are_the_ones_on_the_page() {
    // A start far above the page used to be walked line by line, without end.
    for start in [-1e9, -1e17] {
        let mut far = baseline_grid_lines(start, 12.0, 792.0);
        assert_eq!((far.next(), far.count()), (Some(8.0), 65));
    }
    let lines = |start, increment, height| baseline_grid_lines(start, increment, height).collect::<Vec<_>>();
    assert_eq!(lines(36.0, 12.0, 72.0), [36.0, 48.0, 60.0], "the bottom edge is not a line");
    assert_eq!(lines(-30.0, 12.0, 30.0), [6.0, 18.0], "a start above the page keeps its rhythm");
    assert_eq!(lines(f64::NAN, 12.0, 792.0), [0.0; 0]);
    assert_eq!(baseline_grid_lines(0.0, 12.0, f64::INFINITY).count(), MAX_BASELINES);
}

#[test]
fn trailing_spaces_show_dots_before_the_paragraph_mark() {
    let text = "ab  \ncd  ";
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let rect = DRect::new(0.0, 0.0, 300.0, 100.0);
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), rect, lid, text, Default::default()).unwrap();
    let cs = compose::compose_story(&d, sid, &compose::ComposeOptions::default());
    let lines: Vec<_> = cs.frames.iter().flat_map(|f| &f.lines).collect();
    assert_eq!(lines.len(), 2);
    for (l, end_mark) in lines.iter().zip([MarkKind::Pilcrow, MarkKind::StoryEnd]) {
        let marks = compose::hidden::line_marks(text, l);
        let dots: Vec<f64> = marks.iter().filter(|m| m.kind == DOT).map(|m| m.x + m.adv / 2.0).collect();
        assert_eq!(dots.len(), 2, "a dot for each trailing space: {marks:?}");
        let (para_x, mark) = marks.last().map(|m| (m.x, &m.kind)).unwrap();
        assert_eq!(mark, &end_mark);
        // The dots sit past the last letter, and the mark comes after both spaces.
        let space = l.glyphs.iter().rev().find(|g| g.len > 0).unwrap();
        assert!(dots.iter().all(|&x| x > l.end_x && x < para_x), "{dots:?} then {mark:?} at {para_x}");
        assert!(para_x >= space.x + space.adv, "{mark:?} at {para_x} overlaps the last space");
    }
}

use compose::hidden::MarkKind;
const DOT: MarkKind = MarkKind::Dot;
const TAB: MarkKind = MarkKind::Tab;
const PILCROW: MarkKind = MarkKind::Pilcrow;

/// The kinds of the marks the hidden-character painter draws on the supplied canvas.
fn painted_hidden_character_marks(app: &DesignApp, doc: &Document, layout: &CanvasLayout) -> Vec<MarkKind> {
    let xf = Xf::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0)), &View::default());
    hidden_character_marks(app, &xf, doc, layout).into_iter().map(|m| m.kind).collect()
}

/// Every mark kind paints finite shapes, zoomed far out (the size floor) and far in, and the
/// marks that come from the mark fonts lay out a real glyph of them.
#[test]
fn hidden_marks_paint_at_any_zoom() {
    use designcraft_doc::story;
    let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let mut doc = Document::new(&designcraft_doc::build::NewDocument::default());
    let layer = doc.default_layer();
    let mut text = String::new();
    for c in [
        ' ',
        '\u{2003}',
        '\u{2002}',
        '\u{3000}',
        '\u{2004}',
        '\u{2005}',
        '\u{2006}',
        '\u{2009}',
        '\u{200A}',
        '\u{2007}',
        '\u{2008}',
        '\u{2001}',
        '\u{A0}',
        '\u{202F}',
        '\u{2011}',
        '\u{200B}',
        '\u{AD}',
        '\u{200C}',
        '\u{200E}',
        '\u{200F}',
        '\t',
        story::RIGHT_INDENT_TAB,
        story::INDENT_HERE,
        story::FORCED_LINE_BREAK,
        designcraft_doc::OBJECT_MARK,
        designcraft_doc::INDEX_MARK,
        designcraft_doc::ANCHOR_MARK,
        story::TABLE_ANCHOR,
        story::PAGE_NUMBER,
    ] {
        text.push('a');
        text.push(c);
    }
    text.push_str("\npqr");
    let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), DRect::new(36.0, 36.0, 336.0, 336.0), layer, &text, Default::default()).unwrap();
    // Tracked-deleted text is drawn as hidden text.
    let q = text.find("pqr").unwrap() + 1;
    doc.story_mut(sid).unwrap().format_chars(q..q + 2, |f| f.over.change = Some(designcraft_doc::ChangeMark::Deleted));
    for (i, c) in [story::COLUMN_BREAK, story::FRAME_BREAK, story::PAGE_BREAK, story::ODD_PAGE_BREAK, story::EVEN_PAGE_BREAK].into_iter().enumerate()
    {
        let rect = DRect::new(380.0, 36.0 + 60.0 * i as f64, 530.0, 86.0 + 60.0 * i as f64);
        doc.add_text_frame(SpreadRef::Doc(0), rect, layer, &format!("a{c}\nb"), Default::default()).unwrap();
    }
    let layout = CanvasLayout::new(&doc, false);

    // Every kind is drawn.
    let xf = Xf::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0)), &View::default());
    let kinds: Vec<MarkKind> = hidden_character_marks(&app, &xf, &doc, &layout).into_iter().map(|m| m.kind).collect();
    use compose::hidden::{BreakKind, FixedSpace};
    let mut wanted = vec![
        MarkKind::Dot,
        MarkKind::Caret { dot: false },
        MarkKind::Caret { dot: true },
        MarkKind::HyphenBar,
        MarkKind::DiscretionaryHyphen,
        MarkKind::DottedLine,
        MarkKind::NonJoiner,
        MarkKind::Tab,
        MarkKind::RightIndentTab,
        MarkKind::IndentHere,
        MarkKind::ForcedBreak,
        MarkKind::Pilcrow,
        MarkKind::StoryEnd,
        MarkKind::Anchored,
        MarkKind::Index,
        MarkKind::Destination,
        MarkKind::TableAnchor,
        MarkKind::LeftToRightMark,
        MarkKind::RightToLeftMark,
        MarkKind::Hidden,
        MarkKind::Tint,
    ];
    wanted.extend(
        [
            FixedSpace::Em,
            FixedSpace::En,
            FixedSpace::Ideographic,
            FixedSpace::Third,
            FixedSpace::Quarter,
            FixedSpace::Sixth,
            FixedSpace::Thin,
            FixedSpace::Hair,
            FixedSpace::Figure,
            FixedSpace::Punctuation,
            FixedSpace::Flush,
        ]
        .map(MarkKind::FixedSpace),
    );
    wanted.extend([BreakKind::Column, BreakKind::Frame, BreakKind::Page, BreakKind::OddPage, BreakKind::EvenPage].map(MarkKind::Break));
    for k in &wanted {
        assert!(kinds.contains(k), "{k:?} is not drawn: {kinds:?}");
    }

    // The mark fonts are loaded, as in the app, so the glyphs are laid out for real.
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::theme::font_definitions(&[], "en"));
    // Marks drawn in code, not from a font glyph.
    let in_code = |k: &MarkKind| {
        matches!(
            k,
            MarkKind::HyphenBar
                | MarkKind::Pilcrow
                | MarkKind::DottedLine
                | MarkKind::TableAnchor
                | MarkKind::LeftToRightMark
                | MarkKind::RightToLeftMark
                | MarkKind::Tint
        )
    };
    for zoom in [0.02, 1.0, 16.0] {
        let xf = Xf::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0)), &View { zoom, ..View::default() });
        let from_font = hidden_character_marks(&app, &xf, &doc, &layout).iter().filter(|m| !in_code(&m.kind)).count();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| draw_hidden_characters(&app, ui.painter(), &xf, &doc, &layout));
        out.textures_delta.clear();
        let mut glyphs = 0;
        for s in &out.shapes {
            let r = s.shape.visual_bounding_rect();
            assert!(r.min.is_finite() && r.max.is_finite(), "{:?}", s.shape);
            if let egui::Shape::Text(t) = &s.shape {
                let g = t.galley.rows.first().and_then(|r| r.glyphs.first());
                if g.is_some_and(|g| ('\u{F100}'..='\u{F1FF}').contains(&g.chr)) {
                    assert!(g.is_some_and(|g| !g.uv_rect.is_nothing()), "a mark glyph without a shape: {:?}", t.galley.job.text);
                    glyphs += 1;
                }
            }
        }
        assert_eq!(glyphs, from_font, "zoom {zoom}: every font mark lays out a glyph of its own");
    }
}

/// The left-to-right and right-to-left marks each show a small arrow (and only that) with Show Hidden Characters on, the two
/// arrows differ, and nothing extra is drawn with it off.
#[test]
fn direction_marks_show_arrows_only_with_hidden_characters_on() {
    // The line and circle shapes the canvas draws for a frame with `text`, with the marks on or off. Text shapes are left out:
    // the text itself and the font-drawn marks are those.
    let shapes = |text: &str, on: bool| -> Vec<String> {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [36, 36, 336, 136], "content": "text", "text": text})).unwrap();
        app.run("edit.deselectAll", json!({})).unwrap();
        app.ui.hidden_characters = on;
        let ctx = crate::test_window::context();
        let mut out = Vec::new();
        for _ in 0..2 {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() };
            let mut run = ctx.run_ui(raw, |ui| show(&mut app, ui));
            run.textures_delta.clear();
            out = run.shapes.iter().filter(|s| !matches!(s.shape, egui::Shape::Text(_))).map(|s| format!("{:?}", s.shape)).collect();
        }
        out
    };
    let added = |text: &str| -> Vec<String> {
        let plain = shapes("ab", true);
        shapes(text, true).into_iter().filter(|s| !plain.contains(s)).collect()
    };
    let (ltr, rtl) = (added("a\u{200E}b"), added("a\u{200F}b"));
    assert!(!ltr.is_empty() && !rtl.is_empty(), "each direction mark draws something: {ltr:?} {rtl:?}");
    assert_ne!(ltr, rtl, "the two arrows differ");
    for text in ["a\u{200E}b", "a\u{200F}b"] {
        assert_eq!(shapes(text, false).len(), shapes("ab", false).len(), "{text:?} draws nothing extra with the marks off");
    }
}

/// #1994: hiding a frame or its layer must also hide the separately painted marks.
#[test]
fn hidden_characters_follow_frame_layer_and_group_visibility() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [36, 36, 336, 136], "content": "text", "text": "a b\tc\nd"})).unwrap();
    let id = designcraft_doc::ItemId(frame["id"].as_u64().unwrap());
    let mut doc = (*app.session.active().unwrap().doc).clone();
    let layer = doc.item(id).unwrap().layer;
    let marks = |app: &DesignApp, doc: &Document| painted_hidden_character_marks(app, doc, &CanvasLayout::new(doc, false));
    let expected = marks(&app, &doc);
    for mark in [DOT, TAB, PILCROW, MarkKind::StoryEnd] {
        assert!(expected.contains(&mark), "visible text draws {mark:?}: {expected:?}");
    }
    doc.layer_mut(layer).unwrap().visible = false;
    assert!(marks(&app, &doc).is_empty(), "hidden layers draw no marks");
    doc.layer_mut(layer).unwrap().visible = true;
    assert_eq!(marks(&app, &doc), expected, "showing the layer restores its marks");
    doc.item_mut(id).unwrap().hidden = true;
    assert!(marks(&app, &doc).is_empty(), "hidden frames draw no marks");
    doc.item_mut(id).unwrap().hidden = false;
    doc.layer_mut(layer).unwrap().locked = true;
    assert_eq!(marks(&app, &doc), expected, "locked but visible layers still show marks");

    // A child stays individually visible when its containing group is hidden.
    let sibling = app.run("frame.create", json!({"rect": [400, 36, 450, 86]})).unwrap();
    app.run("selection.set", json!({"ids": [id.0, sibling["id"]]})).unwrap();
    let group = app.run("object.group", json!({})).unwrap();
    let group_id = designcraft_doc::ItemId(group["id"].as_u64().unwrap());
    let mut grouped = (*app.session.active().unwrap().doc).clone();
    assert_eq!(marks(&app, &grouped), expected);
    grouped.item_mut(group_id).unwrap().hidden = true;
    assert!(marks(&app, &grouped).is_empty(), "hidden groups draw no child marks");
}

/// Type on a path: the marks follow the path with the text, not the straight line it is set on.
#[test]
fn hidden_characters_follow_type_on_a_path() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    // An arch: up from (100, 400) over (300, 200) and down to (500, 400).
    let anchors =
        json!([{"p": [100, 400], "out": [100, 250]}, {"p": [300, 200], "in": [200, 200], "out": [400, 200]}, {"p": [500, 400], "in": [500, 250]}]);
    let id = app.run("path.create", json!({"anchors": anchors})).unwrap()["id"].as_u64().unwrap();
    app.run("type.onPath", json!({"id": id, "text": "AAAA BBBB CCCC DDDD EEEE"})).unwrap();
    let doc = (*app.session.active().unwrap().doc).clone();
    let layout = CanvasLayout::new(&doc, false);
    let xf = Xf::new(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0)), &View::default());
    // Where each mark is anchored on its baseline: its centre (spaces) or its start.
    let marks: Vec<(MarkKind, Pos2)> = hidden_character_marks(&app, &xf, &doc, &layout)
        .into_iter()
        .map(|m| {
            let at = if m.kind == DOT { m.start + (m.end - m.start) / 2.0 } else { m.start };
            (m.kind, at)
        })
        .collect();
    assert_eq!(marks.iter().filter(|(m, _)| *m == DOT).count(), 4, "{marks:?}");
    assert!(marks.iter().any(|(m, _)| *m == MarkKind::StoryEnd), "{marks:?}");
    // The arch on screen, finely sampled.
    let it = doc.item(designcraft_doc::ItemId(id)).unwrap();
    let a = layout.slots[0].xf * it.xf;
    let warp = designcraft_geom::warp::PathWarp::new(&it.path.to_bezpath(), false);
    let n = 400;
    let arch: Vec<Pos2> = (0..=n).filter_map(|k| warp.at(warp.length() * f64::from(k) / f64::from(n))).map(|(p, _)| xf.to_screen(a * p)).collect();
    // Every mark sits on the arch (within its own height), and the spaces climb and fall with it.
    for (mark, p) in &marks {
        let d = arch.iter().map(|q| q.distance(*p)).fold(f32::INFINITY, f32::min);
        assert!(d < 12.0, "{mark:?} at {p:?} is {d} px off the path");
    }
    let ys: Vec<f32> = marks.iter().filter(|(m, _)| *m == DOT).map(|(_, p)| p.y).collect();
    assert!(ys.iter().fold(f32::INFINITY, |a, &b| a.min(b)) < ys.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b)) - 20.0, "{ys:?}");
}

/// Parent editing and viewport culling must not paint marks for a spread absent from the layout.
#[test]
fn hidden_characters_only_paint_laid_out_spreads() {
    let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let mut doc = Document::new(&designcraft_doc::build::NewDocument::default());
    let layer = doc.default_layer();
    let rect = DRect::new(36.0, 36.0, 336.0, 136.0);
    doc.add_text_frame(SpreadRef::Doc(0), rect, layer, "a b", Default::default()).unwrap();
    let document_layout = CanvasLayout::new(&doc, false);
    let parent_layout = CanvasLayout::new(&doc, true);
    assert!(!painted_hidden_character_marks(&app, &doc, &document_layout).is_empty());
    assert!(painted_hidden_character_marks(&app, &doc, &parent_layout).is_empty(), "document marks stay off the parent canvas");
    doc.add_text_frame(SpreadRef::Parent(0), rect, layer, "a\tb", Default::default()).unwrap();
    let document_marks = painted_hidden_character_marks(&app, &doc, &document_layout);
    let parent_marks = painted_hidden_character_marks(&app, &doc, &parent_layout);
    assert_eq!(document_marks, [DOT, MarkKind::StoryEnd], "parent marks stay off the document canvas");
    assert_eq!(parent_marks, [TAB, MarkKind::StoryEnd], "only the parent frame is painted while editing parents");
    let mut culled = document_layout;
    culled.slots.clear();
    assert!(painted_hidden_character_marks(&app, &doc, &culled).is_empty(), "culled spreads have no marks");
}

/// Table-cell marks use the same frame and layer visibility checks as ordinary story marks.
#[test]
fn hidden_characters_in_table_cells_follow_frame_visibility() {
    let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let mut doc = Document::new(&designcraft_doc::build::NewDocument::default());
    let layer = doc.default_layer();
    let (frame, story) = doc.add_text_frame(SpreadRef::Doc(0), DRect::new(36.0, 36.0, 336.0, 336.0), layer, "", Default::default()).unwrap();
    let data = vec![vec!["a b\tc\nd".to_owned(), String::new()]];
    let table = designcraft_doc::Table::from_strings(doc.alloc(), &data, 200.0, &Default::default(), &Default::default());
    doc.story_mut(story).unwrap().insert_table(0, table);
    let layout = CanvasLayout::new(&doc, false);
    let expected = painted_hidden_character_marks(&app, &doc, &layout);
    for mark in [DOT, TAB, PILCROW, MarkKind::StoryEnd] {
        assert!(expected.contains(&mark), "visible table cells draw {mark:?}: {expected:?}");
    }
    assert!(expected.iter().filter(|m| **m == MarkKind::StoryEnd).count() >= 2, "including the empty cell's end mark");
    doc.item_mut(frame).unwrap().hidden = true;
    assert!(painted_hidden_character_marks(&app, &doc, &layout).is_empty(), "hidden frames hide cell marks too");
    doc.item_mut(frame).unwrap().hidden = false;
    doc.layer_mut(layer).unwrap().visible = false;
    assert!(painted_hidden_character_marks(&app, &doc, &layout).is_empty(), "hidden layers hide cell marks too");
    doc.layer_mut(layer).unwrap().visible = true;
    assert_eq!(painted_hidden_character_marks(&app, &doc, &layout), expected, "showing the layer restores every cell mark");
}

/// As InDesign: an end-of-story # in every cell (after its text), a ¶ where a cell paragraph
/// ends, and the table paragraph's ¶ just after the table's bottom right corner.
#[test]
fn table_cells_show_their_hidden_characters() {
    let mut d = Document::new(&designcraft_doc::build::NewDocument::default());
    let lid = d.default_layer();
    let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), DRect::new(0.0, 0.0, 300.0, 300.0), lid, "", Default::default()).unwrap();
    let data = vec![vec!["Name:".to_string(), "".into()], vec!["a\nb".into(), "".into()]];
    let t = designcraft_doc::Table::from_strings(d.alloc(), &data, 200.0, &Default::default(), &Default::default());
    d.story_mut(sid).unwrap().insert_table(0, t);
    let cs = compose::compose_story(&d, sid, &compose::ComposeOptions::default());
    let frag = &cs.frames[0].tables[0];
    // The whole frame: the table's own line adds no second ¶; the story's last paragraph
    // (after the table) has its #.
    let story = d.story(sid).unwrap().text.clone();
    let all = compose::hidden::frame_marks(&story, &cs.frames[0]);
    let at = |m: &compose::hidden::HiddenMark| designcraft_geom::Point::new(m.x, m.baseline);
    let marks: Vec<_> = all.iter().filter(|m| frag.rect.inflate(2.0, 2.0).contains(at(m))).cloned().collect();
    let ends = |k: &MarkKind| marks.iter().filter(|x| x.kind == *k).count();
    assert_eq!(ends(&MarkKind::StoryEnd), 4, "one per cell: {marks:?}");
    assert_eq!(ends(&PILCROW), 2, "the cell's first paragraph and the table's, once: {marks:?}");
    assert_eq!(all.iter().filter(|m| m.kind == PILCROW && m.em > 20.0).count(), 0, "no ¶ the size of the table: {all:?}");
    // Each end square is inside its cell, after the cell's text.
    for c in &frag.cells {
        let inside = marks.iter().filter(|m| m.kind == MarkKind::StoryEnd && c.rect.contains(at(m))).count();
        assert_eq!(inside, 1, "cell {},{}: {marks:?}", c.row, c.col);
    }
    let name = frag.cell(0, 0).unwrap();
    assert!(marks.iter().any(|m| m.kind == MarkKind::StoryEnd && name.rect.contains(at(m)) && m.x > name.origin.x + 20.0), "after Name:");
    let last = marks.last().unwrap();
    assert_eq!((at(last), &last.kind), (designcraft_geom::Point::new(frag.rect.x1 + 1.0, frag.rect.y1), &PILCROW));
}

#[test]
fn the_caret_blink_restarts_on_input_and_caret_changes() {
    let ctx = crate::test_window::context();
    let caret = designcraft_doc::TextSel::caret(designcraft_doc::StoryId(1), 7);

    let shown = |t: f64, caret: designcraft_doc::TextSel, reset: bool| {
        let mut visible = false;

        let mut out = ctx.run_ui(egui::RawInput { time: Some(t), ..Default::default() }, |ui| {
            if reset {
                caret::reset(ui.ctx());
            }
            visible = caret::visible(ui.ctx(), caret);
        });
        out.textures_delta.clear();
        visible
    };
    assert!(shown(10.0, caret, true), "a reset shows the caret");
    assert!(shown(10.5, caret, false), "the first half is on");
    assert!(!shown(10.7, caret, false), "the second half is off");
    assert!(shown(11.3, caret, false), "the next cycle is on");
    assert!(shown(10.7, caret, true), "typing shows it again");
    assert!(!shown(11.4, caret, false), "and its phase follows the reset");

    let moved = designcraft_doc::TextSel::caret(designcraft_doc::StoryId(1), 8);
    assert!(shown(11.4, moved, false), "a caret that moved shows at once");
    assert!((caret::until_flip(0.0) - 0.625).abs() < 1e-9);
    assert!((caret::until_flip(0.96) - 0.025).abs() < 1e-9);
    assert!((caret::until_flip(1.0) - 0.625).abs() < 1e-9);
}

#[test]
fn leaving_parent_editing_for_the_left_page_of_a_spread_keeps_that_page_selected() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 4, "facingPages": true})).unwrap();
    let mut h = harness(app);
    h.state_mut().run("layout.parents.edit", json!({"on": true, "parent": "A-Parent"})).unwrap();
    h.run_steps(2);
    let b = page_box(h.state()).unwrap();
    // Page 2 is the left page of the second spread.
    page_box_go(h.state_mut(), &b, 1);
    h.run_steps(3);
    assert_eq!(current_page(h.state()), Some(1));
}

/// macOS input sources whose Space types an ideographic space: a Japanese input method's
/// hiragana, katakana and full-width modes. Its Roman, half-width and code modes, keyboard
/// layouts and Chinese and Korean input methods type a plain one.
#[test]
fn japanese_input_sources_are_told_by_their_mode() {
    use super::ime::japanese_input_source;
    for id in [
        "com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese",
        "com.apple.inputmethod.Kotoeri.KanaTyping.Japanese",
        "com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese.Katakana",
        "com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese.FullWidthRoman",
        "jp.monokakido.inputmethod.Kawasemi4.Japanese",
        "com.google.inputmethod.Japanese.base",
    ] {
        assert!(japanese_input_source(id), "{id}");
    }
    for id in [
        "com.apple.inputmethod.Kotoeri.RomajiTyping.Roman",
        "com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese.HalfWidthKana",
        "jp.monokakido.inputmethod.Kawasemi4.Japanese.HalfWidthRoman",
        "jp.monokakido.inputmethod.Kawasemi4.Japanese.Code",
        "jp.monokakido.inputmethod.Kawasemi4.Roman",
        "com.google.inputmethod.Japanese.Roman",
        "com.apple.keylayout.ABC",
        "com.apple.inputmethod.SCIM.ITABC",
        "com.apple.inputmethod.TCIM.Zhuyin",
        "com.apple.inputmethod.Korean.2SetKorean",
        "",
    ] {
        assert!(!japanese_input_source(id), "{id}");
    }
}

/// Space in a Japanese input mode is the ideographic space, which the window layer reports as a
/// plain one; with Shift, in the Roman mode, in a keyboard layout, with a Chinese or Korean input
/// method or with no source known it stays plain. Shift counts as held at the space, even when it
/// comes up later in the same frame.
#[test]
fn space_follows_the_selected_input_source() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = egui::Context::default();
    let sid = typing_app(&mut app, &ctx, "");
    let space = egui::Event::Text(" ".into());
    let source = |app: &mut DesignApp, id: Option<&str>, events: Vec<egui::Event>| {
        app.set_input_source(id.map(str::to_owned));
        ime_frame(app, &ctx, events);
    };
    let japanese = Some("com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese");
    source(&mut app, japanese, vec![space.clone()]);
    let (shift, up) = (egui::Event::ModifiersChanged(egui::Modifiers::SHIFT), egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    source(&mut app, japanese, vec![shift, space.clone(), up]);
    source(&mut app, Some("com.apple.inputmethod.Kotoeri.RomajiTyping.Roman"), vec![space.clone()]);
    source(&mut app, Some("com.apple.keylayout.ABC"), vec![space.clone()]);
    source(&mut app, Some("com.apple.inputmethod.Korean.2SetKorean"), vec![space.clone()]);
    source(&mut app, None, vec![space.clone()]);
    source(&mut app, japanese, vec![egui::Event::Text("a".into()), space]);
    assert_eq!(story_text(&mut app, &sid), "\u{3000}     a\u{3000}");
}

/// A space an automation step types is the space it sent, whatever input source the Mac it runs
/// on has selected (#3501): only a key the user presses is the input method's to change.
#[test]
fn an_automation_space_is_plain_in_a_japanese_input_mode() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let ctx = egui::Context::default();
    let sid = typing_app(&mut app, &ctx, "");
    app.set_input_source(Some("com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese".to_owned()));
    // As `ui.key` with `text` queues it.
    app.control_synthetic.push(egui::Event::Text(" ".into()));
    let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))), ..Default::default() };
    app.raw_input_hook(&ctx, &mut raw);
    assert_eq!(raw.events, vec![egui::Event::Text(" ".into())], "the step is in this pass");
    ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    })
    .textures_delta
    .clear();
    // The user's own Space after it is still the input method's.
    ime_frame(&mut app, &ctx, vec![egui::Event::Text(" ".into())]);
    assert_eq!(story_text(&mut app, &sid), " \u{3000}");
}

/// Typing in one story must not re-proof the others; a language or dictionary change must.
#[test]
fn dynamic_spelling_reproofs_only_after_a_relevant_change() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let ctx = egui::Context::default();
    let mut doc = (*app.session.active().unwrap().doc).clone();
    let layer = doc.default_layer();
    let rect = designcraft_geom::Rect::new(0.0, 0.0, 200.0, 100.0);
    let add = |doc: &mut designcraft_doc::Document, text: &str| {
        doc.add_text_frame(designcraft_doc::SpreadRef::Doc(0), rect, layer, text, Default::default()).unwrap().1
    };
    let (edited, other) = (add(&mut doc, "jumpd"), add(&mut doc, "lazzy zqcached"));
    let marks = |doc: &designcraft_doc::Document, id| dynamic_misspellings(&ctx, ProofScope::new(1, doc), doc, doc.stories.get(&id).unwrap());
    let (first, unrelated) = (marks(&doc, edited), marks(&doc, other));
    assert!(!first.is_empty());
    assert!(std::sync::Arc::ptr_eq(&first, &marks(&doc, edited)), "unchanged: cached");
    doc.story_mut(edited).unwrap().replace(0..0, "wrng ");
    assert!(marks(&doc, edited).len() > first.len(), "the edited story is checked again");
    assert!(std::sync::Arc::ptr_eq(&unrelated, &marks(&doc, other)), "the other story stays cached");
    doc.user_words.push("lazzy".into());
    assert!(marks(&doc, other).len() < unrelated.len(), "the user dictionary counts at once");
    app.run("spelling.ignoreWord", json!({"word": "zqcached"})).unwrap();
    assert!(marks(&doc, other).is_empty(), "Ignore All counts at once");
    for style in &mut std::sync::Arc::make_mut(&mut doc.styles).paragraph {
        style.chars.language = Some("[No Language]".into());
    }
    assert!(marks(&doc, edited).is_empty(), "a style's language counts at once");
}

/// Selected text shows what lies under it inverted: paper turns black, black turns white,
/// and a half-covered pixel is half inverted.
#[test]
fn the_text_highlight_inverts_what_lies_under_it() {
    let mask = [0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 128, 128, 128, 128, 255, 255, 255, 255];
    let under = [9, 9, 9, 255, 255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 0];
    let out = inverse_under(&mask, &under, [80, 80, 80]);
    assert_eq!(&out[0..4], &[0, 0, 0, 0], "outside the highlight: untouched");
    assert_eq!(&out[4..8], &[0, 0, 0, 255], "white paper turns black");
    assert_eq!(&out[8..12], &[255, 255, 255, 255], "black turns white");
    assert_eq!(&out[12..16], &[128, 128, 128, 128], "half covered: half the inverse");
    assert_eq!(&out[16..20], &[175, 175, 175, 255], "transparent: the inverse of the pasteboard");
}

/// White text on a black frame used to turn black on a black highlight. Now the highlight is
/// light there and the selected letters dark.
#[test]
fn selected_white_text_on_a_dark_fill_stays_readable() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({})).unwrap();
    let id = app
        .run("frame.create", serde_json::json!({"rect": [72, 72, 400, 200], "content": "text", "text": "White text", "caret": true}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    app.run("edit.selectAll", serde_json::json!({})).unwrap();
    app.run("type.char", serde_json::json!({"attrs": {"size": 28, "fill": "[Paper]"}})).unwrap();
    app.run("object.fill", serde_json::json!({"ids": [id], "swatch": "[Black]"})).unwrap();
    let mut h = crate::test_window::open(app, vec2(900.0, 600.0));
    h.run_steps(6);
    let app = &h.state().app;
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let canvas = app.session.layout().xf(designcraft_doc::SpreadRef::Doc(0));
    let (a, b) = (xf.to_screen(canvas * Point::new(76.0, 78.0)), xf.to_screen(canvas * Point::new(180.0, 98.0)));
    let image = match h.render() {
        Ok(image) => image,
        // CI has a renderer: there a missing one is a failure, not a silent pass.
        Err(e) if std::env::var_os("CI").is_some() => panic!("no offscreen renderer in CI: {e}"),
        Err(e) => {
            eprintln!("skipped: no offscreen renderer ({e})");
            return;
        }
    };
    let (mut light, mut dark) = (0, 0);
    for y in a.y as u32..b.y as u32 {
        for x in a.x as u32..b.x as u32 {
            let p = image.get_pixel(x, y);
            let l = (u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3;
            if l > 200 {
                light += 1;
            } else if l < 60 {
                dark += 1;
            }
        }
    }
    assert!(light > dark, "a light highlight under the selected white text: {light} light, {dark} dark");
    assert!(dark > 0, "with the letters dark on it");
}

/// The highlight is drawn from a render of what lies under it: a display option that changes
/// that render (Overprint Preview here) draws it again instead of keeping the old pixels.
#[test]
fn the_text_highlight_follows_the_display_options() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({})).unwrap();
    app.run("frame.create", serde_json::json!({"rect": [72, 72, 400, 200], "content": "text", "text": "Some text", "caret": true})).unwrap();
    app.run("edit.selectAll", serde_json::json!({})).unwrap();
    let mut h = crate::test_window::open(app, vec2(900.0, 600.0));
    h.run_steps(6);
    // The canvas's pixels come from the render worker, and the highlight is drawn again whenever new ones arrive (they are in
    // its cache key): a render that lands between the two samples below is not "a changed display option". Wait for the last.
    let mut quiet = 0;
    let mut seen = h.state().app.canvas.pixels_generation;
    for _ in 0..1000 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
        let canvas = &h.state().app.canvas;
        // The canvas takes a newer image generation up to 250 ms late, without a render pending in between: only a canvas
        // that has taken the current one is quiet.
        let adopted = canvas.images.0 == designcraft_render::images::generation();
        quiet = if canvas.pixels_generation == seen && canvas.pending.is_none() && adopted { quiet + 1 } else { 0 };
        seen = canvas.pixels_generation;
        if quiet == 10 {
            break;
        }
    }
    assert_eq!(quiet, 10, "the canvas's render settles");
    let cached = |h: &Harness<'_, crate::test_window::Window>| {
        let cache_id = super::text_overlay::inverse_selection_texture_id(&h.state().app);
        h.ctx.data(|d| d.get_temp::<(egui::Id, egui::TextureHandle)>(cache_id)).map(|(k, _)| k)
    };
    let before = cached(&h).expect("the highlight is drawn");
    h.run_steps(2);
    assert_eq!(cached(&h), Some(before), "unchanged: the cached highlight is kept");
    h.state_mut().app.ui.overprint_preview = !h.state().app.ui.overprint_preview;
    h.run_steps(2);
    let after = cached(&h).expect("the highlight is drawn");
    assert_ne!(after, before, "a new display option: the highlight is drawn again");
}

/// The highlight's plain fill (painted at `h`'s last frame) and the rects it is clipped to.
fn plain_highlights(h: &Harness<'_, crate::test_window::Window>) -> Vec<Rect> {
    h.output()
        .shapes
        .iter()
        .filter(|c| matches!(&c.shape, egui::Shape::Path(p) if p.fill == super::marks::PLAIN_HIGHLIGHT))
        .map(|c| c.clip_rect)
        .collect()
}

/// A selected text frame that runs past the page's left edge, in a new document.
fn text_past_the_page_edge() -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({})).unwrap();
    let text = "Some text past the edge";
    app.run("frame.create", serde_json::json!({"rect": [-150, 72, 300, 200], "content": "text", "text": text, "caret": true})).unwrap();
    app.run("edit.selectAll", serde_json::json!({})).unwrap();
    app.run("type.char", serde_json::json!({"attrs": {"size": 28}})).unwrap();
    app
}

/// In Preview the plain highlight (here with Separations Preview on) shows only on the page, as
/// the inverted one does: not on the pasteboard where the selection runs past the trim.
#[test]
fn the_plain_text_highlight_is_clipped_to_the_shown_area() {
    let mut app = text_past_the_page_edge();
    app.ui.separations = Some(crate::separations::Separations::default());
    let mut h = crate::test_window::open(app, vec2(900.0, 600.0));
    h.run_steps(6);
    assert!(plain_highlights(&h).iter().any(|c| c.left() < page_left(&h) - 1.0), "Normal: on the pasteboard too");
    h.state_mut().app.ui.screen_mode = ScreenMode::Preview;
    h.run_steps(4);
    let clips = plain_highlights(&h);
    assert!(!clips.is_empty(), "the highlight is drawn");
    let left = page_left(&h);
    assert!(clips.iter().all(|c| c.left() >= left - 0.5), "only on the page: {clips:?}, page from {left}");
}

/// The page's left edge on screen.
fn page_left(h: &Harness<'_, crate::test_window::Window>) -> f32 {
    let app = &h.state().app;
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let canvas = app.session.layout().xf(designcraft_doc::SpreadRef::Doc(0));
    xf.to_screen(canvas * Point::new(0.0, 100.0)).x
}

/// In a turned view the canvas's pixels never match, so the highlight is not rendered on the UI
/// thread: neither when text is selected nor on each zoom step, which get the plain highlight.
#[test]
fn a_turned_view_draws_the_plain_highlight_while_zooming() {
    let mut h = crate::test_window::open(text_past_the_page_edge(), vec2(900.0, 600.0));
    let rendered = |h: &Harness<'_, crate::test_window::Window>| {
        let cache_id = super::text_overlay::inverse_selection_texture_id(&h.state().app);
        h.ctx.data(|d| d.get_temp::<(egui::Id, egui::TextureHandle)>(cache_id)).is_some()
    };
    h.state_mut().app.view_mut().unwrap().rotation = 1;
    // What the unturned view drew when the window opened goes; a turned view adds nothing.
    let cache_id = super::text_overlay::inverse_selection_texture_id(&h.state().app);
    h.ctx.data_mut(|d| d.remove::<(egui::Id, egui::TextureHandle)>(cache_id));
    h.run_steps(6);
    assert!(!rendered(&h), "selected in a turned view: nothing rendered");
    for zoom in [1.0, 1.5, 2.0] {
        h.state_mut().app.view_mut().unwrap().zoom *= zoom;
        h.run_steps(2);
        assert!(!plain_highlights(&h).is_empty(), "zoom ×{zoom}: the plain highlight");
        assert!(!rendered(&h), "zoom ×{zoom}: nothing rendered for it");
    }
}

#[test]
fn selection_center_dot_stays_fixed_when_rotating_an_uneven_shape() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id =
        app.session.execute("frame.create", &json!({"rect": [100, 100, 200, 200], "shape": "polygon", "sides": 3, "content": "unassigned"})).unwrap()
            ["id"]
            .as_u64()
            .unwrap();
    app.session.execute("transform.rotate", &json!({"angle": 45, "ids": [id]})).unwrap();
    app.session.execute("selection.set", &json!({"ids": [id]})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let xf = Xf { min: pos2(0.0, 0.0), origin: Point::new(0.0, 0.0), zoom: 1.0, rot: 0, pivot: pos2(0.0, 0.0) };
    let ctx = crate::test_window::context();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        draw_selection(&app, ui.painter(), &xf, &doc, &layout);
    });
    output.textures_delta.clear();
    let want = xf.to_screen(layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), Point::new(150.0, 150.0)));
    let aabb = xf.to_screen(layout.to_canvas(designcraft_doc::SpreadRef::Doc(0), doc.item(designcraft_doc::ItemId(id)).unwrap().bounds().center()));
    assert!((aabb - want).length() > 10.0, "rotated triangle AABB centre shifts");
    let dot = output
        .shapes
        .into_iter()
        .find_map(|s| match s.shape {
            egui::Shape::Rect(r) if (r.rect.width() - 3.5).abs() < 0.1 && (r.rect.height() - 3.5).abs() < 0.1 => Some(r.rect.center()),
            _ => None,
        })
        .expect("selection centre dot painted");
    assert!((dot - want).length() < 0.1, "centre dot at {dot:?}, want {want:?} (not AABB {aabb:?})");
}

/// Selecting an empty line's return on text set on a path draws a visible highlight along the path.
#[test]
fn path_text_empty_line_selection_draws_highlight() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 1})).unwrap();
    let id = app.run("line.create", json!({"a": [72, 100], "b": [300, 100]})).unwrap()["id"].as_u64().unwrap();
    app.run("type.onPath", json!({"id": id, "text": "\nSecond"})).unwrap();
    for unit in ["word", "line"] {
        app.run("text.selectAt", json!({"frame": id, "point": [80, 100], "unit": unit})).unwrap();
        let st = app.session.doc().unwrap();
        let ts = st.selection.text.unwrap();
        assert_eq!((ts.anchor, ts.focus), (0, 1), "unit={unit}");
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        let xf = Xf { min: pos2(0.0, 0.0), origin: Point::new(0.0, 0.0), zoom: 1.0, rot: 0, pivot: pos2(0.0, 0.0) };
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            draw_text_selection(&app, ui.painter(), &xf, &st.doc, &layout, ts, None);
        });
        output.textures_delta.clear();
        let tint = Color32::from_rgba_unmultiplied(80, 140, 255, 110);
        let painted = output.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Path(p) if p.fill == tint)).count();
        assert!(painted > 0, "empty line return on a path must draw a highlight (unit={unit})");
    }
}

/// A soft-wrapped line (`last_in_para == false`) must not draw a stray end-of-line highlight when
/// the selection starts at the following line (or overset text on a path).
#[test]
fn soft_wrapped_line_gets_no_stray_highlight_when_next_line_is_selected() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 1})).unwrap();
    app.ui.separations = Some(crate::separations::Separations::default());
    let xf = Xf { min: pos2(0.0, 0.0), origin: Point::new(0.0, 0.0), zoom: 1.0, rot: 0, pivot: pos2(0.0, 0.0) };

    // Normal text frame: narrow enough to soft-wrap "Hello world" across two lines.
    let r = app.run("frame.create", json!({"rect": [72, 72, 120, 200], "content": "text", "text": "Hello world"})).unwrap();
    let sid = designcraft_doc::StoryId(r["story"].as_u64().unwrap());
    let (split, end) = {
        let st = app.session.doc().unwrap();
        let cs = app.session.cache.get(&st.doc, sid, None);
        let lines = &cs.frames[0].lines;
        assert_eq!(lines.len(), 2, "must soft-wrap into two lines: {lines:?}");
        assert!(!lines[0].last_in_para);
        assert_eq!(lines[0].range.end, lines[1].range.start);
        (lines[1].range.start, lines[1].range.end)
    };
    app.run("text.select", json!({"story": sid.0, "anchor": split, "focus": end})).unwrap();
    let st = app.session.doc().unwrap();
    let ts = st.selection.text.unwrap();
    let layout = CanvasLayout::new(&st.doc, st.editing_parents);
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        draw_text_selection(&app, ui.painter(), &xf, &st.doc, &layout, ts, None);
    });
    output.textures_delta.clear();
    let plain: Vec<_> =
        output.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Path(p) if p.fill == super::marks::PLAIN_HIGHLIGHT)).collect();
    assert_eq!(plain.len(), 1, "only the selected second line must be highlighted, not the soft-wrapped line above it");

    // Path text: short enough that "world" oversets (`last_in_para == false`); selecting only the
    // overset tail must paint nothing on the visible line.
    let pid = app.run("line.create", json!({"a": [72, 260], "b": [110, 260]})).unwrap()["id"].as_u64().unwrap();
    let pr = app.run("type.onPath", json!({"id": pid, "text": "Hello world"})).unwrap();
    let psid = designcraft_doc::StoryId(pr["story"].as_u64().unwrap());
    let pend = {
        let st = app.session.doc().unwrap();
        let cs = app.session.cache.get(&st.doc, psid, None);
        let lines = &cs.frames[0].lines;
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].last_in_para);
        lines[0].range.end
    };
    app.run("text.select", json!({"story": psid.0, "anchor": pend, "focus": "Hello world".len()})).unwrap();
    let st = app.session.doc().unwrap();
    let ts = st.selection.text.unwrap();
    let layout = CanvasLayout::new(&st.doc, st.editing_parents);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        draw_text_selection(&app, ui.painter(), &xf, &st.doc, &layout, ts, None);
    });
    output.textures_delta.clear();
    let tint = Color32::from_rgba_unmultiplied(80, 140, 255, 110);
    let painted = output.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Path(p) if p.fill == tint)).count();
    assert_eq!(painted, 0, "overset selection past a non-final path line must paint no highlight on that line");
}

/// Short drags past the 3 px tool threshold (but below egui's 6 px `max_click_dist`) and fast
/// drags whose motion and release arrive in the same frame succeed on the first attempt for
/// handle resizes and frame creation, without turning a quick follow-up drag into a double click (#3319).
#[test]
fn short_and_fast_frame_resizes_and_draws_succeed_on_first_attempt() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = designcraft_doc::ItemId(
        app.run("frame.create", json!({"rect": [100, 100, 300, 200], "content": "text", "text": "Short"})).unwrap()["id"].as_u64().unwrap(),
    );
    app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    app.session.set_tool("selection");
    let mut h = crate::test_window::builder().with_size(vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut DesignApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);

    let screen_of = |h: &Harness<'_, DesignApp>, x: f64, y: f64| {
        let app = h.state();
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        xf.to_screen(layout.slots[0].xf * Point::new(x, y))
    };
    let right_edge = |h: &Harness<'_, DesignApp>| h.state().session.doc().unwrap().doc.item(id).unwrap().bounds().x1;

    // 1) Short handle drag: 4.5 px inward (< egui's 6 px max_click_dist, >= 3 px tool threshold).
    let handle = screen_of(&h, 300.0, 150.0);
    let short_to = handle - vec2(4.5, 0.0);
    assert!((short_to - handle).length() < h.ctx.options(|o| o.input_options.max_click_dist));
    h.hover_at(handle);
    h.step();
    h.event(egui::Event::PointerButton { pos: handle, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.step();
    h.event(egui::Event::PointerMoved(short_to));
    h.step();
    h.event(egui::Event::PointerButton { pos: short_to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.step();
    let after_short = right_edge(&h);
    assert!(after_short < 300.0, "short handle resize must take effect on first attempt: right={after_short}");

    // 2) Immediately dragging the relocated handle again (within double-click delay) must start
    //    a resize rather than firing a double-click `object.fit`, and same-frame move+release
    //    must not drop the drag.
    let journal_before = h.state().session.journal.len();
    let handle2 = screen_of(&h, after_short, 150.0);
    let fast_to = handle2 - vec2(40.0, 0.0);
    h.hover_at(handle2);
    h.step();
    h.event(egui::Event::PointerButton { pos: handle2, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.step();
    h.event(egui::Event::PointerMoved(fast_to));
    h.event(egui::Event::PointerButton { pos: fast_to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    let after_fast = right_edge(&h);
    assert!(
        !h.state().session.journal[journal_before..].iter().any(|(cmd, _)| cmd == "object.fit"),
        "follow-up drag after a short resize must not trigger double-click fit"
    );
    assert!(after_fast < after_short - 10.0, "same-frame move+release resize must not be dropped: {after_fast} vs {after_short}");

    // 3) Short FrameTool drag (< max_click_dist, >= 3 px) creates a frame instead of opening the dialog.
    let before_count = h.state().session.doc().unwrap().doc.spreads[0].items.len();
    h.state_mut().session.set_tool("rectangleFrame");
    h.step();
    let draw_from = screen_of(&h, 400.0, 300.0);
    let draw_to = draw_from + vec2(4.0, 4.0);
    assert!((draw_to - draw_from).length() < h.ctx.options(|o| o.input_options.max_click_dist));
    h.hover_at(draw_from);
    h.step();
    h.event(egui::Event::PointerButton { pos: draw_from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.step();
    h.event(egui::Event::PointerMoved(draw_to));
    h.step();
    h.event(egui::Event::PointerButton { pos: draw_to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().session.doc().unwrap().doc.spreads[0].items.len(), before_count + 1, "short frame draw creates a frame on first attempt");
    assert!(h.state().ui.dialog.is_none(), "short frame draw must not open the click size dialog");
}

/// Pointer movement arriving after a primary release in the same pass must not turn a click into
/// a drag or extend a drag past the release position.
#[test]
fn post_release_movement_in_same_pass_does_not_drag_past_release() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = designcraft_doc::ItemId(app.run("frame.create", json!({"rect": [100, 100, 300, 200]})).unwrap()["id"].as_u64().unwrap());
    app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    app.session.set_tool("selection");
    let mut h = crate::test_window::open(app, vec2(1400.0, 900.0));
    h.run_steps(4);

    let screen_of = |h: &Harness<'_, crate::test_window::Window>, x: f64, y: f64| {
        let app = &h.state().app;
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        xf.to_screen(layout.slots[0].xf * Point::new(x, y))
    };
    let spread_x = |h: &Harness<'_, crate::test_window::Window>, p: Pos2| {
        let app = &h.state().app;
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        layout.slots[0].to_spread(xf.to_canvas(p)).x
    };
    let right_edge = |h: &Harness<'_, crate::test_window::Window>| h.state().app.session.doc().unwrap().doc.item(id).unwrap().bounds().x1;

    // 1) Release at the press point followed by movement in the same pass must not resize.
    let handle = screen_of(&h, 300.0, 150.0);
    h.hover_at(handle);
    h.step();
    h.event(egui::Event::PointerButton { pos: handle, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.step();
    h.event(egui::Event::PointerButton { pos: handle, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.event(egui::Event::PointerMoved(handle - vec2(80.0, 0.0)));
    h.run_steps(2);
    assert!((right_edge(&h) - 300.0).abs() < 1e-6, "post-release motion must not resize: {}", right_edge(&h));

    // 2) Pre-release drag to `mid`, release at `mid`, then post-release move to `far`:
    //    the frame stops at `mid`, not `far`.
    let mid = handle - vec2(20.0, 0.0);
    let far = handle - vec2(120.0, 0.0);
    let expected_mid_x = spread_x(&h, mid);
    let far_x = spread_x(&h, far);
    h.hover_at(handle);
    h.step();
    h.event(egui::Event::PointerButton { pos: handle, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.step();
    h.event(egui::Event::PointerMoved(mid));
    h.event(egui::Event::PointerButton { pos: mid, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.event(egui::Event::PointerMoved(far));
    h.run_steps(2);
    let after = right_edge(&h);
    assert!(after < 300.0 - 5.0, "pre-release motion must still resize: {after}");
    assert!(
        (after - expected_mid_x).abs() < (after - far_x).abs(),
        "resize must stop near release point {expected_mid_x}, not post-release {far_x}: got {after}"
    );
}

/// Selection handles (Selection bounding-box handles, Direct Selection anchors, and handles
/// extending past a frame edge) take priority over overlapping ruler and column guides (#3319, #2471).
#[test]
fn selected_frame_handle_wins_over_overlapping_ruler_and_column_guides() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    app.run("layout.marginsAndColumns", json!({"parent": "A", "columns": 2, "gutter": 12})).unwrap();
    app.run("guide.add", json!({"orientation": "vertical", "position": 100})).unwrap();
    let col_left = app.session.doc().unwrap().doc.spreads[0].pages[0].column_rects()[0].x1;
    // Frame spans from the vertical ruler guide (100) to the interior column gutter's left edge.
    let id = designcraft_doc::ItemId(app.run("frame.create", json!({"rect": [100, 100, col_left, 200]})).unwrap()["id"].as_u64().unwrap());
    app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    app.session.set_tool("selection");
    let mut h = crate::test_window::open(app, vec2(1400.0, 900.0));
    h.run_steps(4);

    let screen_of = |h: &Harness<'_, crate::test_window::Window>, x: f64, y: f64| {
        let app = &h.state().app;
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        xf.to_screen(layout.slots[0].xf * Point::new(x, y))
    };
    let drag = |h: &mut Harness<'_, crate::test_window::Window>, a: Pos2, b: Pos2| {
        h.hover_at(a);
        h.step();
        h.event(egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
        h.step();
        for k in 1..=4 {
            h.hover_at(a + (b - a) * (k as f32 / 4.0));
            h.step();
        }
        h.event(egui::Event::PointerButton { pos: b, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(2);
    };

    // 1) Left-middle handle on the vertical ruler guide resizes the frame; the guide stays put.
    let left_handle = screen_of(&h, 100.0, 150.0);
    drag(&mut h, left_handle, left_handle + vec2(40.0, 0.0));
    let left = h.state().app.session.doc().unwrap().doc.item(id).unwrap().bounds().x0;
    let guide_x = h.state().app.session.doc().unwrap().doc.spreads[0].pages[0].guides[0].position;
    assert!(left > 110.0, "handle resized the frame: left={left}");
    assert_eq!(guide_x, 100.0, "ruler guide was not moved");
    assert!(h.state().app.session.doc().unwrap().selection.guides.is_empty());

    // 2) Dragging the same ruler guide away from any handle still moves the guide.
    let guide_free = screen_of(&h, 100.0, 400.0);
    drag(&mut h, guide_free, guide_free + vec2(30.0, 0.0));
    let moved_guide = h.state().app.session.doc().unwrap().doc.spreads[0].pages[0].guides[0].position;
    assert!(moved_guide > 110.0, "dragging guide away from handles still works: {moved_guide}");

    // 3) Outer edge of the right-middle handle over an unlocked column guide resizes the frame
    //    instead of dragging the column gutter (outside 4 px item hit, inside 6.5 px handle hit).
    h.state_mut().app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    h.state_mut().app.run("view.lockColumnGuides", json!({"on": false})).unwrap();
    h.run_steps(2);
    let right_outer = screen_of(&h, col_left, 150.0) + vec2(4.5, 0.0);
    drag(&mut h, right_outer, right_outer - vec2(40.0, 0.0));
    let right = h.state().app.session.doc().unwrap().doc.item(id).unwrap().bounds().x1;
    let gutter_left = h.state().app.session.doc().unwrap().doc.spreads[0].pages[0].column_rects()[0].x1;
    assert!(right < col_left - 10.0, "handle over column guide resized the frame: right={right} vs {col_left}");
    assert!((gutter_left - col_left).abs() < 1e-6, "column guide did not move: {gutter_left} vs {col_left}");

    // 4) Direct Selection anchor over a ruler guide moves the anchor instead of the guide.
    let anchor_x = h.state().app.session.doc().unwrap().doc.item(id).unwrap().bounds().x0;
    h.state_mut().app.run("guide.add", json!({"orientation": "vertical", "position": anchor_x})).unwrap();
    h.state_mut().app.run("selection.set", json!({"ids": [id.0]})).unwrap();
    h.state_mut().app.session.set_tool("directSelection");
    h.run_steps(2);
    let anchor_pos = screen_of(&h, anchor_x, 100.0);
    drag(&mut h, anchor_pos, anchor_pos + vec2(25.0, 0.0));
    let guide2 = h.state().app.session.doc().unwrap().doc.spreads[0].pages[0].guides[1].position;
    assert!((guide2 - anchor_x).abs() < 1e-6, "guide under direct-selection anchor did not move");
    let tl_x = h.state().app.session.doc().unwrap().doc.item(id).unwrap().path.subpaths[0].anchors[0].p.x;
    assert!(tl_x > anchor_x + 5.0, "direct-selection anchor moved over the guide: {tl_x} vs {anchor_x}");
}

fn wrap_outline_paths(app: &mut DesignApp, window: Rect) -> Vec<Vec<Pos2>> {
    let col = {
        let doc = &app.session.active().unwrap().doc;
        doc.spreads.first().and_then(|sp| sp.items.first()).map_or(Color32::from_rgb(79, 153, 255), |it| frames::layer_color(doc, it.as_ref()))
    };
    wrap_outline_paths_for_color(app, window, col)
}

fn wrap_outline_paths_for_color(app: &mut DesignApp, window: Rect, col: Color32) -> Vec<Vec<Pos2>> {
    let ctx = crate::test_window::context();
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let raw = egui::RawInput { screen_rect: Some(window), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| show(app, ui));
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let want = egui::epaint::ColorMode::Solid(col.gamma_multiply(0.65));
    shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            egui::Shape::Path(p) if p.stroke.color == want && p.points.len() >= 2 => Some(p.points),
            _ => None,
        })
        .collect()
}

#[test]
fn text_wrap_bounding_box_paints_asymmetric_offset_outline_and_clears_on_none() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [120, 120, 220, 220]})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textWrap", json!({"ids": [id], "mode": "boundingBox", "offset": [10, 15, 20, 25]})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    let paths = wrap_outline_paths(&mut app, window);
    assert_eq!(paths.len(), 1, "one wrap outline path: {paths:?}");
    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let (a, _) = item_canvas_xf(&doc, &layout, designcraft_doc::ItemId(id)).unwrap();
    let item_screen = xf.rect(a.transform_rect_bbox(out_frame(&doc, id).bounds()));
    let wrap_screen = Rect::from_points(&paths[0]);
    let z = xf.zoom as f32;
    assert!((item_screen.min.y - wrap_screen.min.y - 10.0 * z).abs() < 0.75);
    assert!((item_screen.min.x - wrap_screen.min.x - 15.0 * z).abs() < 0.75);
    assert!((wrap_screen.max.y - item_screen.max.y - 20.0 * z).abs() < 0.75);
    assert!((wrap_screen.max.x - item_screen.max.x - 25.0 * z).abs() < 0.75);

    app.run("object.textWrap", json!({"ids": [id], "mode": "none"})).unwrap();
    assert!(wrap_outline_paths(&mut app, window).is_empty(), "WrapMode::None removes wrap outline");
}

#[test]
fn text_wrap_contour_around_concave_shape_preserves_concavity() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let pts: Vec<Value> = [[100, 100], [260, 100], [260, 160], [160, 160], [160, 260], [100, 260]].iter().map(|p| json!({"p": p})).collect();
    let id = app.run("path.create", json!({"anchors": pts, "closed": true})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textWrap", json!({"ids": [id], "mode": "contour", "offset": 12})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    let paths = wrap_outline_paths(&mut app, window);
    assert_eq!(paths.len(), 1);
    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let (a, _) = item_canvas_xf(&doc, &layout, designcraft_doc::ItemId(id)).unwrap();
    let item_screen = xf.rect(a.transform_rect_bbox(out_frame(&doc, id).bounds()));
    let wrap_screen = Rect::from_points(&paths[0]);
    let z = xf.zoom as f32;
    assert!((item_screen.min.x - wrap_screen.min.x - 12.0 * z).abs() < 0.75);
    assert!((wrap_screen.max.x - item_screen.max.x - 12.0 * z).abs() < 0.75);

    // Point (230, 230) in spread space sits inside the concave notch outside the 12pt offset.
    let notch = xf.to_screen(layout.slots[0].xf * Point::new(230.0, 230.0));
    let mut winding = 0i32;
    for w in paths[0].windows(2) {
        let [p0, p1] = w else { continue };
        if (p0.y <= notch.y && notch.y < p1.y) || (p1.y <= notch.y && notch.y < p0.y) {
            let x = p0.x + (notch.y - p0.y) / (p1.y - p0.y) * (p1.x - p0.x);
            if x > notch.x {
                winding += if p1.y > p0.y { 1 } else { -1 };
            }
        }
    }
    assert_eq!(winding, 0, "concave notch must stay outside painted wrap outline");
}

#[test]
fn text_wrap_outline_respects_preview_and_frame_edges_visibility() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [120, 120, 220, 220]})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textWrap", json!({"ids": [id], "mode": "boundingBox", "offset": 10})).unwrap();
    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));

    // Frame Edges off hides unselected wrap outlines, but shows selected item's wrap outline.
    app.ui.frame_edges = false;
    app.run("edit.deselectAll", json!({})).unwrap();
    assert!(wrap_outline_paths(&mut app, window).is_empty(), "unselected hidden when Frame Edges off");
    app.run("selection.set", json!({"ids": [id]})).unwrap();
    assert_eq!(wrap_outline_paths(&mut app, window).len(), 1, "selected still shows when Frame Edges off");

    // Preview mode hides wrap outlines even when selected and Frame Edges on.
    app.ui.frame_edges = true;
    app.ui.screen_mode = ScreenMode::Preview;
    assert!(wrap_outline_paths(&mut app, window).is_empty(), "Preview hides wrap outline even when selected");
}

#[test]
fn offscreen_item_whose_wrap_offset_reaches_into_view_still_paints_outline() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [-160, 100, -60, 200]})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textWrap", json!({"ids": [id], "mode": "boundingBox", "offset": [0, 0, 0, 120]})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let window = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0));
    let spread_origin = CanvasLayout::new(&app.session.doc().unwrap().doc, false).slots[0].to_canvas(Point::new(0.0, 0.0));
    *app.view_mut().unwrap() = crate::state::View { zoom: 1.0, origin: spread_origin, fitted: true, rotation: 0 };
    let paths = wrap_outline_paths(&mut app, window);
    assert_eq!(paths.len(), 1, "wrap offset extending into viewport from offscreen item must paint");
    let wrap_screen = Rect::from_points(&paths[0]);
    assert!(wrap_screen.max.x > 40.0, "right edge of wrap reaches into viewport: {wrap_screen:?}");
}

#[test]
fn text_wrap_outline_covers_groups_graphics_anchored_and_skips_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("photo.png");
    std::fs::write(&png, designcraft_render::Rendered { width: 100, height: 100, pixels: vec![90; 100 * 100 * 4] }.to_png()).unwrap();
    let window = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0));

    // 1) Group with wrap.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let a = app.run("frame.create", json!({"rect": [100, 100, 180, 180]})).unwrap()["id"].as_u64().unwrap();
    let b = app.run("frame.create", json!({"rect": [180, 100, 260, 180]})).unwrap()["id"].as_u64().unwrap();
    let g = app.run("object.group", json!({"ids": [a, b]})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textWrap", json!({"ids": [g], "mode": "boundingBox", "offset": 8})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    let col = frames::layer_color(&app.session.doc().unwrap().doc, out_frame(&app.session.doc().unwrap().doc, g));
    assert_eq!(wrap_outline_paths_for_color(&mut app, window, col).len(), 1, "group wrap outline");

    // 2) Placed graphic with g.wrap.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let gf = app.run("frame.create", json!({"rect": [100, 100, 220, 220]})).unwrap()["id"].as_u64().unwrap();
    app.run("file.place", json!({"path": png.to_string_lossy(), "frame": gf})).unwrap();
    app.run("object.textWrap", json!({"ids": [gf], "content": true, "mode": "boundingBox", "offset": 10})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    let col = frames::layer_color(&app.session.doc().unwrap().doc, out_frame(&app.session.doc().unwrap().doc, gf));
    assert_eq!(wrap_outline_paths_for_color(&mut app, window, col).len(), 1, "graphic wrap outline");

    // 3) Hidden item and hidden layer draw no wrap outline.
    app.run("object.hide", json!({"ids": [gf]})).unwrap();
    assert!(wrap_outline_paths_for_color(&mut app, window, col).is_empty(), "hidden item hides wrap outline");
    app.run("object.showAll", json!({})).unwrap();
    let lid = app.session.doc().unwrap().doc.default_layer();
    app.run("layer.set", json!({"id": lid.0, "visible": false})).unwrap();
    assert!(wrap_outline_paths_for_color(&mut app, window, col).is_empty(), "hidden layer hides wrap outline");

    // 4) Wrapping anchored object draws its wrap outline.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let tf =
        app.run("frame.create", json!({"rect": [100, 100, 400, 400], "content": "text", "text": "Hello world"})).unwrap()["id"].as_u64().unwrap();
    let box_id = app.run("frame.create", json!({"rect": [0, 0, 50, 50]})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textWrap", json!({"ids": [box_id], "mode": "boundingBox", "offset": 6})).unwrap();
    let sid = out_frame(&app.session.doc().unwrap().doc, tf).text_frame().unwrap().story;
    app.run("anchored.insert", json!({"ids": [box_id], "story": sid.0, "pos": 5})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    let col = frames::layer_color(&app.session.doc().unwrap().doc, out_frame(&app.session.doc().unwrap().doc, tf));
    assert_eq!(wrap_outline_paths_for_color(&mut app, window, col).len(), 1, "anchored object wrap outline");
    app.ui.frame_edges = false;
    assert!(wrap_outline_paths_for_color(&mut app, window, col).is_empty(), "unselected anchored hidden when Frame Edges off");
    app.run("anchored.select", json!({"story": sid.0, "index": 0})).unwrap();
    assert_eq!(wrap_outline_paths_for_color(&mut app, window, col).len(), 1, "selected anchored shows when Frame Edges off");
}

#[test]
fn text_wrap_outline_skips_footnote_and_table_objects_and_hidden_enclosing_group() {
    use designcraft_doc::{AnchoredObject, Item, Shape, WrapMode};
    let window = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0));

    // 1) Wrapping object inside a footnote draws no wrap outline (compose never wraps around footnote objects).
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let tf = app.run("frame.create", json!({"rect": [100, 100, 420, 400], "content": "text", "text": "Body text"})).unwrap()["id"].as_u64().unwrap();
    let sid = out_frame(&app.session.doc().unwrap().doc, tf).text_frame().unwrap().story;
    app.run("text.select", json!({"story": sid.0, "anchor": 4, "focus": 4})).unwrap();
    app.run("footnote.insert", json!({"text": "Note text"})).unwrap();
    {
        let st = app.session.doc_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let lid = doc.default_layer();
        let mut obj_item = Item::new(
            designcraft_doc::ItemId(doc.alloc()),
            lid,
            Shape::Rectangle,
            designcraft_geom::shapes::rectangle(DRect::new(0.0, 0.0, 40.0, 30.0)),
        );
        obj_item.wrap.mode = WrapMode::BoundingBox;
        obj_item.wrap.offsets = [5.0; 4];
        let obj = AnchoredObject::new(obj_item, Default::default());
        let note = std::sync::Arc::make_mut(&mut doc.story_mut(sid).unwrap().notes[0]);
        note.text.insert_object(4, obj);
        st.revision += 1;
    }
    app.run("edit.deselectAll", json!({})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let col = frames::layer_color(&doc, out_frame(&doc, tf));
    assert!(wrap_outline_paths_for_color(&mut app, window, col).is_empty(), "footnote anchored object must not draw wrap outline");

    // 2) Wrapping object inside a table cell draws no wrap outline (compose never wraps around cell objects).
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let tf = app.run("frame.create", json!({"rect": [100, 100, 420, 320], "content": "text", "text": "Header"})).unwrap()["id"].as_u64().unwrap();
    let sid = out_frame(&app.session.doc().unwrap().doc, tf).text_frame().unwrap().story;
    app.run("text.select", json!({"story": sid.0, "anchor": 6, "focus": 6})).unwrap();
    let tid = app.run("table.insert", json!({"rows": 1, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    {
        let st = app.session.doc_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let lid = doc.default_layer();
        let mut obj_item = Item::new(
            designcraft_doc::ItemId(doc.alloc()),
            lid,
            Shape::Rectangle,
            designcraft_geom::shapes::rectangle(DRect::new(0.0, 0.0, 30.0, 20.0)),
        );
        obj_item.wrap.mode = WrapMode::BoundingBox;
        obj_item.wrap.offsets = [5.0; 4];
        let obj = AnchoredObject::new(obj_item, Default::default());
        let table = std::sync::Arc::make_mut(doc.story_mut(sid).unwrap().tables.get_mut(&tid).unwrap());
        table.cell_mut(0, 0).unwrap().text.insert_object(0, obj);
        st.revision += 1;
    }
    app.run("edit.deselectAll", json!({})).unwrap();
    let col = frames::layer_color(&app.session.doc().unwrap().doc, out_frame(&app.session.doc().unwrap().doc, tf));
    assert!(wrap_outline_paths_for_color(&mut app, window, col).is_empty(), "table cell object must not draw wrap outline");

    // 3) Top-level anchored wrapping object inside a text frame hides when its enclosing group is hidden.
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let tf =
        app.run("frame.create", json!({"rect": [100, 100, 400, 300], "content": "text", "text": "Hello world"})).unwrap()["id"].as_u64().unwrap();
    let box_id = app.run("frame.create", json!({"rect": [0, 0, 50, 50]})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textWrap", json!({"ids": [box_id], "mode": "boundingBox", "offset": 6})).unwrap();
    let sid = out_frame(&app.session.doc().unwrap().doc, tf).text_frame().unwrap().story;
    app.run("anchored.insert", json!({"ids": [box_id], "story": sid.0, "pos": 5})).unwrap();
    let other = app.run("frame.create", json!({"rect": [420, 100, 500, 200]})).unwrap()["id"].as_u64().unwrap();
    let gid = app.run("object.group", json!({"ids": [tf, other]})).unwrap()["id"].as_u64().unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    let col = frames::layer_color(&app.session.doc().unwrap().doc, out_frame(&app.session.doc().unwrap().doc, tf));
    assert_eq!(wrap_outline_paths_for_color(&mut app, window, col).len(), 1, "visible grouped frame shows anchored wrap");
    app.run("object.hide", json!({"ids": [gid]})).unwrap();
    assert!(!out_frame(&app.session.doc().unwrap().doc, tf).hidden, "child frame keeps its own hidden=false");
    assert!(wrap_outline_paths_for_color(&mut app, window, col).is_empty(), "hiding enclosing group hides anchored wrap");
}

#[test]
fn text_wrap_cache_hits_across_frames_and_selection_changes_and_invalidates_on_edit() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let id = app.run("frame.create", json!({"rect": [120, 120, 220, 220]})).unwrap()["id"].as_u64().unwrap();
    app.run("object.textWrap", json!({"ids": [id], "mode": "boundingBox", "offset": 10})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    let ctx = crate::test_window::context();
    let spread = designcraft_doc::SpreadRef::Doc(0);
    let step = |app: &mut DesignApp| {
        let raw = egui::RawInput { screen_rect: Some(window), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| show(app, ui));
        out.textures_delta.clear();
    };

    step(&mut app);
    let ptr1 = frames::wrap_cache_spread_ptr(&ctx, app.pane, spread).expect("cache populated on frame 1");
    step(&mut app);
    let ptr2 = frames::wrap_cache_spread_ptr(&ctx, app.pane, spread).expect("cache retained on frame 2");
    assert_eq!(ptr2, ptr1, "WrapCache must hit across consecutive frames with deterministic Id::unique");

    app.run("selection.set", json!({"ids": [id]})).unwrap();
    step(&mut app);
    let ptr3 = frames::wrap_cache_spread_ptr(&ctx, app.pane, spread).expect("cache retained on selection.set");
    assert_eq!(ptr3, ptr1, "selection.set must not rebuild WrapCache");

    app.run("edit.deselectAll", json!({})).unwrap();
    step(&mut app);
    let ptr4 = frames::wrap_cache_spread_ptr(&ctx, app.pane, spread).expect("cache retained on deselectAll");
    assert_eq!(ptr4, ptr1, "edit.deselectAll must not rebuild WrapCache");

    app.run("object.textWrap", json!({"ids": [id], "mode": "boundingBox", "offset": 24})).unwrap();
    step(&mut app);
    let ptr5 = frames::wrap_cache_spread_ptr(&ctx, app.pane, spread).expect("cache rebuilt after document edit");
    assert_ne!(ptr5, ptr1, "editing document wrap offset must invalidate WrapCache");
}

#[test]
fn type_tool_table_edge_hover_and_click_selects_tracks_with_arrow_cursor() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let fid =
        designcraft_doc::ItemId(app.run("frame.create", json!({"rect": [72, 72, 432, 400], "content": "text"})).unwrap()["id"].as_u64().unwrap());
    app.run("table.insert", json!({"rows": 3, "cols": 3})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();
    app.session.set_tool("type");

    let mut h = crate::test_window::open(app, vec2(1400.0, 900.0));
    h.run_steps(4);

    let (col_pos, row_pos, corner_pos) = {
        let app = &h.state().app;
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        let loc = st.doc.find(fid).unwrap();
        let it = st.doc.item_at(&loc).unwrap();
        let sid = it.text_frame().unwrap().story;
        let cs = app.session.cache.get(&st.doc, sid, None);
        let frag = &cs.frames[0].tables[0];
        let to_canvas = layout.xf(loc.spread) * st.doc.parent_xf(&loc) * st.doc.text_xf(it);
        let col1 = frag.cell(0, 1).unwrap().rect.center().x;
        let row2 = frag.cell(2, 0).unwrap().rect.center().y;
        (
            xf.to_screen(to_canvas * Point::new(col1, frag.rect.y0 - 2.0)),
            xf.to_screen(to_canvas * Point::new(frag.rect.x0 - 2.0, row2)),
            xf.to_screen(to_canvas * Point::new(frag.rect.x0 - 2.5, frag.rect.y0 - 2.5)),
        )
    };

    let click_at = |h: &mut Harness<'_, crate::test_window::Window>, p: Pos2| {
        h.hover_at(p);
        h.run_steps(2);
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
        h.step();
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(2);
    };

    // Hovering and clicking top edge of column 1 shows downward arrow and selects column 1.
    h.hover_at(col_pos);
    h.run_steps(2);
    let ppp = h.ctx.pixels_per_point();
    let expected_col_cursor = h.state_mut().app.cursors.get(Cursor::TableSelectS, ppp);
    match crate::cursors::mode() {
        crate::cursors::Mode::Os => {
            let out = &h.output().platform_output;
            assert_eq!(out.cursor_icon, egui::CursorIcon::ResizeSouth);
            assert_eq!(out.cursor_image, expected_col_cursor);
        }
        crate::cursors::Mode::Painted => assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::None),
        crate::cursors::Mode::System => assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeSouth),
    }
    click_at(&mut h, col_pos);
    assert_eq!(h.state().app.session.doc().unwrap().selection.cells.unwrap().range, designcraft_doc::CellRange::new(0, 1, 2, 1));

    // Hovering and clicking left edge of row 2 shows rightward arrow and selects row 2.
    h.hover_at(row_pos);
    h.run_steps(2);
    let expected_row_cursor = h.state_mut().app.cursors.get(Cursor::TableSelectE, ppp);
    if crate::cursors::mode() == crate::cursors::Mode::Os {
        let out = &h.output().platform_output;
        assert_eq!(out.cursor_icon, egui::CursorIcon::ResizeEast);
        assert_eq!(out.cursor_image, expected_row_cursor);
    }
    click_at(&mut h, row_pos);
    assert_eq!(h.state().app.session.doc().unwrap().selection.cells.unwrap().range, designcraft_doc::CellRange::new(2, 0, 2, 2));

    // Clicking top-left corner selects the whole table.
    click_at(&mut h, corner_pos);
    assert_eq!(h.state().app.session.doc().unwrap().selection.cells.unwrap().range, designcraft_doc::CellRange::new(0, 0, 2, 2));
}

fn table_gridline_segments(app: &mut DesignApp, window: Rect, col: Color32) -> Vec<[Pos2; 2]> {
    let ctx = crate::test_window::context();
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let raw = egui::RawInput { screen_rect: Some(window), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| show(app, ui));
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let want = col.gamma_multiply(0.4);
    shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            egui::Shape::LineSegment { points, stroke } if stroke.color == want => Some(points),
            _ => None,
        })
        .collect()
}

#[test]
fn borderless_table_shows_nonprinting_gridlines_with_frame_edges_only() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let fid = app.run("frame.create", json!({"rect": [100, 100, 420, 320], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 3})).unwrap()["table"].as_u64().unwrap();

    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    let doc = app.session.doc().unwrap().doc.clone();
    let it = out_frame(&doc, fid);
    let col = frames::layer_color(&doc, it);

    // Default bordered table has no non-printing gridlines.
    app.run("edit.deselectAll", json!({})).unwrap();
    assert!(frames::table_gridlines(&doc, &app.session.cache, it).is_empty());
    assert!(table_gridline_segments(&mut app, window, col).is_empty());

    // Remove all borders on all cells.
    app.run("table.select", json!({"table": tid, "frame": fid, "what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"weight": 0}})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let doc = app.session.doc().unwrap().doc.clone();
    let it = out_frame(&doc, fid);
    let sid = it.text_frame().unwrap().story;
    let cs = app.session.cache.get(&doc, sid, None);
    let frag = &cs.frames[0].tables[0];
    assert!(frag.strokes.is_empty(), "all table strokes disabled");

    // 2x3 borderless table -> 3 horizontal + 4 vertical coalesced segments inside the frame.
    let gridlines = frames::table_gridlines(&doc, &app.session.cache, it);
    assert_eq!(gridlines.len(), 7, "expected 7 coalesced gridlines: {gridlines:?}");
    let segs = table_gridline_segments(&mut app, window, col);
    assert_eq!(segs.len(), 7, "expected 7 painted gridline segments in Normal mode with Frame Edges on: {segs:?}");
    let layout = CanvasLayout::new(&doc, false);
    let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
    let (a, _) = item_canvas_xf(&doc, &layout, it.id).unwrap();
    let frame_screen = xf.rect(a.transform_rect_bbox(it.bounds())).expand(1.0);
    for [p0, p1] in &segs {
        assert!(frame_screen.contains(*p0) && frame_screen.contains(*p1), "gridline outside frame: {p0:?} -> {p1:?} in {frame_screen:?}");
    }

    // Frame Edges off hides table gridlines.
    app.ui.frame_edges = false;
    assert!(table_gridline_segments(&mut app, window, col).is_empty());

    // Screen modes other than Normal hide table gridlines even when Frame Edges is on.
    app.ui.frame_edges = true;
    for mode in [ScreenMode::Preview, ScreenMode::Bleed, ScreenMode::Slug, ScreenMode::Presentation] {
        app.ui.screen_mode = mode;
        assert!(table_gridline_segments(&mut app, window, col).is_empty(), "screen mode {mode:?} must hide gridlines");
    }
    app.ui.screen_mode = ScreenMode::Normal;
    assert_eq!(table_gridline_segments(&mut app, window, col).len(), 7);

    // Hidden frame and hidden layer hide gridlines.
    app.run("object.hide", json!({"ids": [fid]})).unwrap();
    assert!(table_gridline_segments(&mut app, window, col).is_empty(), "hidden item hides gridlines");
    app.run("edit.undo", json!({})).unwrap();
    let layer_id = it.layer.0;
    app.run("layer.set", json!({"id": layer_id, "visible": false})).unwrap();
    assert!(table_gridline_segments(&mut app, window, col).is_empty(), "hidden layer hides gridlines");
    app.run("layer.set", json!({"id": layer_id, "visible": true})).unwrap();

    // Non-printing proof: raster render (both printing and screen texture) paints pure paper, and PDF export succeeds with no strokes.
    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let placed: Vec<_> = layout.slots.iter().map(|s| designcraft_render::Placed { spread: s.spread, xf: s.xf }).collect();
    let table_canvas = (a * doc.text_xf(it)).transform_rect_bbox(frag.rect);
    let view = Affine::scale(2.0) * Affine::translate((-table_canvas.x0 + 4.0, -table_canvas.y0 + 4.0));
    let size = (((table_canvas.width() + 8.0) * 2.0).ceil() as u32, ((table_canvas.height() + 8.0) * 2.0).ceil() as u32);
    for opts in [
        designcraft_render::RenderOptions { printing_only: true, background: Some([255, 255, 255, 255]), ..Default::default() },
        designcraft_render::RenderOptions { background: Some([255, 255, 255, 255]), ..screen_options(&app, &layout, false, 1.0) },
    ] {
        let img = designcraft_render::Renderer::new().render(&doc, &app.session.cache, &placed, size, view, &opts);
        assert!(
            img.pixels.as_chunks::<4>().0.iter().all(|&px| px == [255, 255, 255, 255]),
            "borderless table gridlines must not render into raster output"
        );
    }
    let pdf = app.run("file.exportPdf", json!({})).unwrap();
    assert!(pdf["base64"].as_str().is_some_and(|b| !b.is_empty()));
}

#[test]
fn nested_borderless_table_inside_bordered_cell_shows_offset_gridlines() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let fid = app.run("frame.create", json!({"rect": [100, 100, 460, 360], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    app.run("table.insert", json!({"rows": 1, "cols": 1})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let tid_inner = {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let inner_id = doc.alloc();
        let mut inner = designcraft_doc::Table::new(inner_id, 2, 2, 0, 0, 100.0);
        inner.options.border = designcraft_doc::CellStroke::none();
        for c in &mut inner.cells {
            c.strokes = std::array::from_fn(|_| designcraft_doc::CellStroke::none());
            c.border_overrides = [true; 4];
            c.stroke_defined = [true; 4];
        }
        let sid = out_frame(doc, fid).text_frame().unwrap().story;
        let story = doc.story_mut(sid).unwrap();
        let outer_id = *story.tables.keys().next().unwrap();
        let outer = std::sync::Arc::make_mut(story.tables.get_mut(&outer_id).unwrap());
        outer.cell_mut(0, 0).unwrap().text.insert_table(0, inner);
        story.rev = story.rev.wrapping_add(1);
        st.revision += 1;
        inner_id
    };

    let doc = app.session.doc().unwrap().doc.clone();
    let it = out_frame(&doc, fid);
    let col = frames::layer_color(&doc, it);
    let cs = app.session.cache.get(&doc, it.text_frame().unwrap().story, None);
    let outer_cell = cs.frames[0].tables[0].cell(0, 0).unwrap();
    let expected_offset = outer_cell.origin.to_vec2();
    assert!(expected_offset.x > 0.0 || expected_offset.y > 0.0);
    let gridlines = frames::table_gridlines(&doc, &app.session.cache, it);
    // Outer 1x1 table is bordered (0 gridlines); inner 2x2 borderless table has 3+3 = 6 gridlines offset by outer cell origin.
    assert_eq!(gridlines.len(), 6, "nested borderless table gridlines: {gridlines:?}");
    let nested_frag = &outer_cell.text.frames[0].tables[0];
    assert_eq!(nested_frag.table, tid_inner);
    let expected: Vec<_> = nested_frag.gridlines.iter().map(|&(a, b)| (a + expected_offset, b + expected_offset)).collect();
    assert_eq!(gridlines, expected);

    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    assert_eq!(table_gridline_segments(&mut app, window, col).len(), 6);
}

#[test]
fn missing_swatch_table_gridlines_clear_when_swatch_is_created_without_clearing_cache() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let fid = app.run("frame.create", json!({"rect": [100, 100, 360, 300], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let sid = out_frame(doc, fid).text_frame().unwrap().story;
        let story = doc.story_mut(sid).unwrap();
        let tid = *story.tables.keys().next().unwrap();
        let table = std::sync::Arc::make_mut(story.tables.get_mut(&tid).unwrap());
        let missing = designcraft_doc::CellStroke { color: "PendingSwatch".into(), ..Default::default() };
        table.options.border = missing.clone();
        for c in &mut table.cells {
            c.strokes = std::array::from_fn(|_| missing.clone());
            c.border_overrides = [true; 4];
            c.stroke_defined = [true; 4];
        }
        story.rev = story.rev.wrapping_add(1);
        st.revision += 1;
    }

    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    let doc = app.session.doc().unwrap().doc.clone();
    let it = out_frame(&doc, fid);
    let sid = it.text_frame().unwrap().story;
    let col = frames::layer_color(&doc, it);
    let frag = &app.session.cache.get(&doc, sid, None).frames[0].tables[0];
    let initial = frames::table_gridlines(&doc, &app.session.cache, it);
    assert_eq!(initial.len(), 6, "missing-swatch segments coalesce like zero-weight gridlines: {initial:?}");
    let h_len: f64 = initial.iter().filter(|(a, b)| (a.y - b.y).abs() < 1e-6).map(|(a, b)| (b.x - a.x).abs()).sum();
    let v_len: f64 = initial.iter().filter(|(a, b)| (a.x - b.x).abs() < 1e-6).map(|(a, b)| (b.y - a.y).abs()).sum();
    assert!((h_len - 3.0 * frag.rect.width()).abs() < 1e-6);
    assert!((v_len - 3.0 * frag.rect.height()).abs() < 1e-6);
    assert_eq!(table_gridline_segments(&mut app, window, col).len(), 6);

    app.run("swatch.create", json!({"name": "PendingSwatch", "color": "#108080"})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let it = out_frame(&doc, fid);
    assert!(frames::table_gridlines(&doc, &app.session.cache, it).is_empty(), "creating missing swatch clears fallback gridlines");
    assert!(table_gridline_segments(&mut app, window, col).is_empty());

    app.run("edit.undo", json!({})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    let it = out_frame(&doc, fid);
    assert_eq!(frames::table_gridlines(&doc, &app.session.cache, it).len(), 6, "undoing swatch creation restores fallback gridlines");
    assert_eq!(table_gridline_segments(&mut app, window, col).len(), 6);
}

#[test]
fn overflowing_borderless_table_shows_gridlines_when_frame_is_offscreen_left() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let fid = app.run("frame.create", json!({"rect": [0, 100, 100, 300], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 3})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"table": tid, "frame": fid, "what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"weight": 0}})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let sid = out_frame(doc, fid).text_frame().unwrap().story;
        let story = doc.story_mut(sid).unwrap();
        let table = std::sync::Arc::make_mut(story.tables.get_mut(&tid).unwrap());
        for col in &mut table.columns {
            col.width = 100.0;
        }
        story.rev = story.rev.wrapping_add(1);
        st.revision += 1;
    }

    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let it = out_frame(&doc, fid);
    let sid = it.text_frame().unwrap().story;
    let col = frames::layer_color(&doc, it);
    let (a, _) = item_canvas_xf(&doc, &layout, it.id).unwrap();
    let frame = a.transform_rect_bbox(it.bounds());

    let window = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 300.0));
    let xf = Xf { min: Pos2::ZERO, origin: Point::new(frame.x1 + 20.0, frame.y0 - 20.0), zoom: 1.0, rot: 0, pivot: window.center() };
    let paint_at = |view_xf: Xf| {
        let ctx = crate::test_window::context();
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
            draw_frames(&app, &ui.painter_at(window), &view_xf, &doc, &layout);
        });
        out.textures_delta.clear();
        let paths = out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Path(_))).count();
        let want = col.gamma_multiply(0.4);
        let segs: Vec<_> = out
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::LineSegment { points, stroke } if stroke.color == want => Some(points),
                _ => None,
            })
            .collect();
        (paths, segs)
    };

    let (paths, segs) = paint_at(xf);
    assert_eq!(paths, 0, "the narrow text frame sits completely left of the viewport");
    assert_eq!(segs.len(), 5, "3 horizontal + 2 overflowing column gridlines must still paint: {segs:?}");
    for [q0, q1] in segs {
        assert!(Rect::from_two_pos(q0, q1).expand(1.0).intersects(window));
    }

    let far = Xf { origin: Point::new(frame.x1 + 350.0, frame.y0 - 20.0), ..xf };
    app.session.cache.clear();
    let (_, far_segs) = paint_at(far);
    assert!(far_segs.is_empty());
    assert!(app.session.cache.composed_for(&doc, sid).is_none(), "offscreen table stories remain culled without composition");
}

#[test]
fn anchored_text_frame_borderless_table_shows_gridlines_and_respects_visibility() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let fid = app.run("frame.create", json!({"rect": [100, 100, 460, 360], "content": "text", "text": "Host "})).unwrap()["id"].as_u64().unwrap();
    let l2_id = app.run("layer.new", json!({"name": "AnchoredLayer"})).unwrap()["id"].as_u64().unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let (host_sid, inner_sid) = {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let inner_id = designcraft_doc::ItemId(doc.alloc());
        let inner_sid = designcraft_doc::StoryId(doc.alloc());
        let tid = doc.alloc();

        let mut table = designcraft_doc::Table::new(tid, 2, 2, 0, 0, 120.0);
        table.options.border = designcraft_doc::CellStroke::none();
        for c in &mut table.cells {
            c.strokes = std::array::from_fn(|_| designcraft_doc::CellStroke::none());
            c.border_overrides = [true; 4];
            c.stroke_defined = [true; 4];
        }
        let mut inner_story = designcraft_doc::Story::new(inner_sid);
        inner_story.frames.push(inner_id);
        inner_story.insert_table(0, table);
        doc.stories.insert(inner_sid, std::sync::Arc::new(inner_story));

        let mut inner = designcraft_doc::Item::new(
            inner_id,
            designcraft_doc::LayerId(l2_id),
            designcraft_doc::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(DRect::new(0.0, 0.0, 160.0, 120.0)),
        );
        inner.content = designcraft_doc::Content::Text(designcraft_doc::TextFrame { story: inner_sid, options: Default::default() });

        let host_sid = out_frame(doc, fid).text_frame().unwrap().story;
        let host_story = doc.story_mut(host_sid).unwrap();
        let at = host_story.len();
        host_story.insert_object(at, designcraft_doc::AnchoredObject::new(inner, designcraft_doc::AnchorPosition::Inline { y_offset: 0.0 }));
        host_story.rev = host_story.rev.wrapping_add(1);
        st.revision += 1;
        (host_sid, inner_sid)
    };

    let doc = app.session.doc().unwrap().doc.clone();
    assert!(doc.story(host_sid).unwrap().tables.is_empty());
    let host_it = out_frame(&doc, fid);
    let host_cs = app.session.cache.get(&doc, host_sid, None);
    let placed_obj = &host_cs.frames[0].objects[0];
    let inner_col = frames::layer_color(&doc, &placed_obj.object.item);
    let inner_cs = app.session.cache.get(&doc, inner_sid, None);
    let inner_frag = &inner_cs.frames[0].tables[0];
    let m = Affine::translate(placed_obj.origin.to_vec2()) * doc.text_xf(&placed_obj.object.item);
    let expected: Vec<_> = inner_frag.gridlines.iter().map(|&(a, b)| (m * a, m * b)).collect();
    assert_eq!(frames::table_gridlines(&doc, &app.session.cache, host_it), expected);

    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    assert_eq!(table_gridline_segments(&mut app, window, inner_col).len(), 6);

    // Hiding the anchored item suppresses its gridlines.
    {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let host_story = doc.story_mut(host_sid).unwrap();
        std::sync::Arc::make_mut(&mut host_story.objects[0]).item.hidden = true;
        host_story.rev = host_story.rev.wrapping_add(1);
        st.revision += 1;
    }
    let doc = app.session.doc().unwrap().doc.clone();
    assert!(frames::table_gridlines(&doc, &app.session.cache, out_frame(&doc, fid)).is_empty());
    assert!(table_gridline_segments(&mut app, window, inner_col).is_empty());

    // Restoring item visibility brings them back, and hiding the anchored item's layer suppresses them again.
    {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let host_story = doc.story_mut(host_sid).unwrap();
        std::sync::Arc::make_mut(&mut host_story.objects[0]).item.hidden = false;
        host_story.rev = host_story.rev.wrapping_add(1);
        st.revision += 1;
    }
    assert_eq!(table_gridline_segments(&mut app, window, inner_col).len(), 6);
    app.run("layer.set", json!({"id": l2_id, "visible": false})).unwrap();
    let doc = app.session.doc().unwrap().doc.clone();
    assert!(frames::table_gridlines(&doc, &app.session.cache, out_frame(&doc, fid)).is_empty());
    assert!(table_gridline_segments(&mut app, window, inner_col).is_empty());
}

#[test]
fn parent_page_borderless_table_shows_gridlines_on_document_page() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
    app.run("layout.parents.edit", json!({"on": true, "parent": "A-Parent"})).unwrap();
    let fid =
        app.run("frame.create", json!({"spread": {"kind": "parent", "index": 0}, "rect": [100, 100, 360, 300], "content": "text"})).unwrap()["id"]
            .as_u64()
            .unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"table": tid, "frame": fid, "what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"weight": 0}})).unwrap();
    app.run("layout.parents.edit", json!({"on": false})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let doc = app.session.doc().unwrap().doc.clone();
    assert!(doc.spreads[0].items.is_empty() && doc.spreads[1].items.is_empty());
    let parent_item = out_frame(&doc, fid);
    let col = frames::layer_color(&doc, parent_item);
    let want = col.gamma_multiply(0.4);
    let layout = CanvasLayout::new(&doc, false);
    assert_eq!(layout.slots.len(), 2);
    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    for slot in &layout.slots {
        let xf = Xf { min: Pos2::ZERO, origin: Point::new(slot.bounds.x0 - 20.0, slot.bounds.y0 - 20.0), zoom: 1.0, rot: 0, pivot: window.center() };
        let ctx = crate::test_window::context();
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
            draw_frames(&app, &ui.painter_at(window), &xf, &doc, &layout);
        });
        out.textures_delta.clear();
        let segs = out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == want)).count();
        assert_eq!(segs, 6, "parent borderless table shows gridlines on {:?}", slot.spread);
    }

    app.ui.frame_edges = false;
    assert!(table_gridline_segments(&mut app, window, col).is_empty());
    app.ui.frame_edges = true;
    app.ui.screen_mode = ScreenMode::Preview;
    assert!(table_gridline_segments(&mut app, window, col).is_empty());
    app.ui.screen_mode = ScreenMode::Normal;

    {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        doc.item_mut(designcraft_doc::ItemId(fid)).unwrap().hidden = true;
        st.revision += 1;
    }
    assert!(table_gridline_segments(&mut app, window, col).is_empty(), "hidden parent item hides gridlines on document page");
}

#[test]
fn negative_space_before_borderless_table_shows_gridlines_above_frame() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let fid = app.run("frame.create", json!({"rect": [100, 100, 220, 260], "content": "text", "text": "A\n"})).unwrap()["id"].as_u64().unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"table": tid, "frame": fid, "what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"weight": 0}})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let sid = out_frame(doc, fid).text_frame().unwrap().story;
        let story = doc.story_mut(sid).unwrap();
        let table = std::sync::Arc::make_mut(story.tables.get_mut(&tid).unwrap());
        table.options.space_before = -80.0;
        story.rev = story.rev.wrapping_add(1);
        st.revision += 1;
    }

    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let it = out_frame(&doc, fid);
    let sid = it.text_frame().unwrap().story;
    let col = frames::layer_color(&doc, it);
    let (a, _) = item_canvas_xf(&doc, &layout, it.id).unwrap();
    let frame = a.transform_rect_bbox(it.bounds());
    let frag = &app.session.cache.get(&doc, sid, None).frames[0].tables[0];
    let table_top = (a * doc.text_xf(it)).transform_rect_bbox(frag.rect).y0;
    assert!(table_top < frame.y0 - 44.0, "table extends past the 36+8pt text margin above frame: {table_top} vs {}", frame.y0);

    let window = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 20.0));
    let xf = Xf { min: Pos2::ZERO, origin: Point::new(frame.x0 - 20.0, table_top - 4.0), zoom: 1.0, rot: 0, pivot: window.center() };
    let paint_at = |view_xf: Xf| {
        let ctx = crate::test_window::context();
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
            draw_frames(&app, &ui.painter_at(window), &view_xf, &doc, &layout);
        });
        out.textures_delta.clear();
        let paths = out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Path(_))).count();
        let want = col.gamma_multiply(0.4);
        let segs: Vec<_> = out
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::LineSegment { points, stroke } if stroke.color == want => Some(points),
                _ => None,
            })
            .collect();
        (paths, segs)
    };

    let (paths, segs) = paint_at(xf);
    assert_eq!(paths, 0, "the frame lies strictly below the viewport");
    assert!(!segs.is_empty(), "gridlines extending above frame via negative spaceBefore must still paint");
    for [q0, q1] in segs {
        assert!(Rect::from_two_pos(q0, q1).expand(1.0).intersects(window));
    }

    let far = Xf { origin: Point::new(frame.x0 - 20.0, frame.y0 - 300.0), ..xf };
    app.session.cache.clear();
    let (_, far_segs) = paint_at(far);
    assert!(far_segs.is_empty());
    assert!(app.session.cache.composed_for(&doc, sid).is_none(), "offscreen table stories remain culled without composition");
}

#[test]
fn paste_into_borderless_table_shows_clipped_gridlines_without_child_outline() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let tf_id = app.run("frame.create", json!({"rect": [100, 100, 340, 260], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"table": tid, "frame": tf_id, "what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"weight": 0}})).unwrap();
    app.run("selection.set", json!({"ids": [tf_id]})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    app.run("edit.clear", json!({})).unwrap();

    let clip_id = app.run("frame.create", json!({"rect": [140, 110, 240, 210]})).unwrap()["id"].as_u64().unwrap();
    app.run("selection.set", json!({"ids": [clip_id]})).unwrap();
    app.run("edit.pasteInto", json!({})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let doc = app.session.doc().unwrap().doc.clone();
    let clip_it = out_frame(&doc, clip_id);
    assert!(clip_it.has_nested_items());
    let col = frames::layer_color(&doc, clip_it);
    let layout = CanvasLayout::new(&doc, false);
    let (a, _) = item_canvas_xf(&doc, &layout, clip_it.id).unwrap();
    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    let slot = &layout.slots[0];
    let xf = Xf { min: Pos2::ZERO, origin: Point::new(slot.bounds.x0 - 20.0, slot.bounds.y0 - 20.0), zoom: 1.0, rot: 0, pivot: window.center() };
    let clip_screen = xf.rect(a.transform_rect_bbox(clip_it.bounds())).expand(1.5);

    let ctx = crate::test_window::context();
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
        draw_frames(&app, &ui.painter_at(window), &xf, &doc, &layout);
    });
    out.textures_delta.clear();
    let paths = out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Path(_))).count();
    assert_eq!(paths, 1, "only the clipping frame's own outline draws (#2345)");

    let want = col.gamma_multiply(0.4);
    let segs: Vec<_> = out
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            egui::Shape::LineSegment { points, stroke } if stroke.color == want => Some(points),
            _ => None,
        })
        .collect();
    assert!(!segs.is_empty(), "borderless table inside Paste Into frame must draw gridlines");
    for [p0, p1] in &segs {
        assert!(clip_screen.contains(*p0) && clip_screen.contains(*p1), "clipped gridline outside frame: {p0:?} -> {p1:?} in {clip_screen:?}");
        assert!((p1.x - p0.x).abs() <= 100.5 && (p1.y - p0.y).abs() <= 100.5, "gridline was not clipped to the 100x100 host: {p0:?} -> {p1:?}");
    }
}

#[test]
fn right_aligned_continuation_table_shows_gridlines_past_narrower_frame() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let f1 = app.run("frame.create", json!({"rect": [0, 0, 260, 35], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    let tid = app.run("table.insert", json!({"rows": 3, "cols": 1})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"table": tid, "frame": f1, "what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"weight": 0}})).unwrap();
    {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let sid = out_frame(doc, f1).text_frame().unwrap().story;
        let story = doc.story_mut(sid).unwrap();
        let table = std::sync::Arc::make_mut(story.tables.get_mut(&tid).unwrap());
        table.columns[0].width = 40.0;
        for row in &mut table.rows {
            row.mode = designcraft_doc::RowHeightMode::Exactly;
            row.height = 20.0;
        }
        for pf in &mut story.paras {
            if pf.table == Some(tid) {
                pf.para.align = Some(designcraft_doc::Align::Right);
            }
        }
        story.rev = story.rev.wrapping_add(1);
        st.revision += 1;
    }
    let f2 = app.run("frame.create", json!({"rect": [0, 100, 100, 260], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
    app.run("text.thread", json!({"from": f1, "to": f2})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let it2 = out_frame(&doc, f2);
    let sid = it2.text_frame().unwrap().story;
    let col = frames::layer_color(&doc, it2);
    let (a2, _) = item_canvas_xf(&doc, &layout, it2.id).unwrap();
    let frame2 = a2.transform_rect_bbox(it2.bounds());
    let cs = app.session.cache.get(&doc, sid, None);
    let cont = cs.frame(it2.id).unwrap().tables[0].rect;
    assert!(cont.x0 > 200.0, "right-aligned continuation retains first frame's x offset: {cont:?}");

    let window = Rect::from_min_size(Pos2::ZERO, vec2(80.0, 180.0));
    let xf = Xf { min: Pos2::ZERO, origin: Point::new(frame2.x1 + 110.0, frame2.y0 - 5.0), zoom: 1.0, rot: 0, pivot: window.center() };
    let ctx = crate::test_window::context();
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
        draw_frames(&app, &ui.painter_at(window), &xf, &doc, &layout);
    });
    out.textures_delta.clear();
    let paths = out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Path(_))).count();
    assert_eq!(paths, 0, "narrower second frame sits strictly left of the viewport");
    let want = col.gamma_multiply(0.4);
    let segs: Vec<_> = out
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            egui::Shape::LineSegment { points, stroke } if stroke.color == want => Some(points),
            _ => None,
        })
        .collect();
    assert!(!segs.is_empty(), "continuation table gridlines past narrower frame must paint: {segs:?}");
    for [q0, q1] in segs {
        assert!(Rect::from_two_pos(q0, q1).expand(1.0).intersects(window));
    }
}

#[test]
fn nested_overflowing_borderless_table_shows_gridlines_past_outer_width() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let fid = app.run("frame.create", json!({"rect": [100, 100, 200, 260], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    let tid_outer = app.run("table.insert", json!({"rows": 1, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let sid = {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let inner_id = doc.alloc();
        let mut inner = designcraft_doc::Table::new(inner_id, 2, 2, 0, 0, 300.0);
        inner.options.border = designcraft_doc::CellStroke::none();
        for c in &mut inner.cells {
            c.strokes = std::array::from_fn(|_| designcraft_doc::CellStroke::none());
            c.border_overrides = [true; 4];
            c.stroke_defined = [true; 4];
        }
        let sid = out_frame(doc, fid).text_frame().unwrap().story;
        let story = doc.story_mut(sid).unwrap();
        let outer = std::sync::Arc::make_mut(story.tables.get_mut(&tid_outer).unwrap());
        outer.columns[0].width = 200.0;
        outer.columns[1].width = 100.0;
        outer.cell_mut(0, 1).unwrap().text.insert_table(0, inner);
        story.rev = story.rev.wrapping_add(1);
        st.revision += 1;
        sid
    };

    let doc = app.session.doc().unwrap().doc.clone();
    let layout = CanvasLayout::new(&doc, false);
    let it = out_frame(&doc, fid);
    let col = frames::layer_color(&doc, it);
    let (a, _) = item_canvas_xf(&doc, &layout, it.id).unwrap();
    let frame = a.transform_rect_bbox(it.bounds());

    let window = Rect::from_min_size(Pos2::ZERO, vec2(120.0, 200.0));
    let xf = Xf { min: Pos2::ZERO, origin: Point::new(frame.x1 + 330.0, frame.y0 - 20.0), zoom: 1.0, rot: 0, pivot: window.center() };
    let paint_at = |view_xf: Xf| {
        let ctx = crate::test_window::context();
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
            draw_frames(&app, &ui.painter_at(window), &view_xf, &doc, &layout);
        });
        out.textures_delta.clear();
        let paths = out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::Path(_))).count();
        let want = col.gamma_multiply(0.4);
        let segs: Vec<_> = out
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::LineSegment { points, stroke } if stroke.color == want => Some(points),
                _ => None,
            })
            .collect();
        (paths, segs)
    };

    let (paths, segs) = paint_at(xf);
    assert_eq!(paths, 0, "outer frame sits strictly left of the viewport");
    assert!(!segs.is_empty(), "nested overflowing table gridlines past outer table width must paint");
    for [q0, q1] in segs {
        assert!(Rect::from_two_pos(q0, q1).expand(1.0).intersects(window));
    }

    let far = Xf { origin: Point::new(frame.x1 + 650.0, frame.y0 - 20.0), ..xf };
    app.session.cache.clear();
    let (_, far_segs) = paint_at(far);
    assert!(far_segs.is_empty());
    assert!(app.session.cache.composed_for(&doc, sid).is_none(), "far-offscreen nested table story remains culled without composition");
}

#[test]
fn table_hint_cache_reuses_entries_across_repaints_and_invalidates_on_edit() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({})).unwrap();
    let fid = app.run("frame.create", json!({"rect": [100, 100, 340, 260], "content": "text"})).unwrap()["id"].as_u64().unwrap();
    let tid = app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap()["table"].as_u64().unwrap();
    app.run("table.select", json!({"table": tid, "frame": fid, "what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"weight": 0}})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    let window = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    let ctx = crate::test_window::context();
    let step = |app: &mut DesignApp| {
        let raw = egui::RawInput { screen_rect: Some(window), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| show(app, ui));
        out.textures_delta.clear();
    };

    step(&mut app);
    let ptr1 = frames::table_hint_cache_ptr(&ctx, app.pane).expect("table hint cache populated on frame 1");
    step(&mut app);
    let ptr2 = frames::table_hint_cache_ptr(&ctx, app.pane).expect("table hint cache retained on frame 2");
    assert_eq!(ptr2, ptr1, "TableHintCache must hit across consecutive repaints");

    app.run("selection.set", json!({"ids": [fid]})).unwrap();
    step(&mut app);
    let ptr3 = frames::table_hint_cache_ptr(&ctx, app.pane).expect("table hint cache retained on selection.set");
    assert_eq!(ptr3, ptr1, "selection.set must not rebuild TableHintCache");

    app.run("table.select", json!({"table": tid, "frame": fid, "what": "table"})).unwrap();
    app.run("table.setCell", json!({"stroke": {"weight": 1}})).unwrap();
    step(&mut app);
    let ptr4 = frames::table_hint_cache_ptr(&ctx, app.pane).expect("table hint cache rebuilt after document edit");
    assert_ne!(ptr4, ptr1, "editing the document must invalidate TableHintCache");
}

/// Each spread draws its own darker pasteboard boundary in Normal mode (hidden in Preview), clips
/// overflowing frame edges to its own pasteboard, and enlarges after switching views and returning
/// (#4071).
#[test]
fn spreads_draw_pasteboard_borders_clip_edges_and_enlarge_after_view_switch() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
    app.run("frame.create", json!({"spread": 0, "rect": [100, 820, 300, 1200], "content": "text"})).unwrap();
    app.run("edit.deselectAll", json!({})).unwrap();

    // Normal mode draws one darker pasteboard border rect per visible spread, and clips spread 0's
    // overflowing frame edges to spread 0's pasteboard.
    let shapes = canvas_shapes(&mut app);
    let border = Tokens::get(&crate::test_window::context()).pasteboard_border;
    let pb_borders =
        shapes.iter().filter(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.stroke.color == border && r.fill == Color32::TRANSPARENT)).count();
    assert_eq!(pb_borders, 2, "one pasteboard border per spread in Normal mode");

    let base_y1 = app.session.layout().slots[0].pasteboard.y1;
    let doc = app.session.doc().unwrap().doc.clone();
    let layout = app.session.layout();
    let canvas_rect = app.canvas_rect.unwrap();
    let xf = Xf::new(canvas_rect, app.view().unwrap());
    let divider_y = xf.to_screen(Point::new(0.0, base_y1)).y;
    let ctx = crate::test_window::context();
    let window = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0));
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
        draw_frames(&app, &ui.painter_at(canvas_rect), &xf, &doc, &layout);
    });
    out.textures_delta.clear();
    assert!(!out.shapes.is_empty(), "spread 0 frame edges must still draw inside its pasteboard");
    assert!(
        out.shapes.iter().all(|c| c.clip_rect.max.y <= divider_y + 0.5),
        "spread 0 frame edges must be clipped at spread 0's pasteboard boundary"
    );

    // Switching to Preview hides pasteboard borders, and coming back to Normal shows spread 0's
    // enlarged pasteboard covering the overflowing object.
    app.run("view.screenMode", json!({"mode": "preview"})).unwrap();
    let preview_shapes = canvas_shapes(&mut app);
    let preview_borders = preview_shapes
        .iter()
        .filter(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.stroke.color == border && r.fill == Color32::TRANSPARENT))
        .count();
    assert_eq!(preview_borders, 0, "Preview mode hides pasteboard borders");
    app.run("view.screenMode", json!({"mode": "normal"})).unwrap();
    assert!(
        app.session.layout().slots[0].pasteboard.y1 > base_y1,
        "returning to Normal view enlarges spread 0's pasteboard for the overflowing item"
    );
}

/// Going back to a document whose pasteboards then enlarge keeps both panes' saved views on the
/// spreads they showed, as the tab switch (`file.activate`, `window.nextDocument`) refreshes them.
#[test]
fn switching_documents_keeps_both_panes_on_the_spread_they_showed() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
    app.run("frame.create", json!({"spread": 0, "rect": [100, 820, 300, 1200], "content": "text"})).unwrap();
    let _ = canvas_shapes(&mut app);
    show_spread(&mut app, SpreadRef::Doc(1));
    let uid = app.session.active().unwrap().uid;
    let other_key = uid ^ (1 << 63);
    let view = *app.view().unwrap();
    app.views.insert(other_key, view);
    app.other_pane = Some((Default::default(), app.canvas_rect));
    let rel = |app: &DesignApp, key: u64| {
        let slot1 = app.session.layout().slots[1];
        app.views[&key].origin - slot1.bounds.origin()
    };
    let (before, before_other) = (rel(&app, uid), rel(&app, other_key));
    let base_y0 = app.session.layout().slots[1].bounds.y0;

    app.run("file.new", json!({})).unwrap();
    app.run("file.activate", json!({"index": 0})).unwrap();
    assert!(app.session.layout().slots[1].bounds.y0 > base_y0, "the refresh pushed spread 1 down");
    assert_eq!(rel(&app, uid), before, "the pane's view stays on spread 1");
    assert_eq!(rel(&app, other_key), before_other, "the other pane's view stays on spread 1 too");

    // Ending a New Document preview refreshes the returning document's pasteboards and shifts both panes too.
    app.run("frame.create", json!({"spread": 0, "rect": [100, 1400, 300, 1800], "content": "text"})).unwrap();
    let mid_y0 = app.session.layout().slots[1].bounds.y0;
    let (mid_rel, mid_other) = (rel(&app, uid), rel(&app, other_key));
    app.session.preview_new_document(&json!({})).unwrap();
    crate::new_document::end_preview(&mut app);
    assert!(app.session.layout().slots[1].bounds.y0 > mid_y0, "ending preview pushed spread 1 further down");
    assert_eq!(rel(&app, uid), mid_rel, "the pane's view stays on spread 1 after ending preview");
    assert_eq!(rel(&app, other_key), mid_other, "the other pane's view stays on spread 1 after ending preview");
}

/// Liquid vertical spread guides across an enlarged pasteboard at high zoom emit only dashes in
/// view, and entering/exiting Presentation when an earlier spread enlarges preserves the viewed
/// spread and saved view position.
#[test]
fn enlarged_pasteboard_clips_liquid_guide_dashes_and_preserves_viewed_spread_in_presentation() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
    app.run("frame.create", json!({"spread": 0, "rect": [100, 820, 300, 10000], "content": "unassigned"})).unwrap();
    app.run("guide.add", json!({"spread": 0, "orientation": "vertical", "position": 200.0, "spreadGuide": true})).unwrap();
    app.run("guide.liquid", json!({"spread": 0, "page": 0, "index": 0, "liquid": true})).unwrap();

    // Navigate to spread 1 before entering Presentation; the refresh enlarges spread 0 and shifts
    // spread 1 downward, but `current_spread` must stay on spread 1 and exiting Presentation must
    // restore the spread-1-relative view.
    let _ = canvas_shapes(&mut app);
    show_spread(&mut app, SpreadRef::Doc(1));
    let before_rel = {
        let v = app.view().unwrap();
        let slot1 = app.session.layout().slots[1];
        v.origin - slot1.bounds.origin()
    };
    app.run("view.screenMode", json!({"mode": "presentation"})).unwrap();
    assert_eq!(current_spread(&app), Some(SpreadRef::Doc(1)), "Presentation stays on spread 1 after refresh");
    app.run("view.screenMode", json!({"mode": "normal"})).unwrap();
    let after_rel = {
        let v = app.view().unwrap();
        let slot1 = app.session.layout().slots[1];
        v.origin - slot1.bounds.origin()
    };
    assert!((after_rel.y - before_rel.y).abs() < 1e-6, "exiting Presentation preserves spread-1-relative view");

    // At 40x zoom over a 400 px viewport, the vertical liquid guide across the enlarged ~10,000 pt
    // pasteboard must emit only the dashes visible in the viewport (dozens, not tens of thousands).
    let doc = app.session.doc().unwrap().doc.clone();
    let layout = app.session.layout();
    let window = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0));
    let xf = Xf { min: Pos2::ZERO, origin: Point::new(195.0, 100.0), zoom: 40.0, rot: 0, pivot: window.center() };
    let ctx = crate::test_window::context();
    let t = Tokens::get(&ctx);
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(window), ..Default::default() }, |ui| {
        draw_guides(&app, &ui.painter_at(window), &xf, &doc, &layout, &t, None);
    });
    out.textures_delta.clear();
    assert!(out.shapes.len() < 200, "expected visible-only dashes, got {} shapes", out.shapes.len());
}

/// A swatch dragged from the Swatches panel onto the canvas, through the installed framework (#3955).
mod swatch_drop_tests {
    use egui::accesskit::Role;
    use egui::{Event, Modifiers, PointerButton};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::*;

    const CYAN: &str = "C=100 M=0 Y=0 K=0";

    /// A document with one empty rectangle frame, nothing selected.
    fn app() -> (DesignApp, designcraft_doc::ItemId) {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let id = app.run("frame.create", json!({"rect": [72, 72, 300, 300], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        (app, designcraft_doc::ItemId(id))
    }

    /// The Swatches panel on the left and the canvas on the right, on the installed framework.
    fn harness(mut app: DesignApp) -> Harness<'static, DesignApp> {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "");
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(1200.0, 800.0)).with_step_dt(0.05).build_ui_state(
            |ui, app: &mut DesignApp| {
                let full = ui.max_rect();
                let (left, right) = full.split_left_right_at_x(full.left() + 320.0);
                ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| crate::panels::swatches::show(app, ui));
                ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| super::show(app, ui));
            },
            app,
        );
        h.input_mut().max_texture_side = Some(8192);
        steps(&mut h, 4);
        h
    }

    fn steps(h: &mut Harness<'_, DesignApp>, count: usize) {
        for _ in 0..count {
            let mut raw = std::mem::take(h.input_mut());
            let ctx = h.ctx.clone();
            h.state_mut().raw_input_hook(&ctx, &mut raw);
            *h.input_mut() = raw;
            h.step();
        }
    }

    fn event(h: &mut Harness<'_, DesignApp>, event: Event) {
        h.input_mut().events.push(event);
        steps(h, 1);
    }

    /// A press on `name`'s row in the Swatches list, a drag in steps to `to` and the release there.
    fn drag_swatch(h: &mut Harness<'_, DesignApp>, name: &str, to: Pos2) {
        let row = h
            .query_by(|n| n.role() == Role::TreeItem && n.label().is_some_and(|l| crate::panels::swatches::names_swatch(&l, name)))
            .expect("the swatch's row")
            .rect();
        let from = pos2(row.left() + 10.0, row.center().y);
        event(h, Event::PointerMoved(from));
        event(h, Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        for i in 1..=12 {
            event(h, Event::PointerMoved(from + (to - from) * (i as f32 / 12.0)));
        }
        event(h, Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        steps(h, 4);
    }

    /// Where the spread point `p` of the first spread shows.
    fn on_screen(h: &Harness<'_, DesignApp>, p: Point) -> Pos2 {
        let app = h.state();
        let layout = CanvasLayout::new(&app.session.doc().unwrap().doc, false);
        Xf::new(app.canvas_rect.unwrap(), app.view().unwrap()).to_screen(layout.slots[0].xf * p)
    }

    fn item(h: &Harness<'_, DesignApp>, id: designcraft_doc::ItemId) -> Item {
        h.state().session.doc().unwrap().doc.item(id).unwrap().clone()
    }

    fn undo_len(h: &Harness<'_, DesignApp>) -> usize {
        h.state().session.active().unwrap().history.undo.len()
    }

    /// A group's member on a hidden layer is painted through the group, so a drop on it colours it: the preview marks it
    /// and the committed fill lands on it. The control hides the member itself, which is not painted, so the drop falls
    /// through to the member behind it.
    #[test]
    fn a_swatch_dropped_on_a_group_member_on_a_hidden_layer_colours_it() {
        // Two frames over the same box in one group, the front one being the group's last child. The steps assert the
        // group is hittable at all before any layer is hidden, so a failure says which rule broke.
        let build = |step: &str| {
            let (mut app, under) = app();
            // The frame made second is in front; it is the one that goes on the hidden layer, so the group keeps the
            // document layer (a group takes its backmost member's layer).
            let over = designcraft_doc::ItemId(
                app.run("frame.create", json!({"rect": [72, 72, 300, 300], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap(),
            );
            app.run("object.fill", json!({"ids": [under.0, over.0], "swatch": "[Black]"})).unwrap();
            let layer = app.run("layer.new", json!({"name": "Hidden"})).unwrap()["id"].as_u64().unwrap();
            if step != "visible" {
                app.run("object.setLayer", json!({"ids": [over.0], "layer": layer})).unwrap();
                app.run("layer.set", json!({"id": layer, "visible": false})).unwrap();
            }
            let group = designcraft_doc::ItemId(app.run("object.group", json!({"ids": [under.0, over.0]})).unwrap()["id"].as_u64().unwrap());
            let doc = app.session.doc().unwrap().doc.clone();
            assert!(doc.layer(doc.item(group).unwrap().layer).is_some_and(|l| l.visible), "the group's own layer is visible");
            let children: Vec<designcraft_doc::ItemId> = doc.item(group).unwrap().children().iter().map(|c| c.id).collect();
            let front = *children.last().expect("the group holds both frames");
            assert_eq!(front, over, "the frame made second is the group's front member");
            if step != "visible" {
                assert!(doc.layer(doc.item(front).unwrap().layer).is_some_and(|l| !l.visible), "its own layer is hidden");
            }
            if step == "member-hidden" {
                app.run("object.hide", json!({"ids": [front.0]})).unwrap();
            }
            app.run("selection.set", json!({"ids": []})).unwrap();
            (app, front, under)
        };
        let land = |h: &Harness<'_, DesignApp>, at: Pos2| {
            let state = h.state();
            let rect = state.canvas_rect.unwrap();
            super::swatch_drop::landing(state, rect, rect, at)
        };
        // 1. Both members on the visible layer: the group is a target, and the front member is the one.
        let (app, front, _back) = build("visible");
        let h = harness(app);
        let to = on_screen(&h, Point::new(186.0, 186.0));
        let landed = land(&h, to).expect("the group is under the pointer");
        assert_eq!(landed.id, front, "the front member, the group's last child");
        // 2. The front member's own layer hidden: still the target, because the group paints it.
        let (app, front, back) = build("layer-hidden");
        let mut h = harness(app);
        let to = on_screen(&h, Point::new(186.0, 186.0));
        let landed = land(&h, to).expect("the member on the hidden layer is under the pointer");
        assert_eq!(landed.id, front, "the preview marks the member painted through its group");
        assert!(!landed.stroke, "inside the box, so its fill");
        assert!(landed.mark.contains(to), "the preview rectangle surrounds the pointer: {landed:?}");
        // Both frames share the same box, so the mark's geometry cannot say which one it is; the landing's id does,
        // and the committed fill proves which member took the drop.
        drag_swatch(&mut h, CYAN, to);
        assert_eq!(item(&h, front).fill.swatch, CYAN, "the member on the hidden layer takes the fill");
        assert_ne!(item(&h, back).fill.swatch, CYAN, "not the member behind it");
        // 3. The control: hidden itself, it takes nothing and the drop falls through to the member behind.
        let (app, front, back) = build("member-hidden");
        let mut h = harness(app);
        let to = on_screen(&h, Point::new(186.0, 186.0));
        let landed = land(&h, to).expect("the member behind is under the pointer");
        assert_eq!(landed.id, back, "a hidden member is not a target");
        drag_swatch(&mut h, CYAN, to);
        assert_ne!(item(&h, front).fill.swatch, CYAN, "a hidden member takes nothing");
        assert_eq!(item(&h, back).fill.swatch, CYAN, "the drop falls through to the member behind");
    }

    /// Let go inside an object, the swatch is its fill: one undo step, the stroke and the selection as they were.
    #[test]
    fn a_swatch_dropped_inside_an_object_becomes_its_fill() {
        let (app, id) = app();
        let mut h = harness(app);
        let before = item(&h, id);
        let undo = undo_len(&h);
        let to = on_screen(&h, before.bounds().center());
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.fill.swatch, CYAN, "the fill");
        assert_eq!(after.stroke, before.stroke, "the stroke stays");
        assert_eq!(undo_len(&h), undo + 1, "one undo step");
        assert!(h.state().session.active().unwrap().selection.items.is_empty(), "the selection stays as it was");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(item(&h, id).fill, before.fill, "Undo takes the fill back");
    }

    /// Let go over an object's edge, the swatch is its stroke; the fill stays.
    #[test]
    fn a_swatch_dropped_on_an_objects_edge_becomes_its_stroke() {
        let (app, id) = app();
        let mut h = harness(app);
        let before = item(&h, id);
        let undo = undo_len(&h);
        let b = before.bounds();
        let to = on_screen(&h, Point::new(b.x0, b.center().y));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.stroke.swatch, CYAN, "the stroke");
        assert_eq!(after.fill, before.fill, "the fill stays");
        assert_eq!(undo_len(&h), undo + 1, "one undo step");
    }

    /// Let go over a member of a group, the swatch colours that member: a group's own fill never shows.
    #[test]
    fn a_swatch_dropped_on_a_grouped_object_colours_that_member() {
        let (mut app, id) = app();
        let other = app.run("frame.create", json!({"rect": [400, 72, 500, 172], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let group = app.run("object.group", json!({"ids": [id.0, other]})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let to = on_screen(&h, before.bounds().center());
        drag_swatch(&mut h, CYAN, to);
        assert_eq!(item(&h, id).fill.swatch, CYAN, "the member under the pointer");
        let doc = &h.state().session.doc().unwrap().doc;
        assert_ne!(doc.item(designcraft_doc::ItemId(other)).unwrap().fill.swatch, CYAN, "not the other member");
        assert_ne!(doc.item(designcraft_doc::ItemId(group)).unwrap().fill.swatch, CYAN, "not the group's own fill");
    }

    /// A member of a locked group is locked with it, and a group whose member under the pointer is hidden takes nothing:
    /// neither drop changes the document.
    #[test]
    fn a_swatch_dropped_through_a_locked_group_or_on_a_hidden_member_changes_nothing() {
        let (mut app, id) = app();
        let b = app.run("frame.create", json!({"rect": [320, 72, 400, 152], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let c = app.run("frame.create", json!({"rect": [420, 72, 500, 152], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let inner = app.run("object.group", json!({"ids": [id.0, b]})).unwrap()["id"].as_u64().unwrap();
        app.run("object.group", json!({"ids": [inner, c]})).unwrap();
        app.run("object.setFlags", json!({"ids": [inner], "locked": true})).unwrap();
        app.run("object.setFlags", json!({"ids": [c], "hidden": true})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let undo = undo_len(&h);
        let (a_before, c_before) = (item(&h, id), item(&h, designcraft_doc::ItemId(c)));
        let to = on_screen(&h, a_before.bounds().center());
        drag_swatch(&mut h, CYAN, to);
        let to = on_screen(&h, c_before.bounds().center());
        drag_swatch(&mut h, CYAN, to);
        assert_eq!(item(&h, id).fill, a_before.fill, "the locked group's member stays");
        assert_eq!(item(&h, designcraft_doc::ItemId(c)).fill, c_before.fill, "the hidden member stays");
        assert_eq!(undo_len(&h), undo, "no undo step");
    }

    /// An inside-aligned stroke is drawn inside the outline: a drop on it, well inside the edge, colours the stroke.
    #[test]
    fn a_swatch_dropped_on_an_inside_aligned_stroke_becomes_the_stroke() {
        let (mut app, id) = app();
        app.run("object.stroke", json!({"ids": [id.0], "swatch": "[Black]", "weight": 40, "align": "inside"})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let b = before.bounds();
        let to = on_screen(&h, Point::new(b.x0 + 30.0, b.center().y));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.stroke.swatch, CYAN, "the stroke, 30 pt inside a 40 pt inside stroke");
        assert_eq!(after.fill, before.fill, "the fill stays");
    }

    /// A group member on a locked layer is locked, even where the group itself sits on an unlocked layer.
    #[test]
    fn a_swatch_dropped_on_a_member_of_a_locked_layer_changes_nothing() {
        let (mut app, id) = app();
        let b = app.run("frame.create", json!({"rect": [320, 72, 400, 152], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let layer = app.run("layer.new", json!({"name": "Locked"})).unwrap()["id"].as_u64().unwrap();
        app.run("object.setLayer", json!({"ids": [b], "layer": layer})).unwrap();
        app.run("object.group", json!({"ids": [id.0, b]})).unwrap();
        app.run("layer.set", json!({"id": layer, "locked": true})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let undo = undo_len(&h);
        let before = item(&h, designcraft_doc::ItemId(b));
        let to = on_screen(&h, before.bounds().center());
        drag_swatch(&mut h, CYAN, to);
        assert_eq!(item(&h, designcraft_doc::ItemId(b)).fill, before.fill, "the member on the locked layer stays");
        assert_eq!(undo_len(&h), undo, "no undo step");
    }

    /// An outside-aligned stroke lies beyond the outline: a drop on it, further out than a click reaches, colours the
    /// stroke.
    #[test]
    fn a_swatch_dropped_on_an_outside_stroke_colours_the_stroke() {
        let (mut app, id) = app();
        app.run("object.stroke", json!({"ids": [id.0], "swatch": "[Black]", "weight": 40, "align": "outside"})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let b = before.bounds();
        let to = on_screen(&h, Point::new(b.x0 - 30.0, b.center().y));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.stroke.swatch, CYAN, "the stroke, 30 pt out in a 40 pt outside stroke");
        assert_eq!(after.fill, before.fill, "the fill stays");
    }

    /// A striped stroke is centred whatever its alignment: a drop beyond its bands is the fill, not the stroke.
    #[test]
    fn a_swatch_dropped_beyond_a_thin_thin_strokes_bands_is_the_fill() {
        let (mut app, id) = app();
        app.run("object.stroke", json!({"ids": [id.0], "swatch": "[Black]", "weight": 40, "align": "inside", "type": {"kind": "thinThin"}})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let b = before.bounds();
        let to = on_screen(&h, Point::new(b.x0 + 30.0, b.center().y));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.fill.swatch, CYAN, "the fill, 30 pt inside the edge, beyond the stroke's bands");
        assert_eq!(after.stroke, before.stroke, "the stroke stays");
    }

    /// A miter join reaches past the corner: a drop on it colours the stroke.
    #[test]
    fn a_swatch_dropped_on_a_miter_corner_colours_the_stroke() {
        let (mut app, id) = app();
        app.run("object.stroke", json!({"ids": [id.0], "swatch": "[Black]", "weight": 20, "join": "miter"})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let b = before.bounds();
        let to = on_screen(&h, Point::new(b.x0 - 8.0, b.y0 - 8.0));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.stroke.swatch, CYAN, "the stroke, on a 20 pt miter corner");
        assert_eq!(after.fill, before.fill, "the fill stays");
    }

    /// A sharp corner's miter tip reaches well past the stroke's weight beyond the path's box: a drop on the tip colours
    /// the stroke, and does not fall through to the object behind.
    #[test]
    fn a_swatch_dropped_on_a_sharp_miter_tip_colours_the_stroke() {
        let (mut app, behind) = app();
        // A triangle pointing up, its apex about 20 degrees wide: a 40 pt stroke's miter tip reaches about 115 pt past it.
        let anchors = json!([{"p": [200, 100]}, {"p": [235, 300]}, {"p": [165, 300]}]);
        let id = app.run("path.create", json!({"anchors": anchors, "closed": true})).unwrap()["id"].as_u64().unwrap();
        app.run("object.stroke", json!({"ids": [id], "swatch": "[Black]", "weight": 40, "join": "miter", "miterLimit": 10})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let b = item(&h, designcraft_doc::ItemId(id)).bounds();
        let to = on_screen(&h, Point::new(b.center().x, b.y0 - 90.0));
        drag_swatch(&mut h, CYAN, to);
        assert_eq!(item(&h, designcraft_doc::ItemId(id)).stroke.swatch, CYAN, "the stroke, on the miter tip");
        assert_ne!(item(&h, behind).fill.swatch, CYAN, "not the object behind it");
    }

    /// A multi-state object's inactive states aren't drawn: a drop colours the active state, never the one on top.
    #[test]
    fn a_swatch_dropped_on_a_multi_state_object_colours_the_active_state() {
        let (mut app, id) = app();
        let b = app.run("frame.create", json!({"rect": [72, 72, 300, 300], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        app.run("states.create", json!({"ids": [id.0, b]})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, designcraft_doc::ItemId(b));
        let to = on_screen(&h, item(&h, id).bounds().center());
        drag_swatch(&mut h, CYAN, to);
        assert_eq!(item(&h, id).fill.swatch, CYAN, "the active state");
        assert_eq!(item(&h, designcraft_doc::ItemId(b)).fill, before.fill, "not the inactive state");
    }

    /// A moved object's transform is applied once: a drop in its middle is its fill.
    #[test]
    fn a_swatch_dropped_in_the_middle_of_a_moved_object_is_its_fill() {
        let (mut app, id) = app();
        app.run("transform.move", json!({"ids": [id.0], "dx": 400.0, "dy": 0.0})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let to = on_screen(&h, before.bounds().center());
        drag_swatch(&mut h, CYAN, to);
        assert_eq!(item(&h, id).fill.swatch, CYAN, "the moved object's middle");
    }

    /// A stroke with a gap colour paints its whole band undashed, so a drop in a gap is still the stroke.
    #[test]
    fn a_swatch_dropped_in_a_dashed_strokes_gap_is_the_stroke() {
        let (mut app, id) = app();
        app.run(
            "object.stroke",
            json!({"ids": [id.0], "swatch": "[Black]", "weight": 40, "gapSwatch": "[Paper]", "type": {"kind": "dashed", "pattern": [4, 4000]}}),
        )
        .unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let b = before.bounds();
        let to = on_screen(&h, Point::new(b.x0 + 15.0, b.center().y));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.stroke.swatch, CYAN, "the gap band, 15 pt inside a 40 pt stroke");
        assert_eq!(after.fill, before.fill, "the fill stays");
    }

    /// A dotted stroke is round dots: a drop on a dot at the path's start is the stroke.
    #[test]
    fn a_swatch_dropped_on_a_dotted_strokes_dot_is_the_stroke() {
        let (mut app, id) = app();
        app.run("object.stroke", json!({"ids": [id.0], "swatch": "[Black]", "weight": 40, "type": {"kind": "dotted"}})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let b = before.bounds();
        let to = on_screen(&h, Point::new(b.x0 - 12.0, b.y0 - 12.0));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.stroke.swatch, CYAN, "the first dot, 12 pt off the corner, past the edge tolerance");
        assert_eq!(after.fill, before.fill, "the fill stays");
    }

    /// A rounded corner's stroke follows the rounded outline: a drop on it is the stroke, not the fill.
    #[test]
    fn a_swatch_dropped_on_a_rounded_corners_stroke_is_the_stroke() {
        let (mut app, id) = app();
        app.run("object.cornerOptions", json!({"ids": [id.0], "shape": "rounded", "size": 40})).unwrap();
        app.run("object.stroke", json!({"ids": [id.0], "swatch": "[Black]", "weight": 20})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let to = on_screen(&h, Point::new(84.0, 84.0));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.stroke.swatch, CYAN, "the stroke on the rounded corner");
        assert_eq!(after.fill, before.fill, "the fill stays");
    }

    /// A rounded corner's outline is the rounded one, not the rectangle's: a drop on the arc, 12 pt from the square corner's
    /// outline, is on the edge even where the stroke is none, so it colours the stroke.
    #[test]
    fn a_swatch_dropped_on_a_rounded_corners_arc_without_a_stroke_is_the_stroke() {
        let (mut app, id) = app();
        app.run("object.cornerOptions", json!({"ids": [id.0], "shape": "rounded", "size": 40})).unwrap();
        app.run("object.stroke", json!({"ids": [id.0], "swatch": "[None]"})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let to = on_screen(&h, Point::new(84.0, 84.0));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.stroke.swatch, CYAN, "the stroke: the drop is on the rounded outline");
        assert_eq!(after.fill, before.fill, "the fill stays");
    }

    /// An arrowhead is painted past the path's end: a drop on it is the stroke.
    #[test]
    fn a_swatch_dropped_on_an_arrowhead_is_the_stroke() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let id = app.run("line.create", json!({"a": [72, 186], "b": [300, 186]})).unwrap()["id"].as_u64().unwrap();
        app.run("object.stroke", json!({"ids": [id], "swatch": "[Black]", "weight": 10, "end": "triangle"})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, designcraft_doc::ItemId(id));
        let to = on_screen(&h, Point::new(260.0, 201.0));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, designcraft_doc::ItemId(id));
        assert_eq!(after.stroke.swatch, CYAN, "the stroke, on the arrowhead");
        assert_eq!(after.fill, before.fill, "the fill stays");
    }

    /// An open path's fill is painted as if the path were closed, so a drop in it, where the missing side is not a
    /// horizontal chord, lands on the path and not on the object behind it.
    #[test]
    fn a_swatch_dropped_on_the_painted_fill_of_an_open_path_lands_on_the_path() {
        let (mut app, behind) = app();
        // A three-sided path (100, 100) -> (250, 100) -> (250, 250) -> (100, 250), open on its left.
        let anchors = json!([{"p": [100, 100]}, {"p": [250, 100]}, {"p": [250, 250]}, {"p": [100, 250]}]);
        let id = app.run("path.create", json!({"anchors": anchors})).unwrap()["id"].as_u64().unwrap();
        app.run("object.fill", json!({"ids": [id], "swatch": "[Black]"})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let to = on_screen(&h, Point::new(175.0, 175.0));
        drag_swatch(&mut h, CYAN, to);
        assert_eq!(item(&h, designcraft_doc::ItemId(id)).stroke.swatch, CYAN, "the path, an open one, takes it as its stroke");
        assert_ne!(item(&h, behind).fill.swatch, CYAN, "not the object behind it");
        assert_ne!(item(&h, behind).stroke.swatch, CYAN, "not the object behind it");
    }

    /// A grouped object's outside stroke reaches as far as it does alone: a drop on it, past the outline, colours that
    /// member's stroke.
    #[test]
    fn a_swatch_dropped_on_a_grouped_objects_outside_stroke_colours_the_stroke() {
        let (mut app, id) = app();
        let other = app.run("frame.create", json!({"rect": [400, 72, 500, 172], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        app.run("object.stroke", json!({"ids": [id.0], "swatch": "[Black]", "weight": 40, "align": "outside"})).unwrap();
        app.run("object.group", json!({"ids": [id.0, other]})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, id);
        let b = before.bounds();
        let to = on_screen(&h, Point::new(b.x0 - 30.0, b.center().y));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!(after.stroke.swatch, CYAN, "the member's stroke, 30 pt out in its 40 pt outside stroke");
        assert_eq!(after.fill, before.fill, "the fill stays");
    }

    /// A group's hidden member isn't drawn, so it doesn't stand in front of the object behind the group: that object takes
    /// the drop.
    #[test]
    fn a_swatch_dropped_through_a_groups_hidden_member_colours_the_object_behind() {
        let (mut app, id) = app();
        let hidden = app.run("frame.create", json!({"rect": [72, 72, 300, 300], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        let shown = app.run("frame.create", json!({"rect": [400, 72, 500, 172], "content": "unassigned"})).unwrap()["id"].as_u64().unwrap();
        app.run("object.group", json!({"ids": [hidden, shown]})).unwrap();
        app.run("object.setFlags", json!({"ids": [hidden], "hidden": true})).unwrap();
        app.run("selection.set", json!({"ids": []})).unwrap();
        let mut h = harness(app);
        let before = item(&h, designcraft_doc::ItemId(hidden));
        let to = on_screen(&h, item(&h, id).bounds().center());
        drag_swatch(&mut h, CYAN, to);
        assert_eq!(item(&h, id).fill.swatch, CYAN, "the object behind the group");
        assert_eq!(item(&h, designcraft_doc::ItemId(hidden)).fill, before.fill, "not the hidden member");
    }

    /// Let go over the page where there is no object, nothing changes.
    #[test]
    fn a_swatch_dropped_on_empty_canvas_changes_nothing() {
        let (app, id) = app();
        let mut h = harness(app);
        let before = item(&h, id);
        let undo = undo_len(&h);
        let journal = h.state().session.journal.len();
        let to = on_screen(&h, Point::new(before.bounds().x1 + 100.0, before.bounds().y1 + 100.0));
        drag_swatch(&mut h, CYAN, to);
        let after = item(&h, id);
        assert_eq!((after.fill, after.stroke), (before.fill, before.stroke), "the object is as it was");
        assert_eq!(undo_len(&h), undo, "no undo step");
        let ran: Vec<&str> = h.state().session.journal[journal..].iter().map(|(c, _)| c.as_str()).collect();
        assert!(!ran.iter().any(|c| c.starts_with("object.")), "no object command ran: {ran:?}");
    }
}

/// Export PDF and the other dialogs open in OS windows of their own. The main window hears nothing once the pointer
/// moves into one, so its last pointer position stays; the canvas must take the pointer as gone, or it keeps painting
/// the tool cursor where the pointer left the window.
#[test]
fn the_pointer_moving_into_a_dialogs_own_window_leaves_the_canvas() {
    let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    let dialog = egui::ViewportId::from_hash_of("a dialog's own window");
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    // The dialog's window hears the pointer move in it on each of its passes.
    egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
        let mut raw =
            egui::RawInput { viewport_id: viewport.ids.this, events: vec![egui::Event::PointerMoved(pos2(40.0, 40.0))], ..Default::default() };
        raw.viewports.entry(viewport.ids.this).or_default();
        let mut cb = viewport.viewport_ui_cb;
        let mut out = ctx.run_ui(raw, |ui| cb(ui));
        out.textures_delta.clear();
    });
    let pass = |events: Vec<egui::Event>, check: &mut dyn FnMut(&egui::Context)| {
        let mut raw = egui::RawInput { events, ..Default::default() };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default();
        raw.viewports.entry(dialog).or_default();
        let mut out = ctx.run_ui(raw, |ui| {
            // The canvas reads the pointer before the dialog's window is drawn, as in the app.
            check(ui.ctx());
            ui.ctx().show_viewport_immediate(dialog, egui::ViewportBuilder::default(), |_, _| {});
        });
        out.textures_delta.clear();
    };
    pass(vec![egui::Event::PointerMoved(pos2(300.0, 200.0))], &mut |ctx| {
        assert!(!pointer_elsewhere(&app, ctx), "over the main window's canvas");
    });
    pass(Vec::new(), &mut |_| {});
    pass(Vec::new(), &mut |ctx| {
        assert!(ctx.pointer_hover_pos().is_some(), "the main window still holds the last position it heard");
        assert!(pointer_elsewhere(&app, ctx), "the pointer is in the dialog's window");
    });
}

/// A pass that releases the table cursor's held press at A, moves to B and presses again ends the drawn table at A.
#[test]
fn table_gesture_ends_at_the_release_before_a_new_press() {
    let (a, b) = (egui::pos2(40.0, 40.0), egui::pos2(260.0, 180.0));
    let events = [native_gui_button(a, false), egui::Event::PointerMoved(b), native_gui_button(b, true)];
    assert_eq!(table_cursor::gesture_release(&events, true, true), (true, Some(a)));
    // A press of this pass whose release follows it ends where that release is.
    let events = [native_gui_button(a, true), egui::Event::PointerMoved(b), native_gui_button(b, false)];
    assert_eq!(table_cursor::gesture_release(&events, false, true), (true, Some(b)));
}

/// A clicked table's frame holds its rows when the default table style gives the cells large insets: the frame's
/// height counts the insets the new table takes, not a default cell's.
#[test]
fn a_clicked_tables_frame_fits_the_default_table_styles_insets() {
    let mut s = designcraft_engine::Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Roomy", "insets": 30})).unwrap();
    s.execute("style.table.create", &json!({"name": "Roomy", "body": "Roomy"})).unwrap();
    s.execute("style.table.setDefault", &json!({"name": "Roomy"})).unwrap();
    let params = json!({"rows": 3, "cols": 2});
    let row = table_cursor::click_row_height(&s.doc().unwrap().doc, &params, 0, 0, 2);
    let rect = [100.0, 100.0, 244.0, 100.0 + 3.0 * row];
    let made = s.execute("table.insert", &json!({"rect": rect, "rows": 3, "cols": 2})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let sid = designcraft_doc::StoryId(made["story"].as_u64().unwrap());
    let table = &doc.story(sid).unwrap().tables[&made["table"].as_u64().unwrap()];
    assert!(table.cells.iter().all(|c| c.insets[0] >= 30.0), "the table takes the default style's insets");
    assert!(compose::Cache::new().get(doc, sid, None).overset_at.is_none(), "the table outgrows its {} pt frame", rect[3] - rect[1]);
}

/// A clicked table's frame holds its rows when the table style's cell style sets a large paragraph style: the frame's
/// height counts a line of the paragraph style the cells take, not the default paragraph style's.
#[test]
fn a_clicked_tables_frame_fits_the_table_styles_cell_paragraph_style() {
    let mut s = designcraft_engine::Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Big", "chars": {"size": 48}})).unwrap();
    s.execute("style.cell.create", &json!({"name": "Big", "paragraphStyle": "Big"})).unwrap();
    s.execute("style.table.create", &json!({"name": "Big", "body": "Big"})).unwrap();
    let params = json!({"rows": 3, "cols": 2, "tableStyle": "Big"});
    let row = table_cursor::click_row_height(&s.doc().unwrap().doc, &params, 0, 0, 2);
    let rect = [100.0, 100.0, 244.0, 100.0 + 3.0 * row];
    let made = s.execute("table.insert", &json!({"rect": rect, "rows": 3, "cols": 2, "tableStyle": "Big"})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let sid = designcraft_doc::StoryId(made["story"].as_u64().unwrap());
    let table = &doc.story(sid).unwrap().tables[&made["table"].as_u64().unwrap()];
    assert!(table.cells.iter().all(|c| c.text.paras[0].style == "Big"), "the cells take the cell style's paragraph style");
    assert!(compose::Cache::new().get(doc, sid, None).overset_at.is_none(), "the table outgrows its {} pt frame", rect[3] - rect[1]);
}

/// Two native actions in one frame: closing document A activates B, then Select Cell changes
/// B's selection. The baseline kept for the canvas's next frame must be B's, or the canvas
/// drops B's change as belonging to another document.
#[test]
fn a_pending_table_announcement_follows_the_document_that_changed_last() {
    use designcraft_doc::{Document, StoryId, TextSel, build::NewDocument};
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.session.add_document(designcraft_engine::DocState::new(Document::new(&NewDocument::default()), None));
    let b = app.session.add_document(designcraft_engine::DocState::new(Document::new(&NewDocument::default()), None));
    app.session.set_active(0);
    let in_a = table_selection(&app);
    app.session.set_active(b);
    announce_table_change_later(&mut app, in_a);
    let in_b = table_selection(&app);
    app.session.doc_mut().expect("document B").selection.text = Some(TextSel::caret(StoryId(1), 0));
    announce_table_change_later(&mut app, in_b);
    assert_eq!(app.ui.table_announce_from, Some(in_b));
}

/// A clicked table's frame holds its rows when the default text frame object style gives new text a large paragraph
/// style: the cells copy the new frame's first paragraph, so the frame's height counts a line of that style.
#[test]
fn a_clicked_tables_frame_fits_the_default_text_frame_styles_paragraph_style() {
    let mut s = designcraft_engine::Session::new();
    s.execute("file.new", &json!({"pages": 1})).unwrap();
    s.execute("style.paragraph.create", &json!({"name": "Big", "chars": {"size": 48}})).unwrap();
    s.execute("style.object.edit", &json!({"name": designcraft_doc::BASIC_TEXT_FRAME, "paragraphStyle": "Big"})).unwrap();
    let params = json!({"rows": 3, "cols": 2});
    let row = table_cursor::click_row_height(&s.doc().unwrap().doc, &params, 0, 0, 2);
    let rect = [100.0, 100.0, 244.0, 100.0 + 3.0 * row];
    let made = s.execute("table.insert", &json!({"rect": rect, "rows": 3, "cols": 2})).unwrap();
    let doc = &s.doc().unwrap().doc;
    let sid = designcraft_doc::StoryId(made["story"].as_u64().unwrap());
    let table = &doc.story(sid).unwrap().tables[&made["table"].as_u64().unwrap()];
    assert!(table.cells.iter().all(|c| c.text.paras[0].style == "Big"), "the cells take the frame style's paragraph style");
    assert!(compose::Cache::new().get(doc, sid, None).overset_at.is_none(), "the table outgrows its {} pt frame", rect[3] - rect[1]);
}

/// With the table cursor armed, Enter places a table of the click size: its frame's top left is at the pointer over a
/// page, and with the pointer away from the canvas at the top-left margin corner of the page in view. The caret goes to
/// the first cell, as after a click.
#[test]
fn enter_places_the_armed_table_cursors_table() {
    let mut h = new_document();
    let page = h.state().session.doc().unwrap().doc.spreads[0].pages[0].clone();
    let at = Point::new(page.bounds().x0 + 100.0, page.bounds().y0 + 150.0);
    let screen = {
        let app = h.state();
        let xf = Xf::new(app.canvas_rect.unwrap(), app.view().unwrap());
        let layout = CanvasLayout::new(&app.session.active().unwrap().doc, false);
        let slot = layout.slots.iter().find(|s| s.spread == SpreadRef::Doc(0)).unwrap();
        xf.to_screen(slot.xf * at)
    };
    let enter = |h: &mut Harness<'_, DesignApp>| {
        for pressed in [true, false] {
            h.event(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
        }
        h.run_steps(2);
    };
    let newest = |h: &Harness<'_, DesignApp>| {
        let doc = &h.state().session.doc().unwrap().doc;
        (doc.spreads[0].items.len(), doc.spreads[0].items.last().map(|it| it.bounds()))
    };
    let corner_near = |r: Option<designcraft_geom::Rect>, p: Point| r.is_some_and(|r| (r.x0 - p.x).abs() < 0.5 && (r.y0 - p.y).abs() < 0.5);

    table_cursor::arm(h.state_mut(), json!({"rows": 2, "cols": 2})).unwrap();
    h.hover_at(screen);
    h.step();
    enter(&mut h);
    let (n, frame) = newest(&h);
    assert_eq!(n, 1, "Enter makes one table frame");
    assert!(corner_near(frame, at), "the frame's top left {frame:?} is at the pointer {at:?}");
    assert!(h.state().ui.table_cursor.is_none(), "placing the table disarms the cursor");
    let caret = h.state().session.active().unwrap().selection.text.and_then(|t| t.cell).map(|c| (c.row, c.col));
    assert_eq!(caret, Some((0, 0)), "the caret is in the first cell");

    table_cursor::arm(h.state_mut(), json!({"rows": 2, "cols": 2})).unwrap();
    h.hover_at(pos2(2.0, 2.0));
    h.step();
    enter(&mut h);
    let (n, frame) = newest(&h);
    let margin = page.margin_rect();
    assert_eq!(n, 2, "Enter without the pointer over the canvas makes a table too");
    assert!(corner_near(frame, Point::new(margin.x0, margin.y0)), "the frame's top left {frame:?} is at the margin corner {margin:?}");
}

#[test]
fn a_new_document_with_short_pages_opens_on_its_first_page() {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 252, "height": 144, "pages": 6, "facingPages": false})).unwrap();
    let h = harness(app);
    assert_eq!(current_spread(h.state()), Some(SpreadRef::Doc(0)));
    assert_eq!(page_box(h.state()).unwrap().current, 0, "the page box shows the first page");
}

#[test]
fn ruler_labels_keep_the_decimals_each_tick_needs() {
    assert_eq!(fmt_tick(0.0), "0");
    assert_eq!(fmt_tick(3.0), "3");
    assert_eq!(fmt_tick(0.25), "0.25");
    assert_eq!(fmt_tick(0.75), "0.75");
    assert_eq!(fmt_tick(0.0625), "0.0625");
    assert_eq!(fmt_tick(0.03125), "0.03125");
    assert_eq!(fmt_tick(1.25), "1.25");
    assert_eq!(fmt_tick(-0.000004), "0");
}

#[test]
fn neighbouring_major_ticks_get_distinct_labels_matching_their_positions() {
    for unit in [Unit::Inches, Unit::InchesDecimal, Unit::Millimeters] {
        for zoom in [1.0, 4.5, 8.0, 17.9, 40.0] {
            let (major, _) = unit.ruler_ticks(zoom);
            let mut last = None;
            for k in 0..6 {
                let v = unit.from_pt(major * f64::from(k));
                let label = fmt_tick(v);
                let parsed: f64 = label.parse().unwrap();
                assert!((parsed - v).abs() < 1e-5, "{unit:?} {zoom}: {label} vs {v}");
                assert_ne!(last.as_deref(), Some(label.as_str()), "{unit:?} {zoom}: repeated {label}");
                last = Some(label);
            }
        }
    }
}
