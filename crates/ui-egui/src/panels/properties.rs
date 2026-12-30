//! The Properties panel (context-sensitive, laid out as InDesign 2026's: selection-type band,
//! sections per selection state — `plan/indesign/11-observed-ui.md` §4.1) and small
//! single-purpose panels (Stroke, Character, Paragraph, Text Wrap, Align, Links, Info).

use designcraft_doc::{Align, Arrowhead, Cap, Join, StrokeAlign, StrokeType};
use designcraft_geom::corners::CornerShape;
use designcraft_geom::{Unit, units};
use egui::{Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};

use super::{SelInfo, sel_info, text_attrs};
use crate::theme::Tokens;
use crate::widgets::{self, FIELD_H, divider, full_width, rule, section, selection_band};
use crate::{DesignApp, icons};

mod document;
#[cfg(test)]
pub(crate) use document::{margin_target, margins_and_columns};
mod flex;
#[cfg(test)]
mod framework_test_kit;
mod links;
mod object;
mod object_panels;
mod text;
pub(crate) use text::openable;
mod typography;
pub(crate) use typography::{direction_icon, mirrored_align};

pub(crate) use document::{PAGE_PRESETS, preset_name};
use document::{document_sections, page_sections};
pub use flex::flex_panel;
use flex::flex_properties;
#[cfg(test)]
pub(crate) use links::preflight_go_to;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use links::relink_to_folder;
pub(crate) use links::{edited_linked_stories, relink_link, run_update_links};
pub use links::{info_panel, links_panel, links_panel_menu, preflight_panel, update_links};
#[cfg(test)]
pub(crate) use object::align_to_icon;
use object::{align_row, appearance_section, guide_section, object_style_section, quick_actions_object, transform_section, wrap_section};
#[cfg(test)]
pub(crate) use object_panels::WRAP_MODES;
pub use object_panels::{align_panel, attributes_panel, effects_panel, pathfinder_panel, stroke_panel, wrap_panel};
use object_panels::{anchor_point_sections, pathfinder_row};
pub(crate) use text::LANGUAGES;
use text::{
    bullets_section, character_section, paragraph_section, quick_actions_text, text_appearance_section, text_frame_section, text_frame_target,
    text_style_section,
};
pub use typography::{DIGIT_OPTIONS, character_panel, digit_label, paragraph_panel, show_typography_panel};
/// The Paragraph panel menu, which the dock shows on the panel's tab strip.
pub mod paragraph_menu {
    pub use super::typography::{MENU_COMMAND, MenuEntry, menu_command_def, panel_menu, panel_menu_rows, run_menu_row, set_menu_states};
}
pub(crate) use typography::{DROP_CAP_CHARS_SET, composer_entries, drop_cap_attrs, no_drop_cap_chars, para_field_min, set_drop_cap};
#[cfg(test)]
use typography::{axis_step, usable_axes, variable_font_style};
/// The framework versions of the kerning field, the language select, the reference-point picker and the stroke type and
/// corner shape pickers, for the Control
/// bar as well as this panel.
pub(crate) use {
    object::framework::{corner_shape_select, reference_point, stroke_type_select},
    object::transform_anchors,
    text::framework::{kerning_field, language_select},
};

/// A link to another panel: `window.panel` shows it in the docking layout. An open flyout of
/// that panel stays: `window.panel` would close it.
fn show_panel(app: &mut DesignApp, panel: &str) {
    if app.ui.docking_flyout.as_deref() != Some(panel) {
        let _ = app.run("window.panel", json!({"panel": panel}));
    }
}

pub(crate) fn units(app: &DesignApp) -> Unit {
    app.session.active().map(|d| d.doc.settings.horizontal_units).unwrap_or(Unit::Picas)
}

/// Allocate a full-width block `h` tall.
pub(crate) fn block(ui: &mut Ui, h: f32) -> Rect {
    ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover()).0
}

/// A sub-rect of a block at (`x`, `y`) relative to its top-left.
pub(crate) fn sub(b: Rect, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(b.min + vec2(x, y), vec2(w, h))
}

/// Run `f` in a child ui occupying `r` (left-to-right, vertically centred). The parent's cursor
/// does not move: callers allocate the whole block first with [`block`].
pub(crate) fn place<R>(ui: &mut Ui, r: Rect, f: impl FnOnce(&mut Ui) -> R) -> R {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
    f(&mut child)
}

fn temp_bool(ui: &Ui, key: &str, default: bool) -> bool {
    ui.data(|d| d.get_temp::<bool>(egui::Id::unique(key))).unwrap_or(default)
}

