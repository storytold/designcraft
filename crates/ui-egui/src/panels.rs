//! Panels and shared panel helpers.

pub mod cell_stroke;
pub mod conditions;
pub mod datamerge;
pub mod flattener;
pub mod glyphs;
pub mod history;
pub mod interactive;
pub mod layers;
pub mod library;
pub mod notes;
pub mod pages;
pub mod properties;
pub mod separations;
pub mod special_characters;
pub mod story;
pub mod styles;
pub mod swatches;
pub mod table;
pub mod tabs;
pub mod typography;

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod book_toc_tests;
#[cfg(test)]
mod color_panel_tests;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;

use designcraft_doc::{Content, StrokeAlign, WrapMode};
use designcraft_geom::Rect;
use egui::vec2;
use serde_json::{Value, json};

use craft_font_manager::picker::{
    FamilySet, FilterLayout, FontFilters, FontPicker, FontPickerSettings, FontPreviewSize, FormatMarks, HostFontGroup, HostFontRow, SampleText,
};

use designcraft_fonts::{FamilyEntry, FamilySource};

use crate::DesignApp;
use crate::theme::Tokens;

/// Summary of the current object selection (for the Control panel and Properties).
#[derive(Clone, Debug)]
pub struct SelInfo {
    /// Bounds measured from the rulers' zero point (as the X/Y fields show them).
    pub page_rect: Rect,
    /// Width and height of the selected objects themselves (with points selected, `page_rect`
    /// measures the points).
    pub object_size: (f64, f64),
    pub count: usize,
    pub fill: String,
    pub stroke: String,
    pub stroke_weight: f64,
    pub stroke_align: StrokeAlign,
    pub opacity: f64,
    pub shadow: bool,
    pub wrap: &'static str,
    pub columns: Option<u32>,
    pub kind: &'static str,
    pub is_graphic: bool,
    pub is_text: bool,
    /// Stroke type id (`solid`, `dashed`, `thickThin`, …).
    pub stroke_kind: String,
    /// Uniform corner (shape, size) — the first corner.
    pub corner: (designcraft_geom::corners::CornerShape, f64),
    pub wrap_invert: bool,
    /// Text wrap offsets: top, left, bottom, right.
    pub wrap_offsets: [f64; 4],
    pub wrap_side: String,
    pub wrap_contour: String,
    /// Contour Options › Include Inside Edges (an Alpha Channel or Detect Edges contour).
    pub wrap_inside_edges: bool,
    /// Image Path contour: the saved path's name the wrap stores (empty: automatic).
    pub wrap_contour_path: String,
    /// Image Path contour: the path an automatic wrap follows (the image's clipping path, else its
    /// first path), once the image's paths are read.
    pub wrap_auto_path: String,
    /// Image Path contour: the names of the paths saved in the placed image, once read.
    pub wrap_image_paths: Vec<String>,
    /// Image Path contour: why it follows the frame instead of a saved path.
    pub wrap_path_fallback: Option<designcraft_doc::PathFallback>,
    pub locked: bool,
}

/// Colour edits go to text: text is selected, or text frames are selected with Formatting
/// Affects Text on.
pub fn colors_affect_text(app: &DesignApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    st.selection.text.is_some()
        || (app.ui.formatting_affects_text && st.selection.items.iter().any(|id| st.doc.item(*id).is_some_and(|i| i.is_text_frame())))
}

/// Fill and stroke swatches and tints of what colour edits apply to: the text (see
/// [`colors_affect_text`]) or the first selected object.
pub fn color_target(app: &mut DesignApp) -> Option<(String, f32, String, f32)> {
    if colors_affect_text(app) {
        let a = text_attrs(app)?;
        let c = &a["chars"];
        let tint = |k: &str| c[k].as_f64().unwrap_or(1.0) as f32;
        return Some((c["fill"].as_str()?.to_string(), tint("fillTint"), c["stroke"].as_str()?.to_string(), tint("strokeTint")));
    }
    let i = sel_info(app)?;
    Some((i.fill, sel_tint(app, false), i.stroke, sel_tint(app, true)))
}

/// [`color_target`], or with nothing selected the colours new shapes get (the Color and Swatches
/// panels then edit those, as InDesign's do).
pub fn color_target_or_defaults(app: &mut DesignApp) -> Option<(String, f32, String, f32)> {
    color_target(app).or_else(|| {
        let state = app.session.active()?;
        if !state.selection.items.is_empty() || state.selection.text.is_some() || state.selection.cells.is_some() {
            return None;
        }
        let colors = &state.doc.settings.new_object;
        Some((colors.fill.clone(), colors.fill_tint, colors.stroke.clone(), colors.stroke_tint))
    })
}

/// Apply a swatch (and tint) to the fill or stroke of what colour edits apply to.
pub fn apply_swatch(app: &mut DesignApp, stroke: bool, swatch: &str, tint: Option<f32>) -> Result<Value, String> {
    remember_swatch(app, swatch);
    if colors_affect_text(app) {
        let (k, kt) = if stroke { ("stroke", "strokeTint") } else { ("fill", "fillTint") };
        let mut attrs = json!({k: swatch});
        if let Some(t) = tint {
            attrs[kt] = json!(t);
        }
        return app.run("type.char", json!({ "attrs": attrs }));
    }
    let mut p = json!({"swatch": swatch});
    if let Some(t) = tint {
        p["tint"] = json!(t);
    }
    app.run(if stroke { "object.stroke" } else { "object.fill" }, p)
}

/// Keep `swatch` as the colour or gradient Apply Color / Apply Gradient use next.
pub fn remember_swatch(app: &mut DesignApp, swatch: &str) {
    let Some(st) = app.session.active() else { return };
    if swatch == designcraft_color::swatch::NONE {
        return;
    }
    if designcraft_color::swatch::resolve_gradient(&st.doc.swatches, swatch).is_some() {
        app.ui.last_gradient = Some(swatch.to_string());
    } else if st.doc.resolve_color(swatch, 1.0).is_some() {
        app.ui.last_color = Some(swatch.to_string());
    }
}

/// Fill (or stroke) tint of the first selected item (1 = 100%).
pub fn sel_tint(app: &DesignApp, stroke: bool) -> f32 {
    let Some(st) = app.session.active() else { return 1.0 };
    st.selection.items.first().and_then(|id| st.doc.item(*id)).map_or(1.0, |it| if stroke { it.stroke.tint } else { it.fill.tint })
}

