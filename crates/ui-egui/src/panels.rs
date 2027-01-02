//! Panels and shared panel helpers.

pub mod cell_stroke;
pub mod conditions;
mod font_menu;
pub use font_menu::{FontMenu, FontPick, SAMPLES as FONT_SAMPLES, font_menu_header, font_menu_list};
pub mod datamerge;
pub mod flattener;
pub mod glyphs;
pub mod history;
pub mod interactive;
pub mod layers;
pub mod library;
pub mod notes;
pub mod pages;
pub mod preflight;
pub mod properties;
pub mod separations;
pub mod special_characters;
pub mod story;
pub mod styles;
pub mod swatches;
pub mod table;
pub(crate) mod table_counts;
pub(crate) mod table_read;
pub mod table_styles;
pub mod tabs;
pub mod trap_presets;
pub mod typography;

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod book_toc_tests;
#[cfg(test)]
mod color_panel_tests;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod table_style_panel_tests;

use designcraft_doc::{Content, StrokeAlign, WrapMode};
use designcraft_geom::Rect;
use egui::vec2;
use serde_json::{Value, json};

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

/// Colour edits go to text: text is selected, or text frames or table cells are selected with
/// Formatting Affects Text on. Selected cells follow the toggle alone, also when the text
/// selection that started the cell drag is still kept.
pub fn colors_affect_text(app: &DesignApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    if st.selection.cells.is_some() {
        return app.ui.formatting_affects_text;
    }
    st.selection.text.is_some()
        || (app.ui.formatting_affects_text && st.selection.items.iter().any(|id| st.doc.item(*id).is_some_and(|i| i.is_text_frame())))
}

/// Colour edits go to the selected table cells: their fill, or the stroke of the edges chosen in
/// the Stroke panel's proxy ([`cell_stroke_edges`]). Cells are selected with Formatting Affects
/// Container on.
pub fn colors_affect_cells(app: &DesignApp) -> bool {
    app.session.active().is_some_and(|st| st.selection.cells.is_some()) && !app.ui.formatting_affects_text
}

/// The edges chosen in the Stroke panel's cell proxy, as `table.setCell` stroke edges (all six
/// until the proxy is used).
pub fn cell_stroke_edges(app: &DesignApp) -> Value {
    let key = egui::Id::unique("cell_stroke_edges");
    let edges = app.egui_ctx.as_ref().and_then(|ctx| ctx.data(|d| d.get_temp::<cell_stroke::Edges>(key))).unwrap_or([true; 6]);
    cell_stroke::edges_param(&edges)
}

/// [`cell_stroke_edges`] for a stroke edit on cells. With every line of the proxy turned off there
/// is nothing to edit: the status bar says so and the error comes back.
pub fn chosen_cell_stroke_edges(app: &mut DesignApp) -> Result<Value, String> {
    let edges = cell_stroke_edges(app);
    if edges.as_array().is_some_and(|a| !a.is_empty()) {
        return Ok(edges);
    }
    let msg = crate::i18n::tr(&app.ui.language, "Choose an edge in the Stroke panel's cell proxy").to_string();
    app.status_error("Stroke", &msg);
    Err(msg)
}

/// Fill and stroke swatches and tints of what colour edits apply to: the text (see
/// [`colors_affect_text`]), the selected cells (see [`colors_affect_cells`]) or the first
/// selected object. A value that differs between the cells or edges reads `[None]` with a NaN tint.
pub fn color_target(app: &mut DesignApp) -> Option<(String, f32, String, f32)> {
    if colors_affect_cells(app) {
        let edges = cell_stroke_edges(app);
        let chosen = edges.as_array().is_some_and(|a| !a.is_empty());
        // With no edge chosen the fill still reads; the stroke reads as mixed.
        let edges = if chosen { edges } else { json!("all") };
        let v = app.session.execute("table.getCellStroke", &json!({ "edges": edges })).ok()?;
        let swatch = |k: &str| v[k].as_str().unwrap_or(designcraft_color::swatch::NONE).to_string();
        let tint = |k: &str| v[k].as_f64().map_or(f32::NAN, |t| t as f32);
        let (stroke, stroke_tint) = if chosen { (swatch("color"), tint("tint")) } else { (designcraft_color::swatch::NONE.to_string(), f32::NAN) };
        return Some((swatch("fill"), tint("fillTint"), stroke, stroke_tint));
    }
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
    if colors_affect_cells(app) {
        let p = if stroke {
            let mut st = json!({"color": swatch, "edges": chosen_cell_stroke_edges(app)?});
            if let Some(t) = tint {
                st["tint"] = json!(t);
            }
            json!({ "stroke": st })
        } else {
            let mut p = json!({"fill": swatch});
            if let Some(t) = tint {
                p["tint"] = json!(t);
            }
            p
        };
        return app.run("table.setCell", p);
    }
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
        let full = d.find(*id).map_or(designcraft_geom::Affine::IDENTITY, |l| d.parent_xf(&l));
        let ib = match it.graphic() {
            Some(g) if st.selection.content => (full * it.xf * g.xf).transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1)),
            // On the spread, through the item's groups: the space the Transform fields set.
            _ if with_stroke => it.visible_bounds_under(full),
            _ => it.bounds_under(full).unwrap_or(Rect::ZERO),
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