fn set_temp_bool(ui: &Ui, key: &str, v: bool) {
    ui.data_mut(|d| d.insert_temp(egui::Id::unique(key), v));
}

/// Label of the current selection for the selection-type band.
fn selection_title(app: &DesignApp, info: &Option<SelInfo>) -> String {
    let Some(st) = app.session.active() else { return String::new() };
    if st.selection.text.is_some() {
        return crate::i18n::tr(&app.ui.language, "Characters").into();
    }
    if !st.selection.anchors.is_empty() || !st.selection.wrap_anchors.is_empty() {
        return crate::i18n::tr(&app.ui.language, "Anchor Point(s)").into();
    }
    if info.is_none() && !st.selection.guides.is_empty() {
        return crate::i18n::tr(&app.ui.language, "Ruler Guide").into();
    }
    match info {
        None => crate::i18n::tr(&app.ui.language, "No Selection").into(),
        Some(i) if i.count > 1 => crate::i18n::tr(&app.ui.language, "Multiple Objects").into(),
        Some(i) => match i.kind {
            "<text frame>" => crate::i18n::tr(&app.ui.language, "Text Frame").into(),
            "<group>" => crate::i18n::tr_context(&app.ui.language, "Group", "selection").into(),
            "<image>" => crate::i18n::tr(&app.ui.language, "Image").into(),
            "<rectangle>" => crate::i18n::tr(&app.ui.language, "Rectangle").into(),
            "<ellipse>" => crate::i18n::tr(&app.ui.language, "Ellipse").into(),
            "<polygon>" => crate::i18n::tr(&app.ui.language, "Polygon").into(),
            "<line>" => crate::i18n::tr(&app.ui.language, "Line").into(),
            _ => crate::i18n::tr(&app.ui.language, "Path").into(),
        },
    }
}

pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    if app.session.active().is_none() {
        crate::rtl::label(ui, egui::RichText::new(crate::i18n::tr(&app.ui.language, "No document open")).color(t.text_dim));
        return;
    }
    ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
    let info = sel_info(app);
    let has_text = app.session.active().is_some_and(|s| s.selection.text.is_some());
    if !(info.is_none() && !has_text && app.session.tool_id() == "page") {
        selection_band(ui, &selection_title(app, &info));
    }
    if has_text {
        text_style_section(app, ui);
        divider(ui);
        section(ui, crate::i18n::tr(&app.ui.language, "Appearance"), true);
        text_appearance_section(app, ui);
        divider(ui);
        section(ui, crate::i18n::tr(&app.ui.language, "Character"), true);
        character_section(app, ui);
        divider(ui);
        section(ui, crate::i18n::tr(&app.ui.language, "Paragraph"), true);
        paragraph_section(app, ui);
        divider(ui);
        section(ui, crate::i18n::tr(&app.ui.language, "Bullets and Numbering"), true);
        bullets_section(app, ui);
        divider(ui);
        // The frame that shows the caret, as with the frame selected.
        if text_frame_target(app).is_some() {
            section(ui, crate::i18n::tr(&app.ui.language, "Text Frame"), true);
            text_frame_section(app, ui);
            divider(ui);
        }
        section(ui, crate::i18n::tr(&app.ui.language, "Quick Actions"), true);
        quick_actions_text(app, ui);
        return;
    }
    if info.is_none() && app.session.active().is_some_and(|st| !st.selection.guides.is_empty()) {
        section(ui, crate::i18n::tr(&app.ui.language, "Transform"), true);
        guide_section(app, ui);
        return;
    }
    // The Page tool with no objects selected: the page's own settings, as InDesign's.
    if info.is_none() && (app.session.tool_id() == "page" || app.session.active().is_some_and(|st| st.editing_parents)) {
        if let Some((spread, page)) = crate::canvas::page_target(app) {
            page_sections(app, ui, spread, page);
        }
        return;
    }
    let Some(i) = info else {
        document_sections(app, ui);
        return;
    };
    if app.session.active().is_some_and(|st| !st.selection.anchors.is_empty() || !st.selection.wrap_anchors.is_empty()) {
        anchor_point_sections(app, ui, &i);
        return;
    }
    section(ui, crate::i18n::tr(&app.ui.language, "Object Style"), true);
    object_style_section(app, ui);
    divider(ui);
    section(ui, crate::i18n::tr(&app.ui.language, "Transform"), true);
    transform_section(app, ui, &i);
    divider(ui);
    if i.is_text && i.count == 1 {
        text_style_section(app, ui);
        divider(ui);
    }
    section(ui, crate::i18n::tr(&app.ui.language, "Appearance"), true);
    appearance_section(app, ui, &i);
    divider(ui);
    if i.is_text && i.count == 1 {
        section(ui, crate::i18n::tr(&app.ui.language, "Character"), true);
        character_section(app, ui);
        divider(ui);
        section(ui, crate::i18n::tr(&app.ui.language, "Paragraph"), true);
        paragraph_section(app, ui);
        divider(ui);
    }
    section(ui, crate::i18n::tr(&app.ui.language, "Align"), true);
    align_row(app, ui);
    divider(ui);
    flex_properties(app, ui, i.count);
    if i.count > 1 {
        section(ui, crate::i18n::tr(&app.ui.language, "Pathfinder"), true);
        pathfinder_row(app, ui);
        divider(ui);
    }
    if i.is_text && i.count == 1 {
        section(ui, crate::i18n::tr(&app.ui.language, "Text Frame"), true);
        text_frame_section(app, ui);
        divider(ui);
    } else {
        if frame_fitting_section_shown(&i) {
            section(ui, crate::i18n::tr(&app.ui.language, "Frame Fitting"), true);
            frame_fitting_section(app, ui);
            divider(ui);
        }
        section(ui, crate::i18n::tr(&app.ui.language, "Text Wrap"), true);
        wrap_section(app, ui, &i);
        divider(ui);
    }
    section(ui, crate::i18n::tr(&app.ui.language, "Quick Actions"), true);
    quick_actions_object(app, ui, &i);
}