/// The one selected ruler guide, as the X field (vertical guide) or Y field (horizontal guide)
/// of the Control and Properties panels shows it: measured as the rulers measure, from the zero
/// point (and the page, when rulers restart per page), in that ruler's units.
#[derive(Clone, Copy, Debug)]
pub struct GuideField {
    pub guide: designcraft_doc::GuideSel,
    pub orientation: designcraft_doc::Orientation,
    /// Points from the ruler origin.
    pub value: f64,
    /// Where `value` 0 is: a spread x for a vertical guide, a y for a horizontal one.
    pub origin: f64,
    pub unit: designcraft_geom::Unit,
}

impl GuideField {
    /// Which field shows it: 0 for X, 1 for Y.
    pub fn row(&self) -> usize {
        match self.orientation {
            designcraft_doc::Orientation::Vertical => 0,
            designcraft_doc::Orientation::Horizontal => 1,
        }
    }
    /// The `guide.move` params that put it at `value` (as the field reads).
    pub fn move_to(&self, value: f64) -> Value {
        let g = self.guide;
        json!({"spread": g.spread, "page": g.page, "index": g.index, "position": value + self.origin})
    }
}

/// [`GuideField`] when exactly one ruler guide is selected.
pub fn guide_field(app: &DesignApp) -> Option<GuideField> {
    let st = app.session.active()?;
    let [g] = st.selection.guides.as_slice() else { return None };
    let pg = st.doc.spread(g.spread)?.pages.get(g.page)?;
    let guide = pg.guides.get(g.index)?;
    let (origin, unit) = match guide.orientation {
        designcraft_doc::Orientation::Vertical => (st.doc.ruler_origin(g.spread, guide.position)?.x, st.doc.settings.horizontal_units),
        designcraft_doc::Orientation::Horizontal => (st.doc.ruler_origin(g.spread, pg.x + pg.width / 2.0)?.y, st.doc.settings.vertical_units),
    };
    let value = guide.position - origin;
    value.is_finite().then_some(GuideField { guide: *g, orientation: guide.orientation, value, origin, unit })
}

/// The anchor points selected with Direct Selection, each with where it is in its spread.
pub fn selected_anchor_points(app: &DesignApp) -> Vec<((designcraft_doc::ItemId, usize, usize), designcraft_geom::Point)> {
    let Some(st) = app.session.active() else { return vec![] };
    let d = &st.doc;
    st.selection
        .anchors
        .iter()
        .filter_map(|&(id, si, ai)| {
            let loc = d.find(id)?;
            let it = d.item(id)?;
            let a = it.path.subpaths.get(si)?.anchors.get(ai)?;
            Some(((id, si, ai), (d.parent_xf(&loc) * it.xf) * a.p))
        })
        .collect()
}

pub fn sel_info(app: &DesignApp) -> Option<SelInfo> {
    let st = app.session.active()?;
    if st.selection.items.is_empty() {
        return None;
    }
    let d = &st.doc;
    let with_stroke = app.session.prefs.dimensions_include_stroke;
    let mut b: Option<Rect> = None;
    for id in &st.selection.items {
        let it = d.item(*id)?;
        // Direct Selection of a placed graphic: its bounds, as the Transform fields then set.
        let ib = match it.graphic() {
            Some(g) if st.selection.content => {
                let full = d.find(*id).map_or(designcraft_geom::Affine::IDENTITY, |l| d.parent_xf(&l));
                (full * it.xf * g.xf).transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1))
            }
            _ if with_stroke => it.visible_bounds(),
            _ => it.bounds(),
        };
        b = Some(b.map_or(ib, |r| r.union(ib)));
    }
    let object_size = b.map_or((0.0, 0.0), |r| (r.width(), r.height()));
    // Points selected with Direct Selection: Transform measures the points, not their paths.
    let points = selected_anchor_points(app);
    let b = match points.split_first() {
        Some(((_, p0), rest)) => rest.iter().fold(Rect::from_points(*p0, *p0), |r, (_, p)| r.union_pt(*p)),
        None => b?,
    };
    let first = d.item(st.selection.items[0])?;
    let loc = d.find(first.id)?;
    let o = d.ruler_origin(loc.spread, b.center().x)?;
    // With the graphic selected (Direct Selection), the Text Wrap panel shows its own wrap.
    let tw = match (&first.content, st.selection.content) {
        (Content::Graphic(g), true) => &g.wrap,
        _ => &first.wrap,
    };
    let outline = first.graphic().and_then(|g| d.wrap_outline(g.asset, tw));
    let wrap_image_paths = outline.map(|o| o.paths.clone()).unwrap_or_default();
    let wrap_auto_path = outline.and_then(|o| o.clipping.or(Some(0)).and_then(|i| o.paths.get(i))).cloned().unwrap_or_default();
    let wrap_path_fallback = first.graphic().and_then(|g| d.image_path_fallback(g.asset, tw));
    let wrap = match tw.mode {
        WrapMode::None => "none",
        WrapMode::BoundingBox => "boundingBox",
        WrapMode::Contour => "contour",
        WrapMode::JumpObject => "jumpObject",
        WrapMode::JumpToNextColumn => "jumpToNextColumn",
    };
    Some(SelInfo {
        page_rect: Rect::new(b.x0 - o.x, b.y0 - o.y, b.x1 - o.x, b.y1 - o.y),
        object_size,
        count: st.selection.items.len(),
        fill: first.fill.swatch.clone(),
        stroke: first.stroke.swatch.clone(),
        stroke_weight: first.stroke.weight,
        stroke_align: first.stroke.align,
        opacity: first.opacity as f64,
        shadow: first.effects.drop_shadow.on,
        wrap,
        columns: first.text_frame().map(|t| t.options.columns),
        kind: first.default_label(),
        is_graphic: matches!(first.content, Content::Graphic(_)),
        is_text: first.is_text_frame(),
        stroke_kind: stroke_kind_id(&first.stroke.kind),
        corner: (first.corners.corners[0].shape, first.corners.corners[0].size),
        wrap_invert: tw.invert,
        wrap_side: serde_json::to_value(tw.side).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(),
        // A boundary edited with Direct Selection or the Pen tool replaces the contour type; an imported one keeps
        // the type it was stored with.
        wrap_contour: if tw.user_modified {
            "userModifiedPath".to_string()
        } else {
            serde_json::to_value(tw.contour).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
        },
        wrap_offsets: tw.offsets,
        wrap_inside_edges: tw.inside_edges,
        wrap_contour_path: tw.contour_path.to_string(),
        wrap_auto_path,
        wrap_image_paths,
        wrap_path_fallback,
        locked: first.locked,
    })
}

