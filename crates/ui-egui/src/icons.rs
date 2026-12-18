//! DesignCraft's icons: the SVG set of `icon_data.rs`, registered with the framework by [`register`] and named by
//! [`id`]. Components show an icon through `IconSpec::svg(id(name))`; [`paint`], [`paint_in`] and [`paint_with`] paint
//! one in a colour of the theme tokens where a glyph or a hand-laid row draws it.

use std::collections::HashMap;
use std::sync::{Once, OnceLock};

use craft_behavior::IconId;
use craft_ui_widgets::primitives::{ContentPainterCx, IconSpec, paint_icon};
use craft_ui_widgets::runtime::env::{Direction, Env};
use craft_ui_widgets::style::{DataColor, Ink, UiTokens};
use egui::{Color32, Painter, Rect, vec2};

use crate::icon_data::{DESIGNCRAFT_ICONS, ICONS, PREFIX};

/// Registers the app's icon set with the framework, once per process; every window and test may call it.
pub fn register() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| craft_ui::primitives::register_app_icons(&DESIGNCRAFT_ICONS));
}

/// The framework id of the set's icon `name`. A name the set lacks gets an id no icon has; in a test build it fails the
/// test, so every test that paints an icon checks its name.
pub fn id(name: &str) -> IconId {
    let id = lookup(name);
    #[cfg(test)]
    {
        register();
        assert!(craft_ui_widgets::primitives::has_icon(&id), "`{name}` is not in DesignCraft's icon set");
    }
    id
}

/// The framework id of the set's icon `name`, unchecked.
fn lookup(name: &str) -> IconId {
    match registered(name) {
        Some(id) => IconId::new(id),
        None => IconId::from(std::borrow::Cow::Owned(format!("{PREFIX}{name}"))),
    }
}

/// The registered id of the set's icon `name`, as a static name: a command's icon (`CommandDef::with_icon`) shows in
/// the palette and menus only when its name is static.
pub fn registered(name: &str) -> Option<&'static str> {
    static IDS: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let ids = IDS.get_or_init(|| ICONS.iter().filter_map(|(id, _)| Some((id.strip_prefix(PREFIX)?, *id))).collect());
    ids.get(name).copied()
}

/// Icon `name` in `c`, a colour of the theme tokens the caller picked for its state.
pub fn spec(name: &str, c: Color32) -> IconSpec<'static> {
    IconSpec::svg(id(name)).data_color(DataColor::new(c))
}

/// Paints icon `name` into `r` in `c`, for a glyph: with the painter and theme tokens the framework hands it.
pub fn paint(p: &Painter, tokens: &UiTokens, r: Rect, name: &str, c: Color32) {
    paint_icon(p, tokens, Direction::Ltr, r, &spec(name, c));
}

/// Paints icon `name` into `r` in `c` with `p`, in the env of `ui`, the scope it paints for.
pub fn paint_in(ui: &egui::Ui, p: &Painter, r: Rect, name: &str, c: Color32) {
    paint_with(&ContentPainterCx::new(p.clone(), &Env::of(ui), Ink::OnPanel), r, name, c);
}

/// Paints icon `name` into `r` in `c` with a content painter.
pub fn paint_with(cx: &ContentPainterCx<'_>, r: Rect, name: &str, c: Color32) {
    cx.with_draw(|draw| draw.icon(r, &spec(name, c)));
}

