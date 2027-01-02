use super::{Align, DesignApp, Stroke, Tokens, Unit, panels};
#[cfg(test)]
use super::{NumField, Sense, icons, vec2};
use crate::selection_context::{TableContext, control_bar_mode, settle_table_choice, table_context};
use crate::state::ControlBarMode;

mod table;

/// Two-row context-sensitive Control panel.
pub fn control_bar(app: &mut DesignApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    settle_table_choice(app);
    let mode = control_bar_mode(app);
    let in_table = table_context(app);
    let chosen = std::mem::take(&mut app.ui.control_bar_mode_chosen);
    let last = app.ui.control_bar_last_mode.replace(mode);
    let changed = last.is_some_and(|last| last != mode);
    // Page mode follows the tool, and a mode the user picked speaks through its own button's state.
    if changed && !chosen && last != Some(ControlBarMode::Page) {
        announce_mode(app, ui.ctx(), mode);
    }
    let panel = match app.ui.control_bar_dock {
        crate::ControlBarDock::Top => egui::Panel::top("control_bar"),
        crate::ControlBarDock::Bottom => egui::Panel::bottom("control_bar"),
    };
    panel
        .exact_size(59.0)
        .frame(
            egui::Frame::NONE.fill(t.panel).inner_margin(egui::Margin { left: 8, right: 8, top: 5, bottom: 3 }).stroke(Stroke::new(1.0, t.divider)),
        )
        .show(ui, |ui| {
            const MENU_W: f32 = 24.0;
            const MENU_GAP: f32 = 4.0;
            let full = ui.available_rect_before_wrap();
            let rtl = ui.ctx().global_style().right_to_left;
            let (scroll_rect, menu_rect) = if full.width() > MENU_W + MENU_GAP {
                if rtl {
                    let menu = egui::Rect::from_min_max(full.min, egui::pos2(full.min.x + MENU_W, full.max.y));
                    let scroll = egui::Rect::from_min_max(egui::pos2(menu.max.x + MENU_GAP, full.min.y), full.max);
                    (scroll, Some(menu))
                } else {
                    let menu = egui::Rect::from_min_max(egui::pos2(full.max.x - MENU_W, full.min.y), full.max);
                    let scroll = egui::Rect::from_min_max(full.min, egui::pos2(menu.min.x - MENU_GAP, full.max.y));
                    (scroll, Some(menu))
                }
            } else {
                (full, None)
            };
            // Wider than the window: the bar scrolls sideways.
            let mut scroll_ui = ui.new_child(egui::UiBuilder::new().id_salt("control_bar_content").max_rect(scroll_rect));
            crate::widgets::overflow_scrolling(&mut scroll_ui);
            egui::ScrollArea::horizontal().id_salt("control_bar_scroll").auto_shrink([false, true]).show(&mut scroll_ui, |ui| {
                ui.horizontal_top(|ui| match (mode, in_table) {
                    (ControlBarMode::Page, _) => control_page(app, ui),
                    (ControlBarMode::Table, Some(at)) => control_table(app, ui, at),
                    (ControlBarMode::Text | ControlBarMode::Table, _) => control_text(app, ui, in_table),
                    (ControlBarMode::Object, _) => crate::object_control::show(app, ui),
                });
            });
            if std::mem::take(&mut app.ui.control_bar_focus_pending) {
                focus_first_control(&scroll_ui, scroll_rect, rtl);
            }
            if let Some(menu_rect) = menu_rect {
                control_bar_menu(app, ui, menu_rect, mode, in_table);
            }
            if changed {
                return_focus_if_gone(ui, full);
            }
            ui.advance_cursor_after_rect(full);
        });
}

/// Moves keyboard focus to the first focusable control drawn in `area` this pass: the top row's start-most one.
fn focus_first_control(ui: &egui::Ui, area: egui::Rect, rtl: bool) {
    let layer = ui.layer_id();
    let first = ui.ctx().viewport(|v| {
        v.this_pass
            .widgets
            .get_layer(layer)
            .filter(|w| w.sense.is_focusable() && area.contains(w.rect.center()))
            .map(|w| (w.id, w.rect.min.y.round(), if rtl { -w.rect.max.x } else { w.rect.min.x }))
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))
            .map(|w| w.0)
    });
    if let Some(id) = first {
        ui.memory_mut(|m| m.request_focus(id));
    }
}

/// Says which controls the bar shows after the selection changed them, in the status live region.
fn announce_mode(app: &DesignApp, ctx: &egui::Context, mode: ControlBarMode) {
    use craft_ui_widgets::contract::{Politeness, announce};
    let text = match mode {
        ControlBarMode::Table => "Table controls",
        ControlBarMode::Text => "Text controls",
        ControlBarMode::Object => "Object controls",
        ControlBarMode::Page => return,
    };
    announce(ctx, crate::i18n::tr(&app.ui.language, text).to_owned(), Politeness::Polite);
}

/// After a mode change, a bar control that held the keyboard and is no longer drawn gives it up, so the canvas takes
/// it at the end of the pass (`canvas::take_key_focus`) instead of the keyboard going nowhere.
fn return_focus_if_gone(ui: &egui::Ui, bar: egui::Rect) {
    let layer = ui.layer_id();
    let Some(focused) = ui.memory(|m| m.focused()) else { return };
    let gone = ui.ctx().viewport(|v| {
        let was_in_bar = v.prev_pass.widgets.get(focused).is_some_and(|w| w.layer_id == layer && bar.y_range().contains(w.rect.center().y));
        was_in_bar && v.this_pass.widgets.get(focused).is_none()
    });
    if gone {
        ui.memory_mut(|m| m.surrender_focus(focused));
    }
}

fn control_bar_menu(app: &mut DesignApp, ui: &mut egui::Ui, menu_rect: egui::Rect, mode: ControlBarMode, in_table: Option<TableContext>) {
    use crate::ControlBarDock;
    use craft_theme::ControlSize;
    use craft_ui_widgets::buttons::IconButton;
    use craft_ui_widgets::contract::{PopupKind, Props as _, Show as _, ShowContainer as _, Trigger};
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::primitives::IconSpec;

    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    let label = tr("Control Panel Menu");
    let button_rect = egui::Rect::from_center_size(menu_rect.center(), egui::vec2(24.0, 24.0));
    let opener = IconButton::new(IconSpec::svg(crate::icons::id("menu")))
        .id(egui::Id::unique("control-bar-menu-button"))
        .size(ControlSize::Sm)
        .label(label.clone())
        .tooltip(label.clone())
        .popup(PopupKind::Menu)
        .show_at(ui, button_rect);
    let current = app.ui.control_bar_dock;
    let text_controls = mode == ControlBarMode::Text;
    let table_controls = mode == ControlBarMode::Table;
    let para_mode = app.ui.control_bar_para_mode;
    let mut picked = None;
    let mut picked_mode = None;
    let mut picked_dialog = None;
    let _ = Menu::new(label).id(egui::Id::unique("control-bar-menu")).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
        for (dock, item_label) in [(ControlBarDock::Top, "Dock at Top"), (ControlBarDock::Bottom, "Dock at Bottom")] {
            if MenuItem::new(tr(item_label)).id_salt(("control_bar_dock", dock.id())).radio_mark(current == dock).show(ui).ran {
                picked = Some(dock);
            }
        }
        if text_controls || table_controls {
            ui.separator();
            for (paragraph, item_label) in [(false, "Character Formatting Controls"), (true, "Paragraph Formatting Controls")] {
                let on = text_controls && para_mode == paragraph;
                if MenuItem::new(tr(item_label)).id_salt(("control_bar_mode", paragraph)).radio_mark(on).show(ui).ran {
                    picked_mode = Some(if paragraph { "paragraph" } else { "character" });
                }
            }
            if in_table.is_some()
                && MenuItem::new(tr("Table Formatting Controls")).id_salt(("control_bar_mode", "table")).radio_mark(table_controls).show(ui).ran
            {
                picked_mode = Some("table");
            }
        }
        if in_table.is_some() && (text_controls || table_controls) {
            ui.separator();
            for (command, item_label) in [("app.tableOptionsDialog", "Table Options…"), ("app.cellOptionsTextDialog", "Cell Options…")] {
                if MenuItem::new(tr(item_label))
                    .id_salt(("control_bar_table_extra", command))
                    .enabled(crate::menus::enabled(app, command))
                    .show(ui)
                    .ran
                {
                    picked_dialog = Some(command);
                }
            }
        }
        if text_controls {
            ui.separator();
            for (command, item_label) in [
                ("app.bulletsNumberingDialog", "Bullets and Numbering…"),
                ("app.justificationDialog", "Justification…"),
                ("app.keepOptionsDialog", "Keep Options…"),
                ("app.spanColumnsDialog", "Span Columns…"),
            ] {
                if MenuItem::new(tr(item_label))
                    .id_salt(("control_bar_text_extra", command))
                    .enabled(crate::menus::enabled(app, command))
                    .show(ui)
                    .ran
                {
                    picked_dialog = Some(command);
                }
            }
        }
    });
    if let Some(dock) = picked {
        let _ = app.run("window.controlBarDock", serde_json::json!({"dock": dock.id()}));
    }
    if let Some(mode) = picked_mode {
        let _ = app.run("window.controlBarMode", serde_json::json!({"mode": mode}));
    }
    // A dialog item with no text to act on says so on the status line (a UI command's error
    // doesn't reach it by itself).
    if let Some(command) = picked_dialog
        && let Err(e) = app.run(command, serde_json::json!({}))
    {
        app.status(crate::i18n::tr(&app.ui.language, &e).to_string());
    }
}