/// Count the preflight errors last found for the active document: `None` when it is not checked
/// while it is edited or until its first check ends, and 0 with no document open.
pub fn preflight_errors(app: &mut DesignApp, ctx: &egui::Context) -> Option<usize> {
    if !crate::preflight_worker::live(app) {
        app.preflight.stop();
        return None;
    }
    match crate::preflight_worker::issues(app, ctx) {
        Some(issues) => Some(issues.iter().filter(|i| i.is_error()).count()),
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

/// A font family combo box `size` big showing `current` by its menu name, with the Font menu
/// ([`font_menu_header`]) as its menu.
/// Returns the font picked.
pub fn font_combo(
    app: &mut DesignApp,
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    current: &str,
    size: egui::Vec2,
) -> Option<FontPick> {
    font_menu::framework::combo(app, ui, id_salt, current, size)
}

/// The Font menu ([`font_menu_header`]) in a menu under `field` (a font field the caller draws in
/// `ui`), which screen readers hear as a combo box with the current family as its value. Returns
/// the font picked.
pub fn font_popup(
    app: &mut DesignApp,
    ui: &mut egui::Ui,
    field: &egui::Response,
    menu: &[designcraft_fonts::FamilyInfo],
    current: &str,
) -> Option<FontPick> {
    let shown = if current.is_empty() { "—".to_string() } else { font_label(app, menu, current) };
    field.widget_info(|| {
        let mut info = egui::WidgetInfo::new(egui::Role::ComboBox);
        info.enabled = true;
        info.current_text_value = Some(shown.clone());
        info.label = Some(crate::i18n::tr(&app.ui.language, "Font Family").to_owned());
        info
    });
    font_menu::framework::popup(app, ui, field, menu, current)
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

/// The text's font family field: the Font menu's field, applied to the text.
pub fn font_family_picker(app: &mut DesignApp, ui: &mut egui::Ui, current: &str, width: f32) {
    let id = ui.scope_id().with("font_family");
    let (at, _) = ui.allocate_exact_size(egui::vec2(width, crate::widgets::FIELD_H), egui::Sense::hover());
    font_family_field(app, ui, id, current, at);
}

/// The Font menu's field in `at`, with `id`, showing `current`, applied to the text when a font is picked.
pub fn font_family_field(app: &mut DesignApp, ui: &mut egui::Ui, id: egui::Id, current: &str, at: egui::Rect) {
    if let Some(pick) = font_menu::framework::combo_at(app, ui, id, current, at) {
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

#[cfg(test)]
mod group_member_readback_tests {
    use serde_json::{Value, json};

    fn id_of(v: Value) -> u64 {
        v["id"].as_u64().unwrap()
    }

    /// What is typed into X/Y/W/H reads back, at the top level and through any chain of groups.
    #[test]
    fn typed_position_and_size_read_back() {
        for (depth, turned, stroke) in [(0, false, true), (1, false, true), (1, true, true), (1, true, false), (2, true, true)] {
            let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({})).unwrap();
            app.session.prefs.dimensions_include_stroke = stroke;
            let a = id_of(app.run("frame.create", json!({"rect": [10, 20, 110, 80]})).unwrap());
            app.run("object.stroke", json!({"ids": [a], "weight": 10, "swatch": "[Black]"})).unwrap();
            let mut top = a;
            for level in 0..depth {
                let other = id_of(app.run("frame.create", json!({"rect": [200 + 80 * level, 200, 260 + 80 * level, 260]})).unwrap());
                top = id_of(app.run("object.group", json!({"ids": [top, other]})).unwrap());
                if turned {
                    app.run("transform.rotate", json!({"ids": [top], "angle": 30})).unwrap();
                    app.run("transform.scale", json!({"ids": [top], "sx": 1.5, "sy": 0.75})).unwrap();
                }
                app.run("transform.move", json!({"ids": [top], "dx": 25, "dy": -15})).unwrap();
            }
            app.run("selection.set", json!({"ids": [a]})).unwrap();
            app.run("transform.set", json!({"x": 30, "y": 40, "width": 150, "height": 90, "ref": 0})).unwrap();
            let i = super::sel_info(&app).unwrap();
            let (r, size) = (i.page_rect, i.object_size);
            let got = [r.x0, r.y0, r.width(), r.height(), size.0, size.1];
            let typed = [30.0, 40.0, 150.0, 90.0, 150.0, 90.0];
            assert!(got.iter().zip(typed).all(|(g, t)| (g - t).abs() < 1e-6), "depth={depth} turned={turned} stroke={stroke}: {got:?}");
        }
    }
}
