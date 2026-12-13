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
pub(super) fn draw_loaded_text_preview(app: &DesignApp, painter: &egui::Painter, p: Pos2, loaded: &designcraft_engine::LoadedText, t: &Tokens) {
    let r = Rect::from_min_size(p + vec2(2.0, 2.0), TEXT_PREVIEW_SIZE);
    painter.rect_filled(r, 2.0, t.panel);
    painter.rect_stroke(r, 2.0, Stroke::new(1.0, t.text_dim), StrokeKind::Inside);

    let badge = Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(16.0, 12.0));
    painter.rect_filled(badge, 2.0, t.measure_bg);
    let ink = Stroke::new(1.2, t.measure_text);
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
            let badge_bg = composite_over(t.measure_bg, t.panel);
            assert!(contrast(t.measure_text, badge_bg) >= 4.5, "{b:?}: badge ink on badge bg");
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
}