/// The JSON kind string for a stroke type (`solid`, `dashed`, `thickThin`, …).
pub fn stroke_kind_id(kind: &designcraft_doc::StrokeType) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.get("kind").and_then(Value::as_str).map(str::to_string).or_else(|| v.as_str().map(str::to_string)))
        .unwrap_or_else(|| "solid".into())
}

/// Resolved attributes at the text selection (or the selected text frames).
/// The fonts the active document sees: its own (its `Document Fonts` folder) ahead of the shared
/// ones.
pub fn fonts(app: &DesignApp) -> designcraft_fonts::ScopedFonts<'static> {
    designcraft_fonts::FontDb::global().scoped(font_scope(app))
}

/// The font menus' families in menu order: Western (and other scripts) first, then Japanese,
/// Simplified Chinese, Traditional Chinese and Korean, each alphabetical by the name shown (CJK
/// families by their native names unless Show Font Names in English).
/// macOS's hidden system families (named with a leading `.`) are left out.
pub fn font_menu(app: &DesignApp) -> Vec<designcraft_fonts::FamilyInfo> {
    let mut v = fonts(app).family_infos();
    v.retain(|f| !f.family.starts_with('.'));
    designcraft_fonts::sort_for_menu(&mut v, app.session.prefs.show_font_names_in_english);
    v
}

/// The name the font menus show for `family` (its native name, see [`font_menu`]).
pub fn font_label(app: &DesignApp, menu: &[designcraft_fonts::FamilyInfo], family: &str) -> String {
    let english = app.session.prefs.show_font_names_in_english;
    menu.iter().find(|f| f.family == family).map_or(family, |f| f.label(english)).to_string()
}

/// The active document's font scope (0 without a document or fonts of its own).
pub fn font_scope(app: &DesignApp) -> u32 {
    app.session.active().map_or(0, |d| d.doc.font_scope)
}

pub fn text_attrs(app: &mut DesignApp) -> Option<Value> {
    let v = app.session.execute("type.selectionAttrs", &json!({})).ok()?;
    if v.is_null() { None } else { Some(serde_json::to_value(v).ok()?) }
}

/// Count the preflight errors last found for the active document: `None` until its first check
/// ends, and 0 with no document open.
pub fn preflight_errors(app: &mut DesignApp, ctx: &egui::Context) -> Option<usize> {
    match crate::preflight_worker::issues(app, ctx) {
        Some(issues) => Some(issues.iter().filter(|i| i.severity == "error").count()),
        None => app.session.active().is_none().then_some(0),
    }
}

/// Height of one swatch-menu row.
const SWATCH_MENU_ROW_H: f32 = 22.0;

/// One swatch-menu row: a chip and the swatch name; the whole row is clickable (the chip included).
/// `name == current` highlights it. Returns true when the row was clicked.
/// Where a swatch row's name starts, after its chip.
const SWATCH_MENU_TEXT_X: f32 = 28.0;

fn swatch_menu_font() -> egui::FontId {
    egui::FontId::proportional(12.5)
}

/// One swatch in a swatch list, `width` wide: the swatch under the pointer is highlighted (white
/// on blue, like a menu), the current one shaded.
pub fn swatch_menu_row(ui: &mut egui::Ui, doc: &designcraft_doc::Document, name: &str, current: &str, width: f32) -> bool {
    let t = Tokens::get(ui.ctx());
    let (row, resp) = ui.allocate_exact_size(vec2(width, SWATCH_MENU_ROW_H), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, name == current, name));
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(row, 2.0, t.accent_strong);
    } else if name == current {
        ui.painter().rect_filled(row, 2.0, t.row_selected);
    }
    let (c, g) = crate::widgets::swatch_colors(doc, name, 1.0);
    let chip = egui::Rect::from_min_size(row.min + vec2(4.0, 3.0), vec2(16.0, 16.0));
    crate::widgets::paint_chip(ui.painter(), chip, c, g);
    // A name too long for the list is cut at the row's end.
    let text = ui.painter().with_clip_rect(ui.clip_rect().intersect(row.shrink2(vec2(2.0, 0.0))));
    crate::rtl::paint(
        &text,
        row.min + vec2(SWATCH_MENU_TEXT_X, SWATCH_MENU_ROW_H / 2.0),
        egui::Align2::LEFT_CENTER,
        name,
        swatch_menu_font(),
        if hovered { egui::Color32::WHITE } else { t.text },
    );
    resp.clicked()
}

/// The list in a swatch popup → the swatch picked. It is as wide as its longest name (within
/// limits), and its rows stop short of the scroll bar that floats over the list's edge.
pub fn swatch_list(ui: &mut egui::Ui, doc: &designcraft_doc::Document, current: &str) -> Option<String> {
    let font = swatch_menu_font();
    let widest = doc
        .swatches
        .iter()
        .map(|sw| ui.painter().layout_no_wrap(sw.name.clone(), font.clone(), egui::Color32::PLACEHOLDER).size().x)
        .fold(0.0, f32::max);
    let scroll = &ui.spacing().scroll;
    let bar = scroll.bar_inner_margin + scroll.bar_width + scroll.bar_outer_margin;
    let width = (SWATCH_MENU_TEXT_X + widest + 10.0 + bar).clamp(200.0, 360.0);
    ui.set_min_width(width);
    ui.set_max_width(width);
    let mut picked = None;
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        for sw in &doc.swatches {
            if swatch_menu_row(ui, doc, &sw.name, current, width - bar) {
                picked = Some(sw.name.clone());
                ui.close();
            }
        }
    });
    picked
}

/// A swatch dropdown showing a chip and name; `on_pick` gets the chosen swatch name. Returns the
/// chip's response (`None` without a document), for a caller to label or annotate.
pub fn swatch_picker(
    app: &mut DesignApp,
    ui: &mut egui::Ui,
    id: &str,
    current: Option<String>,
    on_pick: impl FnOnce(&mut DesignApp, String),
) -> Option<egui::Response> {
    let doc = app.session.active().map(|d| d.doc.clone())?;
    let cur = current.unwrap_or_default();
    let (c, g) = crate::widgets::swatch_colors(&doc, &cur, 1.0);
    let mut picked = None;
    let resp = ui
        .push_id(id, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(30.0, 18.0), egui::Sense::click());
            crate::widgets::paint_chip(
                ui.painter(),
                egui::Rect::from_min_size(r.min, vec2(18.0, 18.0)),
                if cur.is_empty() { Some(crate::theme::Tokens::get(ui.ctx()).text_disabled) } else { c },
                g,
            );
            crate::icons::paint_in(
                ui,
                ui.painter(),
                egui::Rect::from_min_size(r.min + vec2(18.0, 3.0), vec2(12.0, 12.0)),
                "chevron-down",
                Tokens::get(ui.ctx()).icon,
            );
            egui::Popup::menu(&resp).show(|ui| {
                picked = swatch_list(ui, &doc, &cur);
            });
            resp
        })
        .inner;
    if let Some(p) = picked {
        on_pick(app, p);
    }
    Some(resp)
}

