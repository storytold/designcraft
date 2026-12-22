use super::{CanvasLayout, Color32, DesignApp, Point, Pos2, Rect, View, Xf, json, render_texture, vec2};

fn app_with_document_object() -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "pages": 1, "facingPages": true, "margins": 4})).unwrap();
    app.run("frame.create", json!({"rect": [24, 24, 40, 40], "content": "unassigned"})).unwrap();
    app.run("object.fill", json!({"swatch": "[Black]"})).unwrap();
    // Exercise the production texture cache without starting a background thread.
    app.canvas.worker_started = true;
    // The font scan `DesignApp::new` starts changes the display key when it finishes, which
    // replaces the canvas at once: wait for it before the first frame.
    let started = std::time::Instant::now();
    while !designcraft_fonts::FontDb::global().system_fonts_cataloged() {
        assert!(started.elapsed().as_secs() < 60, "the font catalog finishes");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app
}

fn render(app: &mut DesignApp, ctx: &egui::Context) -> egui::epaint::ImageDelta {
    render_at_zoom(app, ctx, 1.0)
}

fn render_at_zoom(app: &mut DesignApp, ctx: &egui::Context, zoom: f64) -> egui::epaint::ImageDelta {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(128.0, 64.0));
    let view = View { zoom, origin: Point::new(-64.0, 0.0), fitted: true, rotation: 0 };
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        render_texture(app, ui.ctx(), rect, &Xf::new(rect, &view), &layout, false);
    });
    let id = app.canvas.texture.as_ref().unwrap().id();
    let deltas = output.textures_delta.set.remove(&id);
    output.textures_delta.clear();
    let mut deltas = deltas.expect("canvas pixels must update");
    assert_eq!(deltas.len(), 1, "one canvas render should produce one texture update");
    deltas.pop().unwrap()
}

fn pixel(delta: &egui::epaint::ImageDelta, shown: crate::Shown, point: Point) -> Color32 {
    let egui::ImageData::Color(image) = &delta.image;
    let offset = delta.pos.unwrap_or([0, 0]);
    let x = ((point.x - shown.origin.x) * shown.zoom).round() as usize - offset[0];
    let y = ((point.y - shown.origin.y) * shown.zoom).round() as usize - offset[1];
    image[(x, y)]
}

