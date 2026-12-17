//! History panel: one row per undo state, with step, clear, delete and New Document buttons below.

use egui::{Sense, Stroke, vec2};
use serde_json::{Value, json};

use crate::DesignApp;
use crate::theme::Tokens;

/// The list of states. The footer stays put while the list scrolls.
pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    let lang = app.ui.language.clone();
    let value = match app.session.execute("document.history.states", &json!({})) {
        Ok(value) => value,
        Err(_) => {
            dim(ui, &t, crate::i18n::tr(&lang, "No document"));
            return;
        }
    };
    let current = value.get("current").and_then(Value::as_u64).unwrap_or(0);
    let Some(states) = value.get("states").and_then(Value::as_array) else {
        dim(ui, &t, crate::i18n::tr(&lang, "No document"));
        return;
    };
    let footer_h = 56.0;
    let list_h = (ui.available_height() - footer_h).max(48.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(list_h).show(ui, |ui| {
        for state in states {
            let index = state.get("index").and_then(Value::as_u64).unwrap_or(0);
            let raw = state.get("label").and_then(Value::as_str).unwrap_or("");
            let kind = state.get("kind").and_then(Value::as_str).unwrap_or("action");
            let future = state.get("future").and_then(Value::as_bool).unwrap_or(false);
            let selected = state.get("current").and_then(Value::as_bool).unwrap_or(false);
            let owned = raw.to_string();
            let shown = if kind == "file" { owned } else { crate::i18n::tr(&lang, &owned).to_string() };
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
            response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, shown.clone()));
            if selected {
                ui.painter().rect_filled(rect, 2.0, t.row_selected);
            } else if response.hovered() {
                ui.painter().rect_filled(rect, 2.0, t.hover);
            }
            let icon = egui::Rect::from_min_size(rect.min + vec2(4.0, 3.0), vec2(16.0, 16.0));
            let color = if future {
                t.text_dim
            } else if selected {
                t.text_strong
            } else {
                t.text
            };
            crate::icons::paint(ui.painter(), icon, "panel-history", if future { t.text_disabled } else { t.icon });
            crate::rtl::paint(
                ui.painter(),
                rect.left_center() + vec2(24.0, 0.0),
                egui::Align2::LEFT_CENTER,
                &shown,
                egui::FontId::proportional(12.0),
                color,
            );
            if response.clicked()
                && let Err(error) = app.run("edit.history.go", json!({"index": index}))
            {
                app.status_error("History", error);
            }
        }
    });
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment([line.left_center(), line.right_center()], Stroke::new(1.0, t.border));
    let (can_back, can_forward, has_doc) = match app.session.active() {
        Some(st) => (!st.history.undo.is_empty(), !st.history.redo.is_empty(), true),
        None => (false, false, false),
    };
    let steps = [
        ("Step Backward", can_back, "edit.undo", json!({})),
        ("Step Forward", can_forward, "edit.redo", json!({})),
        ("Clear History", can_back || can_forward, "edit.history.clear", json!({})),
        ("Delete", current > 0, "edit.history.delete", json!({"index": current})),
        ("New Document", has_doc, "edit.history.newDocument", json!({})),
    ];
    ui.horizontal_wrapped(|ui| {
        for (label, enabled, id, params) in steps {
            let text = crate::i18n::tr(&lang, label).to_string();
            let mut button = ui.add_enabled(enabled, egui::Button::new(crate::rtl::widget(ui, &text)).small());
            button = button.on_hover_text(text);
            if button.clicked()
                && let Err(error) = app.run(id, params)
            {
                app.status_error("History", error);
            }
        }
    });
}

fn dim(ui: &mut egui::Ui, t: &Tokens, text: &str) {
    ui.label(egui::RichText::new(text).color(t.text_dim));
}