/// A font picked in a font field: the family, and the style when one of its style rows was picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontPick {
    pub family: String,
    pub style: Option<String>,
}

/// The sample texts the font fields' lists can preview (the first is the text selection's own).
pub const FONT_SAMPLES: [(&str, &str); 5] = [
    ("selected", "Selected Text"),
    ("sample", "Sample"),
    ("pairs", "Aa Bb Cc"),
    ("pangram", "The quick brown fox jumps over the lazy dog"),
    ("digits", "0123456789"),
];

/// The sample sizes `UiState::font_preview_size` (0–2) keeps.
const FONT_PREVIEW_SIZES: [FontPreviewSize; 3] = [FontPreviewSize::Small, FontPreviewSize::Medium, FontPreviewSize::Large];

/// How long a font file counts as Recently Added.
#[cfg(not(target_arch = "wasm32"))]
const ADDED_WITHIN: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 60 * 60);

/// The most characters of the selected text the lists preview.
const PREVIEW_CHARS: usize = 60;

/// What the font fields keep between passes, shared by every field: settings a dialog's field changed while it could
/// only read the app (stored by [`flush_font_settings`]), the list's filters, the selected text of the last pass
/// that read it, and the last pass that drew a dialog's field.
#[derive(Clone, Default)]
struct FontFieldMemory {
    pending: Option<FontPickerSettings>,
    filters: FontFilters,
    selected: Option<(u64, Option<String>)>,
    dialog_shown: Option<u64>,
}

fn font_field_memory_id() -> egui::Id {
    egui::Id::unique("designcraft_font_fields")
}

fn font_field_memory(ctx: &egui::Context) -> FontFieldMemory {
    ctx.data(|d| d.get_temp(font_field_memory_id())).unwrap_or_default()
}

fn edit_font_field_memory(ctx: &egui::Context, edit: impl FnOnce(&mut FontFieldMemory)) {
    let mut m = font_field_memory(ctx);
    edit(&mut m);
    ctx.data_mut(|d| d.insert_temp(font_field_memory_id(), m));
}

/// The picker settings the app keeps: favourites, recent fonts and Show Font Names in English in the engine
/// preferences, the sample text and size in the window's state.
fn stored_font_settings(app: &DesignApp) -> FontPickerSettings {
    let prefs = &app.session.prefs;
    // `FontPickerSettings` is non-exhaustive: start from its default and set what the app keeps.
    let mut s = FontPickerSettings::default();
    s.favorites = prefs.favorite_fonts.clone();
    s.recent = prefs.recent_fonts.clone();
    s.names_in_english = prefs.show_font_names_in_english;
    s.preview = FONT_PREVIEW_SIZES[usize::from(app.ui.font_preview_size).min(FONT_PREVIEW_SIZES.len() - 1)];
    s.sample_text = Some(app.ui.font_sample.clone());
    // The interface language's fonts list first, as a group under the recent fonts ([`picker_language`]).
    s.language_fonts_first = true;
    s
}

/// The interface language as the BCP 47 code the font picker reads (`app.ui.language` is empty for English).
fn picker_language(lang: &str) -> &str {
    if lang.is_empty() { "en" } else { lang }
}

/// Stores what `s` changed of [`stored_font_settings`]: preferences through `prefs.set`, the sample in the window's state.
fn store_font_settings(app: &mut DesignApp, s: &FontPickerSettings) {
    if s.favorites != app.session.prefs.favorite_fonts {
        let _ = app.run("prefs.set", json!({ "favoriteFonts": s.favorites }));
    }
    if s.recent != app.session.prefs.recent_fonts {
        let _ = app.run("prefs.set", json!({ "recentFonts": s.recent }));
    }
    if s.names_in_english != app.session.prefs.show_font_names_in_english {
        let _ = app.run("prefs.set", json!({ "showFontNamesInEnglish": s.names_in_english }));
    }
    if let Some(i) = FONT_PREVIEW_SIZES.iter().position(|p| *p == s.preview) {
        app.ui.font_preview_size = i as u8;
    }
    if let Some(key) = s.sample_text.as_ref().filter(|k| FONT_SAMPLES.iter().any(|(sample, _)| sample == k)) {
        app.ui.font_sample.clone_from(key);
    }
}

/// Stores the settings a dialog's font field changed (stars, recent fonts, the sample text and size). Each font field
/// that can change the app calls it; the window calls it once a pass, so a change made in a dialog is kept even when no
/// other font field is shown.
pub fn flush_font_settings(app: &mut DesignApp, ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr();
    let (mut pending, mut dialog) = (None, false);
    edit_font_field_memory(ctx, |m| {
        pending = m.pending.take();
        dialog = m.dialog_shown == Some(frame);
    });
    if let Some(s) = pending {
        store_font_settings(app, &s);
    }
    // A dialog's field can't read the selected text it previews: read it here for the next pass, drawn again when it
    // changed.
    if dialog {
        let selected = |ctx: &egui::Context| font_field_memory(ctx).selected.and_then(|(_, text)| text);
        let before = selected(ctx);
        note_selected_text(app, ctx);
        if selected(ctx) != before {
            ctx.request_repaint();
        }
    }
}

/// The selected text as the lists preview it: its lines joined, at most [`PREVIEW_CHARS`] characters; `None` when blank.
fn preview_line(text: &str) -> Option<String> {
    let joined = text.split(['\n', '\r', '\u{2028}', '\u{2029}']).map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    let line: String = joined.chars().take(PREVIEW_CHARS).collect();
    (!line.is_empty()).then_some(line)
}

/// Reads the selected text for the lists' previews, once a pass.
fn note_selected_text(app: &mut DesignApp, ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr();
    if font_field_memory(ctx).selected.as_ref().is_some_and(|(read, _)| *read == frame) {
        return;
    }
    let text = text_attrs(app).and_then(|a| a["selectedText"].as_str().and_then(preview_line));
    edit_font_field_memory(ctx, |m| m.selected = Some((frame, text)));
}

