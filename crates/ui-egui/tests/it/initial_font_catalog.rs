//! Catalog-only canvas refresh, isolated from tests that initialize the process-wide font DB.
use std::sync::{Arc, mpsc};
use std::time::Duration;

use designcraft_engine::Session;
use designcraft_fonts::{FALLBACK_FAMILY, FontDb};
use designcraft_geom::Affine;
use designcraft_ui_egui::{DesignApp, Services, canvas, render_worker};
use serde_json::json;

fn draw(ctx: &egui::Context, app: &mut DesignApp) -> Option<Vec<egui::Color32>> {
    let mut out = ctx.run_ui(
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0))), ..Default::default() },
        |ui| canvas::show(app, ui),
    );
    let pixels = app.canvas.texture.as_ref().and_then(|texture| {
        out.textures_delta.set.get(&texture.id()).and_then(|deltas| deltas.last()).map(|delta| {
            assert!(delta.pos.is_none(), "the catalog-only update repaints the complete canvas");
            let egui::ImageData::Color(image) = &delta.image;
            image.pixels.clone()
        })
    });
    out.textures_delta.clear();
    pixels
}

fn ink(pixels: &[egui::Color32]) -> usize {
    pixels.iter().filter(|p| p.a() > 0 && p.r() < 128 && p.g() < 128 && p.b() < 128).count()
}

fn completed_worker(job: render_worker::Job) -> render_worker::Worker {
    // Worker sends Done before requesting repaint: the notification acknowledges that the
    // obsolete result is queued, without timing the renderer or draining its result channel.
    let (tx, rx) = mpsc::channel();
    let wake = egui::Context::default();
    wake.set_request_repaint_callback(move |_| {
        let _ = tx.send(());
    });
    let worker = render_worker::Worker::spawn(wake).unwrap();
    worker.submit(job);
    rx.recv_timeout(Duration::from_secs(5)).expect("the old render must finish before catalog publication");
    worker
}

