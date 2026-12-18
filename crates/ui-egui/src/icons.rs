//! DesignCraft's icons: the SVG set of `icon_data.rs`, registered with the framework by [`register`] and named by
//! [`id`]. Components show an icon through `IconSpec::svg(id(name))`; [`paint`], [`paint_in`] and [`paint_with`] paint
//! one in a colour of the theme tokens where a glyph or a hand-laid row draws it.
//!
//! The set is drawn on a 16-unit grid, shown at one unit per point so its edges land on whole pixels at 1x and 2x:
//! small places show it in a `size.icon.md` square ([`small_side`]), and the tool rail and the dock's icon column, whose
//! boxes are `size.icon.lg`, show the [`boxed_id`] copy, which keeps the drawing at its size with a margin round it.

use std::collections::HashMap;
use std::sync::{Once, OnceLock};

use craft_behavior::IconId;
use craft_ui::primitives::AppIcons;
use craft_ui_widgets::primitives::{ContentPainterCx, IconSpec, paint_icon};
use craft_ui_widgets::runtime::env::{Direction, Env};
use craft_ui_widgets::style::{DataColor, Ink, UiTokens};
use egui::{Color32, Painter, Rect, pos2, vec2};

use crate::icon_data::{DESIGNCRAFT_ICONS, ICONS, PREFIX};

/// The units of the set's grid.
const GRID: f32 = 16.0;

/// The side in points of the box the tool rail and the dock's icon column show an icon in, `size.icon.lg` of the
/// default interface size; the drawing keeps one unit per point inside it.
const BOX: f32 = 20.0;

/// The prefix of the [`boxed_id`] copies' ids.
const BOXED_PREFIX: &str = "dc-boxed-";

/// Registers the app's icon set with the framework, once per process; every window and test may call it.
pub fn register() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        craft_ui::primitives::register_app_icons(&DESIGNCRAFT_ICONS);
        craft_ui::primitives::register_app_icons(&boxed().set);
    });
}

/// The set's copies for `size.icon.lg` boxes, each document's grid widened by [`boxed_document`], and the id of each
/// name's copy.
struct Boxed {
    set: AppIcons,
    ids: HashMap<&'static str, &'static str>,
}

/// The boxed copies, built once from the set.
fn boxed() -> &'static Boxed {
    static BOXED: OnceLock<Boxed> = OnceLock::new();
    BOXED.get_or_init(|| {
        let icons: Vec<(&'static str, &'static [u8])> = ICONS
            .iter()
            .filter_map(|(id, svg)| {
                let name = id.strip_prefix(PREFIX)?;
                let boxed_id: &'static str = Box::leak(format!("{BOXED_PREFIX}{name}").into_boxed_str());
                let document: &'static [u8] = Box::leak(boxed_document(svg).into_boxed_slice());
                Some((boxed_id, document))
            })
            .collect();
        let ids = icons.iter().zip(ICONS).filter_map(|((boxed_id, _), (id, _))| Some((id.strip_prefix(PREFIX)?, *boxed_id))).collect();
        Boxed { set: AppIcons::new("designcraft-boxed", None, Box::leak(icons.into_boxed_slice())), ids }
    })
}

/// `svg` for a [`BOX`]-point box: a document on the [`GRID`]-unit grid gets a viewBox widened evenly on every side, so
/// the box shows its grid at one unit per point; a document on another grid stays as drawn and fills the box.
fn boxed_document(svg: &[u8]) -> Vec<u8> {
    const ATTRIBUTE: &[u8] = b"viewBox=\"";
    let Some(start) = svg.windows(ATTRIBUTE.len()).position(|w| w == ATTRIBUTE).map(|at| at + ATTRIBUTE.len()) else {
        return svg.to_vec();
    };
    let Some(len) = svg[start..].iter().position(|b| *b == b'"') else { return svg.to_vec() };
    let Ok(text) = std::str::from_utf8(&svg[start..start + len]) else { return svg.to_vec() };
    let values: Vec<f32> =
        text.split(|c: char| c.is_ascii_whitespace() || c == ',').filter(|v| !v.is_empty()).filter_map(|v| v.parse().ok()).collect();
    let [x, y, w, h] = values[..] else { return svg.to_vec() };
    if w != GRID || h != GRID {
        return svg.to_vec();
    }
    let margin = (BOX - GRID) / 2.0;
    let widened = format!("{} {} {} {}", x - margin, y - margin, w + 2.0 * margin, h + 2.0 * margin);
    [&svg[..start], widened.as_bytes(), &svg[start + len..]].concat()
}