/// The families the font fields' sets and Type › Document Installed Fonts list, read from
/// [`designcraft_fonts::ScopedFonts::family_entries`], so they hold the families `font.families {source: [..]}` returns.
pub struct FontSets {
    /// The font scope they were read for.
    scope: u32,
    /// Every family the document sees, in Font menu order.
    entries: Vec<FamilyEntry>,
    /// Families with a font file added (created, else last modified) within [`ADDED_WITHIN`].
    recently_added: Vec<String>,
    /// Families with an installed face: the system's, the font store's or the app fonts folder's.
    installed: Vec<String>,
    /// Families with a face from the font store or the app fonts folder, or added while the app runs.
    added: Vec<String>,
    /// The document's own families.
    document: Vec<String>,
    /// When the first family leaves Recently Added, its newest file then older than [`ADDED_WITHIN`].
    #[cfg(not(target_arch = "wasm32"))]
    recent_until: Option<std::time::SystemTime>,
}

impl FontSets {
    fn of(scope: u32, entries: Vec<FamilyEntry>) -> FontSets {
        let names = |keep: &dyn Fn(&FamilyEntry) -> bool| entries.iter().filter(|e| keep(e)).map(|e| e.family.clone()).collect::<Vec<_>>();
        FontSets {
            scope,
            recently_added: names(&|e| added_recently(e.added)),
            installed: names(&|e| e.has_source(FamilySource::Installed)),
            added: names(&|e| e.has_source(FamilySource::Added)),
            document: names(&|e| e.has_source(FamilySource::Document)),
            #[cfg(not(target_arch = "wasm32"))]
            recent_until: entries
                .iter()
                .filter(|e| added_recently(e.added))
                .filter_map(|e| e.added)
                .min()
                .map(|at| std::time::UNIX_EPOCH + std::time::Duration::from_secs(at) + ADDED_WITHIN),
            entries,
        }
    }

    /// The active document's own families, in Font menu order.
    pub fn document_families(&self) -> impl Iterator<Item = &FamilyEntry> {
        self.entries.iter().filter(|e| e.has_source(FamilySource::Document))
    }

    /// Is Recently Added still as it was read (no family in it has grown too old since)?
    fn current(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.recent_until.is_none_or(|until| std::time::SystemTime::now() < until)
        }
        #[cfg(target_arch = "wasm32")]
        {
            true
        }
    }
}

/// Was a file added at `added` (seconds since the Unix epoch) within [`ADDED_WITHIN`]? The web's fonts have no files.
fn added_recently(added: Option<u64>) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(at) = added else { return false };
        // A date in the future is not an age.
        (std::time::UNIX_EPOCH + std::time::Duration::from_secs(at)).elapsed().is_ok_and(|age| age < ADDED_WITHIN)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = added;
        false
    }
}

/// What [`FontSets`] are read for: the font scope, the catalog generation and Show Font Names in English.
type FontSetsKey = (u32, u64, bool);

/// The font sets read last, the newest last, for a few keys (switching back to a document finds its sets): each with
/// the key it was read for, the sets last read for it (`None` before the first read ends) and whether a background read
/// for it runs.
type FontSetsCache = Vec<(FontSetsKey, Option<std::sync::Arc<FontSets>>, bool)>;

/// How many keys' font sets [`FontSetsCache`] keeps.
const FONT_SETS_KEPT: usize = 8;

static FONT_SETS: std::sync::Mutex<FontSetsCache> = std::sync::Mutex::new(Vec::new());

fn lock_font_sets() -> std::sync::MutexGuard<'static, FontSetsCache> {
    FONT_SETS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Keep `sets` as the newest for `key`, with whether a read for it runs. While one runs the sets read before stay.
fn store_font_sets(cache: &mut FontSetsCache, key: FontSetsKey, sets: Option<std::sync::Arc<FontSets>>, reading: bool) {
    let before = cache.iter().position(|(of, ..)| *of == key).map(|at| cache.remove(at).1);
    cache.push((key, sets.or(before.flatten()), reading));
    if cache.len() > FONT_SETS_KEPT {
        cache.remove(0);
    }
}

fn font_sets_key(app: &DesignApp) -> FontSetsKey {
    let generation = fonts(app).catalog_view().map_or_else(|| craft_font_catalog::Catalog::global().generation(), |v| v.generation());
    (font_scope(app), generation, app.session.prefs.show_font_names_in_english)
}

/// The font sets of the active document's fonts. Reading them reads every font file's date, so on the desktop it is done
/// on a background thread when the scope, the catalog or the language of the names changes, or a family has grown too
/// old for Recently Added, and this is `None` until it ends (then `ctx` repaints). The web's fonts have no files, so it
/// reads them here.
pub fn font_sets(app: &DesignApp, ctx: &egui::Context) -> Option<std::sync::Arc<FontSets>> {
    let key = font_sets_key(app);
    let mut cache = lock_font_sets();
    match cache.iter().find(|(of, ..)| *of == key) {
        Some((_, Some(sets), false)) if sets.current() => return Some(sets.clone()),
        Some((.., true)) => return None,
        _ => {}
    }
    let read = move || std::sync::Arc::new(FontSets::of(key.0, designcraft_fonts::FontDb::global().scoped(key.0).family_entries(key.2)));
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        let sets = read();
        store_font_sets(&mut cache, key, Some(sets.clone()), false);
        Some(sets)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        store_font_sets(&mut cache, key, None, true);
        drop(cache);
        let finish = move |sets: std::sync::Arc<FontSets>| store_font_sets(&mut lock_font_sets(), key, Some(sets), false);
        let ctx = ctx.clone();
        let job = move || {
            finish(read());
            ctx.request_repaint();
        };
        if std::thread::Builder::new().name("font-sets".into()).spawn(job).is_ok() {
            return None;
        }
        // Without a thread to spare they are read here.
        let sets = read();
        finish(sets.clone());
        Some(sets)
    }
}

/// The font sets a font field shows while [`font_sets`] reads new ones: the newest read for `scope`, else the newest.
fn last_font_sets(scope: u32) -> Option<std::sync::Arc<FontSets>> {
    let cache = lock_font_sets();
    let done = || cache.iter().rev().filter_map(|(_, sets, _)| sets.clone());
    done().find(|sets| sets.scope == scope).or_else(|| done().next())
}

/// What a font field shows besides its family.
struct FontFieldSpec<'a> {
    label: String,
    current: &'a str,
    /// The field's own rows above the families (a dialog's blank, the parent's font).
    rows: &'a [HostFontRow],
    /// The key of the row of `rows` the field shows instead of a family.
    current_row: Option<&'a str>,
    enabled: bool,
}

/// What a font field picked: a family, or one of its own rows.
enum FontFieldPicked {
    Family(FontPick),
    Row(String),
}

