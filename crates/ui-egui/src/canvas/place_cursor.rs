//! The loaded place cursor's image count, drawn beside the thumbnail's badge.

use super::{Color32, DesignApp, Pos2, Rect, Stroke, StrokeKind, Tokens, pos2, vec2};

/// Longest side of a loaded place cursor preview card, in points.
const TEXT_PREVIEW_SIZE: egui::Vec2 = vec2(128.0, 88.0);

/// Several items loaded: how many, beside the preview's badge ("(6)"), navy with a white rim so
/// it reads over any picture or page.
pub(super) fn draw_loaded_count(app: &DesignApp, painter: &egui::Painter, badge: Rect) {
    let loaded = app.session.loaded.is_some().then(|| app.session.loaded_queue.len().saturating_add(1));
    let Some(label) = loaded_count_label(loaded) else { return };
    let at: Pos2 = pos2(badge.max.x + 6.0, badge.center().y);
    let font = crate::theme::semibold(15.0);
    for d in [vec2(-1.0, 0.0), vec2(1.0, 0.0), vec2(0.0, -1.0), vec2(0.0, 1.0)] {
        painter.text(at + d, egui::Align2::LEFT_CENTER, &label, font.clone(), Color32::WHITE);
    }
    painter.text(at, egui::Align2::LEFT_CENTER, label, font, Color32::from_rgb(25, 35, 100));
}

/// The loaded place cursor's text preview card: an opaque panel card hanging from the pointer with
/// a corner text badge, an optional item count "(N)", and the clipped snippet of the loaded text.
///
/// The card itself is a non-focusable pointer-following painter overlay; its accessible name and
/// queue state are exposed on the canvas AccessKit node in [`super::show`] and announced via the
/// polite live region on `place.cycle`, `place.skip`, and `place.cancel`.
pub(super) fn draw_loaded_text_preview(app: &DesignApp, painter: &egui::Painter, p: Pos2, loaded: &designcraft_engine::LoadedText, t: &Tokens) {
    let r = Rect::from_min_size(p + vec2(2.0, 2.0), TEXT_PREVIEW_SIZE);
    painter.rect_filled(r, 2.0, t.panel);
    painter.rect_stroke(r, 2.0, Stroke::new(1.0, t.text_dim), StrokeKind::Inside);

    let badge = Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(16.0, 12.0));
    painter.rect_filled(badge, 2.0, super::marks::MEASURE_BG);
    let ink = Stroke::new(1.2, super::marks::MEASURE_TEXT);
    for (dy, w) in [(3.5, 10.0), (6.0, 10.0), (8.5, 6.5)] {
        painter.line_segment([pos2(badge.min.x + 3.0, badge.min.y + dy), pos2(badge.min.x + 3.0 + w, badge.min.y + dy)], ink);
    }
    draw_loaded_count(app, painter, badge);

    if !loaded.preview.is_empty() {
        let text_rect = Rect::from_min_max(pos2(r.min.x + 6.0, badge.max.y + 5.0), r.max - vec2(6.0, 6.0));
        if text_rect.is_positive() {
            let galley =
                painter.fonts_mut(|f| f.layout(loaded.preview.clone(), egui::FontId::proportional(10.0), t.text, text_rect.width().max(1.0)));
            painter.with_clip_rect(text_rect).galley(text_rect.min, galley, t.text);
        }
    }
}

/// Accessible label and queue position for the currently loaded place-cursor item, if any.
pub(super) fn loaded_cursor_status(app: &DesignApp) -> Option<String> {
    let loaded = app.session.loaded.as_ref()?;
    let lang = &app.ui.language;
    let remaining = app.session.loaded_queue.len().saturating_add(1);
    let name = app.session.active().map(|st| loaded.name(&st.doc)).unwrap_or("");
    let kind = match loaded {
        designcraft_engine::LoadedPlace::Graphic(_) => crate::i18n::tr(lang, "Image"),
        designcraft_engine::LoadedPlace::Text(_) => crate::i18n::tr(lang, "Text"),
    };
    let label = if name.is_empty() { kind } else { name };
    Some(format!("{}: {label} (1/{remaining})", crate::i18n::tr(lang, "Loaded for placement")))
}

/// Announce the active place-cursor item (or cancellation when emptied) through the polite live region.
pub(crate) fn announce_loaded_cursor(app: &DesignApp) {
    let Some(ctx) = &app.egui_ctx else { return };
    let message = loaded_cursor_status(app).unwrap_or_else(|| crate::i18n::tr(&app.ui.language, "Placement cancelled").to_string());
    craft_ui::runtime::access::announce(ctx, message, craft_ui::runtime::access::Politeness::Polite);
}

/// The count the loaded place cursor shows, as InDesign's "(6)": only when more than one item
/// is loaded.
pub(super) fn loaded_count_label(loaded: Option<usize>) -> Option<String> {
    loaded.filter(|n| *n > 1).map(|n| format!("({n})"))
}

#[cfg(test)]
mod tests {
    use crate::theme::{Brightness, Tokens};
    use serde_json::json;

