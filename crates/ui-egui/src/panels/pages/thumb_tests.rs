//! The thumbnail cache while a preview (a drag, a dialog's preview) is open, and after it ends.

use std::collections::HashMap;

use egui::vec2;
use serde_json::json;

use super::*;

/// The Pages panel on one egui context, keeping the pixels of every thumbnail it uploads.
struct Panel {
    app: DesignApp,
    ctx: egui::Context,
    time: f64,
    pixels: HashMap<egui::TextureId, egui::ImageData>,
}

impl Panel {
    /// A document of three pages, with a filled frame on the first.
    fn open() -> (Panel, serde_json::Value) {
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0)));
        app.run("file.new", json!({"pages": 3, "facingPages": false})).unwrap();
        let id = app.run("frame.create", json!({"rect": [36, 36, 236, 236]})).unwrap()["id"].clone();
        app.run("object.fill", json!({"swatch": "[Black]", "ids": [id]})).unwrap();
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "");
        app.install_framework(&ctx);
        let mut panel = Panel { app, ctx, time: 0.0, pixels: HashMap::new() };
        panel.settle();
        (panel, id)
    }

    fn frame(&mut self) {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(280.0, 700.0))),
            max_texture_side: Some(8192),
            time: Some(self.time),
            ..Default::default()
        };
        self.app.raw_input_hook(&self.ctx, &mut raw);
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| show(app, ui));
        for (id, deltas) in &out.textures_delta.set {
            if let Some(whole) = deltas.last().filter(|delta| delta.pos.is_none()) {
                self.pixels.insert(*id, whole.image.clone());
            }
        }
        out.textures_delta.clear();
    }

    /// Frames until every thumbnail in view that is due has been drawn.
    fn settle(&mut self) {
        self.frame();
        self.time += THUMB_QUIET_SECS + 0.01;
        for _ in 0..8 {
            self.frame();
        }
    }

    /// The first page's thumbnail at the panel's size: the revision it is stored under and its pixels.
    fn first_page(&self) -> (u64, egui::ImageData) {
        let st = self.app.session.documents().first().unwrap();
        let key: ThumbKey = (st.uid, ThumbOf::Page(st.doc.page(0).unwrap().id), self.app.ui.pages_panel.page_size.page_h().round() as u32);
        let thumbs = THUMBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (revision, _, texture, ..) = thumbs.as_ref().unwrap().get(&key).expect("the first page is in view");
        (*revision, self.pixels[&texture.as_ref().unwrap().id()].clone())
    }
}

/// A thumbnail is never drawn from a preview: while the pointer rests in a drag, and however the drag
/// ends, the row shows the committed document, also at a size first asked for during the drag.
#[test]
fn a_preview_never_takes_the_place_of_a_committed_thumbnail() {
    let (mut p, id) = Panel::open();
    let uid = p.app.session.active().unwrap().uid;
    let small = p.app.ui.pages_panel.page_size;
    let (committed, picture) = p.first_page();
    assert_eq!(committed, p.app.session.active().unwrap().revision);

    let drag = |p: &mut Panel| {
        p.app.session.begin_interaction("Move").unwrap();
        p.app.session.preview("transform.move", json!({"ids": [id], "dx": 300, "dy": 400})).unwrap();
        assert_ne!(p.app.session.active().unwrap().revision, committed, "the preview has a revision of its own");
        p.settle();
    };
    let cancels: [(&str, fn(&mut Panel, u64)); 2] = [
        ("cancelled", |p, _| p.app.session.cancel_interaction()),
        ("cancelled from another document", |p, uid| {
            p.app.run("file.new", json!({})).unwrap();
            p.app.session.cancel_interaction_of(uid);
            p.app.session.set_active(0);
        }),
    ];
    for (how, cancel) in cancels {
        drag(&mut p);
        assert!(p.first_page() == (committed, picture.clone()), "{how}: during the preview");
        cancel(&mut p, uid);
        p.frame();
        assert_eq!(p.app.session.active().unwrap().revision, committed, "{how}");
        assert!(p.first_page() == (committed, picture.clone()), "{how}: in the first frame after it");
    }

    // A size the panel first shows during the preview.
    drag(&mut p);
    p.app.ui.pages_panel.page_size = IconSize::Large;
    p.settle();
    let large = p.first_page();
    p.app.session.cancel_interaction();
    // Drawn afresh from the committed document, it is the same picture.
    THUMBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut().unwrap().retain(|key, _| key.0 != uid);
    p.settle();
    assert!(p.first_page() == large, "the size first shown during the preview");
    p.app.ui.pages_panel.page_size = small;
    p.settle();

    // Committed, the change shows; undone, the picture is the first one again.
    drag(&mut p);
    p.app.session.commit_interaction().unwrap();
    p.settle();
    let (moved, moved_picture) = p.first_page();
    assert_eq!(moved, p.app.session.active().unwrap().revision);
    assert!(moved_picture != picture, "the committed move shows");
    p.app.run("edit.undo", json!({})).unwrap();
    p.settle();
    assert!(p.first_page().1 == picture, "undo brings the first picture back");
}