/// A font field: the shared font picker over the fonts the active document sees (its own ahead of the shared ones), in
/// `at` or in the flow. A family installed in two technologies lists as `"<family> (TT)"` and `"<family> (OTF)"`, and a
/// pick stores that name, which the fonts resolve within its technology. Its list has the filter chips with the sets
/// Recently Added, Installed Fonts, Added Fonts and Document Fonts ([`font_sets`]), the interface language's fonts as a
/// group under the recent fonts, the format icons, the sample texts
/// of [`FONT_SAMPLES`] and the selected text as its preview. Returns what was picked, and the settings when the pass
/// changed them (stars, recent fonts, the sample text and size), for the caller to store.
fn show_font_field(
    app: &DesignApp,
    ui: &mut egui::Ui,
    id: egui::Id,
    at: Option<egui::Rect>,
    spec: FontFieldSpec<'_>,
) -> (Option<FontFieldPicked>, Option<FontPickerSettings>) {
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _};
    let lang = &app.ui.language;
    let ctx = ui.ctx().clone();
    let memory = font_field_memory(&ctx);
    let before = memory.pending.clone().unwrap_or_else(|| stored_font_settings(app));
    let mut settings = before.clone();
    let mut filters = memory.filters.clone();
    let fonts = fonts(app);
    let catalog = craft_font_catalog::Catalog::global();
    let view = fonts.catalog_view();
    // While new sets are read the last ones show, and Document Fonts waits for its document's.
    let scope = font_scope(app);
    let read = font_sets(app, &ctx);
    let ready = read.is_some();
    let shown = read.or_else(|| last_font_sets(scope));
    let set = |of: fn(&FontSets) -> &[String]| shown.as_deref().map_or(&[][..], of);
    let document = shown.as_deref().filter(|s| s.scope == scope).map_or(&[][..], |s| s.document.as_slice());
    let sets = [
        FamilySet::new("recentlyAdded", crate::i18n::tr(lang, "Recently Added").to_owned(), set(|s| s.recently_added.as_slice())),
        FamilySet::new("installed", crate::i18n::tr(lang, "Installed Fonts").to_owned(), set(|s| s.installed.as_slice())),
        FamilySet::new("added", crate::i18n::tr(lang, "Added Fonts").to_owned(), set(|s| s.added.as_slice())),
        FamilySet::new("document", crate::i18n::tr(lang, "Document Fonts").to_owned(), document)
            .enabled(!ready || !document.is_empty())
            .hint(crate::i18n::tr(lang, "This document has no fonts of its own").to_owned()),
    ];
    let sample = memory.selected.and_then(|(_, text)| text).unwrap_or_else(|| crate::i18n::tr(lang, "Sample").to_owned());
    let labels: Vec<String> = FONT_SAMPLES.iter().map(|(_, label)| crate::i18n::tr(lang, label).to_owned()).collect();
    let samples: Vec<SampleText<'_>> = FONT_SAMPLES
        .iter()
        .zip(&labels)
        .map(|((key, _), label)| SampleText::new(key, label.clone(), if *key == "selected" { sample.as_str() } else { label.as_str() }))
        .collect();
    let groups = [HostFontGroup::new(None, spec.rows)];
    let value = if spec.current.is_empty() { craft_behavior::Mixed::Mixed } else { craft_behavior::Mixed::Same(spec.current.to_owned()) };
    let mut picker = FontPicker::new(spec.label, Bind::given(value), catalog)
        .id(id)
        .settings(Bind::bound(&mut settings))
        .filters(Bind::bound(&mut filters))
        .filter_layout(FilterLayout::Chips)
        .format_marks(FormatMarks::Icons)
        .color_format(true)
        .distinct_duplicates(true)
        .sets(&sets)
        .sample_texts(&samples)
        .preview_text(&sample)
        .ui_language(picker_language(lang));
    if !spec.rows.is_empty() {
        picker = picker.host(&groups);
    }
    if let Some(row) = spec.current_row {
        picker = picker.current_host(row.to_owned());
    }
    if let Some(view) = &view {
        picker = picker.view(view);
    }
    // The picker is disabled until the catalog is ready; only a field that is off for its own reason says so.
    if !spec.enabled {
        picker = picker.enabled(false);
    }
    let out = match at {
        Some(at) => picker.show_at(ui, at),
        None => picker.show(ui),
    };
    edit_font_field_memory(&ctx, |m| m.filters = filters);
    let picked = match (out.host_picked, out.picked) {
        (Some(row), _) => Some(FontFieldPicked::Row(row)),
        // A family row's own pick takes the family's Regular style ([`pick_style`]), as a pick always has.
        (None, Some(family)) => Some(FontFieldPicked::Family(FontPick { family, style: out.picked_style.filter(|_| out.style_row_picked) })),
        (None, None) => None,
    };
    (picked, (settings != before).then_some(settings))
}

/// [`show_font_field`] for a field that changes the text: settings it changed are stored at once.
fn font_field(app: &mut DesignApp, ui: &mut egui::Ui, id: egui::Id, current: &str, at: egui::Rect) -> Option<FontPick> {
    flush_font_settings(app, ui.ctx());
    note_selected_text(app, ui.ctx());
    let label = crate::i18n::tr(&app.ui.language, "Font Family").to_owned();
    let spec = FontFieldSpec { label, current, rows: &[], current_row: None, enabled: true };
    let (picked, changed) = show_font_field(app, ui, id, Some(at), spec);
    if let Some(s) = changed {
        store_font_settings(app, &s);
    }
    match picked {
        Some(FontFieldPicked::Family(pick)) => Some(pick),
        Some(FontFieldPicked::Row(_)) | None => None,
    }
}

/// A font family field `size` big in the flow showing `current`, whose list is the shared font picker's.
/// Returns the font picked.
pub fn font_combo(
    app: &mut DesignApp,
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    current: &str,
    size: egui::Vec2,
) -> Option<FontPick> {
    let id = ui.make_persistent_id(("font_combo", id_salt));
    let at = craft_ui_widgets::layout::place_in_flow(ui, size);
    font_field(app, ui, id, current, at)
}

/// The font family field in the place of `field` (a field the caller laid out), showing `current`. Screen readers hear
/// it as a combo box named "Font Family" with the current family as its value. Returns the font picked.
pub fn font_popup(app: &mut DesignApp, ui: &mut egui::Ui, field: &egui::Response, current: &str) -> Option<FontPick> {
    font_field(app, ui, field.id.with("font_popup"), current, field.rect)
}

/// What a dialog's font family field picked: a family (with its style when one of its style rows was picked), or one of
/// the field's own rows, by its key.
pub enum DialogFontPick {
    Family(FontPick),
    Row(String),
}