/// The Control panel with the Page tool, as InDesign's: reference point, X/Y, W/H, page-size
/// preset, orientation, Liquid Page Rule and Show Parent Page Overlay, for
/// the page the Page tool selected (else the page in view). W/H keep the reference point in place.
pub(super) fn control_page(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::page(app, ui);
}

/// The Control panel's font sizes (and leadings), as InDesign lists them.
const SIZES: &[f64] = &[6.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 18.0, 24.0, 30.0, 36.0, 48.0, 60.0, 72.0];

/// The Control panel's tracking values (1/1000 em).
const TRACKING: &[f64] = &[-100.0, -75.0, -50.0, -25.0, -10.0, -5.0, 0.0, 5.0, 10.0, 25.0, 50.0, 75.0, 100.0, 200.0];

/// An icon and a field after it, as the Control panel lays its fields out.
#[cfg(test)]
pub(crate) fn icon_field(ui: &mut egui::Ui, icon: &str, tip: &str, field: NumField) -> Option<f64> {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    icons::paint_in(ui, ui.painter(), r, icon, t.icon);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tip));
    let label = resp.id;
    resp.on_hover_text(tip);
    field.spinner().labelled_by(label).show(ui)
}

/// The text Control panel, as InDesign's: A shows the Character Formatting Controls (font, size
/// and leading, the case and position buttons, kerning and tracking, the scales, baseline shift
/// and skew, the character style and language); ¶ the Paragraph Formatting Controls (alignment,
/// the indents, space before and after, the drop cap, the paragraph style, Hyphenate and Align to
/// Baseline Grid).
fn control_text(app: &mut DesignApp, ui: &mut egui::Ui, in_table: Option<TableContext>) {
    framework::text(app, ui, in_table);
}

/// The table Control panel: the mode strip, then the table's groups (`table::show`).
fn control_table(app: &mut DesignApp, ui: &mut egui::Ui, at: TableContext) {
    framework::mode_strip(app, ui, ControlBarMode::Table, Some(at));
    crate::object_control::framework::separator(ui);
    table::show(app, ui, at);
}

/// The page and text Control panel on the framework's components, in fixed two-row groups as the object panel's.
mod framework {
    use super::{Align, DesignApp, SIZES, TRACKING, Unit, panels};
    use crate::framework_transform::{self as kit, Length, Letters, Number, Quantity};
    use crate::object_control::HEIGHT;
    use crate::object_control::framework::{cell, separator};
    use crate::selection_context::TableContext;
    use crate::state::ControlBarMode;
    use egui::{Rect, Sense, Ui, vec2};
    use serde_json::{Value, json};

    /// The scales the Control panel lists (percent).
    const SCALES: &[f64] = &[25.0, 50.0, 75.0, 80.0, 90.0, 100.0, 110.0, 120.0, 125.0, 150.0, 200.0];

