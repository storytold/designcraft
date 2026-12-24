//! History panel: one row per undo state, with step, clear, delete and New Document buttons below.

use egui::{Sense, Stroke, vec2};
use serde_json::{Value, json};

use crate::DesignApp;
use crate::theme::Tokens;

const ROW_H: f32 = 22.0;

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
    // The footer's height as drawn last frame (before the first frame, about two rows of buttons): the list takes the
    // rest, and the footer, drawn after it, keeps its place in the Tab order.
    let footer_id = ui.scope_id().with("history-footer-height");
    let estimate = 2.0 * (ui.spacing().interact_size.y + ui.spacing().item_spacing.y) + 1.0;
    let footer_h = ui.data(|d| d.get_temp::<f32>(footer_id)).unwrap_or(estimate);
    let spacing = ui.spacing().item_spacing.y;
    let room = ui.available_height();
    if ui.is_sizing_pass() || craft_ui_widgets::runtime::measure::active(ui.ctx()) || !room.is_finite() {
        // The dock measures the panel: a flyout in endless room, to be as tall as its content (every row and the footer as
        // drawn), a floating group in the room it may take, which the list fills. Nothing is laid out here: in endless
        // room the whole list fits, which would set its scroll position back to the start, and the footer's rows are
        // shorter in a measuring pass than on screen.
        let content = states.len() as f32 * (ROW_H + spacing) + footer_h;
        ui.allocate_space(vec2(ui.available_width(), if room.is_finite() { room } else { content }));
        return;
    }
    let list_h = room - footer_h - spacing;
    if list_h >= ROW_H {
        body(app, ui, states, current, list_h, footer_id, footer_h);
    } else {
        // A footer wrapped onto rows that leave the list less than one row (the panel's minimum size): the panel
        // scrolls, the list keeps one row, and the footer still follows it.
        egui::ScrollArea::vertical().id_salt("history-panel").auto_shrink([false, false]).show(ui, |ui| {
            body(app, ui, states, current, ROW_H, footer_id, footer_h);
        });
    }
}

/// The list of states at `list_h` points, then the footer; `footer_h` is the footer's height as drawn last frame,
/// kept at `footer_id`.
fn body(app: &mut DesignApp, ui: &mut egui::Ui, states: &[Value], current: u64, list_h: f32, footer_id: egui::Id, footer_h: f32) {
    let t = Tokens::get(ui.ctx());
    let lang = app.ui.language.clone();
    egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(list_h).min_scrolled_height(ROW_H).show(ui, |ui| {
        for state in states {
            let index = state.get("index").and_then(Value::as_u64).unwrap_or(0);
            let raw = state.get("label").and_then(Value::as_str).unwrap_or("");
            let kind = state.get("kind").and_then(Value::as_str).unwrap_or("action");
            let future = state.get("future").and_then(Value::as_bool).unwrap_or(false);
            let selected = state.get("current").and_then(Value::as_bool).unwrap_or(false);
            let owned = raw.to_string();
            let shown = if kind == "file" { owned } else { crate::i18n::tr(&lang, &owned).to_string() };
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
            // An undone state says so in its name: the dimmed colour alone would not reach a screen reader.
            let name = if future { format!("{shown} ({})", crate::i18n::tr(&lang, "undone")) } else { shown.clone() };
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, name.clone()));
            if response.gained_focus() {
                response.scroll_to_me(None);
            }
            if selected {
                ui.painter().rect_filled(rect, 2.0, t.row_selected);
            } else if response.hovered() {
                ui.painter().rect_filled(rect, 2.0, t.hover);
            }
            if response.has_focus() {
                ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
            }
            let icon = egui::Rect::from_min_size(rect.min + vec2(4.0, 3.0), vec2(16.0, 16.0));
            let color = if future {
                t.text_dim
            } else if selected {
                t.text_strong
            } else {
                t.text
            };
            crate::icons::paint_in(ui, ui.painter(), icon, "panel-history", if future { t.text_disabled } else { t.icon });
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
    let footer_top = ui.cursor().min.y;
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
            // At the minimum panel size the footer can sit below the visible area.
            if button.gained_focus() {
                button.scroll_to_me(None);
            }
            if button.clicked()
                && let Err(error) = app.run(id, params)
            {
                app.status_error("History", error);
            }
        }
    });
    let drawn = ui.cursor().min.y - footer_top;
    if (drawn - footer_h).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(footer_id, drawn));
        ui.ctx().request_repaint();
    }
}

fn dim(ui: &mut egui::Ui, t: &Tokens, text: &str) {
    ui.label(egui::RichText::new(text).color(t.text_dim));
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::DesignApp;
    use crate::dialogs::table_layout_kit::{panel_harness, steps};
    use egui_kittest::kittest::Queryable as _;

    /// A narrow panel wraps the footer's buttons onto more rows; the list gives up the room, so every button stays in
    /// the panel while the list is longer than it; at the panel's minimum size the panel scrolls to them.
    #[test]
    fn a_narrow_panel_keeps_every_footer_button_inside_it() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        for k in 0..20 {
            app.run("frame.create", json!({"rect": [10 + k * 5, 10, 50 + k * 5, 50]})).unwrap();
        }
        let size = egui::vec2(110.0, 260.0);
        let mut h = panel_harness(app, size, super::show);
        steps(&mut h, 3);
        let step_back = h.get_by_label("Step Backward").rect();
        let new_document = h.get_by_label("New Document").rect();
        assert!(new_document.min.y > step_back.max.y, "the buttons wrapped onto more than one row");
        assert!(new_document.max.y <= size.y, "New Document at {new_document:?} is inside the {size:?} panel");

        // The panel's minimum size (`SizeLimits::at_least` in `panel_docking`).
        let app = std::mem::replace(h.state_mut(), DesignApp::new(designcraft_engine::Session::new(), crate::Services::default()));
        let size = egui::vec2(220.0, 80.0);
        let mut h = panel_harness(app, size, super::show);
        steps(&mut h, 3);
        // The footer's rows don't all fit: the panel scrolls to the last of them.
        h.hover_at(egui::pos2(size.x / 2.0, size.y - 12.0));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        steps(&mut h, 10);
        let new_document = h.get_by_label("New Document").rect();
        assert!(new_document.max.y <= size.y, "New Document at {new_document:?} is inside the {size:?} panel");
    }
}