/// The framework id of the copy of icon `name` for a `size.icon.lg` box (the tool rail, the dock's icon column), which
/// shows a 16-unit drawing at one unit per point with a margin round it. A name the set lacks gets an id no icon has;
/// in a test build it fails the test, as [`id`] does.
pub fn boxed_id(name: &str) -> IconId {
    let id = match boxed().ids.get(name) {
        Some(id) => IconId::new(id),
        None => IconId::from(std::borrow::Cow::Owned(format!("{BOXED_PREFIX}{name}"))),
    };
    #[cfg(test)]
    {
        register();
        assert!(craft_ui_widgets::primitives::has_icon(&id), "`{name}` is not in DesignCraft's icon set");
    }
    id
}

/// The side of an icon in a small place (a control bar or panel button, a field's icon): `size.icon.md`, where the
/// default interface size shows the set's grid at one unit per point.
pub fn small_side(tokens: &UiTokens) -> f32 {
    tokens.size.icon.md
}

/// A square of `side` points, rounded to whole pixels at `ppp`, centred in `at` with its corner on a whole pixel. The
/// framework fits an icon into the whole pixels of its square, so a square that starts mid-pixel loses a row and a
/// column of the drawing's pixels; this one keeps them all, up to half a pixel off `at`'s centre.
pub fn pixel_square(at: Rect, side: f32, ppp: f32) -> Rect {
    let side = (side * ppp).round().max(1.0) / ppp;
    let corner = at.center() - vec2(side, side) / 2.0;
    Rect::from_min_size(pos2((corner.x * ppp).round() / ppp, (corner.y * ppp).round() / ppp), vec2(side, side))
}

/// `at` moved by under half a pixel, so that a square of `side` a component centres in it (an icon button's glyph)
/// starts on a whole pixel at `ppp`, as [`pixel_square`] places it. The rect keeps its size; egui paints a rect's fill
/// on whole pixels either way.
pub fn centred_on_pixels(at: Rect, side: f32, ppp: f32) -> Rect {
    at.translate(pixel_square(at, side, ppp).center() - at.center())
}

/// The rect to show a small icon button of the set at in the cell `at`: the button shows its glyph at [`small_side`]
/// (`GlyphRole::Tool`), or the cell's shorter side when that is less, and the rect is `at` as [`centred_on_pixels`]
/// moves it, so the glyph keeps its pixels.
pub fn small_button_at(ui: &egui::Ui, at: Rect) -> Rect {
    let side = small_side(&Env::of(ui).tokens).min(at.width()).min(at.height());
    centred_on_pixels(at, side, ui.ctx().pixels_per_point())
}