    /// A group of the panel `width` wide, its two rows drawn by `draw` in its rect.
    pub(super) fn group(ui: &mut Ui, key: &str, width: f32, draw: impl FnOnce(&mut Ui, Rect)) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
        ui.interact(rect, egui::Id::unique(("control_bar", key)), Sense::hover());
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("control_bar", key)).max_rect(rect));
        draw(&mut child, rect);
    }

    /// The id of the control `key` of the panel.
    pub(super) fn id(key: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
        egui::Id::unique(("control-bar", key))
    }

    /// The width a label takes in the panel's caption type, rounded up.
    pub(super) fn text_width(ui: &Ui, text: &str) -> f32 {
        ui.painter()
            .layout_no_wrap(text.to_owned(), egui::FontId::proportional(crate::widgets::LABEL_SIZE), egui::Color32::PLACEHOLDER)
            .size()
            .x
            .ceil()
    }

    /// The icon of a field and the field after it in row `row` of `rect`, as the native panel lays them: the value it
    /// committed this pass.
    fn icon_field(ui: &mut Ui, rect: Rect, row: usize, key: &str, artwork: &'static str, width: f32, n: Number<'_>) -> Option<f64> {
        let enabled = true;
        cell(ui, rect, 0.0, row, 22.0 + width, enabled, |ui, at| {
            let icon_at = Rect::from_min_size(at.min + vec2(0.0, 1.5), vec2(18.0, 18.0));
            let field_at = Rect::from_min_size(at.min + vec2(22.0, 0.0), vec2(width, at.height()));
            kit::icon_number(ui, icon_at, field_at, id(key), artwork, n).flatten()
        })
    }

    /// The Control panel with the Page tool: reference point, X/Y, W/H, page-size preset, orientation, Liquid Page
    /// Rule and Show Parent Page Overlay, for the page the Page tool selected (else the page in view).
    pub(super) fn page(app: &mut DesignApp, ui: &mut Ui) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let Some(st) = app.session.active() else { return };
        let units = st.doc.settings.horizontal_units;
        let Some((spread, page)) = crate::canvas::page_target(app) else { return };
        let Some(st) = app.session.active() else { return };
        let d = st.doc.clone();
        let Some(sp) = d.spread(spread) else { return };
        let Some(pg) = sp.pages.get(page).cloned() else { return };
        let n = match spread {
            designcraft_doc::SpreadRef::Doc(si) => Some(d.first_page_of_spread(si) + page + 1),
            _ => None,
        };
        let resize = |app: &mut DesignApp, params| {
            if let Some((cmd, params)) = designcraft_tools::layout::page_size_command(&d, spread, page, params) {
                let _ = app.run(cmd, params);
            }
        };
        // Reference point: W/H edits keep it in place.
        group(ui, "page_reference", 30.0, |ui, rect| {
            let proxy = Rect::from_center_size(rect.center(), vec2(27.0, 27.0));
            if let Some(p) = panels::properties::reference_point(ui, proxy, id("page_reference"), &lang, app.ui.ref_point) {
                app.ui.ref_point = p;
            }
        });
        let anchor = app.ui.ref_point.min(8);
        let (fx, fy) = ((anchor % 3) as f64 / 2.0, (anchor / 3) as f64 / 2.0);
        // The reference point's position: from the spine across, from the top down.
        let (x, y) = (pg.x - sp.spine_x() + fx * pg.width, fy * pg.height);
        group(ui, "page_xywh", 168.0, |ui, rect| {
            for (row, cells) in [[("X:", "x", x, false), ("W:", "width", pg.width, true)], [("Y:", "y", y, false), ("H:", "height", pg.height, true)]]
                .into_iter()
                .enumerate()
            {
                for (column, (caption, key, value, enabled)) in cells.into_iter().enumerate() {
                    let at = column as f32 * 88.0;
                    cell(ui, rect, at, row, 14.0, true, |ui, r| kit::caption(ui, Some(r), &tr(caption)));
                    let name = tr(caption).trim_end_matches([':', '：']).trim_end().to_owned();
                    // Pages don't move within their spread yet: X and Y show where the page is.
                    let committed = cell(ui, rect, at + 16.0, row, 64.0, enabled, |ui, r| {
                        kit::length_field(ui, r, id(("page", key)), &name, Length { value: Some(value), unit: units, range: None }, enabled).0
                    });
                    if let Some(v) = committed {
                        resize(app, json!({ key: v, "anchor": anchor }));
                    }
                }
            }
        });
        separator(ui);
        // Page-size preset and orientation.
        let size = (pg.width, pg.height);
        let landscape = size.0 > size.1;
        group(ui, "page_preset", 130.0, |ui, rect| {
            let cur = panels::properties::preset_name(size.0, size.1);
            let presets = panels::properties::PAGE_PRESETS;
            let choices: Vec<(usize, String)> = presets.iter().enumerate().map(|(k, (name, _, _))| (k, tr(name))).collect();
            let held = presets.iter().position(|(name, _, _)| *name == cur);
            let shown = tr(cur);
            let picked = cell(ui, rect, 0.0, 0, 130.0, true, |ui, r| {
                kit::choice(ui, Some(r), id("page_preset"), &tr("Page Size"), held, &choices, Some(shown.as_str()))
            });
            if let Some((_, w, h)) = picked.and_then(|k| presets.get(k)) {
                let (w, h) = if landscape { (*h, *w) } else { (*w, *h) };
                resize(app, json!({"width": w, "height": h, "anchor": anchor}));
            }
            for (k, (icon, tip, want)) in [("orient-portrait", "Portrait", false), ("orient-landscape", "Landscape", true)].into_iter().enumerate() {
                let on = landscape == want;
                if cell(ui, rect, k as f32 * 24.0, 1, 20.0, true, |ui, r| kit::icon_button(ui, r, id(icon), icon, &tr(tip), on)) && !on {
                    resize(app, json!({"width": size.1, "height": size.0, "anchor": anchor}));
                }
            }
        });
        separator(ui);
        group(ui, "page_rule", 150.0, |ui, rect| {
            let label = tr("Liquid Page Rule:");
            cell(ui, rect, 0.0, 0, 150.0, n.is_some(), |ui, r| kit::caption(ui, Some(r), &label));
            let rules = panels::interactive::LIQUID_RULES;
            let choices: Vec<(usize, String)> = rules.iter().enumerate().map(|(k, (_, l))| (k, tr(l))).collect();
            let held = rules.iter().position(|(r, _)| *r == pg.liquid);
            let shown = tr(panels::interactive::liquid_rule_label(pg.liquid));
            let picked = cell(ui, rect, 0.0, 1, 150.0, n.is_some(), |ui, r| {
                kit::choice(ui, Some(r), id("page_rule"), &label, held, &choices, Some(shown.as_str()))
            });
            if let Some((rule, _)) = picked.and_then(|k| rules.get(k))
                && *rule != pg.liquid
                && let Some(n) = n
            {
                let _ = app.run("liquid.pageRule", json!({"rule": rule, "pages": [n]}));
            }
        });
        separator(ui);
        let label = tr("Show Parent Page Overlay");
        let width = text_width(ui, &label) + 28.0;
        group(ui, "page_overlay", width, |ui, rect| {
            let toggled = cell(ui, rect, 0.0, 0, width, n.is_some(), |ui, r| {
                kit::check(ui, Some(r), id("page_overlay"), &label, pg.show_parent_overlay, n.is_some())
            });
            if let Some(overlay) = toggled
                && let Some(n) = n
            {
                let _ = app.run("layout.pageOptions", json!({"pages": [n], "showParentOverlay": overlay}));
            }
        });
    }

    /// The text Control panel: A shows the Character Formatting Controls, ¶ the Paragraph Formatting Controls, as the
    /// native panel's.
    pub(super) fn text(app: &mut DesignApp, ui: &mut Ui, in_table: Option<TableContext>) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let attrs = panels::text_attrs(app);
        let chars = attrs.as_ref().map(|a| a["chars"].clone()).unwrap_or_default();
        let para = attrs.as_ref().map(|a| a["para"].clone()).unwrap_or_default();
        let para_mode = app.ui.control_bar_para_mode;
        mode_strip(app, ui, ControlBarMode::Text, in_table);
        separator(ui);
        if para_mode {
            paragraph(app, ui, &attrs, &para, &tr);
        } else {
            character(app, ui, &attrs, &chars, &para, &tr);
            trailing_paragraph_groups(app, ui, &attrs, &para, &tr);
        }
    }

    /// The mode strip at the start of the text and table panels: A and ¶ in its first column and, in a table, the
    /// Table Formatting Controls button at the top of a second. The button of the `shown` mode is on.
    pub(super) fn mode_strip(app: &mut DesignApp, ui: &mut Ui, shown: ControlBarMode, in_table: Option<TableContext>) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let para_mode = app.ui.control_bar_para_mode;
        let text_shown = shown == ControlBarMode::Text;
        let mut picked = None;
        group(ui, "text_mode", if in_table.is_some() { 56.0 } else { 24.0 }, |ui, rect| {
            for (row, (mode, text, tip)) in
                [(false, "A", "Character Formatting Controls"), (true, "¶", "Paragraph Formatting Controls")].into_iter().enumerate()
            {
                let on = text_shown && para_mode == mode;
                let letters = Letters { text, struck: false };
                if cell(ui, rect, 0.0, row, 24.0, true, |ui, r| kit::letters_button(ui, r, id(("text_mode", row)), letters, &tr(tip), on)) {
                    picked = Some(if mode { "paragraph" } else { "character" });
                }
            }
            if in_table.is_some() {
                let label = tr("Table Formatting Controls");
                let on = shown == ControlBarMode::Table;
                if cell(ui, rect, 32.0, 0, 24.0, true, |ui, r| kit::icon_button(ui, r, id(("text_mode", "table")), "panel-table", &label, on)) {
                    picked = Some("table");
                }
            }
        });
        if let Some(mode) = picked {
            let _ = app.run("window.controlBarMode", json!({"mode": mode}));
        }
    }

    /// The Character Formatting Controls and the text commands they run.
    fn character(app: &mut DesignApp, ui: &mut Ui, attrs: &Option<Value>, chars: &Value, para: &Value, tr: &dyn Fn(&str) -> String) {
        group(ui, "font", 170.0, |ui, rect| {
            let fam = chars["fontFamily"].as_str().unwrap_or("").to_string();
            let sty = chars["fontStyle"].as_str().unwrap_or("").to_string();
            cell(ui, rect, 0.0, 0, 170.0, true, |ui, _| panels::font_family_picker(app, ui, &fam, 170.0));
            cell(ui, rect, 0.0, 1, 170.0, true, |ui, _| panels::font_style_picker(app, ui, &fam, &sty, egui::vec2(170.0, crate::widgets::FIELD_H)));
        });
        separator(ui);
        // Size and leading, each with the list of common values.
        group(ui, "size_leading", 106.0, |ui, rect| {
            let size_label = tr("Font Size");
            let size = Number::new(&size_label, chars["size"].as_f64(), Quantity::Points).presets(SIZES).range(0.1, 1296.0);
            if let Some(v) = icon_field(ui, rect, 0, "size", "font-size", 84.0, size) {
                let _ = app.run("type.char", json!({"attrs": {"size": v}}));
            }
            // Automatic leading shows its value in parentheses, as the native field does.
            let auto = chars["leading"]["kind"].as_str() != Some("points");
            let lead = if auto {
                chars["size"].as_f64().map(|s| s * para["autoLeading"].as_f64().unwrap_or(1.2))
            } else {
                chars["leading"]["value"].as_f64()
            };
            let lead = lead.map(|v| (v * 100.0).round() / 100.0);
            let lead_label = tr("Leading");
            let leading = Number::new(&lead_label, lead, Quantity::Points).presets(SIZES).range(0.0, 5000.0).derived(auto);
            if let Some(v) = icon_field(ui, rect, 1, if auto { "leading_auto" } else { "leading" }, "leading", 84.0, leading) {
                let _ = app.run("type.char", json!({"attrs": {"leading": {"kind": "points", "value": v}}}));
            }
        });
        separator(ui);
        // All Caps, Superscript, Underline / Small Caps, Subscript, Strikethrough.
        let caps = chars["capitalization"].as_str().unwrap_or("normal").to_string();
        let pos = chars["position"].as_str().unwrap_or("normal").to_string();
        let (ul, st) = (chars["underline"].as_bool().unwrap_or(false), chars["strikethrough"].as_bool().unwrap_or(false));
        let mut set = None;
        group(ui, "case", 76.0, |ui, rect| {
            let buttons: [[(&'static str, bool, bool, &str, Value); 3]; 2] = [
                [
                    ("TT", false, caps == "allCaps", "All Caps", json!({"capitalization": if caps == "allCaps" { "normal" } else { "allCaps" }})),
                    (
                        "T¹",
                        false,
                        pos == "superscript",
                        "Superscript",
                        json!({"position": if pos == "superscript" { "normal" } else { "superscript" }}),
                    ),
                    ("T̲", false, ul, "Underline", json!({"underline": !ul})),
                ],
                [
                    (
                        "small-caps",
                        false,
                        caps == "smallCaps",
                        "Small Caps",
                        json!({"capitalization": if caps == "smallCaps" { "normal" } else { "smallCaps" }}),
                    ),
                    ("T₁", false, pos == "subscript", "Subscript", json!({"position": if pos == "subscript" { "normal" } else { "subscript" }})),
                    ("T", true, st, "Strikethrough", json!({"strikethrough": !st})),
                ],
            ];
            for (row, buttons) in buttons.into_iter().enumerate() {
                for (k, (text, struck, on, tip, attrs)) in buttons.into_iter().enumerate() {
                    let tip = tr(tip);
                    let clicked = cell(ui, rect, k as f32 * 26.0, row, 24.0, true, |ui, r| {
                        // Small Caps has always been drawn, not lettered.
                        if text == "small-caps" {
                            kit::icon_button(ui, r, id(("case", row, k)), "small-caps", &tip, on)
                        } else {
                            kit::letters_button(ui, r, id(("case", row, k)), Letters { text, struck }, &tip, on)
                        }
                    });
                    if clicked {
                        set = Some(attrs);
                    }
                }
            }
        });
        if let Some(a) = set {
            let _ = app.run("type.char", json!({"attrs": a}));
        }
        separator(ui);
        group(ui, "kern_track", 114.0, |ui, rect| {
            let kerning = tr("Kerning");
            cell(ui, rect, 0.0, 0, 114.0, true, |ui, at| {
                kit::icon(ui, Rect::from_min_size(at.min + vec2(0.0, 1.5), vec2(18.0, 18.0)), "kerning", Some(kerning.as_str()), true);
                let field = Rect::from_min_size(at.min + vec2(22.0, 0.0), vec2(92.0, at.height()));
                panels::properties::kerning_field(app, ui, Some(field), id("kerning"), &chars["kerning"], None);
            });
            let tracking_label = tr("Tracking");
            let tracking = Number::new(&tracking_label, chars["tracking"].as_f64(), Quantity::Plain { decimals: 0 })
                .presets(TRACKING)
                .step(5.0)
                .range(-1000.0, 10000.0);
            if let Some(v) = icon_field(ui, rect, 1, "tracking", "tracking", 92.0, tracking) {
                let _ = app.run("type.char", json!({"attrs": {"tracking": v}}));
            }
        });
        separator(ui);
        let pct = |v: &Value| v.as_f64().map(|s| (s * 1000.0).round() / 10.0);
        group(ui, "scales", 106.0, |ui, rect| {
            for (row, key, icon, tip) in [(0, "vScale", "vscale", "Vertical Scale"), (1, "hScale", "hscale", "Horizontal Scale")] {
                let label = tr(tip);
                let n = Number::new(&label, pct(&chars[key]), Quantity::Percent).presets(SCALES).range(1.0, 1000.0);
                if let Some(v) = icon_field(ui, rect, row, key, icon, 84.0, n) {
                    let _ = app.run("type.char", json!({"attrs": {key: v / 100.0}}));
                }
            }
        });
        separator(ui);
        group(ui, "shift_skew", 98.0, |ui, rect| {
            let shift_label = tr("Baseline Shift");
            let shift = Number::new(&shift_label, chars["baselineShift"].as_f64(), Quantity::Points).range(-5000.0, 5000.0);
            if let Some(v) = icon_field(ui, rect, 0, "baselineShift", "baseline-shift", 76.0, shift) {
                let _ = app.run("type.char", json!({"attrs": {"baselineShift": v}}));
            }
            let skew_label = tr("Skew (False Italic)");
            let skew = Number::new(&skew_label, chars["skew"].as_f64(), Quantity::Degrees).range(-85.0, 85.0);
            if let Some(v) = icon_field(ui, rect, 1, "skew", "skew", 76.0, skew) {
                let _ = app.run("type.char", json!({"attrs": {"skew": v}}));
            }
        });
        separator(ui);
        // The character style, then the language.
        group(ui, "char_style_language", 150.0, |ui, rect| {
            let cs = attrs.as_ref().and_then(|a| a["characterStyle"].as_str()).unwrap_or(designcraft_doc::NO_CHAR_STYLE).to_string();
            let names: Vec<String> =
                app.session.active().map(|d| d.doc.styles.character.iter().map(|c| c.name.clone()).collect()).unwrap_or_default();
            let choices: Vec<(String, String)> = names.iter().map(|n| (n.clone(), crate::i18n::style_name(&app.ui.language, n).to_owned())).collect();
            let held = names.iter().find(|n| **n == cs).cloned();
            let shown = crate::i18n::style_name(&app.ui.language, &cs).to_owned();
            let label = tr("Character Style");
            let picked =
                cell(ui, rect, 0.0, 0, 150.0, true, |ui, r| kit::choice(ui, Some(r), id("char_style"), &label, held, &choices, Some(shown.as_str())));
            if let Some(n) = picked {
                let _ = app.run("style.character.apply", json!({"name": n}));
            }
            let language = chars["language"].as_str().unwrap_or("English: USA").to_string();
            cell(ui, rect, 0.0, 1, 150.0, true, |ui, r| panels::properties::language_select(app, ui, Some(r), id("language"), &language));
        });
    }

    /// The Paragraph Formatting Controls' groups, in the order the panel shows them: alignment (and the paragraph
    /// direction); the indents, spacing and drop cap; the lists; shading and border; the paragraph style.
    const PARA_GROUPS: usize = 5;

    /// The Paragraph Formatting Controls and the text commands they run.
    fn paragraph(app: &mut DesignApp, ui: &mut Ui, attrs: &Option<Value>, para: &Value, tr: &dyn Fn(&str) -> String) {
        for group in 0..PARA_GROUPS {
            if group > 0 {
                separator(ui);
            }
            paragraph_group_measured(app, ui, attrs, para, tr, group);
        }
    }

    /// The Paragraph Formatting Controls that fit after the Character Formatting Controls, as many whole groups as the
    /// panel's visible width leaves room for, so a wide window shows the alignment (and more) without switching to ¶.
    fn trailing_paragraph_groups(app: &mut DesignApp, ui: &mut Ui, attrs: &Option<Value>, para: &Value, tr: &dyn Fn(&str) -> String) {
        let right = ui.clip_rect().right();
        // The separator before each group and the spacing around it.
        let sep = 4.0 + 2.0 * ui.spacing().item_spacing.x;
        for group in 0..PARA_GROUPS {
            let known: Option<f32> = ui.data(|d| d.get_temp(group_width_id(app, attrs, para, group)));
            if known.is_some_and(|w| ui.cursor().min.x + sep + w > right) {
                break;
            }
            separator(ui);
            let end = paragraph_group_measured(app, ui, attrs, para, tr, group);
            // A group drawn before its width was known (or after it grew) that doesn't fit: lay the pass out again
            // without it.
            if end > right {
                ui.ctx().request_discard("the Control panel measured a paragraph group");
                break;
            }
        }
    }

    /// Where a group's width is kept: per interface language, since the labels set it (a width measured in another
    /// language would hide a group that fits, or show one that doesn't), and for alignment per whether the paragraph
    /// direction buttons show beside it.
    fn group_width_id(app: &DesignApp, attrs: &Option<Value>, para: &Value, group: usize) -> egui::Id {
        let direction = group == 0 && direction_shows(app, attrs, para);
        egui::Id::unique(("ctl_para_group_width", group, app.ui.language.as_str(), direction))
    }

    /// One of the [`PARA_GROUPS`], remembering its width for [`trailing_paragraph_groups`]: its right edge.
    fn paragraph_group_measured(
        app: &mut DesignApp,
        ui: &mut Ui,
        attrs: &Option<Value>,
        para: &Value,
        tr: &dyn Fn(&str) -> String,
        group: usize,
    ) -> f32 {
        let rect = ui.scope(|ui| paragraph_group(app, ui, attrs, para, tr, group)).response.rect;
        let key = group_width_id(app, attrs, para, group);
        ui.data_mut(|d| d.insert_temp(key, rect.width()));
        rect.right()
    }

    /// The paragraph group `group` of the [`PARA_GROUPS`] and the text commands it runs.
    fn paragraph_group(app: &mut DesignApp, ui: &mut Ui, attrs: &Option<Value>, para: &Value, tr: &dyn Fn(&str) -> String, group: usize) {
        match group {
            0 => alignment(app, ui, attrs, para, tr),
            1 => indents_and_drop_cap(app, ui, para, tr),
            2 => lists(app, ui, tr),
            3 => shading_and_border(app, ui, para, tr),
            _ => style_and_hyphenation(app, ui, attrs, para, tr),
        }
    }

    /// Whether the paragraph direction buttons show after alignment: under Show Right-to-Left Features, or for a
    /// right-to-left paragraph or one with right-to-left text.
    fn direction_shows(app: &DesignApp, attrs: &Option<Value>, para: &Value) -> bool {
        let rtl = para["direction"] == "rightToLeft";
        let rtl_text = attrs.as_ref().is_some_and(|a| a["rightToLeftText"] == true);
        crate::show_rtl_control(app, rtl || rtl_text)
    }

    /// The alignment buttons, then the paragraph direction where it shows.
    fn alignment(app: &mut DesignApp, ui: &mut Ui, attrs: &Option<Value>, para: &Value, tr: &dyn Fn(&str) -> String) {
        let cur: Align = serde_json::from_value(para["align"].clone()).unwrap_or_default();
        let mut align = None;
        group(ui, "align", 116.0, |ui, rect| {
            let rows: [&[(Align, &'static str)]; 2] = [
                &[
                    (Align::Left, "palign-left"),
                    (Align::Center, "palign-center"),
                    (Align::Right, "palign-right"),
                    (Align::TowardsSpine, "palign-spine-towards"),
                ],
                &[
                    (Align::LeftJustified, "palign-justify-left"),
                    (Align::CenterJustified, "palign-justify-center"),
                    (Align::RightJustified, "palign-justify-right"),
                    (Align::FullyJustified, "palign-justify-all"),
                    (Align::AwayFromSpine, "palign-spine-away"),
                ],
            ];
            for (row, buttons) in rows.into_iter().enumerate() {
                for (k, (a, icon)) in buttons.iter().copied().enumerate() {
                    if cell(ui, rect, k as f32 * 24.0, row, 20.0, true, |ui, r| kit::icon_button(ui, r, id(icon), icon, &tr(a.label()), cur == a)) {
                        align = Some(a);
                    }
                }
            }
        });
        if let Some(a) = align {
            let _ = app.run("type.para", json!({"attrs": {"align": a}}));
        }
        // Left-to-Right over Right-to-Left Paragraph Direction, right after alignment as in InDesign.
        let rtl = para["direction"] == "rightToLeft";
        if direction_shows(app, attrs, para) {
            let mut dir = None;
            group(ui, "direction", 48.0, |ui, rect| {
                for (row, (on, d)) in [(!rtl, "leftToRight"), (rtl, "rightToLeft")].into_iter().enumerate() {
                    let (icon, tip) = panels::properties::direction_icon(d);
                    if cell(ui, rect, 0.0, row, 24.0, !on, |ui, r| kit::icon_button(ui, r, id(icon), icon, &tr(tip), on)) {
                        dir = Some(d);
                    }
                }
            });
            if let Some(d) = dir {
                let _ = app.run("type.para", json!({"attrs": {"direction": d}, "mirrorAlign": true}));
            }
            separator(ui);
        }
    }

    /// The indents and space before and after, then the drop cap.
    fn indents_and_drop_cap(app: &mut DesignApp, ui: &mut Ui, para: &Value, tr: &dyn Fn(&str) -> String) {
        let units = app.session.active().map(|d| d.doc.settings.horizontal_units).unwrap_or(Unit::Picas);
        // The indents and space before and after, two per group.
        for (k, ((ia, ta, ka), (ib, tb, kb))) in [
            (("indent-left", "Left Indent", "leftIndent"), ("indent-first", "First Line Left Indent", "firstLineIndent")),
            (("indent-right", "Right Indent", "rightIndent"), ("indent-last", "Last Line Right Indent", "lastLineIndent")),
            (("space-before", "Space Before", "spaceBefore"), ("space-after", "Space After", "spaceAfter")),
        ]
        .into_iter()
        .enumerate()
        {
            let mut set = None;
            group(ui, &format!("indents{k}"), 106.0, |ui, rect| {
                for (row, (icon, tip, key)) in [(ia, ta, ka), (ib, tb, kb)].into_iter().enumerate() {
                    let min = if row == 0 { 0.0 } else { crate::panels::properties::para_field_min(key) };
                    let label = tr(tip);
                    let n = Number::new(&label, para[key].as_f64(), Quantity::Length(units)).range(min, 10_000.0);
                    if let Some(v) = icon_field(ui, rect, row, key, icon, 84.0, n) {
                        set = Some((key, v));
                    }
                }
            });
            if let Some((key, v)) = set {
                let _ = app.run("type.para", json!({"attrs": {key: v}}));
            }
            separator(ui);
        }
        // The drop cap's line and character counts.
        let mut drop = None;
        group(ui, "drop_cap", 86.0, |ui, rect| {
            for (row, (icon, tip, key, max)) in [
                ("drop-lines", "Drop Cap Number of Lines", "dropCapLines", designcraft_compose::MAX_DROP_CAP_LINES as f64),
                ("drop-chars", "Drop Cap One or More Characters", "dropCapChars", designcraft_compose::MAX_DROP_CAP_CHARS as f64),
            ]
            .into_iter()
            .enumerate()
            {
                let label = tr(tip);
                let n = Number::new(&label, para[key].as_f64(), Quantity::Plain { decimals: 0 }).range(0.0, max).step(1.0);
                if let Some(v) = icon_field(ui, rect, row, key, icon, 64.0, n) {
                    drop = Some((key, v));
                }
            }
        });
        if let Some((key, v)) = drop {
            crate::panels::properties::set_drop_cap(app, ui.ctx(), key, v.max(0.0) as u64);
        }
    }

    fn lists(app: &mut DesignApp, ui: &mut Ui, tr: &dyn Fn(&str) -> String) {
        // Bulleted List over Numbered List: pressed when every selected paragraph has it, as Type › Apply Bullets
        // shows.
        use designcraft_doc::ListType;
        let pressed = [ListType::Bullets, ListType::Numbers].map(|k| app.session.selection_has_list(k));
        let mut list = None;
        group(ui, "lists", 20.0, |ui, rect| {
            for (row, (icon, cmd, tip)) in
                [("bullets", "list.bullets", "Bulleted List"), ("numbering", "list.numbers", "Numbered List")].into_iter().enumerate()
            {
                let on = pressed[row];
                if cell(ui, rect, 0.0, row, 20.0, true, |ui, r| kit::icon_button(ui, r, id(icon), icon, &tr(tip), on)) {
                    list = Some((cmd, !on));
                }
            }
        });
        if let Some((cmd, on)) = list {
            let _ = app.run(cmd, json!({"on": on}));
        }
    }

    fn shading_and_border(app: &mut DesignApp, ui: &mut Ui, para: &Value, tr: &dyn Fn(&str) -> String) {
        // Shading over Border: on or off, the Paragraph Borders and Shading dialog on its tab, and the colour.
        let doc = app.session.active().map(|d| d.doc.clone());
        let check_w = ["Shading", "Border"].iter().map(|l| text_width(ui, &tr(l))).fold(0.0, f32::max) + 28.0;
        let mut shade = None;
        let mut dialog = None;
        group(ui, "shading_border", check_w + 4.0 + 20.0 + 4.0 + 96.0, |ui, rect| {
            for (row, (on_key, color_key, label, icon, tab, color_label)) in [
                ("shadingOn", "shadingColor", "Shading", "para-shading", "shading", "Paragraph Shading"),
                ("borderOn", "borderColor", "Border", "para-border", "border", "Paragraph Border"),
            ]
            .into_iter()
            .enumerate()
            {
                let on = para[on_key].as_bool().unwrap_or(false);
                if let Some(v) = cell(ui, rect, 0.0, row, check_w, true, |ui, r| kit::check(ui, Some(r), id(on_key), &tr(label), on, true)) {
                    shade = Some(json!({ on_key: v }));
                }
                let dialog_tip = tr("Paragraph Borders and Shading…");
                if cell(ui, rect, check_w + 4.0, row, 20.0, true, |ui, r| kit::icon_button(ui, r, id(icon), icon, &dialog_tip, false)) {
                    dialog = Some(tab);
                }
                if let Some(doc) = &doc {
                    let cur = para[color_key].as_str().unwrap_or("[Black]").to_string();
                    let name = tr(color_label);
                    let picked = cell(ui, rect, check_w + 28.0, row, 96.0, true, |ui, r| {
                        kit::swatch_select(ui, Some(r), id(color_key), &name, doc, Some(cur.as_str()), Some(cur.as_str()))
                    });
                    if let Some(w) = picked {
                        shade = Some(json!({ color_key: w }));
                    }
                }
            }
        });
        if let Some(attrs) = shade {
            let _ = app.run("type.para", json!({ "attrs": attrs }));
        }
        if let Some(tab) = dialog {
            let _ = app.run("app.paragraphBordersDialog", json!({ "tab": tab }));
        }
    }

    fn style_and_hyphenation(app: &mut DesignApp, ui: &mut Ui, attrs: &Option<Value>, para: &Value, tr: &dyn Fn(&str) -> String) {
        // The paragraph style, then Hyphenate and Align to Baseline Grid.
        let hyphenate = tr("Hyphenate");
        let hyphenate_w = text_width(ui, &hyphenate) + 28.0;
        group(ui, "para_style", 170.0_f32.max(hyphenate_w + 24.0), |ui, rect| {
            let ps = attrs.as_ref().and_then(|a| a["paragraphStyle"].as_str()).unwrap_or("").to_string();
            let ov = attrs.as_ref().and_then(|a| a["paraOverrides"].as_u64()).unwrap_or(0)
                + attrs.as_ref().and_then(|a| a["charOverrides"].as_u64()).unwrap_or(0);
            cell(ui, rect, 0.0, 0, 170.0, true, |ui, _| panels::para_style_picker(app, ui, &ps, ov > 0, 170.0));
            let h = para["hyphenate"].as_bool().unwrap_or(true);
            if let Some(h) = cell(ui, rect, 0.0, 1, hyphenate_w, true, |ui, r| kit::check(ui, Some(r), id("hyphenate"), &hyphenate, h, true)) {
                let _ = app.run("type.para", json!({"attrs": {"hyphenate": h}}));
            }
            // First Line Only is aligned too: the button shows it pressed, and a click turns alignment off.
            let grid = matches!(para["gridAlign"].as_str(), Some("allLines" | "firstLineOnly"));
            let tip = tr("Align to Baseline Grid");
            if cell(ui, rect, hyphenate_w + 4.0, 1, 20.0, true, |ui, r| kit::icon_button(ui, r, id("grid-baseline"), "grid-baseline", &tip, grid)) {
                let _ = app.run("type.para", json!({"attrs": {"gridAlign": if grid { "none" } else { "allLines" }}}));
            }
        });
    }
}

/// The page and text Control panel with the framework installed: the same commands from the same controls as the
/// native panel's tests in `chrome/tests.rs` drive, through real pointer and key input on the shipping top panel.
#[cfg(test)]
mod framework_tests {
    use crate::DesignApp;
    use crate::theme::Tokens;
    use egui::accesskit::{Role, Toggled};
    use egui::{Event, Key, Modifiers, PointerButton, Rect, vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::{Value, json};

    struct Rig {
        app: DesignApp,
        bar: Option<Rect>,
    }

    fn step(h: &mut Harness<'_, Rig>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn idle(h: &mut Harness<'_, Rig>, frames: usize) {
        for _ in 0..frames {
            step(h);
        }
    }
    fn event(h: &mut Harness<'_, Rig>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn click_at(h: &mut Harness<'_, Rig>, pos: egui::Pos2) {
        for pressed in [true, false] {
            event(h, Event::PointerMoved(pos));
            event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        idle(h, 3);
    }
    fn type_text(h: &mut Harness<'_, Rig>, text: &str) {
        event(h, Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND });
        event(h, Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND });
        event(h, Event::Text(text.into()));
        for pressed in [true, false] {
            event(h, Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
        idle(h, 3);
    }

    /// The Control panel alone, on a context with the framework installed, at a window wide enough for every group.
    fn harness(app: DesignApp) -> Harness<'static, Rig> {
        harness_at(app, 2400.0)
    }

    /// The Control panel alone, on a context with the framework installed, in a window `width` wide.
    fn harness_at(mut app: DesignApp, width: f32) -> Harness<'static, Rig> {
        app.run("window.workspace", json!({"name": "Advanced"})).unwrap();
        assert!(app.ui.control_bar);
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(width, 700.0)).build_ui_state(
            move |ui, state: &mut Rig| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &state.app.ui.language);
                    crate::theme::apply(ui.ctx(), &Tokens::for_brightness(state.app.ui.brightness));
                    ready = true;
                    return;
                }
                let parent = ui.scope_id().with("control_bar");
                crate::chrome::control_bar(&mut state.app, ui);
                state.bar = egui::containers::panel::PanelState::load(ui.ctx(), parent).map(|panel| panel.outer_rect);
            },
            Rig { app, bar: None },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }

    /// A text frame with its text selected, with the Type tool.
    fn text_app(text: &str) -> (DesignApp, Value) {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let f = session.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": text})).unwrap();
        session.execute("text.select", &json!({"story": f["story"], "anchor": 0, "focus": text.chars().count()})).unwrap();
        session.set_tool("type");
        (DesignApp::new_for_panel_tests(session, crate::Services::default()), f)
    }

    /// The control named `label` with one of `roles` in the Control panel, the `nth` in reading order.
    fn control(h: &Harness<'_, Rig>, label: &str, roles: &[Role], nth: usize) -> Rect {
        let bar = h.state().bar.expect("the shipping top panel persisted its rect");
        let mut found: Vec<Rect> = h
            .query_all_by_label(label)
            .filter(|n| roles.contains(&n.accesskit_node().role()))
            .map(|n| n.rect())
            .filter(|r| bar.contains(r.center()))
            .collect();
        found.sort_by(|a, b| a.min.y.total_cmp(&b.min.y).then(a.min.x.total_cmp(&b.min.x)));
        *found.get(nth).unwrap_or_else(|| panic!("no {label:?} ({roles:?}) #{nth} in the Control panel"))
    }
    fn has_role(h: &Harness<'_, Rig>, label: &str, roles: &[Role]) -> bool {
        let bar = h.state().bar.unwrap();
        h.query_all_by_label(label).any(|n| roles.contains(&n.accesskit_node().role()) && bar.contains(n.rect().center()))
    }
    fn has(h: &Harness<'_, Rig>, label: &str) -> bool {
        let bar = h.state().bar.unwrap();
        h.query_all_by_label(label).any(|n| bar.contains(n.rect().center()))
    }
    fn press(h: &mut Harness<'_, Rig>, label: &str, roles: &[Role], nth: usize) -> Vec<(String, Value)> {
        let start = h.state().app.session.journal.len();
        let at = control(h, label, roles, nth).center();
        click_at(h, at);
        h.state().app.session.journal[start..].to_vec()
    }
    fn button(h: &mut Harness<'_, Rig>, label: &str) -> Vec<(String, Value)> {
        press(h, label, &[Role::Button], 0)
    }
    fn attrs(h: &mut Harness<'_, Rig>) -> Value {
        crate::panels::text_attrs(&mut h.state_mut().app).unwrap()
    }
    fn undo_depth(h: &Harness<'_, Rig>) -> usize {
        h.state().app.session.active().unwrap().history.undo.len()
    }
    const FIELDS: &[Role] = &[Role::SpinButton, Role::TextInput];

    #[test]
    fn installed_page_tool_control_panel_sets_orientation_and_parent_overlay() {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({"width": 252, "height": 144, "facingPages": false})).unwrap();
        session.set_tool("page");
        // The Page tool's selection names the page: this harness draws the Control panel alone, with no canvas, so
        // there is no page in view for the panel to fall back on.
        session.active_mut().unwrap().selection.page = Some(0);
        let mut h = harness(DesignApp::new_for_panel_tests(session, crate::Services::default()));
        // The rule's select is named by its caption; the framework may name it without the caption's colon.
        let rule = ["Liquid Page Rule:", "Liquid Page Rule"].iter().any(|name| has_role(&h, name, &[Role::ComboBox]));
        let bar = h.state().bar.unwrap();
        let roles = [Role::Button, Role::ComboBox, Role::CheckBox, Role::RadioButton, Role::TextInput, Role::SpinButton, Role::ListBox, Role::Label];
        let nodes: Vec<String> = roles
            .iter()
            .flat_map(|role| h.query_all_by_role(*role).collect::<Vec<_>>())
            .filter(|n| bar.contains(n.rect().center()))
            .map(|n| format!("{:?} {:?}", n.accesskit_node().role(), n.accesskit_node().label()))
            .collect();
        assert!(rule, "the Liquid Page Rule select is in the Control panel; the bar's named nodes: {nodes:?}");
        control(&h, "Page Size", &[Role::ComboBox], 0);
        assert!(!has(&h, "Objects Move with Page"));
        let ran = press(&mut h, "Show Parent Page Overlay", &[Role::CheckBox], 0);
        assert_eq!(ran, [("layout.pageOptions".to_owned(), json!({"pages": [1], "showParentOverlay": true}))]);
        assert!(h.state().app.session.doc().unwrap().doc.spreads[0].pages[0].show_parent_overlay);
        // Landscape is pressed for a wide page; Portrait swaps its sides about the reference point, in one step.
        assert!(button(&mut h, "Landscape").is_empty(), "the pressed orientation changes nothing");
        let before = undo_depth(&h);
        let ran = button(&mut h, "Portrait");
        assert_eq!(ran.len(), 1, "one page-size command: {ran:?}");
        let page = &h.state().app.session.doc().unwrap().doc.spreads[0].pages[0];
        assert_eq!((page.width, page.height), (144.0, 252.0));
        assert_eq!(undo_depth(&h), before + 1);
    }

    #[test]
    fn installed_type_control_panel_sets_size_and_fixes_automatic_leading() {
        let (app, f) = text_app("Headline");
        let mut h = harness(app);
        let story = designcraft_doc::StoryId(f["story"].as_u64().unwrap());
        let format = |h: &Harness<'_, Rig>| h.state().app.session.doc().unwrap().doc.story(story).unwrap().format_after(0).over.clone();
        let at = control(&h, "Font Size", FIELDS, 0).center();
        click_at(&mut h, at);
        let start = h.state().app.session.journal.len();
        type_text(&mut h, "72");
        assert_eq!(&h.state().app.session.journal[start..], &[("type.char".to_owned(), json!({"attrs": {"size": 72.0}}))]);
        assert_eq!(format(&h).size, Some(72.0));
        // Typing the automatic value itself fixes the leading at it.
        let at = control(&h, "Leading", FIELDS, 0).center();
        click_at(&mut h, at);
        let start = h.state().app.session.journal.len();
        type_text(&mut h, "60");
        assert_eq!(
            &h.state().app.session.journal[start..],
            &[("type.char".to_owned(), json!({"attrs": {"leading": {"kind": "points", "value": 60.0}}}))]
        );
        assert_eq!(format(&h).leading, Some(designcraft_doc::Leading::Points(60.0)));
    }

    #[test]
    fn control_bar_mode_is_remembered_across_sessions() {
        let (app, _) = text_app("Bulbs");
        let mut h = harness(app);
        assert!(!h.state().app.ui.control_bar_para_mode);
        button(&mut h, "Paragraph Formatting Controls");
        let saved = serde_json::to_value(&h.state().app.ui).unwrap();
        let restored: crate::UiState = serde_json::from_value(saved).unwrap();
        assert!(restored.control_bar_para_mode, "the saved state opens in paragraph mode");
        let old: crate::UiState = serde_json::from_value(json!({})).unwrap();
        assert!(!old.control_bar_para_mode, "state saved before the mode was kept still loads");
    }

    #[test]
    fn control_bar_menu_in_text_mode_has_mode_items_and_text_extras_that_open_their_dialogs() {
        let (app, _) = text_app("Bulbs");
        let mut h = harness(app);
        let item = |h: &Harness<'_, Rig>, role: Role, label: &str| h.query_all_by_role_and_label(role, label).next().map(|n| n.rect().center());
        let open_menu = |h: &mut Harness<'_, Rig>| {
            button(h, "Control Panel Menu");
            idle(h, 3);
        };
        open_menu(&mut h);
        for label in ["Bullets and Numbering…", "Justification…", "Keep Options…", "Span Columns…"] {
            assert!(item(&h, Role::MenuItem, label).is_some(), "{label} is in the menu");
        }
        let radio = |h: &Harness<'_, Rig>, label: &str| {
            h.query_all_by_role_and_label(Role::MenuItemRadio, label).next().map(|n| n.accesskit_node().toggled())
        };
        assert_eq!(radio(&h, "Character Formatting Controls"), Some(Some(Toggled::True)));
        assert_eq!(radio(&h, "Paragraph Formatting Controls"), Some(Some(Toggled::False)));

        let at = item(&h, Role::MenuItemRadio, "Paragraph Formatting Controls").unwrap();
        click_at(&mut h, at);
        assert!(h.state().app.ui.control_bar_para_mode);

        open_menu(&mut h);
        let at = item(&h, Role::MenuItem, "Keep Options…").unwrap();
        click_at(&mut h, at);
        assert!(h.state().app.ui.dialog.is_some(), "Keep Options opens its dialog");
    }

    #[test]
    fn control_panel_focus_command_moves_keyboard_focus_into_the_bar() {
        let (app, _) = text_app("Bulbs");
        let mut h = harness(app);
        assert!(!h.query_all_by_label("Character Formatting Controls").any(|n| n.is_focused()));
        h.state_mut().app.run("window.controlBarFocus", json!({})).unwrap();
        idle(&mut h, 3);
        assert!(h.query_all_by_label("Character Formatting Controls").any(|n| n.is_focused()), "the first control has focus");
        h.state_mut().app.run("window.controlBarMode", json!({})).unwrap();
        assert!(h.state().app.ui.control_bar_para_mode, "the mode command toggles");
        assert!(h.state_mut().app.run("window.controlBarMode", json!({"mode": 123})).is_err());
        assert!(h.state().app.ui.control_bar_para_mode, "a mode that isn't one leaves the mode alone");
    }

    #[test]
    fn control_panel_focus_command_refuses_with_no_document() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        assert!(!crate::menus::enabled(&app, "window.controlBarFocus"));
        assert!(app.run("window.controlBarFocus", json!({})).is_err(), "no Control panel is drawn to take the focus");
        assert!(!app.ui.control_bar_focus_pending, "no focus request waits for a later document");
    }

    #[test]
    fn control_panel_focus_command_refuses_in_presentation_mode() {
        let (mut app, _) = text_app("Bulbs");
        app.ui.screen_mode = crate::ScreenMode::Presentation;
        assert!(!crate::menus::enabled(&app, "window.controlBarFocus"));
        assert!(app.run("window.controlBarFocus", json!({})).is_err(), "Presentation mode draws no Control panel");
        assert!(!app.ui.control_bar_focus_pending, "no focus request waits for the end of the presentation");
    }

    #[test]
    fn control_panel_focus_command_works_with_the_object_controls_too() {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        session.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "none"})).unwrap();
        session.set_tool("select");
        let mut h = harness(DesignApp::new_for_panel_tests(session, crate::Services::default()));
        let bar = h.state().bar.unwrap();
        assert!(!h.query_all_by_label("Character Formatting Controls").any(|_| true), "the object controls are showing");
        h.state_mut().app.run("window.controlBarFocus", json!({})).unwrap();
        idle(&mut h, 3);
        let focused = h.ctx.memory(|m| m.focused()).expect("some control has focus");
        assert!(h.ctx.viewport(|v| v.prev_pass.widgets.get(focused).is_some_and(|w| bar.contains(w.rect.center()))), "focus is inside the bar");
    }

    #[test]
    fn installed_type_control_panel_has_character_and_paragraph_modes() {
        let (app, _) = text_app("Bulbs");
        let mut h = harness(app);
        // A wide window also shows paragraph controls after the character ones (see
        // `a_wide_type_control_panel_also_shows_paragraph_controls` in `chrome/tests.rs`).
        assert!(has(&h, "Small Caps") && has(&h, "Vertical Scale"));
        assert_eq!(button(&mut h, "Small Caps"), [("type.char".to_owned(), json!({"attrs": {"capitalization": "smallCaps"}}))]);
        assert!(button(&mut h, "Paragraph Formatting Controls").is_empty(), "the mode is the panel's own, no command");
        assert!(has(&h, "Drop Cap Number of Lines") && has(&h, "Space Before") && !has(&h, "Small Caps"));
        assert_eq!(button(&mut h, "Align to Baseline Grid"), [("type.para".to_owned(), json!({"attrs": {"gridAlign": "allLines"}}))]);
        let center = crate::i18n::tr(&h.state().app.ui.language, designcraft_doc::Align::Center.label()).to_owned();
        assert_eq!(button(&mut h, &center), [("type.para".to_owned(), json!({"attrs": {"align": "center"}}))]);
        let a = attrs(&mut h);
        assert_eq!(
            (a["chars"]["capitalization"].as_str(), a["para"]["gridAlign"].as_str(), a["para"]["align"].as_str()),
            (Some("smallCaps"), Some("allLines"), Some("center"))
        );
        button(&mut h, "Character Formatting Controls");
        assert!(has(&h, "Small Caps"));
    }

    #[test]
    fn installed_paragraph_control_panel_has_lists_shading_and_border() {
        let (app, _) = text_app("4 eggs\n1 cup milk");
        let mut h = harness(app);
        button(&mut h, "Paragraph Formatting Controls");
        assert_eq!(button(&mut h, "Bulleted List"), [("list.bullets".to_owned(), json!({"on": true}))]);
        let a = attrs(&mut h);
        assert_eq!(
            (a["para"]["listType"].as_str(), a["para"]["leftIndent"].as_f64(), a["para"]["firstLineIndent"].as_f64()),
            (Some("bullets"), Some(18.0), Some(-18.0))
        );
        assert_eq!(button(&mut h, "Numbered List"), [("list.numbers".to_owned(), json!({"on": true}))]);
        assert_eq!(attrs(&mut h)["para"]["listType"], "numbers");
        assert_eq!(press(&mut h, "Shading", &[Role::CheckBox], 0), [("type.para".to_owned(), json!({"attrs": {"shadingOn": true}}))]);
        assert_eq!(press(&mut h, "Border", &[Role::CheckBox], 0), [("type.para".to_owned(), json!({"attrs": {"borderOn": true}}))]);
        control(&h, "Paragraph Shading", &[Role::ComboBox], 0);
        // The button beside Border opens the dialog on its Border tab.
        press(&mut h, "Paragraph Borders and Shading…", &[Role::Button], 1);
        let d = h.state().app.ui.dialog.clone().expect("the dialog");
        assert_eq!((d.id.as_str(), d.s("section").as_str()), ("paragraphLocal", "border"));
        h.state_mut().app.ui.dialog = None;
        idle(&mut h, 2);
        // The Last Line Right Indent takes a negative value, as the First Line Left Indent does.
        let at = control(&h, "Last Line Right Indent", FIELDS, 0).center();
        click_at(&mut h, at);
        type_text(&mut h, "-0p6");
        assert_eq!(attrs(&mut h)["para"]["lastLineIndent"].as_f64(), Some(-6.0));
    }

    #[test]
    fn installed_control_panel_grid_button_keeps_first_line_only() {
        let (mut app, _) = text_app("Bulbs");
        app.run("type.para", json!({"attrs": {"gridAlign": "firstLineOnly"}})).unwrap();
        let mut h = harness(app);
        button(&mut h, "Paragraph Formatting Controls");
        let bar = h.state().bar.unwrap();
        let pressed = h
            .query_all_by_label("Align to Baseline Grid")
            .find(|n| bar.contains(n.rect().center()) && n.accesskit_node().role() == Role::Button)
            // A framework icon button shows its on state as pressed (toggled), as the native toggle did.
            .map(|n| n.accesskit_node().toggled());
        assert_eq!(pressed, Some(Some(Toggled::True)));
        assert_eq!(attrs(&mut h)["para"]["gridAlign"], "firstLineOnly");
        assert_eq!(button(&mut h, "Align to Baseline Grid"), [("type.para".to_owned(), json!({"attrs": {"gridAlign": "none"}}))]);
        assert_eq!(attrs(&mut h)["para"]["gridAlign"], "none");
    }

    #[test]
    fn installed_object_control_panel_sets_width_about_the_reference_point_in_one_step() {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let id = session.execute("frame.create", &json!({"rect": [20, 30, 80, 90]})).unwrap()["id"].as_u64().unwrap();
        session.execute("selection.set", &json!({"ids": [id]})).unwrap();
        let mut h = harness(DesignApp::new_for_panel_tests(session, crate::Services::default()));
        let before = undo_depth(&h);
        let at = control(&h, "W", FIELDS, 0).center();
        click_at(&mut h, at);
        let start = h.state().app.session.journal.len();
        type_text(&mut h, "10p");
        let ran = h.state().app.session.journal[start..].to_vec();
        let reference = h.state().app.ui.ref_point.min(8);
        assert_eq!(ran, [("transform.set".to_owned(), json!({"width": 120.0, "ref": reference}))]);
        let bounds = h.state().app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
        assert!((bounds.width() - 120.0).abs() < 1e-6, "{bounds:?}");
        assert_eq!(undo_depth(&h), before + 1);
    }

    #[test]
    fn installed_object_control_panel_moves_only_selected_anchor_points() {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let id = session.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].as_u64().unwrap();
        session.execute("selection.set", &json!({"anchors": [[id, 0, 0]]})).unwrap();
        let mut h = harness(DesignApp::new_for_panel_tests(session, crate::Services::default()));
        let at = control(&h, "Y", FIELDS, 0).center();
        click_at(&mut h, at);
        let start = h.state().app.session.journal.len();
        type_text(&mut h, "10p");
        let ran = h.state().app.session.journal[start..].to_vec();
        assert_eq!(ran.len(), 1, "one anchor move: {ran:?}");
        assert_eq!(ran[0].0, "path.moveAnchors", "the selected point moves, not the frame");
        let frame = h.state().app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap();
        let p0 = frame.xf * frame.path.subpaths[0].anchors[0].p;
        let p2 = frame.xf * frame.path.subpaths[0].anchors[2].p;
        assert!((p0.y - 120.0).abs() < 1e-6, "the selected corner moved: {p0:?}");
        assert_eq!((p2.x, p2.y), (172.0, 172.0), "the opposite corner stayed");
    }

    /// A new document with one frame selected (and the Selection tool): the object Control panel.
    fn object_app(select: bool) -> (DesignApp, u64) {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let id = session.execute("frame.create", &json!({"rect": [20, 30, 80, 90]})).unwrap()["id"].as_u64().unwrap();
        session.execute("selection.set", &json!({"ids": if select { vec![id] } else { Vec::new() }})).unwrap();
        (DesignApp::new_for_panel_tests(session, crate::Services::default()), id)
    }

    #[test]
    fn installed_object_control_panel_edits_height_in_its_second_row_inside_the_panel() {
        let (app, id) = object_app(true);
        let mut h = harness(app);
        let field = control(&h, "H", FIELDS, 0);
        let bar = h.state().bar.expect("the shipping top panel persisted its rect");
        assert!(bar.contains_rect(field), "the second row is inside the panel: {field:?} in {bar:?}");
        click_at(&mut h, field.center());
        let start = h.state().app.session.journal.len();
        type_text(&mut h, "10p");
        let ran = h.state().app.session.journal[start..].to_vec();
        let reference = h.state().app.ui.ref_point.min(8);
        assert_eq!(ran, [("transform.set".to_owned(), json!({"height": 120.0, "ref": reference}))]);
        let bounds = h.state().app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().bounds();
        assert!((bounds.height() - 120.0).abs() < 1e-6, "{bounds:?}");
    }

    /// The field's name is the caption beside it, never the unit that shares its letter (Japanese has H as the ha).
    #[test]
    fn installed_object_control_panel_names_the_height_field_by_its_caption_in_japanese() {
        let (mut app, _) = object_app(true);
        app.ui.language = "ja".into();
        let h = harness(app);
        control(&h, "H", FIELDS, 0);
    }

    #[test]
    fn installed_object_control_panel_numeric_fields_stay_inactive_without_a_selection() {
        let (app, _) = object_app(false);
        let mut h = harness(app);
        assert!(crate::panels::sel_info(&h.state().app).is_none());
        for label in ["X", "Y", "W", "H"] {
            let fields: Vec<_> = h.query_all_by_label(label).filter(|n| FIELDS.contains(&n.accesskit_node().role())).collect();
            assert!(!fields.is_empty(), "the {label} field is drawn");
            assert!(fields.iter().all(|n| n.accesskit_node().is_disabled()), "the {label} field is inactive without a selection");
        }
        let status = h.state().app.ui.status.clone();
        let start = h.state().app.session.journal.len();
        let at = control(&h, "W", FIELDS, 0).center();
        click_at(&mut h, at);
        type_text(&mut h, "10p");
        assert_eq!(h.state().app.ui.status, status, "inactive fields do not attempt transforms");
        assert_eq!(h.state().app.session.journal.len(), start, "inactive fields run no command");
    }

    #[test]
    fn installed_narrow_windows_can_scroll_to_the_alignment_controls() {
        let (app, _) = object_app(true);
        let mut h = harness_at(app, 900.0);
        idle(&mut h, 2);
        let id = egui::Id::unique(("object_control", "align"));
        let before = h.ctx.read_response(id).unwrap().rect;
        assert!(before.right() > 900.0, "the Control panel overflows at the minimum width");
        event(&mut h, Event::PointerMoved(egui::pos2(700.0, 30.0)));
        event(
            &mut h,
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(-500.0, 0.0),
                phase: egui::TouchPhase::Move,
                modifiers: Modifiers::NONE,
                source: egui::MouseWheelSource::Unknown,
            },
        );
        idle(&mut h, 6);
        let after = h.ctx.read_response(id).unwrap().rect;
        assert!(after.left() < before.left() && after.right() <= 900.0, "scrolling reaches the last group: {before:?} -> {after:?}");
    }

    /// A text frame with "Above" and a 3×4 table after it, with the Type tool: the frame and the table as created.
    fn table_app() -> (DesignApp, Value, Value) {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let frame = session.execute("frame.create", &json!({"rect": [72, 72, 500, 400], "content": "text", "text": "Above"})).unwrap();
        session.execute("text.select", &json!({"story": frame["story"], "anchor": 5, "focus": 5})).unwrap();
        let made = session.execute("table.insert", &json!({"rows": 3, "cols": 4})).unwrap();
        session.set_tool("type");
        (DesignApp::new_for_panel_tests(session, crate::Services::default()), frame, made)
    }

    /// The Control panel's mode as `ui.inspect` reports it.
    fn bar_mode(h: &Harness<'_, Rig>) -> String {
        crate::control::inspect(&h.state().app, &h.ctx)["controlBar"]["mode"].as_str().unwrap_or_default().to_owned()
    }

    fn select_cells(h: &mut Harness<'_, Rig>, made: &Value, extra: Value) {
        let mut params = json!({"story": made["story"], "table": made["table"]});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        h.state_mut().app.run("table.select", params).unwrap();
        idle(h, 3);
    }

    /// The caret alone in cell (`row`, `col`): the cell selection `table.select` makes, without the cells.
    fn caret_in_cell(h: &mut Harness<'_, Rig>, made: &Value, row: usize, col: usize) {
        h.state_mut().app.run("table.select", json!({"story": made["story"], "table": made["table"], "row": row, "col": col})).unwrap();
        h.state_mut().app.session.active_mut().unwrap().selection.cells = None;
        idle(h, 3);
    }

    #[test]
    fn table_mode_follows_the_selection() {
        let (app, frame, made) = table_app();
        let mut h = harness(app);
        select_cells(&mut h, &made, json!({"rows": [0, 0], "cols": [0, 2]}));
        assert_eq!(bar_mode(&h), "table", "a cell range");
        select_cells(&mut h, &made, json!({"what": "table"}));
        assert_eq!(bar_mode(&h), "table", "the whole table");
        caret_in_cell(&mut h, &made, 1, 1);
        assert_eq!(bar_mode(&h), "text", "the caret alone keeps the text controls");
        assert!(has(&h, "Table Formatting Controls"), "the mode strip offers the table controls in a table");
        h.state_mut().app.run("window.controlBarMode", json!({"mode": "table"})).unwrap();
        idle(&mut h, 3);
        assert_eq!(bar_mode(&h), "table", "the Table choice shows the table controls for the caret's cell");
        h.state_mut().app.session.set_tool("selection");
        h.state_mut().app.run("selection.set", json!({"ids": [frame["id"]]})).unwrap();
        idle(&mut h, 3);
        assert_eq!(bar_mode(&h), "object", "the frame holding the table shows the frame controls");
        select_cells(&mut h, &made, json!({"row": 2, "col": 3}));
        assert_eq!(bar_mode(&h), "table", "cells selected with the Selection tool active show the table controls too");
    }

    #[test]
    fn a_text_choice_holds_inside_one_table_only() {
        let (app, frame, first) = table_app();
        let mut h = harness(app);
        let other = h.state_mut().app.run("frame.create", json!({"rect": [72, 450, 500, 700], "content": "text", "text": ""})).unwrap();
        h.state_mut().app.run("text.select", json!({"story": other["story"], "anchor": 0, "focus": 0})).unwrap();
        let second = h.state_mut().app.run("table.insert", json!({"rows": 2, "cols": 2})).unwrap();
        select_cells(&mut h, &first, json!({"row": 0, "col": 0}));
        assert_eq!(bar_mode(&h), "table");
        button(&mut h, "Paragraph Formatting Controls");
        assert_eq!(bar_mode(&h), "text", "¶ chooses the text controls for this table");
        select_cells(&mut h, &first, json!({"rows": [1, 2], "cols": [1, 2]}));
        assert_eq!(bar_mode(&h), "text", "the choice holds across cells of the same table");
        h.state_mut().app.run("text.select", json!({"story": frame["story"], "anchor": 0, "focus": 0})).unwrap();
        idle(&mut h, 3);
        assert_eq!(bar_mode(&h), "text");
        select_cells(&mut h, &first, json!({"row": 0, "col": 0}));
        assert_eq!(bar_mode(&h), "table", "coming back into the table starts again from the selection");
        button(&mut h, "Paragraph Formatting Controls");
        assert_eq!(bar_mode(&h), "text");
        select_cells(&mut h, &second, json!({"row": 0, "col": 0}));
        assert_eq!(bar_mode(&h), "table", "another table starts from the selection");
    }

    #[test]
    fn window_control_bar_mode_table_outside_a_table_is_refused() {
        let (app, _) = text_app("Bulbs");
        let mut h = harness(app);
        let before = bar_mode(&h);
        let refused = h.state_mut().app.run("window.controlBarMode", json!({"mode": "table"}));
        assert!(refused.as_ref().is_err_and(|e| e.contains("table")), "refused, naming the table rule: {refused:?}");
        idle(&mut h, 3);
        assert_eq!(bar_mode(&h), before, "the bar is unchanged");
        assert!(h.state().app.ui.control_bar_table_choice.is_none(), "no choice is recorded");
    }
}