    fn composite_over(fg: egui::Color32, bg: egui::Color32) -> egui::Color32 {
        let a = fg.a() as f32 / 255.0;
        let mix = |f: u8, b: u8| ((f as f32) * a + (b as f32) * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
        egui::Color32::from_rgb(mix(fg.r(), bg.r()), mix(fg.g(), bg.g()), mix(fg.b(), bg.b()))
    }

    fn luminance(c: egui::Color32) -> f32 {
        let lin = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    fn collect_texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_texts(s, out);
                }
            }
            _ => {}
        }
    }

    /// The loaded cursor counts the items as InDesign's "(6)", and shows no count for the last
    /// one or with nothing loaded.
    #[test]
    fn the_loaded_cursor_counts_several_images() {
        assert_eq!(super::loaded_count_label(Some(6)).as_deref(), Some("(6)"));
        assert_eq!(super::loaded_count_label(Some(1)), None);
        assert_eq!(super::loaded_count_label(None), None);
    }

    /// The loaded text preview card meets contrast targets across all UI brightness themes.
    #[test]
    fn loaded_text_preview_meets_contrast_in_every_brightness() {
        for b in Brightness::ALL {
            let t = Tokens::for_brightness(b);
            assert!(contrast(t.text, t.panel) >= 4.5, "{b:?}: text on panel");
            assert!(contrast(t.text_dim, t.panel) >= 3.0, "{b:?}: card border on panel");
            let badge_bg = composite_over(super::super::marks::MEASURE_BG, t.panel);
            assert!(contrast(super::super::marks::MEASURE_TEXT, badge_bg) >= 4.5, "{b:?}: badge ink on badge bg");
        }
    }

    /// Rendering the loaded text preview draws the preview snippet and the "(2)" count badge.
    #[test]
    fn loaded_text_preview_renders_snippet_and_count_badge() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let files = json!([
            {"base64": designcraft_engine::cmd::base64_encode(b"First paragraph snippet"), "name": "one.txt"},
            {"base64": designcraft_engine::cmd::base64_encode(b"Second story"), "name": "two.txt"}
        ]);
        app.run("place.load", json!({"files": files})).unwrap();
        let Some(designcraft_engine::LoadedPlace::Text(lt)) = app.session.loaded.clone() else {
            panic!("expected loaded text");
        };
        let t = Tokens::for_brightness(Brightness::MediumDark);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            super::draw_loaded_text_preview(&app, ui.painter(), super::pos2(40.0, 40.0), &lt, &t);
        });
        output.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        assert!(texts.iter().any(|s| s.contains("First paragraph snippet")), "{texts:?}");
        assert!(texts.iter().any(|s| s == "(2)"), "{texts:?}");
    }

    /// Cycling and skipping loaded text announce the current file and remaining count through the
    /// live region, and expose the active item on the canvas AccessKit node.
    #[test]
    fn place_cycle_and_skip_announce_loaded_text_and_update_canvas_label() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let files = json!([
            {"base64": designcraft_engine::cmd::base64_encode(b"Alpha"), "name": "alpha.txt"},
            {"base64": designcraft_engine::cmd::base64_encode(b"Beta"), "name": "beta.txt"}
        ]);
        app.run("place.load", json!({"files": files})).unwrap();

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        app.egui_ctx = Some(ctx.clone());

        let run_canvas = |app: &mut crate::DesignApp, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| crate::canvas::show(app, ui));
                crate::canvas::take_key_focus(app, ui.ctx());
            });
            out.textures_delta.clear();
            let announcements = craft_ui::runtime::frame::take_output(&ctx).announcements;
            let labels: Vec<String> =
                out.platform_output.accesskit_update.into_iter().flat_map(|u| u.nodes).filter_map(|(_, n)| n.label().map(str::to_string)).collect();
            (announcements, labels)
        };

        // Initial pass exposes the loaded item on the canvas AccessKit node and focuses the canvas.
        let (_, labels) = run_canvas(&mut app, vec![]);
        assert!(labels.iter().any(|l| l.contains("alpha.txt") && l.contains("1/2")), "{labels:?}");

        // ArrowRight cycles to beta.txt and announces it via the live region.
        let (announced, labels) = run_canvas(
            &mut app,
            vec![egui::Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        );
        assert!(announced.iter().any(|a| a.contains("beta.txt") && a.contains("1/2")), "{announced:?}");
        assert!(labels.iter().any(|l| l.contains("beta.txt") && l.contains("1/2")), "{labels:?}");

        // Escape skips beta.txt, advancing to alpha.txt (1/1), and announces it.
        let (announced, labels) = run_canvas(
            &mut app,
            vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        );
        assert!(announced.iter().any(|a| a.contains("alpha.txt") && a.contains("1/1")), "{announced:?}");
        assert!(labels.iter().any(|l| l.contains("alpha.txt") && l.contains("1/1")), "{labels:?}");

        // Direct command place.skip on the last item announces cancellation.
        app.run("place.skip", json!({})).unwrap();
        let announced = craft_ui::runtime::frame::take_output(&ctx).announcements;
        assert!(announced.iter().any(|a| a == "Placement cancelled"), "{announced:?}");
    }
}