/// The square to show a small icon of the set in, inside `at`: [`small_side`], or `at`'s shorter side when that is
/// less, placed by [`pixel_square`].
pub fn small_square(ui: &egui::Ui, at: Rect) -> Rect {
    let side = small_side(&Env::of(ui).tokens).min(at.width()).min(at.height());
    pixel_square(at, side, ui.ctx().pixels_per_point())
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

/// Paints icon `name` into `r` in `c`, for a glyph: with the painter and theme tokens the framework hands it. The icon
/// is the square of `r`'s shorter side on whole pixels ([`pixel_square`]), and its `fixed` parts keep their colours.
pub fn paint(p: &Painter, tokens: &UiTokens, r: Rect, name: &str, c: Color32) {
    let square = pixel_square(r, r.width().min(r.height()), p.pixels_per_point());
    paint_icon(p, tokens, Direction::Ltr, square, &spec(name, c));
}

/// Paints icon `name` into `r` in `c` with `p`, in the env of `ui`, the scope it paints for.
pub fn paint_in(ui: &egui::Ui, p: &Painter, r: Rect, name: &str, c: Color32) {
    paint_with(&ContentPainterCx::new(p.clone(), &Env::of(ui), Ink::OnPanel), r, name, c);
}

/// Paints icon `name` into `r` in `c` with a content painter, as [`paint`] places it.
pub fn paint_with(cx: &ContentPainterCx<'_>, r: Rect, name: &str, c: Color32) {
    let square = pixel_square(r, r.width().min(r.height()), cx.painter.pixels_per_point());
    cx.with_draw(|draw| draw.icon(square, &spec(name, c)));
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

    /// Every document in the set and every boxed copy parses: the framework parses lazily and only logs a refused
    /// document, which then draws nothing.
    #[test]
    fn every_svg_in_the_set_parses() {
        register();
        let unparsed: Vec<&str> = ICONS.iter().map(|(n, _)| *n).filter(|n| !has_icon(&IconId::new(n))).collect();
        assert!(unparsed.is_empty(), "icons whose SVG does not parse: {unparsed:?}");
        let unparsed: Vec<&str> = boxed().set.icons.iter().map(|(n, _)| *n).filter(|n| !has_icon(&IconId::new(n))).collect();
        assert!(unparsed.is_empty(), "boxed copies whose SVG does not parse: {unparsed:?}");
    }

    /// The root viewBox of `svg`.
    fn view_box(svg: &[u8]) -> [f32; 4] {
        let text = std::str::from_utf8(svg).unwrap();
        let start = text.find("viewBox=\"").unwrap() + "viewBox=\"".len();
        let values: Vec<f32> = text[start..].split('"').next().unwrap().split_whitespace().map(|v| v.parse().unwrap()).collect();
        values.try_into().unwrap()
    }

    /// A boxed copy of a drawing on the grid shows it at one unit per point in the box, centred, with its other markup
    /// kept; a drawing on another grid is left to fill the box.
    #[test]
    fn a_boxed_grid_drawing_keeps_one_unit_per_point_in_the_box() {
        let drawn = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" stroke-width="1"><path class="fixed" d="M1.5 1.5H14.5"/></svg>"#;
        let boxed = boxed_document(drawn);
        let ([x, y, w, h], [bx, by, bw, bh]) = (view_box(drawn), view_box(&boxed));
        assert_eq!((BOX / bw, BOX / bh), (1.0, 1.0), "the box shows a unit per point");
        assert_eq!((bx + bw / 2.0, by + bh / 2.0), (x + w / 2.0, y + h / 2.0), "the drawing is centred");
        let rest = |svg: &[u8]| String::from_utf8_lossy(svg).split_once('>').map(|(_, rest)| rest.to_owned());
        assert_eq!(rest(&boxed), rest(drawn), "the drawing itself is unchanged");
        let other = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M3 3H21"/></svg>"#;
        assert_eq!(boxed_document(other), other.to_vec(), "another grid is left as drawn");
    }

    /// An icon's square keeps its side in whole pixels and starts on a whole pixel wherever its cell lies, so the
    /// framework draws every pixel of the drawing; a button's cell moves under half a pixel so its centred glyph does too.
    #[test]
    fn small_icons_land_on_whole_pixels() {
        let whole = |v: f32, ppp: f32| ((v * ppp) - (v * ppp).round()).abs() < 1e-3;
        for ppp in [1.0, 1.5, 2.0] {
            for at in [Rect::from_min_size(pos2(10.0, 12.5), vec2(23.0, 21.0)), Rect::from_min_size(pos2(0.25, 3.0), vec2(18.0, 18.0))] {
                let square = pixel_square(at, 16.0, ppp);
                assert!(whole(square.min.x, ppp) && whole(square.min.y, ppp), "{at:?} at {ppp}x starts mid-pixel: {square:?}");
                assert!(whole(square.width(), ppp) && (square.width() - 16.0).abs() * ppp <= 0.5, "{at:?} at {ppp}x: {square:?}");
                assert!((square.center() - at.center()).length() * ppp <= 0.75, "{at:?} at {ppp}x moves off centre: {square:?}");
                let cell = centred_on_pixels(at, 16.0, ppp);
                assert_eq!(cell.size(), at.size(), "the cell keeps its size");
                assert!((cell.center() - at.center()).length() * ppp <= 0.75, "{cell:?} moves off {at:?}");
                let glyph = Rect::from_center_size(cell.center(), square.size());
                assert!(whole(glyph.min.x, ppp) && whole(glyph.min.y, ppp), "{at:?} at {ppp}x: the glyph starts mid-pixel in {cell:?}");
            }
        }
    }
}