/// An icon-sized clickable button. Returns the response.
pub fn button(ui: &mut egui::Ui, name: &str, size: f32, selected: bool, tip: &str) -> egui::Response {
    let t = crate::theme::Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click());
    if selected {
        ui.painter().rect_filled(r, 3.0, t.tool_active);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 3.0, t.hover);
    }
    let pad = size * 0.16;
    paint_in(ui, ui.painter(), r.shrink(pad), name, if selected { t.text_strong } else { t.icon });
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, tip));
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_ui(|ui| {
            crate::rtl::label(ui, tip);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_ui::primitives::has_icon;

    /// The icon names of the app's name tables: the panels, the tools and the value-to-icon maps.
    fn tabled_names() -> Vec<&'static str> {
        use crate::panels::properties::{FITTINGS, WRAP_MODES, align_to_icon, direction_icon};
        let mut names: Vec<&'static str> = crate::dock::all_panels().map(|p| p.2).collect();
        names.extend(designcraft_tools::TOOL_GROUPS.iter().flat_map(|g| g.iter()).map(|t| t.icon));
        names.extend(crate::panels::tabs::ALIGNS.iter().map(|(a, _)| crate::panels::tabs::tab_icon(*a)));
        names.extend(["leftToRight", "rightToLeft"].map(|d| direction_icon(d).0));
        names.extend(["selection", "keyObject", "margins", "page", "spread"].map(align_to_icon));
        names.extend(FITTINGS.iter().map(|f| f.0));
        names.extend(WRAP_MODES.iter().map(|m| m.0));
        names
    }

    /// Every icon name of the app's tables is in the registered set; a name without a document would draw nothing.
    #[test]
    fn every_tabled_icon_is_registered() {
        register();
        register();
        let missing: Vec<&str> = tabled_names().into_iter().filter(|n| !has_icon(&id(n))).collect();
        assert!(missing.is_empty(), "icons not in the registered set: {missing:?}");
        assert!(!has_icon(&lookup("no-such-icon")), "an unknown name resolves");
    }

    /// Each panel and each tool shows its own drawing: no two distinct names among them share a document.
    #[test]
    fn panel_and_tool_icons_are_pairwise_different_documents() {
        let mut names: Vec<&str> = crate::dock::all_panels().map(|p| p.2).collect();
        names.extend(designcraft_tools::TOOL_GROUPS.iter().flat_map(|g| g.iter()).map(|t| t.icon));
        names.sort_unstable();
        names.dedup();
        let document = |name: &str| -> Vec<u8> {
            let wanted = id(name);
            let (_, svg) = ICONS.iter().find(|(n, _)| *n == wanted.name()).unwrap_or_else(|| panic!("{name} is not in the set"));
            svg.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect()
        };
        let docs: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (*n, document(n))).collect();
        for (i, (a, da)) in docs.iter().enumerate() {
            for (b, db) in &docs[i + 1..] {
                assert_ne!(da, db, "{a} and {b} are the same drawing");
            }
        }
    }

    /// Every document in the set parses: the framework parses lazily and only logs a refused document, which then draws nothing.
    #[test]
    fn every_svg_in_the_set_parses() {
        register();
        let unparsed: Vec<&str> = ICONS.iter().map(|(n, _)| *n).filter(|n| !has_icon(&IconId::new(*n))).collect();
        assert!(unparsed.is_empty(), "icons whose SVG does not parse: {unparsed:?}");
    }

    /// Icons that sit side by side in one control or menu must not share a drawing.
    #[test]
    fn look_alike_groups_have_pairwise_different_documents() {
        let groups: [&[&str]; 5] = [
            &["align-to", "align-to-key", "align-to-margins", "align-to-page", "align-to-spread"],
            &[
                "dist-top",
                "dist-vcenter",
                "dist-bottom",
                "dist-left",
                "dist-hcenter",
                "dist-right",
                "objdistribute-h",
                "objdistribute-v",
                "objalign-left",
                "objalign-hcenter",
                "objalign-right",
                "objalign-top",
                "objalign-vcenter",
                "objalign-bottom",
            ],
            &["pf-add", "pf-subtract", "pf-intersect", "pf-exclude", "pf-minus-back"],
            &[
                "path-join",
                "path-open",
                "path-close",
                "path-reverse",
                "shape-rect",
                "shape-rounded",
                "shape-beveled",
                "shape-inverse",
                "shape-ellipse",
                "shape-triangle",
                "shape-polygon",
                "shape-line",
                "shape-orthogonal",
                "point-plain",
                "point-corner",
                "point-smooth",
                "point-symmetrical",
            ],
            &["vjust-top", "vjust-center", "vjust-bottom", "vjust-justify", "text-columns", "text-gutter", "text-inset", "text-autosize"],
        ];
        let document = |name: &str| -> Vec<u8> {
            let wanted = id(name);
            let (_, svg) = ICONS.iter().find(|(n, _)| *n == wanted.name()).unwrap_or_else(|| panic!("{name} is not in the set"));
            svg.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect()
        };
        for group in groups {
            for (i, a) in group.iter().enumerate() {
                for b in &group[i + 1..] {
                    assert_ne!(document(a), document(b), "{a} and {b} are the same drawing");
                }
            }
        }
    }
}