#[test]
fn catalog_publication_refreshes_the_unchanged_canvas_and_discards_old_results() {
    const CHILD: &str = "DESIGNCRAFT_INITIAL_FONT_CANVAS_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "initial_font_catalog::catalog_publication_refreshes_the_unchanged_canvas_and_discards_old_results", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        return;
    }
    let db = FontDb::global();
    let dir = tempfile::tempdir().unwrap();
    // Existing OFL bundled-font fixture: identical glyph IDs and metrics, a distinct face.
    let bytes = designcraft_fonts::testing::font_with_names(
        &[(1, FALLBACK_FAMILY), (2, "Catalog Only"), (16, FALLBACK_FAMILY), (17, "Catalog Only")],
        &['X'],
    )
    .unwrap();
    let bytes = designcraft_fonts::testing::with_empty_glyph(bytes, 'X').unwrap();
    std::fs::write(dir.path().join("Later.ttf"), bytes).unwrap();
    let ctx = egui::Context::default();
    let (mut app, sid, before, shown_doc, old_ink) = db
        .during_initial_catalog(vec![dir.path().to_path_buf()], || {
            let _ = designcraft_ui_egui::theme::install_fonts(&ctx, "en");
            let mut app = DesignApp::new(Session::new(), Services::default());
            // Keep the initial canvas synchronous; below we queue a real completed worker result.
            app.canvas.worker_started = true;
            app.run("file.new", json!({})).unwrap();
            let made = app.run("frame.create", json!({"rect":[36,36,300,120],"content":"text","text":"XXX","caret":false})).unwrap();
            let sid = designcraft_doc::StoryId(made["story"].as_u64().unwrap());
            Arc::make_mut(&mut app.session.doc_mut().unwrap().doc).story_mut(sid).unwrap().format_chars(0..3, |f| {
                f.over.font_family = Some(FALLBACK_FAMILY.into());
                f.over.font_style = Some("Catalog Only".into());
            });
            // The selected-frame task bar enumerates font styles (a separate, blocking
            // catalog query); an unselected canvas isolates the texture cache under test.
            app.run("edit.deselectAll", json!({})).unwrap();
            let mut pixels = None;
            for _ in 0..3 {
                pixels = draw(&ctx, &mut app).or(pixels);
            }
            let old_pixels = pixels.expect("the fallback texture must be uploaded");
            let old_ink = ink(&old_pixels);
            assert!(old_ink > 0, "the fallback draws the bundled X outlines");
            let shown_doc = app.session.doc().unwrap().doc.clone();
            let before = app.canvas.pixels_generation;
            assert!(before > 0 && app.canvas.texture.is_some());
            let _ = draw(&ctx, &mut app);
            assert_eq!(app.canvas.pixels_generation, before, "the unchanged pre-publication texture is reused");
            let composed = app.session.cache.composed_for(&shown_doc, sid).unwrap();
            assert!(composed.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).all(|g| g.face.style != "Catalog Only"));

            let shown = app.canvas.shown.unwrap();
            let [w, h] = app.canvas.texture.as_ref().unwrap().size();
            let layout = designcraft_tools::CanvasLayout::new(&shown_doc, false);
            let job = || render_worker::Job {
                token: 7,
                doc: shown_doc.clone(),
                cache: app.session.cache.clone(),
                placed: layout.slots.iter().map(|s| designcraft_render::Placed { spread: s.spread, xf: s.xf }).collect(),
                w: w as u32,
                h: h as u32,
                view: Affine::scale(ctx.pixels_per_point() as f64 * shown.zoom) * Affine::translate((-shown.origin.x, -shown.origin.y)),
                opts: designcraft_render::RenderOptions {
                    greek_below_px: 3.0 * ctx.pixels_per_point() as f64,
                    quality: app.ui.display_quality,
                    rich_black: app.ui.rich_black,
                    blend_space_view: !app.ui.proof_colors,
                    ..Default::default()
                },
                roots: None,
            };
            let worker = completed_worker(job());
            let old = worker.poll().unwrap();
            assert!(
                old.image.pixels.iter().copied().eq(old_pixels.iter().flat_map(|p| p.to_array())),
                "the queued result must carry the same fallback pixels as the displayed canvas"
            );
            drop(worker);
            // Queue the identical job again so its completed old pixels reach the real delivery path.
            app.canvas.worker = Some(completed_worker(job()));
            app.canvas.pending = Some((7, shown));
            app.canvas.pending_doc = Some(shown_doc.clone());
            (app, sid, before, shown_doc, old_ink)
        })
        .expect("the subprocess must own a fresh initial catalog");
    assert!(db.system_fonts_cataloged());
    let doc_key = app.canvas.shown.unwrap().doc;
    let pixels = draw(&ctx, &mut app).expect("catalog completion must upload a new canvas");
    assert!(ink(&pixels) < old_ink, "the old fallback outlines must leave the displayed texture, including an obsolete completed worker result");
    assert_eq!(app.canvas.shown.unwrap().doc, doc_key, "catalog completion does not change the document revision");
    assert!(Arc::ptr_eq(&shown_doc, &app.session.doc().unwrap().doc), "catalog completion is not a document edit");
    assert!(app.canvas.pending.is_none() && app.canvas.pending_doc.is_none(), "obsolete requests must be retired");
    let after = app.session.cache.composed_for(&shown_doc, sid).expect("the canvas must actually render against the completed catalog");
    let glyphs: Vec<_> = after.frames.iter().flat_map(|f| &f.lines).flat_map(|l| &l.glyphs).collect();
    assert!(!glyphs.is_empty());
    assert!(glyphs.iter().all(|g| g.face.style == "Catalog Only"));
    assert!(app.canvas.pixels_generation > before);
    let ready = app.canvas.pixels_generation;
    let _ = draw(&ctx, &mut app);
    assert_eq!(app.canvas.pixels_generation, ready, "the completed catalog does not rerender an unchanged canvas every frame");
}