/// A dialog's font family field named `label` in the flow, showing `current`, or of `own` = (rows, current row) the row
/// keyed by the current row. The rows are the field's own entries listed above the families (a blank, the parent's
/// font). Stars, recent fonts and the sample settings it changes are stored by [`flush_font_settings`], as a dialog
/// draws with the app read-only.
pub fn dialog_font_field(
    app: &DesignApp,
    ui: &mut egui::Ui,
    salt: &str,
    label: &str,
    current: &str,
    (rows, current_row): (&[HostFontRow], Option<&str>),
    enabled: bool,
) -> Option<DialogFontPick> {
    let id = ui.make_persistent_id(("dialog_font_field", salt));
    let spec = FontFieldSpec { label: label.to_owned(), current, rows, current_row, enabled };
    let (picked, changed) = show_font_field(app, ui, id, None, spec);
    let frame = ui.ctx().cumulative_frame_nr();
    edit_font_field_memory(ui.ctx(), |m| {
        m.dialog_shown = Some(frame);
        if let Some(s) = changed {
            m.pending = Some(s);
        }
    });
    picked.map(|p| match p {
        FontFieldPicked::Family(pick) => DialogFontPick::Family(pick),
        FontFieldPicked::Row(key) => DialogFontPick::Row(key),
    })
}

/// The style a pick sets: the one picked, else the family's Regular (else its first).
pub fn pick_style(app: &DesignApp, pick: &FontPick) -> String {
    if let Some(s) = &pick.style {
        return s.clone();
    }
    let styles = fonts(app).styles(&pick.family);
    if styles.iter().any(|s| s == "Regular") { "Regular".to_string() } else { styles.first().cloned().unwrap_or_default() }
}

/// Set the text's font to the one picked (a family's Regular style unless a style was picked).
pub fn apply_font(app: &mut DesignApp, pick: &FontPick) {
    let style = pick_style(app, pick);
    let _ = app.run("type.char", json!({"attrs": {"fontFamily": pick.family, "fontStyle": style}}));
}

/// The text's font family field: the font field, applied to the text.
pub fn font_family_picker(app: &mut DesignApp, ui: &mut egui::Ui, current: &str, width: f32) {
    let id = ui.scope_id().with("font_family");
    let (at, _) = ui.allocate_exact_size(egui::vec2(width, crate::widgets::FIELD_H), egui::Sense::hover());
    font_family_field(app, ui, id, current, at);
}

/// The font field in `at`, with `id`, showing `current`, applied to the text when a font is picked.
pub fn font_family_field(app: &mut DesignApp, ui: &mut egui::Ui, id: egui::Id, current: &str, at: egui::Rect) {
    if let Some(pick) = font_field(app, ui, id, current, at) {
        apply_font(app, &pick);
    }
}

/// The style a style field shows: `—` for none; a style with axis settings is no longer its named
/// style, so it shows its axes alone (`Cd Hair {wght:620}` → `(wght:620)`).
pub fn style_shown(current: &str) -> String {
    if current.is_empty() {
        "—".to_string()
    } else if let Some((_, axes)) = current.split_once('{') {
        format!("({})", axes.trim_end_matches('}').trim())
    } else {
        current.to_string()
    }
}

/// The text's font style select, `size` big in the flow (on the line of a row it is in).
pub fn font_style_picker(app: &mut DesignApp, ui: &mut egui::Ui, family: &str, current: &str, size: egui::Vec2) {
    let id = ui.scope_id().with("font_style");
    let at = craft_ui_widgets::layout::place_in_flow(ui, size);
    if let Some(s) = crate::framework_transform::font_style_select(app, ui, Some(at), id, family, current) {
        let _ = app.run("type.char", json!({"attrs": {"fontStyle": s}}));
    }
}

pub fn para_style_picker(app: &mut DesignApp, ui: &mut egui::Ui, current: &str, overridden: bool, width: f32) {
    let names: Vec<String> = app.session.active().map(|d| d.doc.styles.paragraph.iter().map(|p| p.name.clone()).collect()).unwrap_or_default();
    if let Some(n) = para_style_select(app, ui, &names, current, overridden, width) {
        let _ = app.run("style.paragraph.apply", json!({"name": n, "clearOverrides": false}));
    }
}

/// The paragraph style select `width` wide in the flow: the document's paragraph styles by the names the menus show,
/// the current one with `+` after it on the face when its text has overrides. The style picked this pass.
fn para_style_select(app: &DesignApp, ui: &mut egui::Ui, names: &[String], current: &str, overridden: bool, width: f32) -> Option<String> {
    use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _};
    use craft_ui_widgets::pickers::Select;
    let lang = &app.ui.language;
    let shown = crate::i18n::style_name(lang, current);
    let face = if overridden { format!("{shown}+") } else { shown.to_string() };
    let entries: Vec<Entry<String>> = names
        .iter()
        .filter(|n| *n != designcraft_doc::NO_PARA_STYLE)
        .map(|n| {
            let entry = Entry::new(n.clone(), crate::i18n::style_name(lang, n).to_owned());
            if n == current { entry.closed_label(face.clone()) } else { entry }
        })
        .collect();
    let held = names.iter().find(|n| *n == current && *n != designcraft_doc::NO_PARA_STYLE).cloned();
    let held = held.map_or(craft_behavior::Mixed::Mixed, craft_behavior::Mixed::Same);
    let id = ui.scope_id().with("para_style");
    let (at, _) = ui.allocate_exact_size(egui::vec2(width, crate::widgets::FIELD_H), egui::Sense::hover());
    Select::new(crate::i18n::tr(lang, "Paragraph Style").to_owned(), Bind::given(held), &entries)
        .id(id)
        .placeholder(face)
        .show_at(ui, at)
        .events
        .committed()
        .cloned()
}

#[cfg(test)]
mod font_menu_tests {
    use designcraft_fonts::FontGroup;
    use designcraft_fonts::testing::{font_with, with_names};

    use super::*;

    #[test]
    fn a_style_with_axis_settings_shows_its_axes_alone() {
        assert_eq!(style_shown("Cd Hair {wdth:110,wght:620,ital:1}"), "(wdth:110,wght:620,ital:1)");
        assert_eq!(style_shown("Cd Hair"), "Cd Hair");
        assert_eq!(style_shown(""), "—");
    }