#[test]
fn switching_parent_editing_repaints_pages_and_document_objects() {
    let mut app = app_with_document_object();
    let ctx = crate::test_window::context();
    let left_page = Point::new(-32.0, 32.0);
    let document_object = Point::new(32.0, 32.0);
    let before = render(&mut app, &ctx);
    let shown = app.canvas.shown.unwrap();
    assert_eq!(pixel(&before, shown, left_page), Color32::TRANSPARENT);
    let document_color = pixel(&before, shown, document_object);
    assert_ne!(document_color, Color32::WHITE);
    assert_eq!(document_color.a(), 255);

    let doc = app.session.active().unwrap().doc.clone();
    app.run("layout.parents.edit", json!({"on": true})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "switching canvas mode does not edit the document");
    let parent = render(&mut app, &ctx);
    assert!(parent.pos.is_none(), "the parent canvas needs a complete repaint");
    let shown = app.canvas.shown.unwrap();
    assert_eq!(pixel(&parent, shown, left_page), Color32::WHITE, "the parent's left page must become visible");
    assert_eq!(pixel(&parent, shown, document_object), Color32::WHITE, "document-only objects must disappear in parent editing");

    app.run("layout.parents.edit", json!({"on": false})).unwrap();
    let restored = render(&mut app, &ctx);
    assert!(restored.pos.is_none());
    let shown = app.canvas.shown.unwrap();
    assert_eq!(pixel(&restored, shown, left_page), Color32::TRANSPARENT);
    assert_eq!(pixel(&restored, shown, document_object), document_color);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn switching_parent_editing_with_a_new_zoom_repaints_before_the_worker() {
    let mut app = app_with_document_object();
    let ctx = crate::test_window::context();
    app.canvas.worker = Some(crate::render_worker::Worker::spawn(ctx.clone()).expect("render worker must start"));
    let before = render(&mut app, &ctx);
    assert_ne!(pixel(&before, app.canvas.shown.unwrap(), Point::new(32.0, 32.0)), Color32::WHITE);

    // Fitting the parent spread can change the zoom as well as the canvas mode.
    app.run("layout.parents.edit", json!({"on": true})).unwrap();
    let parent = render_at_zoom(&mut app, &ctx, 0.75);
    assert!(parent.pos.is_none(), "a mode switch must upload the new canvas in this frame");
    assert!(app.canvas.pending.is_none(), "parent pages must not wait behind an asynchronous zoom render");
    let shown = app.canvas.shown.unwrap();
    assert_eq!(shown.zoom, 0.75);
    assert_eq!(pixel(&parent, shown, Point::new(-32.0, 32.0)), Color32::WHITE);
    assert_eq!(pixel(&parent, shown, Point::new(32.0, 32.0)), Color32::WHITE);
}

#[test]
fn small_edits_in_the_same_canvas_mode_still_repaint_partially() {
    let mut app = app_with_document_object();
    let ctx = crate::test_window::context();
    let before = render(&mut app, &ctx);
    let point = Point::new(32.0, 32.0);
    assert_ne!(pixel(&before, app.canvas.shown.unwrap(), point), Color32::WHITE);

    app.run("object.fill", json!({"swatch": "[Paper]"})).unwrap();
    let patch = render(&mut app, &ctx);
    assert!(patch.pos.is_some(), "an ordinary small edit should keep the partial repaint optimization");
    assert_eq!(app.canvas.patches, 1);
    assert_eq!(pixel(&patch, app.canvas.shown.unwrap(), point), Color32::WHITE);
}

/// Proof Colors reaches every way the canvas gets pixels: a full render, a small edit's patch,
/// and a zoom rendered on the worker thread, and a render made with an earlier Proof Setup is
/// not shown.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn proof_colors_reach_full_renders_patches_and_worker_renders() {
    // The expected colours and the renders must use the same colour settings.
    let _settings = crate::dialogs::COLOR_SETTINGS_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut app = app_with_document_object();
    let ctx = crate::test_window::context();
    let point = Point::new(32.0, 32.0);
    app.run("swatch.create", json!({"name": "Vivid Green", "color": [0, 255, 0]})).unwrap();
    app.run("swatch.create", json!({"name": "Vivid Blue", "color": [0, 0, 255]})).unwrap();
    // Each colour as shown without the proof, and through it.
    let setup = app.ui.proof_setup.clone();
    let proofed = |c: Color32| {
        let mut img = designcraft_render::Rendered { width: 1, height: 1, pixels: c.to_array().to_vec() };
        designcraft_render::proof_view(&mut img, &setup);
        Color32::from_rgba_premultiplied(img.pixels[0], img.pixels[1], img.pixels[2], img.pixels[3])
    };
    let mut plain = vec![];
    for swatch in ["Vivid Blue", "Vivid Green"] {
        app.run("object.fill", json!({"swatch": swatch})).unwrap();
        app.canvas.shown = None;
        let full = render(&mut app, &ctx);
        plain.push(pixel(&full, app.canvas.shown.unwrap(), point));
    }
    let [blue, green] = [plain[0], plain[1]];
    assert_ne!(proofed(green), green, "the proof changes this green");
    assert_ne!(proofed(blue), blue, "the proof changes this blue");

    app.run("view.proofColors", json!({"on": true})).unwrap();
    let full = render(&mut app, &ctx);
    assert_eq!(pixel(&full, app.canvas.shown.unwrap(), point), proofed(green), "full render");

    app.run("object.fill", json!({"swatch": "Vivid Blue"})).unwrap();
    let patch = render(&mut app, &ctx);
    assert!(patch.pos.is_some(), "a small edit repaints a patch");
    assert_eq!(pixel(&patch, app.canvas.shown.unwrap(), point), proofed(blue), "patch");

    app.canvas.worker = Some(crate::render_worker::Worker::spawn(ctx.clone()).expect("render worker must start"));
    let started = std::time::Instant::now();
    let delta = loop {
        if let Some(delta) = frame(&mut app, &ctx, 0.75).filter(|_| app.canvas.pending.is_none()) {
            break delta;
        }
        assert!(started.elapsed().as_secs() < 30, "the worker's render arrives");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let shown = app.canvas.shown.unwrap();
    assert_eq!(shown.zoom, 0.75, "rendered on the worker at the new zoom");
    assert_eq!(pixel(&delta, shown, point), proofed(blue), "worker render");

    // Proof Setup changes while a worker render with the old setup waits to be collected: the
    // canvas shows the new setup.
    let (done, finished) = std::sync::mpsc::channel();
    let wake = egui::Context::default();
    wake.set_request_repaint_callback(move |_| {
        let _ = done.send(());
    });
    app.canvas.worker = Some(crate::render_worker::Worker::spawn(wake).expect("render worker must start"));
    assert!(frame(&mut app, &ctx, 0.5).is_none() && app.canvas.pending.is_some(), "a zoom renders on the worker");
    finished.recv_timeout(std::time::Duration::from_secs(30)).expect("the render with the old setup finishes");
    app.run("view.proofSetup", json!({"target": "srgb"})).unwrap();
    let srgb = designcraft_color::cms::ProofSetup { target: designcraft_color::cms::ProofTarget::Srgb, ..setup.clone() };
    let mut want = designcraft_render::Rendered { width: 1, height: 1, pixels: blue.to_array().to_vec() };
    designcraft_render::proof_view(&mut want, &srgb);
    let want = Color32::from_rgba_premultiplied(want.pixels[0], want.pixels[1], want.pixels[2], want.pixels[3]);
    assert_ne!(want, proofed(blue), "the two setups show this blue differently");
    let delta = frame(&mut app, &ctx, 0.5).expect("the new setup is shown at once");
    assert_eq!(pixel(&delta, app.canvas.shown.unwrap(), point), want, "the new setup, not the old render");
}

/// One canvas frame at `zoom`: the texture update it made, if any.
fn frame(app: &mut DesignApp, ctx: &egui::Context, zoom: f64) -> Option<egui::epaint::ImageDelta> {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(128.0, 64.0));
    let view = View { zoom, origin: Point::new(-64.0, 0.0), fitted: true, rotation: 0 };
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let st = app.session.active().unwrap();
        let layout = CanvasLayout::new(&st.doc, st.editing_parents);
        render_texture(app, ui.ctx(), rect, &Xf::new(rect, &view), &layout, false);
    });
    let id = app.canvas.texture.as_ref().unwrap().id();
    output.textures_delta.set.remove(&id).and_then(|mut d| d.pop())
}