#[test]
fn catalog_publication_moves_cached_inline_wrap_outline() {
    const CHILD: &str = "DESIGNCRAFT_INITIAL_FONT_WRAP_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "initial_font_catalog::catalog_publication_moves_cached_inline_wrap_outline", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        return;
    }
    let db = FontDb::global();
    let dir = tempfile::tempdir().unwrap();
    // Bundled Source Sans 3 'i' is narrow, while `font_with_names` maps 'i' to 'X' in style
    // "Wide Catalog Only", widening the text run once system font discovery finishes.
    let bytes = designcraft_fonts::testing::font_with_names(
        &[(1, FALLBACK_FAMILY), (2, "Wide Catalog Only"), (16, FALLBACK_FAMILY), (17, "Wide Catalog Only")],
        &['i'],
    )
    .unwrap();
    std::fs::write(dir.path().join("WideLater.ttf"), bytes).unwrap();
    let ctx = egui::Context::default();
    let draw_wrap_rects = |ctx: &egui::Context, app: &mut DesignApp, want: &egui::epaint::ColorMode| -> Vec<egui::Rect> {
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0))), ..Default::default() },
                |ui| canvas::show(app, ui),
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Path(p) if &p.stroke.color == want && p.points.len() >= 2 => Some(egui::Rect::from_points(&p.points)),
                _ => None,
            })
            .collect()
    };

    let (mut app, shown_doc, want, before_rect) = db
        .during_initial_catalog(vec![dir.path().to_path_buf()], || {
            let _ = designcraft_ui_egui::theme::install_fonts(&ctx, "en");
            let mut app = DesignApp::new(Session::new(), Services::default());
            app.canvas.worker_started = true;
            app.run("file.new", json!({})).unwrap();
            let made = app.run("frame.create", json!({"rect":[36,36,420,180],"content":"text","text":"iiiiiiiiii","caret":false})).unwrap();
            let sid = designcraft_doc::StoryId(made["story"].as_u64().unwrap());
            Arc::make_mut(&mut app.session.doc_mut().unwrap().doc).story_mut(sid).unwrap().format_chars(0..10, |f| {
                f.over.font_family = Some(FALLBACK_FAMILY.into());
                f.over.font_style = Some("Wide Catalog Only".into());
            });
            let box_id = app.run("frame.create", json!({"rect": [0, 0, 20, 20]})).unwrap()["id"].as_u64().unwrap();
            app.run("object.textWrap", json!({"ids": [box_id], "mode": "boundingBox", "offset": 6})).unwrap();
            app.run("anchored.insert", json!({"ids": [box_id], "story": sid.0, "pos": 10})).unwrap();
            app.run("edit.deselectAll", json!({})).unwrap();
            let shown_doc = app.session.doc().unwrap().doc.clone();
            let [r, g, b] = shown_doc.layer(shown_doc.default_layer()).unwrap().color;
            let want = egui::epaint::ColorMode::Solid(egui::Color32::from_rgb(r, g, b).gamma_multiply(0.65));
            let rects = draw_wrap_rects(&ctx, &mut app, &want);
            assert_eq!(rects.len(), 1, "wrap outline must be painted and cached before catalog completion: {rects:?}");
            (app, shown_doc, want, rects[0])
        })
        .expect("the subprocess must own a fresh initial catalog");
    assert!(db.system_fonts_cataloged());
    let doc_key = app.canvas.shown.unwrap().doc;
    let after_rects = draw_wrap_rects(&ctx, &mut app, &want);
    assert_eq!(app.canvas.shown.unwrap().doc, doc_key, "catalog completion does not change the document revision");
    assert!(Arc::ptr_eq(&shown_doc, &app.session.doc().unwrap().doc), "catalog completion is not a document edit");
    assert_eq!(after_rects.len(), 1, "wrap outline remains visible after catalog completion");
    assert!(
        after_rects[0].min.x > before_rect.min.x + 10.0,
        "cached wrap outline must move right with the widened text run: before={before_rect:?}, after={:?}",
        after_rects[0]
    );
}