    #[test]
    fn cjk_fonts_follow_the_western_ones_under_their_native_names() {
        const FAMILY: &str = "DC UI Test Mincho";
        let font = font_with(FAMILY, &['a']).unwrap();
        let font = with_names(&font, &[(3, 1, 0x409, 1, FAMILY), (3, 1, 0x409, 2, "Regular"), (3, 1, 0x0411, 1, "UIテスト明朝")]).unwrap();
        // A database of this test's own: a font added to the process-wide one stays there, and its
        // Japanese native name would then need CJK glyphs in every later test that draws the menu.
        let db = designcraft_fonts::FontDb::with_font_dirs(Vec::new());
        db.add_font(font);
        let menu = |app: &DesignApp| {
            let mut v: Vec<designcraft_fonts::FamilyInfo> = db.scoped(0).family_infos();
            v.retain(|f| !f.family.starts_with('.'));
            designcraft_fonts::sort_for_menu(&mut v, app.session.prefs.show_font_names_in_english);
            v
        };
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let entries = menu(&app);
        let at = entries.iter().position(|f| f.family == FAMILY).unwrap();
        assert_eq!(entries[at].group, FontGroup::Japanese);
        assert!(entries[..at].iter().any(|f| f.family == designcraft_fonts::DEFAULT_FAMILY), "Western fonts first");
        assert!(entries.windows(2).all(|w| w[0].group <= w[1].group), "grouped");
        assert_eq!(font_label(&app, &entries, FAMILY), "UIテスト明朝");
        assert_eq!(font_label(&app, &entries, designcraft_fonts::DEFAULT_FAMILY), designcraft_fonts::DEFAULT_FAMILY);
        app.run("prefs.set", json!({"showFontNamesInEnglish": true})).unwrap();
        assert_eq!(font_label(&app, &menu(&app), FAMILY), FAMILY);
    }

    #[test]
    fn hidden_system_fonts_stay_out_of_the_font_menus() {
        const HIDDEN: &str = ".DC UI Test Hidden";
        designcraft_fonts::FontDb::global().add_font(font_with(HIDDEN, &['a']).unwrap());
        let app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        assert!(fonts(&app).family_infos().iter().any(|f| f.family == HIDDEN), "installed");
        let menu = font_menu(&app);
        assert!(menu.iter().all(|f| !f.family.starts_with('.')), "no hidden family is listed");
        // Text that already uses one still shows its name.
        assert_eq!(font_label(&app, &menu, HIDDEN), HIDDEN);
    }
}

#[cfg(test)]
mod font_menu_ui_tests;

#[cfg(test)]
mod swatch_list_tests {
    use super::*;

    fn rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(egui::Rect, egui::Color32)> {
        fn walk(s: &egui::Shape, out: &mut Vec<(egui::Rect, egui::Color32)>) {
            match s {
                egui::Shape::Rect(r) => out.push((r.rect, r.fill)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        out
    }

    fn texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Rect)> {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.visual_bounding_rect())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        out
    }

    #[test]
    fn the_swatch_under_the_pointer_is_highlighted_and_names_clear_the_scroll_bar() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", serde_json::json!({})).unwrap();
        // A long name, as process swatches have.
        app.run("swatch.create", serde_json::json!({"name": "C=15 M=100 Y=100 K=0 Long Name", "color": {"c": 15, "m": 100, "y": 100, "k": 0}}))
            .unwrap();
        let long = "C=15 M=100 Y=100 K=0 Long Name";
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "");
        let tokens = Tokens::for_brightness(crate::theme::Brightness::MediumDark);
        crate::theme::apply(&ctx, &tokens);
        let mut time = 0.0;
        let mut frame = |app: &mut DesignApp, events: Vec<egui::Event>| {
            time += 0.1;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 700.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                swatch_picker(app, ui, "list", Some("[Black]".into()), |_, _| {});
            });
            out.textures_delta.clear();
            out.shapes
        };
        frame(&mut app, vec![]);
        let chip = egui::pos2(17.0, 17.0);
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(chip),
                    egui::Event::PointerButton { pos: chip, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
                ],
            );
        }
        let shapes = frame(&mut app, vec![]);
        let (_, name) = texts(&shapes).into_iter().find(|(t, _)| t == "[Registration]").expect("the list is open");
        let pointer = name.center();
        frame(&mut app, vec![egui::Event::PointerMoved(pointer)]);
        let shapes = frame(&mut app, vec![]);
        let all = rects(&shapes);
        let (row, _) = *all.iter().find(|(r, c)| *c == tokens.accent_strong && r.contains(pointer)).expect("the hovered row is highlighted");
        let (list, _) = *all
            .iter()
            .filter(|(r, c)| *c == tokens.panel && r.contains_rect(row))
            .min_by(|a, b| a.0.area().total_cmp(&b.0.area()))
            .expect("the popup");
        let scroll = ctx.global_style().spacing.scroll;
        assert!(row.right() + scroll.bar_width <= list.right(), "rows {row:?} stop short of the scroll bar in {list:?}");
        let (_, long_rect) = texts(&shapes).into_iter().find(|(t, _)| t == long).unwrap();
        assert!(long_rect.right() <= row.right(), "the longest name {long_rect:?} fits its row {row:?}");
        assert!(texts(&shapes).iter().any(|(t, r)| t == "[Black]" && r.right() <= row.right()));
    }
}

#[cfg(test)]
mod content_selection_tests {
    use serde_json::json;

    /// With a placed graphic selected (Direct Selection), X/Y/W/H are the graphic's: what the
    /// Transform fields then set.
    #[test]
    fn a_selected_graphic_shows_its_own_bounds() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let f = app.run("frame.create", json!({"rect": [100, 100, 300, 300], "content": "graphic"})).unwrap()["id"].clone();
        let png = designcraft_render::Rendered { width: 400, height: 400, pixels: vec![200u8; 400 * 400 * 4] }.to_png();
        let b64 = designcraft_engine::cmd::base64_encode(&png);
        app.run("file.place", json!({"base64": b64, "name": "a.png", "frame": f})).unwrap();
        app.run("selection.set", json!({"ids": [f]})).unwrap();
        let frame = super::sel_info(&app).unwrap().page_rect;
        assert!((frame.width() - 200.0).abs() < 1e-6, "{frame:?}");
        app.run("selection.set", json!({"ids": [f], "content": true})).unwrap();
        // Placing fitted it to 50%: back to its own 400 pt.
        app.run("transform.set", json!({"scaleX": 100, "scaleY": 100})).unwrap();
        let g = super::sel_info(&app).unwrap().page_rect;
        assert!((g.width() - 400.0).abs() < 1e-6, "the graphic's width, not the frame's: {g:?}");
        // So a width typed from it scales the graphic by that ratio, not by half.
        app.run("transform.set", json!({"width": 401})).unwrap();
        let after = super::sel_info(&app).unwrap().page_rect;
        assert!((after.width() - 401.0).abs() < 1e-6, "{after:?}");
    }
}