/// The fitting buttons, as InDesign's Properties panel shows them for a graphic frame.
pub(crate) const FITTINGS: [(&str, &str, &str); 5] = [
    ("fit-fill", "fillProportionally", "Fill Frame Proportionally"),
    ("fit-prop", "fitProportionally", "Fit Content Proportionally"),
    ("fit-content", "fitContentToFrame", "Fit Content to Frame"),
    ("fit-frame", "fitFrameToContent", "Fit Frame to Content"),
    ("fit-center", "centerContent", "Center Content"),
];

/// Whether the first selected frame's graphic is refitted whenever the frame is resized (Auto-Fit).
fn auto_fit(app: &DesignApp) -> bool {
    app.session
        .active()
        .and_then(|st| st.selection.items.first().and_then(|id| st.doc.item(*id)))
        .and_then(|it| it.graphic())
        .is_some_and(|g| g.auto_fit != designcraft_doc::Fitting::None)
}

/// Whether the Properties panel has a Frame Fitting section for the selection: a graphic frame that is not a text
/// frame of its own.
fn frame_fitting_section_shown(i: &SelInfo) -> bool {
    i.is_graphic && !(i.is_text && i.count == 1)
}

/// Frame Fitting for a graphic frame: the fitting buttons and Auto-Fit on one row; `•••` shows Frame Fitting
/// Options….
fn frame_fitting_section(app: &mut DesignApp, ui: &mut Ui) {
    use crate::framework_transform::{button, check, icon_button, more_options};
    let lang = app.ui.language.clone();
    let b = block(ui, FIELD_H);
    for (k, (icon, mode, tip)) in FITTINGS.into_iter().enumerate() {
        let (at, id) = (sub(b, k as f32 * 28.0, 0.0, 23.0, FIELD_H), ui.scope_id().with(("frame-fitting", mode)));
        if icon_button(ui, at, id, icon, crate::i18n::tr(&lang, tip), false) {
            let _ = app.run("object.fit", json!({"mode": mode}));
        }
    }
    let id = ui.scope_id().with("frame-fitting-auto");
    let auto_x = FITTINGS.len() as f32 * 28.0 + 4.0;
    if let Some(on) =
        check(ui, Some(sub(b, auto_x, 0.0, (b.width() - auto_x).max(0.0), FIELD_H)), id, crate::i18n::tr(&lang, "Auto-Fit"), auto_fit(app), true)
    {
        let _ = app.run("object.fittingOptions", json!({"autoFit": on}));
    }
    let shown = app.ui.properties_more.frame_fitting;
    if shown {
        ui.add_space(5.0);
        let id = ui.scope_id().with("frame-fitting-options");
        let b = block(ui, FIELD_H);
        if button(ui, Some(sub(b, 0.0, 0.0, 64.0, FIELD_H)), id, crate::i18n::tr(&lang, "Options"), true).clicked() {
            crate::menus::activate(app, "app.fittingOptions", &Value::Null);
        }
    }
    let id = ui.scope_id().with("frame-fitting-more");
    if more_options(ui, &lang, id, Some(shown)) {
        app.ui.properties_more.frame_fitting = !shown;
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
#[cfg(test)]
mod tests;
