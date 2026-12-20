use super::object::{anchor_transform_section, appearance_section};
use super::{
    Arrowhead, Cap, DesignApp, Join, SelInfo, Stroke, StrokeAlign, StrokeType, Tokens, Ui, Value, divider, full_width, json, pos2, rule, section,
    sel_info, text_attrs, units, vec2, widgets,
};

/// The Stroke panel's cap, join and alignment choices: label, the value the engine takes, and the stroke's own.
const CAPS: [(&str, &str, Cap); 3] = [("Butt", "butt", Cap::Butt), ("Round", "round", Cap::Round), ("Projecting", "projecting", Cap::Projecting)];
const JOINS: [(&str, &str, Join); 3] = [("Miter", "miter", Join::Miter), ("Round", "round", Join::Round), ("Bevel", "bevel", Join::Bevel)];
const STROKE_ALIGNS: [(&str, &str, StrokeAlign); 3] =
    [("Center", "center", StrokeAlign::Center), ("Inside", "inside", StrokeAlign::Inside), ("Outside", "outside", StrokeAlign::Outside)];
/// The built-in stroke types the Type list offers, before the document's own stroke styles.
const BUILT_IN_STROKES: [&str; 11] =
    ["solid", "dashed", "dotted", "thickThin", "thinThick", "thinThin", "thickThick", "thinThickThin", "thickThinThick", "wavy", "hashed"];

/// The `type` a built-in stroke type sets (a dash its default pattern), and its label.
fn built_in_stroke(kind: &str) -> (Value, &'static str) {
    let ty = if kind == "dashed" { json!({"kind": kind, "pattern": [12.0, 4.0]}) } else { json!({"kind": kind}) };
    let label = serde_json::from_value::<StrokeType>(ty.clone()).map(|k| k.label()).unwrap_or("");
    (ty, label)
}

/// The Effects panel's blend modes, in InDesign's order.
const BLEND_MODES: [designcraft_color::BlendMode; 16] = {
    use designcraft_color::BlendMode as B;
    [
        B::Normal,
        B::Multiply,
        B::Screen,
        B::Overlay,
        B::SoftLight,
        B::HardLight,
        B::ColorDodge,
        B::ColorBurn,
        B::Darken,
        B::Lighten,
        B::Difference,
        B::Exclusion,
        B::Hue,
        B::Saturation,
        B::Color,
        B::Luminosity,
    ]
};

/// The Text Wrap modes: icon, mode and name.
pub(crate) const WRAP_MODES: [(&str, &str, &str); 5] = [
    ("wrap-none", "none", "No Text Wrap"),
    ("wrap-bbox", "boundingBox", "Wrap Around Bounding Box"),
    ("wrap-contour", "contour", "Wrap Around Object Shape"),
    ("wrap-jump", "jumpObject", "Jump Object"),
    ("wrap-next", "jumpToNextColumn", "Jump to Next Column"),
];
/// Wrap To's sides.
const WRAP_SIDES: [(&str, &str); 6] = [
    ("bothSides", "Both Right & Left Sides"),
    ("rightSide", "Right Side"),
    ("leftSide", "Left Side"),
    ("towardsSpine", "Side Towards Spine"),
    ("awayFromSpine", "Side Away from Spine"),
    ("largestArea", "Largest Area"),
];
/// The contour types offered for a graphic frame. An outline edited on the canvas (User-Modified Path) shows by name
/// ([`CONTOUR_SHOWN_ONLY`]); choosing a type rebuilds the outline from it.
const CONTOUR_TYPES: [(&str, &str); 6] = [
    ("boundingBox", "Bounding Box"),
    ("detectEdges", "Detect Edges"),
    ("alphaChannel", "Alpha Channel"),
    ("photoshopPath", "Image Path"),
    ("graphicFrame", "Graphic Frame"),
    ("sameAsClipping", "Same as Clipping"),
];
/// The contour types offered for another object with an edited outline: those that need no placed graphic.
const FRAME_CONTOUR_TYPES: [(&str, &str); 2] = [("boundingBox", "Bounding Box"), ("graphicFrame", "Graphic Frame")];
const CONTOUR_SHOWN_ONLY: [(&str, &str); 1] = [("userModifiedPath", "User-Modified Path")];

/// The Attributes panel's rows: attribute and label, with the selected object's value.
fn attribute_rows(it: &designcraft_doc::Item) -> [(&'static str, &'static str, bool); 4] {
    [
        ("overprintFill", "Overprint Fill", it.fill.overprint),
        ("overprintStroke", "Overprint Stroke", it.stroke.overprint),
        ("nonprinting", "Nonprinting", it.nonprinting),
        ("overprintGap", "Overprint Gap", it.stroke.gap_overprint),
    ]
}

/// The key the Text Wrap offsets' link keeps its state under.
fn wrap_link_id() -> egui::Id {
    egui::Id::unique("wrap_offsets_linked")
}

/// Whether the Text Wrap offsets start linked: while they are all the same, until the link is clicked.
fn wrap_linked(ui: &Ui, offsets: Option<[f64; 4]>) -> bool {
    ui.data(|d| d.get_temp::<bool>(wrap_link_id())).unwrap_or_else(|| offsets.is_none_or(|o| o.iter().all(|v| (v - o[0]).abs() < 1e-9)))
}

/// The offsets an edit of the offset `side` to `v` sets, `[top, left, bottom, right]`: all four while linked, else that
/// side alone, each selected object keeping its own other sides (`None`). The panel shows the first object's offsets;
/// an edit never copies them onto the others.
fn wrap_offsets_set(linked: bool, side: usize, v: f64) -> [Option<f64>; 4] {
    if linked {
        [Some(v); 4]
    } else {
        let mut o = [None; 4];
        o[side] = Some(v);
        o
    }
}

/// Stroke panel: weight, cap, miter limit, join, alignment, type, arrowheads, gap colour.
pub fn stroke_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    if crate::panels::cell_stroke::in_cells(app) {
        crate::panels::cell_stroke::panel(app, ui);
        return;
    }
    framework::stroke_panel(app, ui);
}

/// Paints in `r` a short line ending in arrowhead `a` (pointing left for Start, right for End).
fn paint_arrow(painter: &egui::Painter, r: egui::Rect, a: Arrowhead, start: bool, color: egui::Color32) {
    use designcraft_geom::kurbo;
    let mut line = kurbo::BezPath::new();
    let (y, x0, x1) = (r.center().y as f64, r.left() as f64 + 6.0, r.right() as f64 - 6.0);
    if start {
        line.move_to((x1, y));
        line.line_to((x0, y));
    } else {
        line.move_to((x0, y));
        line.line_to((x1, y));
    }
    let st = designcraft_doc::Stroke { weight: 1.5, end: a, ..Default::default() };
    let (line, heads) = designcraft_doc::arrow::apply(&line, &st, false).unwrap_or((line, vec![]));
    let pts = |p: &kurbo::BezPath| {
        let mut v = Vec::new();
        kurbo::flatten(p.iter(), 0.1, |el| match el {
            kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => v.push(pos2(p.x as f32, p.y as f32)),
            _ => {}
        });
        v
    };
    painter.add(egui::Shape::line(pts(&line), Stroke::new(1.5, color)));
    for h in heads {
        let p = pts(&h.path);
        match h.outline {
            Some(w) if matches!(h.path.elements().last(), Some(kurbo::PathEl::ClosePath)) => {
                painter.add(egui::Shape::closed_line(p, Stroke::new(w as f32, color)));
            }
            Some(w) => {
                painter.add(egui::Shape::line(p, Stroke::new(w as f32, color)));
            }
            None => {
                painter.add(egui::Shape::convex_polygon(p, color, Stroke::NONE));
            }
        }
    }
}

/// Each discrete press belongs to the current document and frame/content target, not its old occupant.
fn wrap_control_id(app: &DesignApp, ui: &egui::Ui) -> egui::Id {
    let target = app
        .session
        .active()
        .map(|st| format!("{:?}", (st.uid, st.identity_epoch, &st.selection.items, st.selection.content, &st.selection.text, &st.selection.cells)));
    ui.scope_id().with(("text-wrap-mode-invert", target))
}

fn wrap_mode_button(ui: &mut egui::Ui, id: egui::Id, icon: &str, selected: bool, label: &str) -> bool {
    use craft_theme::ControlSize;
    use craft_ui_widgets::buttons::Button;
    use craft_ui_widgets::contract::{Props as _, Show as _};
    use craft_ui_widgets::primitives::IconSpec;
    use craft_ui_widgets::style::Variant;

    // Keep the original compact row and selected plate, not a six-wide row of painted labels.
    let (_, rect) = ui.allocate_space(vec2(26.0, 26.0));
    if selected {
        ui.painter().rect_filled(rect, 3.0, Tokens::get(ui.ctx()).tool_active);
    }
    Button::new(label.to_owned())
        .id(id)
        .painted("")
        .icon(IconSpec::svg(crate::icons::id(icon)))
        .size(ControlSize::Sm)
        .variant(Variant::GHOST)
        .selected(selected)
        .tooltip(label.to_owned())
        .show_at(ui, rect)
        .clicked()
}

fn wrap_invert_checkbox(ui: &mut egui::Ui, id: egui::Id, value: &mut bool, label: &str) -> bool {
    use craft_ui_widgets::choice::Checkbox;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _};
    let output = Checkbox::new(Bind::given(*value)).id(id).size(craft_theme::ControlSize::Sm).label(label.to_owned()).show(ui);
    if let Some(next) = output.events.committed().copied().filter(|next| *next != *value) {
        *value = next;
        return true;
    }
    false
}

pub fn wrap_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    let info = sel_info(app);
    let mode = info.as_ref().map_or("none", |i| i.wrap);
    let input_id = wrap_control_id(app, ui);
    // As InDesign's Text Wrap panel: the five wrap buttons and Invert, then the four offsets
    // (top and bottom, left and right) with the link button that makes them all the same.
    ui.horizontal(|ui| {
        for (icon, m, tip) in WRAP_MODES {
            if wrap_mode_button(ui, input_id.with(m), icon, mode == m, crate::i18n::tr(&app.ui.language, tip)) {
                let _ = app.run("object.textWrap", json!({"mode": m}));
            }
        }
        ui.add_space(6.0);
        let mut inv = info.as_ref().is_some_and(|i| i.wrap_invert);
        let changed = ui
            .add_enabled_ui(mode != "none", |ui| {
                wrap_invert_checkbox(ui, input_id.with("invert"), &mut inv, crate::i18n::tr(&app.ui.language, "Invert"))
            })
            .inner;
        if changed {
            let _ = app.run("object.textWrap", json!({"mode": mode, "invert": inv}));
        }
    });
    framework::wrap_options(app, ui, info.as_ref(), mode);
}

/// The Pathfinder operations, in the order of InDesign's Pathfinder buttons.
const PATHFINDER: [(&str, &str, &str); 5] = [
    ("pf-add", "add", "Add"),
    ("pf-subtract", "subtract", "Subtract"),
    ("pf-intersect", "intersect", "Intersect"),
    ("pf-exclude", "exclude", "Exclude Overlap"),
    ("pf-minus-back", "minusBack", "Minus Back"),
];

/// Properties › Pathfinder (several objects selected): combine them into one shape.
pub(super) fn pathfinder_row(app: &mut DesignApp, ui: &mut Ui) {
    framework::pathfinder_row(app, ui);
}

/// Pathfinder panel › Paths: (icon, command, params, tooltip).
const PATHS: [(&str, &str, &str, &str); 4] = [
    ("path-join", "path.join", "{}", "Join Path"),
    ("path-open", "object.convertShape", r#"{"to": "openPath"}"#, "Open Path"),
    ("path-close", "object.convertShape", r#"{"to": "closedPath"}"#, "Close Path"),
    ("path-reverse", "path.reverse", "{}", "Reverse Path"),
];

/// Pathfinder panel › Convert Shape: (icon, shape, tooltip).
const CONVERT_SHAPE: [(&str, &str, &str); 9] = [
    ("shape-rect", "rectangle", "Rectangle"),
    ("shape-rounded", "roundedRectangle", "Rounded Rectangle"),
    ("shape-beveled", "beveledRectangle", "Beveled Rectangle"),
    ("shape-inverse", "inverseRoundedRectangle", "Inverse Rounded Rectangle"),
    ("shape-ellipse", "ellipse", "Ellipse"),
    ("shape-triangle", "triangle", "Triangle"),
    ("shape-polygon", "polygon", "Polygon"),
    ("shape-line", "line", "Line"),
    ("shape-orthogonal", "orthogonalLine", "Orthogonal Line"),
];

/// Points selected with Direct Selection, as InDesign's Properties shows them: Transform,
/// Appearance, Convert Points (the point type of the selected points) and Delete Point(s); text wrap outline points
/// get Delete Point(s).
pub(super) fn anchor_point_sections(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
    framework::anchor_point_sections(app, ui, i);
}

/// Pathfinder panel › Convert Point: (icon, kind, tooltip).
const CONVERT_POINT: [(&str, &str, &str); 4] = [
    ("point-plain", "plain", "Plain"),
    ("point-corner", "corner", "Corner"),
    ("point-smooth", "smooth", "Smooth"),
    ("point-symmetrical", "symmetrical", "Symmetrical"),
];

/// Pathfinder panel, as InDesign's: Paths, Pathfinder, Convert Shape and Convert Point, each a row of
/// icon buttons acting on the selection.
pub fn pathfinder_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::pathfinder_panel(app, ui);
}

pub fn align_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::align_panel(app, ui);
}

pub fn effects_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    framework::effects_panel(app, ui);
}

/// Ordinary boolean input only; the engine retains ownership of the selected objects and Undo.
fn attribute_checkbox(app: &DesignApp, ui: &mut egui::Ui, id: egui::Id, value: &mut bool, label: &str) -> bool {
    use craft_ui_widgets::choice::Checkbox;
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _};
    // The geometry observers below are the tests' alone.
    let _ = app;
    #[cfg(test)]
    attributes_workflow_tests::observe_geometry(app, ui, "before SDK checkbox", label, None);
    let output = Checkbox::new(Bind::given(*value)).id(id).label(label.to_owned()).show(ui);
    #[cfg(test)]
    attributes_workflow_tests::observe_geometry(app, ui, "after SDK checkbox", label, Some(output.response.rect));
    if let Some(next) = output.events.committed().copied().filter(|next| *next != *value) {
        *value = next;
        return true;
    }
    false
}

/// Window › Output › Attributes: overprint fill, stroke and gap; nonprinting.
pub fn attributes_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
    #[cfg(test)]
    attributes_workflow_tests::observe_geometry(app, ui, "before direction scope", "", None);
    use craft_ui_widgets::runtime::env::{Direction, with_env};
    let direction = if crate::i18n::is_rtl(&app.ui.language) { Direction::Rtl } else { Direction::Ltr };
    with_env(ui, |scope| scope.direction = Some(direction), |ui| attributes_contents(app, ui));
}

fn attributes_contents(app: &mut DesignApp, ui: &mut egui::Ui) {
    let Some(it) = app.session.active().and_then(|d| d.selection.items.first().and_then(|id| d.doc.item(*id)).cloned()) else {
        crate::framework_transform::caption(ui, None, crate::i18n::tr(&app.ui.language, "Select an object."));
        return;
    };
    let rows = attribute_rows(&it);
    let target =
        app.session.active().map(|st| format!("{:?}", (st.uid, st.identity_epoch, &st.selection.items, &st.selection.text, &st.selection.cells)));
    let id = ui.scope_id().with(("attributes", target));
    let mut show_grid = |ui: &mut egui::Ui| {
        #[cfg(test)]
        attributes_workflow_tests::observe_geometry(app, ui, "before native Grid", "", None);
        egui::Grid::new("attributes_panel").num_columns(2).spacing(vec2(16.0, 6.0)).show(ui, |ui| {
            for (i, (key, label, on)) in rows.into_iter().enumerate() {
                let mut v = on;
                if attribute_checkbox(app, ui, id.with(key), &mut v, crate::i18n::tr(&app.ui.language, label)) {
                    let _ = app.run("object.attributes", json!({ key: v }));
                }
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    };
    if ui.layout().prefer_right_to_left() {
        // egui Grid places cells from cursor.min, so its physical row must stay left-to-right.
        // The SDK's inherited Direction::Rtl still owns each checkbox's text and logical direction.
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), show_grid);
    } else {
        show_grid(ui);
    }
}

/// The object panels on the craft UI framework: every control a framework component. The Text Wrap mode buttons and
/// Invert, and the Attributes check boxes, are drawn by `wrap_mode_button`, `wrap_invert_checkbox` and `attribute_checkbox`.
mod framework {
    /// The width of the shadow's Distance and Size fields: room for a measurement with its unit (`35.278 mm`), as the
    /// Effects dialog has.
    const SHADOW_FIELD_W: f32 = 66.0;

    use super::{
        Arrowhead, BLEND_MODES, BUILT_IN_STROKES, CAPS, CONTOUR_SHOWN_ONLY, CONTOUR_TYPES, CONVERT_POINT, CONVERT_SHAPE, DesignApp,
        FRAME_CONTOUR_TYPES, JOINS, PATHFINDER, PATHS, STROKE_ALIGNS, SelInfo, StrokeType, Tokens, Ui, Value, WRAP_SIDES, anchor_transform_section,
        appearance_section, built_in_stroke, divider, full_width, json, paint_arrow, rule, section, text_attrs, units, widgets, wrap_link_id,
        wrap_linked, wrap_offsets_set,
    };
    use crate::framework_transform::{Letters, MenuRow, Number, Quantity, button, caption as text, check, choice, menu, number_field, swatch_select};
    use crate::panels::properties::{block, sub};
    use crate::widgets::FIELD_H;
    use craft_behavior::Mixed;
    use craft_ui_widgets::choice::Segmented;
    use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _};
    use craft_ui_widgets::display::Text;
    use craft_ui_widgets::pickers::Select;
    use craft_ui_widgets::primitives::ContentPainterCx;
    use craft_ui_widgets::runtime::env::UnitKind;
    use craft_ui_widgets::text::{NumberField, StepArrows, link_toggle};
    use egui::Rect;

    /// The id of the control `key` of the panel the `ui` shows.
    fn cid(ui: &Ui, key: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
        ui.scope_id().with(("object-panels", key))
    }

    /// The width of the widest of `labels` in the interface language, for a column of captions: each measured as the
    /// framework `Text` that `text` shows it with, so a caption cell this wide holds its caption on one line.
    fn caption_width(app: &DesignApp, ui: &Ui, labels: &[&str]) -> f32 {
        labels
            .iter()
            .map(|l| Text::new(crate::i18n::tr(&app.ui.language, l).to_string()).measure_in(ui, craft_behavior::Proposal::Ideal).x)
            .fold(0.0, f32::max)
            .ceil()
    }

    /// A row of `label_w` caption then a field `width` wide: the caption is shown, and the field's rect returned.
    fn labelled(ui: &mut Ui, caption: &str, label_w: f32, width: f32) -> Rect {
        let b = block(ui, FIELD_H);
        text(ui, Some(sub(b, 0.0, 0.0, label_w, FIELD_H)), caption);
        let field = sub(b, label_w + 8.0, 0.0, width, FIELD_H);
        ui.add_space(6.0);
        field
    }

    /// A command strip's icon button at `at`: the app's artwork `icon` at the tool glyph size (`GlyphRole::Tool`,
    /// `size.icon.md`), as the old panels drew their align, distribute and pathfinder glyphs at 17 pt in a 23 × 21
    /// button, named and tipped `label`: whether it was clicked this pass.
    fn tool_button(ui: &mut Ui, at: Rect, id: egui::Id, icon: &'static str, label: &str) -> bool {
        use craft_ui_widgets::buttons::IconButton;
        use craft_ui_widgets::primitives::IconSpec;
        use craft_ui_widgets::style::GlyphRole;
        IconButton::new(IconSpec::svg(crate::icons::id(icon)))
            .id(id)
            .label(label.to_owned())
            .tooltip(label.to_owned())
            .glyphs(GlyphRole::Tool)
            .show_at(ui, crate::icons::small_button_at(ui, at))
            .clicked()
    }

    /// A row of icon buttons wrapped to the panel's width, 23 pt each at `pitch`: the index of the one clicked.
    fn icon_row(app: &DesignApp, ui: &mut Ui, key: &str, buttons: &[(&'static str, &str)], pitch: f32) -> Option<usize> {
        let width = full_width(ui);
        let per_row = ((width + pitch - 23.0) / pitch).floor().max(1.0) as usize;
        let rows = buttons.len().div_ceil(per_row);
        let b = block(ui, rows as f32 * 29.0 - 8.0);
        let mut clicked = None;
        for (k, (artwork, tip)) in buttons.iter().enumerate() {
            let (row, col) = (k / per_row, k % per_row);
            let (at, id) = (sub(b, col as f32 * pitch, row as f32 * 29.0, 23.0, 21.0), cid(ui, (key, k)));
            if tool_button(ui, at, id, artwork, crate::i18n::tr(&app.ui.language, tip)) {
                clicked = Some(k);
            }
        }
        clicked
    }

    /// A segmented choice of `choices` (label and value) at `at`, named `label`, showing `current`: the value picked.
    /// The segments are the small size, whose tighter side padding fits a row's longest labels ("Projecting",
    /// "Outside") whole in the panel's width beside the caption column, as the old panel showed them.
    fn segmented(
        app: &DesignApp,
        ui: &mut Ui,
        at: Rect,
        id: egui::Id,
        label: &str,
        current: Option<&'static str>,
        choices: &[(&str, &'static str)],
    ) -> Option<&'static str> {
        let entries: Vec<Entry<&'static str>> =
            choices.iter().map(|(l, v)| Entry::new(*v, crate::i18n::tr(&app.ui.language, l).to_owned())).collect();
        let held = current.map_or(Mixed::Mixed, Mixed::Same);
        Segmented::new(label.to_owned(), Bind::given(held), &entries)
            .id(id)
            .size(craft_theme::ControlSize::Sm)
            .show_at(ui, at)
            .events
            .committed()
            .copied()
    }

    pub(super) fn stroke_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
        if crate::panels::colors_affect_text(app)
            && let Some(a) = text_attrs(app)
        {
            text_stroke_panel(app, ui, &a["chars"]);
            return;
        }
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let Some(active) = app.session.active() else {
            text(ui, None, &tr("No document open"));
            return;
        };
        let st = if let Some(id) = active.selection.items.first() {
            let Some(item) = active.doc.item(*id) else { return };
            item.stroke.clone()
        } else {
            active.doc.settings.new_object.to_stroke()
        };
        let doc = active.doc.clone();
        let owner = crate::framework_transform::object_edit_target(app);
        let label_w =
            caption_width(app, ui, &["Weight:", "Cap:", "Join:", "Miter Limit:", "Align Stroke:", "Type:", "Start/End:", "Gap Color:", "Color:"]);
        let wide = (full_width(ui) - label_w - 8.0).clamp(60.0, 220.0);
        let at = labelled(ui, &tr("Weight:"), label_w, 60.0);
        let id = cid(ui, "weight").with(owner);
        if let Some(Some(v)) = number_field(ui, Some(at), id, Number::new(&tr("Weight:"), Some(st.weight), Quantity::Points)) {
            let _ = app.run("object.stroke", json!({"weight": v.clamp(0.0, 1000.0)}));
        }
        let at = labelled(ui, &tr("Cap:"), label_w, wide);
        let caps: Vec<(&str, &'static str)> = CAPS.iter().map(|(l, v, _)| (*l, *v)).collect();
        let cur = CAPS.iter().find(|c| c.2 == st.cap).map(|c| c.1);
        let id = cid(ui, "cap").with(owner);
        if let Some(v) = segmented(app, ui, at, id, &tr("Cap:"), cur, &caps) {
            let _ = app.run("object.stroke", json!({"cap": v}));
        }
        let at = labelled(ui, &tr("Join:"), label_w, wide);
        let joins: Vec<(&str, &'static str)> = JOINS.iter().map(|(l, v, _)| (*l, *v)).collect();
        let cur = JOINS.iter().find(|c| c.2 == st.join).map(|c| c.1);
        let id = cid(ui, "join").with(owner);
        if let Some(v) = segmented(app, ui, at, id, &tr("Join:"), cur, &joins) {
            let _ = app.run("object.stroke", json!({"join": v}));
        }
        let at = labelled(ui, &tr("Miter Limit:"), label_w, 60.0);
        let id = cid(ui, "miter").with(owner);
        // The miter limit is a multiple of the stroke weight: it shows its times sign ("4×"), as the old panel's "4 x".
        let miter = NumberField::new(tr("Miter Limit:"), Bind::given(Some(st.miter_limit)))
            .id(id)
            .unit_kind(UnitKind::Times)
            .step(1.0)
            .commit_decimals(0)
            .step_arrows(StepArrows::Leading)
            .show_at(ui, at);
        if let Some(Some(v)) = miter.edit.events.committed().copied().filter(|v| v.is_some_and(f64::is_finite)) {
            let _ = app.run("object.stroke", json!({"miterLimit": v.clamp(1.0, 500.0)}));
        }
        let at = labelled(ui, &tr("Align Stroke:"), label_w, wide);
        let aligns: Vec<(&str, &'static str)> = STROKE_ALIGNS.iter().map(|(l, v, _)| (*l, *v)).collect();
        let cur = STROKE_ALIGNS.iter().find(|c| c.2 == st.align).map(|c| c.1);
        let id = cid(ui, "align").with(owner);
        if let Some(v) = segmented(app, ui, at, id, &tr("Align Stroke:"), cur, &aligns) {
            let _ = app.run("object.stroke", json!({"align": v}));
        }
        // Type: the built-in types, then the document's own stroke styles.
        let at = labelled(ui, &tr("Type:"), label_w, wide.min(140.0));
        let custom: Vec<String> = doc.stroke_styles.iter().map(|x| x.name.clone()).collect();
        let mut entries: Vec<Entry<Value>> = BUILT_IN_STROKES
            .iter()
            .map(|k| {
                let (ty, label) = built_in_stroke(k);
                Entry::new(ty, tr(label))
            })
            .collect();
        if !custom.is_empty() {
            entries.push(Entry::separator());
        }
        entries.extend(custom.iter().map(|n| Entry::new(json!({"kind": "style", "name": n}), n.clone())));
        // The stroke's type as the list holds it: a built-in by its kind (a dash with any pattern is Dashed), a style
        // by its name.
        let held = match &st.kind {
            StrokeType::Style { name } => Some(json!({"kind": "style", "name": name})),
            k => {
                let label = k.label();
                BUILT_IN_STROKES.iter().map(|b| built_in_stroke(b)).find(|(_, l)| *l == label).map(|(ty, _)| ty)
            }
        };
        let shown = match &st.kind {
            StrokeType::Style { name } => name.clone(),
            k => tr(k.label()),
        };
        let id = cid(ui, "type").with(owner);
        let picked =
            Select::new(crate::i18n::tr_context(&lang, "Type", "kind").to_owned(), Bind::given(held.map_or(Mixed::Mixed, Mixed::Same)), &entries)
                .id(id)
                .placeholder(shown)
                .show_at(ui, at)
                .events
                .committed()
                .cloned();
        if let Some(ty) = picked {
            let _ = app.run("object.stroke", json!({"type": ty}));
        }
        // Start and End arrowheads, each previewed in its list.
        let arrows: Vec<Entry<Arrowhead>> = Arrowhead::ALL.iter().map(|a| Entry::new(*a, tr(a.label()))).collect();
        let ink = Tokens::get(ui.ctx()).text_strong;
        for (key, label, name, cur, flip) in [("start", "Start/End:", "Start/End", st.start, true), ("end", "", "End", st.end, false)] {
            let at = labelled(ui, &tr(label), label_w, wide.min(140.0));
            let id = cid(ui, ("arrowhead", key)).with(owner);
            let picked = Select::new(tr(name), Bind::given(Mixed::Same(cur)), &arrows)
                .id(id)
                .picture(move |a: &Arrowhead, cx: &ContentPainterCx<'_>, rect: Rect| paint_arrow(&cx.painter, rect, *a, flip, ink))
                .show_at(ui, at)
                .events
                .committed()
                .copied();
            if let Some(a) = picked {
                let _ = app.run("object.stroke", json!({key: a}));
            }
        }
        for (label, key, cur) in [("Gap Color:", "gapSwatch", st.gap_swatch.clone()), ("Color:", "swatch", st.swatch.clone())] {
            let at = labelled(ui, &tr(label), label_w, wide.min(180.0));
            let id = cid(ui, key).with(owner);
            if let Some(n) = swatch_select(ui, Some(at), id, &tr(label), &doc, Some(&cur), Some(&cur)) {
                let _ = app.run("object.stroke", json!({key: n}));
            }
        }
    }

    /// The Stroke panel while text is selected: the text's outline weight and colour, and whether it sits behind the fill.
    fn text_stroke_panel(app: &mut DesignApp, ui: &mut egui::Ui, c: &Value) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let swatch = c["stroke"].as_str().unwrap_or(designcraft_color::swatch::NONE).to_string();
        let label_w = caption_width(app, ui, &["Weight:", "Color:"]);
        let at = labelled(ui, &tr("Weight:"), label_w, 60.0);
        let id = cid(ui, "text-stroke-weight");
        if let Some(Some(v)) = number_field(ui, Some(at), id, Number::new(&tr("Weight:"), c["strokeWeight"].as_f64(), Quantity::Points)) {
            // The character stroke weight's range, as the character style's Weight field has it.
            let _ = app.run("type.char", json!({"attrs": {"strokeWeight": v.clamp(0.0, 800.0)}}));
        }
        if let Some(doc) = app.session.active().map(|d| d.doc.clone()) {
            let at = labelled(ui, &tr("Color:"), label_w, 180.0);
            let id = cid(ui, "text-stroke-color");
            if let Some(n) = swatch_select(ui, Some(at), id, &tr("Color:"), &doc, Some(&swatch), Some(&swatch)) {
                let _ = crate::panels::apply_swatch(app, true, &n, None);
            }
        }
        let id = cid(ui, "text-stroke-behind");
        if let Some(on) = check(ui, None, id, &tr("Stroke Behind Fill"), c["strokeBehindFill"].as_bool().unwrap_or(false), true) {
            let _ = app.run("type.char", json!({"attrs": {"strokeBehindFill": on}}));
        }
    }

    /// The Text Wrap panel under its mode buttons and Invert: the four offsets with their link, Wrap To, and for a
    /// graphic's contour or an outline edited on the canvas the Contour Type and Include Inside Edges.
    pub(super) fn wrap_options(app: &mut DesignApp, ui: &mut egui::Ui, info: Option<&SelInfo>, mode: &str) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let u = units(app);
        let enabled = mode != "none" && info.is_some();
        let offsets = info.map(|i| i.wrap_offsets);
        let linked = wrap_linked(ui, offsets);
        let mut set = None;
        let target = crate::framework_transform::object_edit_target(app);
        // Two rows: Top | Left, then Bottom | Right; the link between the columns. The columns share the panel's width,
        // so the right-hand fields end inside it at any width.
        let fw = full_width(ui);
        let (left_w, right_w) = (caption_width(app, ui, &["Top", "Bottom"]), caption_width(app, ui, &["Left", "Right"]));
        let (gap, link_w) = (4.0, 22.0);
        let field_w = ((fw - left_w - right_w - 2.0 * gap - link_w - 12.0) / 2.0).clamp(40.0, 80.0);
        let link_x = left_w + gap + field_w + 6.0;
        let right_x = link_x + link_w + 6.0;
        let b = block(ui, 2.0 * FIELD_H + 5.0);
        for (side, label, right, y) in
            [(0, "Top", false, 0.0), (1, "Left", true, 0.0), (2, "Bottom", false, FIELD_H + 5.0), (3, "Right", true, FIELD_H + 5.0)]
        {
            let name = tr(label);
            let (x, caption_w) = if right { (right_x, right_w) } else { (0.0, left_w) };
            text(ui, Some(sub(b, x, y, caption_w, FIELD_H)), &name);
            let id = cid(ui, ("wrap-offset", side));
            let n = Number::new(&name, offsets.map(|o| o[side]), Quantity::Length(u)).enabled(enabled).edit_target(target);
            if let Some(Some(v)) = number_field(ui, Some(sub(b, x + caption_w + gap, y, field_w, FIELD_H)), id, n) {
                set = Some(wrap_offsets_set(linked, side, v));
            }
        }
        let tip = tr("Make all settings the same");
        let id = cid(ui, "wrap-link");
        let toggled = link_toggle(tip.clone(), Bind::given(linked))
            .id(id)
            .tooltip(tip)
            .enabled(enabled)
            .show_at(ui, sub(b, link_x, (FIELD_H + 5.0) / 2.0, link_w, FIELD_H))
            .events
            .committed()
            .copied();
        if let Some(on) = toggled {
            ui.data_mut(|d| d.insert_temp(wrap_link_id(), on));
        }
        if let Some(o) = set {
            // Each object keeps its own mode (null): only the edited offsets change.
            let _ = app.run("object.textWrap", json!({"mode": null, "offset": o}));
        }
        ui.add_space(6.0);
        let Some(i) = info.filter(|i| i.wrap != "none") else { return };
        if i.wrap == "boundingBox" || i.wrap == "contour" {
            wrap_choice(app, ui, "Wrap To", &WRAP_SIDES, &[], &i.wrap_side, "side");
        }
        // A graphic's contour, and any wrap whose outline was edited on the canvas: choosing a type there gives the
        // outline back to it.
        if (i.wrap == "contour" && i.is_graphic) || i.wrap_contour == "userModifiedPath" {
            let types: &[(&str, &str)] = if i.is_graphic { &CONTOUR_TYPES } else { &FRAME_CONTOUR_TYPES };
            wrap_choice(app, ui, "Contour Type", types, &CONTOUR_SHOWN_ONLY, &i.wrap_contour, "contour");
            if i.wrap_contour == "photoshopPath" {
                image_path_choice(app, ui, i);
            }
            if i.wrap_contour == "alphaChannel" || i.wrap_contour == "detectEdges" {
                let id = cid(ui, "inside-edges");
                if let Some(on) = check(ui, None, id, &tr("Include Inside Edges"), i.wrap_inside_edges, true) {
                    let _ = app.run("object.textWrap", json!({"insideEdges": on}));
                }
            }
        }
    }

    /// Image Path's Path: Automatic (the image's clipping path, else its first path) and the paths saved in the
    /// image, the wrap's choice chosen; and why the contour follows the frame when it does.
    fn image_path_choice(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
        let lang = app.ui.language.clone();
        let name = crate::i18n::tr(&lang, "Path").to_owned();
        let label_w = caption_width(app, ui, &["Wrap To", "Contour Type", "Path"]);
        let at = labelled(ui, &name, label_w, 170.0);
        let auto = if i.wrap_auto_path.is_empty() {
            crate::i18n::tr(&lang, "Automatic").to_owned()
        } else {
            crate::i18n::tr(&lang, "Automatic ({name})").replace("{name}", &i.wrap_auto_path)
        };
        let choices: Vec<(String, String)> =
            std::iter::once((String::new(), auto)).chain(i.wrap_image_paths.iter().map(|p| (p.clone(), p.clone()))).collect();
        let held = choices.iter().map(|c| &c.0).find(|p| **p == i.wrap_contour_path).cloned();
        // Keyed by the selection: a keyboard preview in the list ends with the selection it was made for.
        let owner = app.session.active().map(|st| (st.uid, st.identity_epoch, st.selection.items.clone(), st.selection.content));
        let id = cid(ui, ("wrap-image-path", owner));
        let shown = Some(i.wrap_contour_path.as_str()).filter(|p| !p.is_empty());
        if let Some(p) = choice(ui, Some(at), id, &name, held, &choices, shown) {
            // Another selected image may lack the path: its fallback is reported here, as the
            // panel shows only the first item's state.
            // The warning this list last put in the status bar goes once a path edit has none.
            let said_id = egui::Id::unique("wrap-image-path-warning");
            if app.run("object.textWrap", json!({ "contourPath": p })).is_ok() {
                let warnings = wrap_path_warnings(app);
                if warnings.is_empty() {
                    let said = ui.data_mut(|d| d.remove_temp::<String>(said_id));
                    if said.is_some_and(|s| s == app.ui.status) {
                        app.status("");
                    }
                } else {
                    let text = warnings.join(" ");
                    ui.data_mut(|d| d.insert_temp(said_id, text.clone()));
                    app.status(text);
                }
            }
        }
        if let Some(f) = &i.wrap_path_fallback {
            Text::new(f.fill(crate::i18n::tr(&lang, f.message()))).show(ui);
            ui.add_space(6.0);
        }
    }

    /// A Text Wrap choice of `opts`, `cur` chosen.
    fn wrap_choice(
        app: &mut DesignApp,
        ui: &mut Ui,
        caption: &str,
        opts: &[(&'static str, &str)],
        shown_only: &[(&str, &str)],
        cur: &str,
        key: &str,
    ) {
        let lang = app.ui.language.clone();
        let name = crate::i18n::tr(&lang, caption).to_owned();
        let label_w = caption_width(app, ui, &["Wrap To", "Contour Type", "Path"]);
        let at = labelled(ui, &name, label_w, 170.0);
        let choices: Vec<(&'static str, String)> = opts.iter().map(|(v, l)| (*v, crate::i18n::tr(&lang, l).to_owned())).collect();
        let held = opts.iter().map(|o| o.0).find(|v| *v == cur);
        let shown = opts.iter().chain(shown_only).find(|o| o.0 == cur).map_or(cur, |o| o.1);
        let id = cid(ui, ("wrap-choice", key));
        if let Some(v) = choice(ui, Some(at), id, &name, held, &choices, Some(crate::i18n::tr(&lang, shown))) {
            // Choosing Image Path may leave the wrap on the frame: the status bar says why.
            if app.run("object.textWrap", json!({ key: v })).is_ok() {
                let warnings = wrap_path_warnings(app);
                if !warnings.is_empty() {
                    app.status(warnings.join(" "));
                }
            }
        }
    }

    /// Why the selected images' Image Path wraps follow the frame, in the interface language, as
    /// `object.textWrap` reports it in `warnings` (English): one text for each distinct reason.
    fn wrap_path_warnings(app: &DesignApp) -> Vec<String> {
        let Some(st) = app.session.active() else { return Vec::new() };
        let mut texts: Vec<String> = Vec::new();
        for id in &st.selection.items {
            let Some(g) = st.doc.item(*id).and_then(|it| it.graphic().map(|g| (it, g))) else { continue };
            let wrap = if st.selection.content { &g.1.wrap } else { &g.0.wrap };
            if let Some(f) = st.doc.image_path_fallback(g.1.asset, wrap) {
                let text = f.fill(crate::i18n::tr(&app.ui.language, f.message()));
                if !texts.contains(&text) {
                    texts.push(text);
                }
            }
        }
        texts
    }

    pub(super) fn pathfinder_row(app: &mut DesignApp, ui: &mut Ui) {
        let buttons: Vec<(&'static str, &str)> = PATHFINDER.iter().map(|(icon, _, tip)| (*icon, *tip)).collect();
        if let Some(k) = icon_row(app, ui, "pathfinder-row", &buttons, 31.0) {
            let _ = app.run("object.pathfinder", json!({"op": PATHFINDER[k].1}));
        }
    }

    pub(super) fn anchor_point_sections(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
        let lang = app.ui.language.clone();
        // Points of a text wrap outline: only Delete Point(s) acts on them; the other sections act on path points.
        let wrap = app.session.active().is_some_and(|st| st.selection.anchors.is_empty() && !st.selection.wrap_anchors.is_empty());
        if wrap {
            delete_points_action(app, ui);
            return;
        }
        section(ui, crate::i18n::tr(&lang, "Transform"), true);
        anchor_transform_section(app, ui, i);
        divider(ui);
        section(ui, crate::i18n::tr(&lang, "Appearance"), true);
        appearance_section(app, ui, i);
        divider(ui);
        // Convert Points: the title, and the point types at the row's end (Plain … Symmetrical).
        ui.add_space(8.0);
        let b = block(ui, 23.0);
        text(ui, Some(sub(b, 0.0, 0.0, 100.0, 23.0)), crate::i18n::tr(&lang, "Convert Points"));
        let start = b.width() - 4.0 - (CONVERT_POINT.len() as f32 * 23.0 + (CONVERT_POINT.len() - 1) as f32 * 14.0);
        for (k, (artwork, kind, tip)) in CONVERT_POINT.into_iter().enumerate() {
            let (at, id) = (sub(b, start + k as f32 * 37.0, 1.0, 23.0, 21.0), cid(ui, ("convert-point", kind)));
            if tool_button(ui, at, id, artwork, crate::i18n::tr(&lang, tip)) {
                let _ = app.run("path.convertPoints", json!({"kind": kind}));
            }
        }
        ui.add_space(6.0);
        rule(ui);
        delete_points_action(app, ui);
    }

    /// Quick Actions › Delete Point(s), on the selected points.
    fn delete_points_action(app: &mut DesignApp, ui: &mut Ui) {
        let lang = app.ui.language.clone();
        section(ui, crate::i18n::tr(&lang, "Quick Actions"), true);
        let fw = full_width(ui);
        let b = block(ui, widgets::BUTTON_H);
        let id = cid(ui, "delete-points");
        if button(ui, Some(sub(b, 0.0, 0.0, fw, widgets::BUTTON_H)), id, crate::i18n::tr(&lang, "Delete Point(s)"), true).clicked() {
            let _ = app.run("path.deletePoints", json!({}));
        }
    }

    pub(super) fn pathfinder_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
        // The framework caption stands about 2 pt taller than the old label, so the spaces around it give that back and
        // each section keeps the old pitch.
        let title = |ui: &mut egui::Ui, app: &DesignApp, title: &str| {
            ui.add_space(3.0);
            text(ui, None, crate::i18n::tr(&app.ui.language, title));
            ui.add_space(1.0);
        };
        title(ui, app, "Paths:");
        let paths: Vec<(&'static str, &str)> = PATHS.iter().map(|(icon, _, _, tip)| (*icon, *tip)).collect();
        if let Some(k) = icon_row(app, ui, "paths", &paths, 35.0) {
            let (_, cmd, params, _) = PATHS[k];
            let _ = app.run(cmd, serde_json::from_str(params).unwrap_or_default());
        }
        title(ui, app, "Pathfinder:");
        let ops: Vec<(&'static str, &str)> = PATHFINDER.iter().map(|(icon, _, tip)| (*icon, *tip)).collect();
        if let Some(k) = icon_row(app, ui, "pathfinder", &ops, 35.0) {
            let _ = app.run("object.pathfinder", json!({"op": PATHFINDER[k].1}));
        }
        title(ui, app, "Convert Shape:");
        let shapes: Vec<(&'static str, &str)> = CONVERT_SHAPE.iter().map(|(icon, _, tip)| (*icon, *tip)).collect();
        if let Some(k) = icon_row(app, ui, "convert-shape", &shapes, 35.0) {
            let _ = app.run("object.convertShape", json!({"to": CONVERT_SHAPE[k].1}));
        }
        title(ui, app, "Convert Point:");
        let points: Vec<(&'static str, &str)> = CONVERT_POINT.iter().map(|(icon, _, tip)| (*icon, *tip)).collect();
        if let Some(k) = icon_row(app, ui, "convert-point", &points, 35.0) {
            let _ = app.run("path.convertPoints", json!({"kind": CONVERT_POINT[k].1}));
        }
    }

    /// The Align panel, whether or not anything is selected: Align Objects, Distribute Objects and Distribute Spacing,
    /// each with its own Use Spacing, and Align To, each under its caption. A button that can't run with this selection is
    /// disabled and says why.
    pub(super) fn align_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
        use crate::panels::properties::object::framework::{
            Strip, align_buttons, align_to_button, distribute_objects_buttons, distribute_spacing_buttons, use_spacing_row,
        };
        // As the Pathfinder panel's captions: the spaces around each give back what the framework caption stands taller.
        let title = |ui: &mut egui::Ui, app: &DesignApp, title: &str| {
            ui.add_space(3.0);
            text(ui, None, crate::i18n::tr(&app.ui.language, title));
            ui.add_space(1.0);
        };
        // 23 × 21 buttons at the old panel's spacing: 6 pt between buttons.
        let strip = Strip { x0: 0.0, pitch: 29.0, h: 21.0 };
        title(ui, app, "Align Objects:");
        let b = block(ui, 21.0);
        align_buttons(app, ui, b, strip, cid(ui, "align"));
        title(ui, app, "Distribute Objects:");
        let b = block(ui, 21.0);
        distribute_objects_buttons(app, ui, b, strip, cid(ui, "distribute"));
        ui.add_space(4.0);
        use_spacing_row(app, ui, cid(ui, "use-object-spacing"), true);
        title(ui, app, "Distribute Spacing:");
        let b = block(ui, 21.0);
        distribute_spacing_buttons(app, ui, b, strip, cid(ui, "distribute-spacing"));
        ui.add_space(4.0);
        use_spacing_row(app, ui, cid(ui, "use-spacing"), false);
        title(ui, app, "Align To:");
        let b = block(ui, FIELD_H);
        align_to_button(app, ui, sub(b, 0.0, 0.0, 23.0, FIELD_H), cid(ui, "align-to"), cid(ui, "align-to-menu"));
    }

    /// `p` for the Effects panel's level `level`: the level named, except the object level of selected objects (with a
    /// text selection a call without a level takes the Text level, so there the object level is named too). The engine
    /// finds the frames showing a text selection for every level.
    fn at_level(app: &DesignApp, mut p: Value, level: designcraft_doc::Level) -> Value {
        let text = app.session.active().is_some_and(|st| st.selection.items.is_empty() && st.selection.text.is_some());
        if level != designcraft_doc::Level::Object || text {
            p["level"] = json!(level.id());
        }
        p
    }

    /// The egui key of the panel's announcement waiting for a pass that is shown.
    fn level_announcement() -> egui::Id {
        egui::Id::unique("effects-panel-level-announcement")
    }

    /// The Effects panel's level rows, as InDesign's: one per level the selection has ("Fill: Multiply 40%", or "Mixed"),
    /// with an fx badge on a level that has effects. Several rows can be selected; the lead row is the primary level,
    /// which the panel's other controls edit. What the rows asked for: the selected levels with the primary, and the
    /// level whose dialog to open.
    #[derive(Default)]
    struct LevelPick {
        chosen: Option<(Vec<designcraft_doc::Level>, designcraft_doc::Level, Option<designcraft_doc::Level>)>,
        open: Option<designcraft_doc::Level>,
    }

    /// The rows of the level list: each level's id, the text the row shows, its accessible name, whether it shows the fx
    /// badge.
    struct LevelRows(Vec<(String, String, String, bool)>);

    impl craft_behavior::DisplayOrder<String> for LevelRows {
        fn len(&self) -> usize {
            self.0.len()
        }

        fn key(&self, at: usize) -> String {
            self.0.get(at).map(|row| row.0.clone()).unwrap_or_default()
        }

        fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
            self.0.get(at).map(|row| std::borrow::Cow::Borrowed(row.1.as_str()))
        }
    }

    impl craft_behavior::ItemSource<String> for LevelRows {}

    /// The level list: a multi-select list over `rows` with the panel's selected levels, `current` the lead. A click
    /// selects a row (Shift a range, Cmd/Ctrl adds or drops one) and makes it the primary level; Up and Down move the
    /// selection and the keyboard focus with it. Enter or a double click opens the Effects dialog at the row's level, on
    /// its first applied effect, else on Transparency. The fx badge only marks a level with effects.
    fn level_list(app: &DesignApp, ui: &mut Ui, rows: &LevelRows, current: designcraft_doc::Level) -> LevelPick {
        use craft_behavior::{Selection, SelectionModel as _};
        use craft_ui_widgets::contract::{CollectionEvent, SelectMode, ShowCollection as _, Sizing};
        use craft_ui_widgets::list::{List, ListRow};
        let lang = &app.ui.language;
        let badge = crate::i18n::tr(lang, "Effects applied: double-click or press Enter to edit them").to_owned();
        let level = |key: &str| designcraft_doc::Level::parse(key);
        let id = |l: &designcraft_doc::Level| l.id().to_owned();
        let mut selection =
            Selection::new(app.ui.effects_levels.iter().map(id).collect(), Some(id(&current)), app.ui.effects_levels_anchor.as_ref().map(id));
        let out = List::<String>::new(crate::i18n::tr(lang, "Effects levels").to_owned())
            .id_salt("effects_levels")
            .select(SelectMode::Multi)
            .allow_empty(false)
            .header(false)
            .sizing(Sizing::Content)
            .natural_height(true)
            .selection(Bind::given(selection.clone()))
            .show_items(ui, rows, &mut |key, _| {
                let Some((_, shown, name, fx)) = rows.0.iter().find(|row| row.0 == *key) else { return ListRow::spacer() };
                let row = ListRow::new(shown.clone()).accessible_name(name.clone());
                if *fx { row.trailing_strong("fx", badge.clone()) } else { row }
            });
        let mut pick = LevelPick::default();
        let mut changed = false;
        for event in out.events {
            match event {
                CollectionEvent::Selection { change, .. } => {
                    selection.apply(change);
                    changed = true;
                }
                CollectionEvent::Activate(key) => pick.open = level(&key),
                _ => {}
            }
        }
        // The selected levels in panel order; the primary is the lead, or the last selected row when Cmd/Ctrl dropped the
        // lead. An emptied selection keeps the panel's.
        let selected: Vec<designcraft_doc::Level> =
            rows.0.iter().filter(|row| selection.items.contains(&row.0)).filter_map(|row| level(&row.0)).collect();
        let primary = selection
            .lead
            .as_deref()
            .and_then(level)
            .filter(|l| selected.contains(l))
            .or_else(|| selection.items.iter().rev().find_map(|k| level(k).filter(|l| selected.contains(l))));
        if changed && let Some(primary) = primary {
            pick.chosen = Some((selected, primary, selection.anchor.as_deref().and_then(level)));
        }
        pick
    }

    /// A button of the panel's bottom row at `at`: the app's artwork `icon`, named and tipped `tip`.
    fn bottom_button(ui: &mut Ui, at: Rect, id: egui::Id, icon: &'static str, tip: &str, enabled: bool) -> bool {
        use craft_ui_widgets::buttons::IconButton;
        use craft_ui_widgets::primitives::IconSpec;
        use craft_ui_widgets::style::GlyphRole;
        IconButton::new(IconSpec::svg(crate::icons::id(icon)))
            .id(id)
            .label(tip.to_owned())
            .tooltip(tip.to_owned())
            .enabled(enabled)
            .glyphs(GlyphRole::Tool)
            .show_at(ui, crate::icons::small_button_at(ui, at))
            .clicked()
    }

    /// The Effects panel, as InDesign's: Blending and Opacity of the current level, the level rows, the current level's
    /// Drop Shadow, Isolate Blending and Knockout Group for a group, and Clear All, the fx menu and Remove Effects. The
    /// values come from `object.levels`; across a selection a value that differs shows "Mixed", and a typed value sets
    /// every selected object.
    pub(super) fn effects_panel(app: &mut DesignApp, ui: &mut egui::Ui) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        if app.session.active().is_none() {
            return;
        }
        let Some(info) = crate::effects_dialog::levels_info(app) else {
            text(ui, None, &tr("Select an object."));
            return;
        };
        // The current level follows the selection: Text when the Type tool starts a text selection, Graphic when Direct
        // Selection selects a placed graphic, Object when the selection lacks the level. Such a change is said aloud.
        let (text_selection, content) =
            app.session.active().map(|st| (st.selection.items.is_empty() && st.selection.text.is_some(), st.selection.content)).unwrap_or_default();
        let first = crate::effects_dialog::targets(app).first().and_then(|i| app.session.active().and_then(|st| st.doc.item(*i)).cloned());
        let group = first.as_ref().is_some_and(|it| it.is_group());
        if app.ui.follow_effects_level(app.session.active().map(|st| st.identity_epoch), text_selection, content, &info.available) {
            let level = tr(crate::effects_dialog::level_label(app.ui.effects_level, group));
            let said = tr("Effects level: {level}").replace("{level}", &level);
            ui.data_mut(|d| d.insert_temp(level_announcement(), said));
        }
        if !ui.is_sizing_pass()
            && !craft_ui_widgets::runtime::measure::active(ui.ctx())
            && let Some(said) = ui.data_mut(|d| d.remove_temp::<String>(level_announcement()))
        {
            craft_ui_widgets::contract::announce(ui.ctx(), said, craft_ui_widgets::contract::Politeness::Polite);
        }
        let cur = app.ui.effects_level;
        let values = info.values(cur).cloned();
        let global = app.session.active().map_or(120.0, |st| st.doc.settings.global_light);
        // Blending and Opacity of the current level.
        let b = block(ui, FIELD_H);
        let modes: Vec<(designcraft_color::BlendMode, String)> = BLEND_MODES.iter().map(|m| (*m, tr(m.label()))).collect();
        let id = cid(ui, "blend");
        let blend = values.as_ref().map_or(Some(designcraft_color::BlendMode::Normal), |v| v.blend);
        if let Some(m) = choice(ui, Some(sub(b, 0.0, 0.0, 130.0, FIELD_H)), id, &tr("Blending"), blend, &modes, None) {
            // The blend mode alone: each object keeps its own opacity.
            let p = at_level(app, json!({"blend": m}), cur);
            let _ = app.run("object.opacity", p);
        }
        text(ui, Some(sub(b, 138.0, 0.0, 50.0, FIELD_H)), &tr("Opacity"));
        let id = cid(ui, "opacity");
        let opacity = values.as_ref().map_or(Some(1.0), |v| v.opacity).map(|o| (f64::from(o) * 100.0).round());
        let shown = opacity.map_or(craft_behavior::Mixed::Mixed, |o| craft_behavior::Mixed::Same(Some(o)));
        let typed = NumberField::new(tr("Opacity"), Bind::given(shown))
            .id(id)
            .unit_kind(UnitKind::Percent)
            .range(0.0..=100.0)
            .step_arrows(StepArrows::Leading)
            // Differing opacities: the field is empty with "Mixed" for its placeholder, and a typed value sets them all.
            .mixed_word(opacity.is_none())
            .show_at(ui, sub(b, 192.0, 0.0, 52.0, FIELD_H));
        if let Some(Some(v)) = typed.edit.events.committed().copied()
            && v.is_finite()
        {
            let p = at_level(app, json!({"opacity": (v / 100.0).clamp(0.0, 1.0)}), cur);
            let _ = app.run("object.opacity", p);
        }
        ui.add_space(4.0);
        // The levels: "<Level>: <Blend> <n>%", or Mixed, and the fx badge on a level with effects.
        let rows = LevelRows(
            info.available
                .iter()
                .map(|level| {
                    let caption = tr(crate::effects_dialog::level_caption(*level, group));
                    let v = info.values(*level);
                    let value = match v.map_or((Some(designcraft_color::BlendMode::Normal), Some(1.0)), |v| (v.blend, v.opacity)) {
                        (Some(blend), Some(o)) => format!("{} {}%", tr(blend.label()), (o * 100.0).round()),
                        _ => tr("Mixed"),
                    };
                    let shown = format!("{caption} {value}");
                    let fx = v.is_some_and(|v| v.has_effects());
                    let name = if fx { tr("{level}, effects applied").replace("{level}", &shown) } else { shown.clone() };
                    (level.id().to_owned(), shown, name, fx)
                })
                .collect(),
        );
        let pick = level_list(app, ui, &rows, cur);
        if let Some((levels, primary, anchor)) = pick.chosen {
            app.ui.effects_level = primary;
            app.ui.effects_levels = levels;
            app.ui.effects_levels_anchor = anchor;
        }
        if let Some(level) = pick.open {
            // The dialog edits the primary level: a row opened outside the selection becomes the only one selected.
            if app.ui.effects_levels.contains(&level) {
                app.ui.effects_level = level;
            } else {
                app.ui.select_effects_level(level);
            }
            // A refusal is on the status line.
            let _ = crate::effects_dialog::open_at(app, None, level);
        }
        let cur = app.ui.effects_level;
        divider(ui);
        // The current level's Drop Shadow, as the first selected object has it.
        let ds = first.as_ref().and_then(|it| it.transparency(cur)).unwrap_or_default().effects.drop_shadow;
        let id = cid(ui, "drop-shadow");
        if let Some(on) = check(ui, None, id, &tr("Drop Shadow"), ds.on, true) {
            let p = at_level(app, json!({"on": on}), cur);
            let _ = app.run("object.dropShadow", p);
        }
        if ds.on {
            // Distance and Size in the document's unit, as in the Effects dialog.
            let u = units(app);
            let row = FIELD_H + 4.0;
            let b = block(ui, 3.0 * row);
            let cell = |x: f32, y: f32, w: f32| sub(b, x, y, w, FIELD_H);
            text(ui, Some(cell(0.0, 0.0, 52.0)), &tr("Distance"));
            let id = cid(ui, "shadow-distance");
            if let Some(Some(v)) =
                number_field(ui, Some(cell(56.0, 0.0, SHADOW_FIELD_W)), id, Number::new(&tr("Distance"), Some(ds.distance), Quantity::Length(u)))
            {
                let p = at_level(app, json!({"on": true, "distance": v}), cur);
                let _ = app.run("object.dropShadow", p);
            }
            text(ui, Some(cell(120.0, 0.0, 40.0)), &tr("Angle"));
            let id = cid(ui, ("shadow-angle", ds.global_light));
            let angle = if ds.global_light { global } else { ds.angle };
            if let Some(Some(v)) = number_field(ui, Some(cell(164.0, 0.0, 50.0)), id, Number::new(&tr("Angle"), Some(angle), Quantity::Degrees)) {
                // With Use Global Light on, the angle is the document's (every such shadow moves).
                let _ = if ds.global_light {
                    app.run("object.globalLight", json!({"angle": v}))
                } else {
                    let p = at_level(app, json!({"on": true, "angle": v}), cur);
                    app.run("object.dropShadow", p)
                };
            }
            let id = cid(ui, "shadow-global-light");
            if let Some(on) = check(ui, Some(cell(120.0, row, 130.0)), id, &tr("Use Global Light"), ds.global_light, true) {
                let p = at_level(app, json!({"on": true, "globalLight": on}), cur);
                let _ = app.run("object.dropShadow", p);
            }
            text(ui, Some(cell(0.0, 2.0 * row, 52.0)), &tr("Opacity"));
            let id = cid(ui, "shadow-opacity");
            let opacity = tr("Opacity");
            let n = Number::new(&opacity, Some(f64::from(ds.opacity) * 100.0), Quantity::Percent);
            if let Some(Some(v)) = number_field(ui, Some(cell(56.0, 2.0 * row, 56.0)), id, n) {
                let p = at_level(app, json!({"on": true, "opacity": v / 100.0}), cur);
                let _ = app.run("object.dropShadow", p);
            }
            text(ui, Some(cell(120.0, 2.0 * row, 40.0)), &tr("Size"));
            let id = cid(ui, "shadow-size");
            if let Some(Some(v)) =
                number_field(ui, Some(cell(164.0, 2.0 * row, SHADOW_FIELD_W)), id, Number::new(&tr("Size"), Some(ds.size), Quantity::Length(u)))
            {
                let p = at_level(app, json!({"on": true, "size": v}), cur);
                let _ = app.run("object.dropShadow", p);
            }
        }
        divider(ui);
        // Groups only, as in InDesign (greyed for other objects).
        let (isolate, knockout) = first.as_ref().map_or((false, false), |it| (it.isolate, it.knockout));
        let b = block(ui, FIELD_H);
        let id = cid(ui, "isolate");
        if let Some(on) = check(ui, Some(sub(b, 0.0, 0.0, 120.0, FIELD_H)), id, &tr("Isolate Blending"), isolate, group) {
            let _ = app.run("object.transparencyGroup", json!({"isolate": on}));
        }
        let id = cid(ui, "knockout");
        if let Some(on) = check(ui, Some(sub(b, 126.0, 0.0, 120.0, FIELD_H)), id, &tr("Knockout Group"), knockout, group) {
            let _ = app.run("object.transparencyGroup", json!({"knockout": on}));
        }
        ui.add_space(4.0);
        // The buttons at the bottom of InDesign's Effects panel, at its end: Clear All (every level's effects go and every
        // level is Normal 100 %), the fx menu (each effect opens the Effects dialog on its page at the current level) and
        // Remove Effects (every selected level's effects go). They act on what Clear Effects can: not on locked objects.
        let editable = crate::menus::enabled(app, "object.clearEffects");
        let b = block(ui, 20.0);
        let end = b.width();
        let id = cid(ui, "clear-all");
        let tip = tr("Clear all effects and make object opaque");
        if bottom_button(ui, sub(b, end - 84.0, 0.0, 22.0, 20.0), id, "none", &tip, editable) {
            // A Direct-Selected graphic shows only its Graphic level: Clear All clears that one.
            let p = if info.available == [designcraft_doc::Level::Graphic] {
                json!({"level": "graphic", "opaque": true})
            } else {
                json!({"opaque": true})
            };
            let _ = app.run("object.clearEffects", p);
        }
        let id = cid(ui, "fx");
        let tip = tr("Add an object effect to the selected target");
        let opener =
            craft_ui_widgets::buttons::IconButton::new(craft_ui_widgets::primitives::IconSpec::glyph(&Letters { text: "fx", struck: false }))
                .id(id)
                .label(tip.clone())
                .tooltip(tip.clone())
                .enabled(editable)
                .popup(craft_ui_widgets::contract::PopupKind::Menu)
                .show_at(ui, sub(b, end - 58.0, 0.0, 28.0, 20.0));
        let labels: Vec<String> = crate::effects_dialog::PAGES.iter().map(|(_, label)| format!("{}…", tr(label))).collect();
        let rows: Vec<MenuRow<'_, usize>> =
            labels.iter().enumerate().map(|(k, label)| MenuRow { key: k, label, checked: None, enabled: true, shortcut: None }).collect();
        let id = cid(ui, "fx-menu");
        if let Some(k) = menu(ui, id, &tip, &opener, &[rows]) {
            // A refusal is on the status line, except with no document open.
            let _ = crate::effects_dialog::open(app, crate::effects_dialog::PAGES[k].0);
        }
        let id = cid(ui, "remove-effects");
        let tip = tr("Remove effects from the selected target");
        if bottom_button(ui, sub(b, end - 24.0, 0.0, 22.0, 20.0), id, "trash", &tip, editable) {
            let selected: Vec<designcraft_doc::Level> = info.available.iter().copied().filter(|l| app.ui.effects_levels.contains(l)).collect();
            let p =
                if selected.len() > 1 { json!({"levels": selected.iter().map(|l| l.id()).collect::<Vec<_>>()}) } else { json!({"level": cur.id()}) };
            let _ = app.run("object.clearEffects", p);
        }
    }
}

// The native Effects panel's tests, `the_effects_panel_shows_the_level_and_isolate_blending_and_knockout_group_for_groups`
// and `pasted_into_frames_keep_object_level_and_disable_group_blending`, went with its native body. Their successors on
// the framework are `the_framework_effects_panel_shows_the_level_and_group_blending_options` and
// `the_framework_effects_panel_keeps_a_frame_with_pasted_content_an_object` in `successor_tests.rs`.

#[cfg(test)]
mod wrap_panel_tests {
    use super::*;

    /// One frame of the Text Wrap panel: the text painted and where.
    fn frame(app: &mut DesignApp, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(360.0, 300.0));
        let time = ctx.input(|i| i.time) + 1.0 / 60.0;
        let mut out =
            ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() }, |ui| wrap_panel(app, ui));
        out.textures_delta.clear();
        out.shapes
            .into_iter()
            .filter_map(|s| if let egui::Shape::Text(t) = s.shape { Some((t.galley.job.text.clone(), t.visual_bounding_rect())) } else { None })
            .collect()
    }

    #[test]
    fn the_text_wrap_panel_shows_each_offset_and_invert() {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let id = app.run("frame.create", json!({"rect": [72, 72, 144, 144]})).unwrap()["id"].as_u64().unwrap();
        app.run("object.textWrap", json!({"mode": "boundingBox", "offset": [1, 2, 3, 4]})).unwrap();
        let ctx = crate::test_window::context();
        crate::theme::install_fonts(&ctx, "en");
        // Top and Left, then Bottom and Right, each with its own value (picas here: 0p1 = 1 pt),
        // then the Wrap To side.
        let t: Vec<String> = frame(&mut app, &ctx, vec![]).into_iter().map(|(t, _)| t).filter(|t| !t.is_empty()).collect();
        assert_eq!(t, ["Invert", "Top", "0p1", "Left", "0p2", "Bottom", "0p3", "Right", "0p4", "Wrap To", "Both Right & Left Sides"]);
        // Invert, next to the wrap buttons.
        let pos = frame(&mut app, &ctx, vec![]).into_iter().find(|(t, _)| t == "Invert").unwrap().1.center();
        for pressed in [true, false] {
            frame(
                &mut app,
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
                ],
            );
        }
        assert!(app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().wrap.invert);
    }

    /// An edit of one offset in a mixed selection changes that side alone on every object, and keeps each object's
    /// mode and other sides: the panel shows the first object's offsets, and never copies them onto the others.
    #[test]
    fn an_offset_edit_in_a_mixed_selection_keeps_each_objects_mode_and_other_sides() {
        use designcraft_doc::{ItemId, WrapMode};
        let mut app = DesignApp::new(designcraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({})).unwrap();
        let a = app.run("frame.create", json!({"rect": [72, 72, 144, 144]})).unwrap()["id"].as_u64().unwrap();
        let b = app.run("frame.create", json!({"rect": [200, 72, 272, 144]})).unwrap()["id"].as_u64().unwrap();
        app.run("object.textWrap", json!({"ids": [a], "mode": "contour", "offset": [1, 2, 3, 4]})).unwrap();
        app.run("object.textWrap", json!({"ids": [b], "mode": "jumpObject", "offset": [5, 6, 7, 8]})).unwrap();
        app.run("selection.set", json!({"ids": [a, b]})).unwrap();
        // Top to 9, unlinked: what the panel sends for that edit.
        let o = wrap_offsets_set(false, 0, 9.0);
        app.run("object.textWrap", json!({"mode": null, "offset": o})).unwrap();
        let wrap = |app: &DesignApp, id: u64| {
            let w = app.session.doc().unwrap().doc.item(ItemId(id)).unwrap().wrap.clone();
            (w.offsets, w.mode)
        };
        assert_eq!(wrap(&app, a), ([9.0, 2.0, 3.0, 4.0], WrapMode::Contour));
        assert_eq!(wrap(&app, b), ([9.0, 6.0, 7.0, 8.0], WrapMode::JumpObject));
        // Linked: all four sides of each, still each with its own mode.
        let o = wrap_offsets_set(true, 2, 5.0);
        app.run("object.textWrap", json!({"mode": null, "offset": o})).unwrap();
        assert_eq!(wrap(&app, a), ([5.0; 4], WrapMode::Contour));
        assert_eq!(wrap(&app, b), ([5.0; 4], WrapMode::JumpObject));
    }
}

#[cfg(test)]
mod attributes_workflow_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use egui::{Event, Key, Modifiers, PointerButton, UiBuilder};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use std::{collections::HashSet, sync::Arc};

    const ROWS: [(&str, &str); 4] = [
        ("overprintFill", "Overprint Fill"),
        ("overprintStroke", "Overprint Stroke"),
        ("nonprinting", "Nonprinting"),
        ("overprintGap", "Overprint Gap"),
    ];
    struct Rig {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        enabled: bool,
        sizing: bool,
    }
    type Mark = (Arc<designcraft_doc::Document>, String, (usize, usize));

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
    fn key(h: &mut Harness<'_, Rig>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
    }
    fn pointer(h: &mut Harness<'_, Rig>, pos: egui::Pos2, pressed: bool) {
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    /// Genuine already-installed native face, using the protected current47 Interactive fixture contract.
    /// This is a strict test precondition; it does not change the production/default font input.
    fn install_arabic_fixture(ctx: &egui::Context, language: &str) {
        #[cfg(target_os = "macos")]
        let family = "Geeza Pro";
        #[cfg(target_os = "windows")]
        let family = "Segoe UI";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let family = "DejaVu Sans";
        // The regular face's style name: DejaVu Sans calls it Book.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let regular = "Regular";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let regular = "Book";
        let db = designcraft_fonts::FontDb::global();
        assert!(db.has_family(family), "the native Arabic fixture requires the already-installed {family}; do not skip Arabic or substitute tofu");
        let face = db.face(family, regular);
        assert!(face.family.eq_ignore_ascii_case(family), "the named fixture must resolve to {family}, not {}", face.family);
        assert!(
            !face.is_placeholder() && face.covers('\u{0627}') && face.covers('\u{0625}') && face.covers('\u{0637}') && face.covers('\u{0639}'),
            "the real existing face must contain U+0627/U+0625 and both actual failed U+0637/U+0639 glyphs"
        );
        #[cfg(target_os = "macos")]
        assert_eq!(face.index(), 0, "the observed existing Geeza Pro Regular fixture is TTC face0");
        assert!(face.style.eq_ignore_ascii_case(regular), "the genuine fixture requires the requested regular face");
        for key in ROWS.iter().map(|row| row.1).chain(["Select an object."]) {
            for c in crate::i18n::tr(language, key).chars().filter(|c| designcraft_fonts::is_rtl(*c)) {
                assert!(face.covers(c), "{family} lacks the real glyph U+{:04X} from {key}", u32::from(c));
            }
        }
        let mut definitions = ctx.fonts(|fonts| fonts.definitions().clone());
        let fallback = crate::theme::SystemFont::new("Arab", face.family.clone(), face.data().to_vec(), face.index());
        crate::theme::add_system_fallbacks(&mut definitions, &[fallback], language);
        ctx.set_fonts(definitions);
        eprintln!(
            "Attributes Arabic fixture: real existing {} {}, face {}, {} font bytes, full original Attributes Arabic-string glyph coverage checked",
            face.family,
            face.style,
            face.index(),
            face.data().len()
        );
    }

    /// Read-only boundary evidence for the original negative-child-size failure. Never repairs a rectangle.
    pub(super) fn observe_geometry(app: &DesignApp, ui: &egui::Ui, stage: &str, label: &str, reply: Option<egui::Rect>) {
        eprintln!(
            "Attributes geometry: stage={stage} locale={:?} label={label:?} layout={:?} cursor={:?} max={:?} min={:?} clip={:?} available={:?} sizing={} reply={reply:?}",
            app.ui.language,
            ui.layout(),
            ui.cursor(),
            ui.max_rect(),
            ui.min_rect(),
            ui.clip_rect(),
            ui.available_size(),
            ui.is_sizing_pass(),
        );
    }

    fn harness(mut app: DesignApp) -> Harness<'static, Rig> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut locale_fonts_ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(680.0, 300.0)).build_ui_state(
            move |ui, state: &mut Rig| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &state.app.ui.language);
                    ready = true;
                    return;
                }
                if !locale_fonts_ready {
                    locale_fonts_ready = true;
                    if state.app.ui.language == "ar" {
                        install_arabic_fixture(ui.ctx(), &state.app.ui.language);
                        return;
                    }
                }
                let builder = if state.sizing { UiBuilder::new().sizing_pass() } else { UiBuilder::new() };
                ui.scope_builder(builder, |ui| {
                    ui.add_enabled_ui(state.enabled, |ui| {
                        state.controls = record(ui, egui::Id::unique("attributes-workflow"), |ui| attributes_panel(&mut state.app, ui)).1;
                    })
                });
            },
            Rig { app, controls: None, enabled: true, sizing: false },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn fixture() -> (DesignApp, [u64; 3]) {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let mut ids = Vec::new();
        for rect in [[10, 10, 40, 40], [60, 10, 90, 40], [110, 10, 140, 40]] {
            ids.push(session.execute("frame.create", &json!({"rect":rect})).unwrap()["id"].as_u64().unwrap());
        }
        session.execute("object.attributes", &json!({"ids":[ids[2]], "overprintGap":true, "nonprinting":true})).unwrap();
        session.execute("frame.create", &json!({"rect":[160,10,190,40]})).unwrap();
        session.execute("edit.undo", &json!({})).unwrap();
        session.execute("selection.set", &json!({"ids":[ids[0]]})).unwrap();
        assert!(!session.active().unwrap().history.undo.is_empty());
        assert_eq!(session.active().unwrap().history.redo.len(), 1);
        (DesignApp::new_for_panel_tests(session, crate::Services::default()), ids.try_into().unwrap())
    }
    fn mark(h: &Harness<'_, Rig>) -> Mark {
        let st = h.state().app.session.active().unwrap();
        (
            st.doc.clone(),
            format!("{:?}", (st.uid, st.identity_epoch, &st.selection.items, &st.selection.text, &st.selection.cells)),
            (st.history.undo.len(), st.history.redo.len()),
        )
    }
    fn unchanged(h: &Harness<'_, Rig>, before: &Mark) {
        let now = mark(h);
        assert!(Arc::ptr_eq(&now.0, &before.0), "no document COW on rendering or refused input");
        assert_eq!((now.1, now.2), (before.1.clone(), before.2));
    }
    fn item(h: &Harness<'_, Rig>, id: u64) -> designcraft_doc::Item {
        h.state().app.session.active().unwrap().doc.item(designcraft_doc::ItemId(id)).unwrap().clone()
    }
    fn flags(h: &Harness<'_, Rig>, id: u64) -> [bool; 4] {
        let it = item(h, id);
        [it.fill.overprint, it.stroke.overprint, it.nonprinting, it.stroke.gap_overprint]
    }
    fn name(h: &Harness<'_, Rig>, key: &str) -> String {
        let label = ROWS.iter().find(|r| r.0 == key).unwrap().1;
        crate::i18n::tr(&h.state().app.ui.language, label).to_string()
    }
    fn checkbox(h: &Harness<'_, Rig>, key: &str) -> Element {
        let name = name(h, key);
        let found: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.component == "Checkbox" && e.part.is_none() && e.facts.as_ref().is_some_and(|f| f.name.as_deref() == Some(name.as_str())))
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one complete named Attributes Checkbox: {name}");
        let field = found.into_iter().next().unwrap();
        assert_eq!(field.facts.as_ref().unwrap().role, format!("{:?}", egui::accesskit::Role::CheckBox));
        let node = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(name.as_str()));
        let rect = node.rect();
        assert!(rect.width() > 0.0 && rect.height() > 0.0 && field.rect.contains(rect.center()), "actual AX hit target");
        field
    }
    fn checked(h: &Harness<'_, Rig>, key: &str, expected: bool) {
        checkbox(h, key);
        let name = name(h, key);
        let node = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(name.as_str()));
        assert_eq!(node.accesskit_node().toggled(), Some(if expected { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False }));
    }
    fn click(h: &mut Harness<'_, Rig>, key: &str) {
        checkbox(h, key);
        let name = name(h, key);
        let pos = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(name.as_str())).rect().center();
        pointer(h, pos, true);
        pointer(h, pos, false);
    }
    fn tab_to(h: &mut Harness<'_, Rig>, key_name: &str) {
        let field = checkbox(h, key_name);
        let name = name(h, key_name);
        let mut seen = HashSet::new();
        loop {
            let focused = {
                let current = checkbox(h, key_name);
                assert_eq!(current.id, field.id, "the actual target Checkbox remains current");
                assert!(!current.facts.as_ref().unwrap().disabled, "the current Checkbox target must be enabled");
                let control = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(name.as_str()));
                let access = control.accesskit_node();
                assert!(!access.is_disabled(), "the actual named CheckBox AX member must be enabled");
                access.is_focused()
            };
            if focused {
                return;
            }
            // Native focus can belong to an arena root; cycle identities must be actual AX members.
            let focused_members: Vec<_> = {
                let root = h.queryable_node();
                std::iter::once(root)
                    .chain(root.children_recursive())
                    .filter_map(|node| {
                        let access = node.accesskit_node();
                        access.is_focused().then(|| format!("{:?}", access.id()))
                    })
                    .collect()
            };
            assert!(seen.insert(focused_members.clone()), "natural Tab reaches {name}; repeated AX focus {focused_members:?}");
            key(h, Key::Tab);
        }
    }
    fn journal_one(h: &Harness<'_, Rig>, start: usize, key: &str, value: bool) {
        assert_eq!(&h.state().app.session.journal[start..], &[("object.attributes".to_string(), json!({key:value}))]);
    }

    #[test]
    fn installed_attributes_idle_keeps_real_model_identity_nonempty_undo_redo_and_four_ids() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        let controls: Vec<_> = ROWS.iter().map(|r| checkbox(&h, r.0).id).collect();
        assert_eq!(controls.iter().copied().collect::<HashSet<_>>().len(), 4);
        for (index, row) in ROWS.iter().enumerate() {
            checked(&h, row.0, flags(&h, ids[0])[index]);
        }
        idle(&mut h, 8);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        assert_eq!(controls, ROWS.iter().map(|r| checkbox(&h, r.0).id).collect::<Vec<_>>());
    }

    #[test]
    fn installed_attributes_each_pointer_action_has_exact_payload_one_undo_and_real_redo() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        for (index, (key, _)) in ROWS.iter().enumerate() {
            let before = mark(&h);
            let other = [item(&h, ids[1]), item(&h, ids[2])];
            let mut expected = item(&h, ids[0]);
            match index {
                0 => expected.fill.overprint = true,
                1 => expected.stroke.overprint = true,
                2 => expected.nonprinting = true,
                _ => expected.stroke.gap_overprint = true,
            }
            let start = h.state().app.session.journal.len();
            click(&mut h, key);
            journal_one(&h, start, key, true);
            assert_eq!(item(&h, ids[0]), expected);
            assert_eq!([item(&h, ids[1]), item(&h, ids[2])], other);
            assert_eq!(mark(&h).1, before.1);
            assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
            checked(&h, key, true);
            h.state_mut().app.run("edit.undo", json!({})).unwrap();
            idle(&mut h, 2);
            assert!(!flags(&h, ids[0])[index]);
            assert_eq!(mark(&h).2, (before.2.0, 1));
            checked(&h, key, false);
            h.state_mut().app.run("edit.redo", json!({})).unwrap();
            idle(&mut h, 2);
            assert_eq!(item(&h, ids[0]), expected);
            assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
            h.state_mut().app.run("edit.undo", json!({})).unwrap();
            idle(&mut h, 2);
        }
    }

    #[test]
    fn installed_attributes_natural_tab_space_and_enter_use_real_focus_once() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        for (index, (key_name, _)) in ROWS.iter().enumerate() {
            let start = h.state().app.session.journal.len();
            let before = mark(&h);
            tab_to(&mut h, key_name);
            unchanged(&h, &before);
            key(&mut h, if index % 2 == 0 { Key::Space } else { Key::Enter });
            journal_one(&h, start, key_name, true);
            assert!(flags(&h, ids[0])[index]);
            checked(&h, key_name, true);
            idle(&mut h, 3);
            assert_eq!(h.state().app.session.journal.len(), start + 1);
        }
    }

    #[test]
    fn installed_attributes_mixed_multiselection_keeps_first_item_display_and_targets_all_selected() {
        let (mut app, ids) = fixture();
        app.run("object.attributes", json!({"ids":[ids[1]],"overprintFill":true})).unwrap();
        app.run("selection.set", json!({"ids":[ids[0],ids[1]]})).unwrap();
        let mut h = harness(app);
        let before = mark(&h);
        let untouched = item(&h, ids[2]);
        checked(&h, "overprintFill", false);
        let start = h.state().app.session.journal.len();
        click(&mut h, "overprintFill");
        journal_one(&h, start, "overprintFill", true);
        assert!(flags(&h, ids[0])[0] && flags(&h, ids[1])[0]);
        assert_eq!(item(&h, ids[2]), untouched);
        assert_eq!(mark(&h).1, before.1);
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert!(!flags(&h, ids[0])[0] && flags(&h, ids[1])[0]);
        checked(&h, "overprintFill", false);
        h.state_mut().app.run("selection.set", json!({"ids":[ids[1],ids[0]]})).unwrap();
        idle(&mut h, 2);
        checked(&h, "overprintFill", true);
        let start = h.state().app.session.journal.len();
        click(&mut h, "overprintFill");
        journal_one(&h, start, "overprintFill", false);
        assert!(!flags(&h, ids[0])[0] && !flags(&h, ids[1])[0]);
        assert_eq!(item(&h, ids[2]), untouched);
    }

    #[test]
    fn installed_attributes_model_refresh_uses_current_boolean_without_a_draft_or_extra_command() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        let field = checkbox(&h, "overprintGap").id;
        h.state_mut().app.run("object.attributes", json!({"overprintGap":true})).unwrap();
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        idle(&mut h, 4);
        unchanged(&h, &before);
        checked(&h, "overprintGap", true);
        assert_eq!(checkbox(&h, "overprintGap").id, field);
        assert_eq!(h.state().app.session.journal.len(), start);
        click(&mut h, "overprintGap");
        journal_one(&h, start, "overprintGap", false);
        assert!(!flags(&h, ids[0])[3]);
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        checked(&h, "overprintGap", true);
    }

    #[test]
    fn installed_attributes_group_nonprinting_keeps_children_and_group_identity() {
        let (mut app, ids) = fixture();
        let group = app.run("object.group", json!({"ids":[ids[0],ids[1]]})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids":[group]})).unwrap();
        let mut h = harness(app);
        let before = mark(&h);
        let children = [item(&h, ids[0]), item(&h, ids[1])];
        let untouched = item(&h, ids[2]);
        let mut expected = item(&h, group);
        expected.nonprinting = true;
        let start = h.state().app.session.journal.len();
        click(&mut h, "nonprinting");
        journal_one(&h, start, "nonprinting", true);
        assert_eq!(item(&h, group), expected);
        assert_eq!([item(&h, ids[0]), item(&h, ids[1])], children);
        assert_eq!(item(&h, ids[2]), untouched);
        assert_eq!(mark(&h).1, before.1);
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert!(!item(&h, group).nonprinting);
        assert_eq!([item(&h, ids[0]), item(&h, ids[1])], children);
    }

    #[test]
    fn installed_attributes_held_press_cannot_follow_an_expanded_or_reordered_selection() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        for selected in [vec![ids[0], ids[1]], vec![ids[1], ids[0]]] {
            let old = checkbox(&h, "overprintFill");
            let label = name(&h, "overprintFill");
            let pos = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(label.as_str())).rect().center();
            let press_start = h.state().app.session.journal.len();
            pointer(&mut h, pos, true);
            assert_eq!(h.state().app.session.journal.len(), press_start, "native-compatible activation waits for release");
            h.state_mut().app.run("selection.set", json!({"ids":selected})).unwrap();
            idle(&mut h, 2);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            assert_ne!(checkbox(&h, "overprintFill").id, old.id);
            pointer(&mut h, pos, false);
            idle(&mut h, 2);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
            assert!(!flags(&h, ids[0])[0] && !flags(&h, ids[1])[0]);
        }
        let start = h.state().app.session.journal.len();
        click(&mut h, "overprintFill");
        journal_one(&h, start, "overprintFill", true);
        assert!(flags(&h, ids[0])[0] && flags(&h, ids[1])[0]);
    }

    #[test]
    fn installed_attributes_held_press_cannot_cross_documents_with_identical_object_ids() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        let original = mark(&h);
        let old = checkbox(&h, "nonprinting");
        let label = name(&h, "nonprinting");
        let pos = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(label.as_str())).rect().center();
        pointer(&mut h, pos, true);
        h.state_mut().app.run("file.new", json!({})).unwrap();
        let other = h.state_mut().app.run("frame.create", json!({"rect":[10,10,40,40]})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(other, ids[0], "real different documents reuse document-local object IDs");
        let dir = tempfile::tempdir().unwrap();
        h.state_mut().app.run("file.saveAs", json!({"path":dir.path().join("Other.designcraft")})).unwrap();
        idle(&mut h, 2);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        assert_ne!(checkbox(&h, "nonprinting").id, old.id);
        pointer(&mut h, pos, false);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        assert!(!flags(&h, other)[2]);
        h.state_mut().app.session.execute("file.close", &json!({})).unwrap();
        idle(&mut h, 2);
        unchanged(&h, &original);
        assert!(!flags(&h, ids[0])[2]);
        let start = h.state().app.session.journal.len();
        click(&mut h, "nonprinting");
        journal_one(&h, start, "nonprinting", true);
        assert!(flags(&h, ids[0])[2]);
    }

    #[test]
    fn installed_attributes_empty_selection_and_no_document_keep_the_real_engine_refusal() {
        let (app, _) = fixture();
        let mut h = harness(app);
        let label = name(&h, "overprintFill");
        let pos = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(label.as_str())).rect().center();
        pointer(&mut h, pos, true);
        h.state_mut().app.run("selection.set", json!({"ids":[]})).unwrap();
        idle(&mut h, 2);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        assert_eq!(h.query_all_by_role(egui::accesskit::Role::CheckBox).count(), 0);
        pointer(&mut h, pos, false);
        key(&mut h, Key::Tab);
        key(&mut h, Key::Space);
        key(&mut h, Key::Enter);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        assert!(h.state_mut().app.run("object.attributes", json!({"overprintFill":true})).is_err());
        unchanged(&h, &before);
        let app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        let mut empty = harness(app);
        let start = empty.state().app.session.journal.len();
        assert_eq!(empty.query_all_by_role(egui::accesskit::Role::CheckBox).count(), 0);
        key(&mut empty, Key::Tab);
        key(&mut empty, Key::Space);
        key(&mut empty, Key::Enter);
        idle(&mut empty, 3);
        assert!(empty.state().app.session.active().is_none());
        assert_eq!(empty.state().app.session.journal.len(), start);
    }

    #[test]
    fn installed_attributes_disabled_and_sizing_passes_cannot_commit_then_recover() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        let before = mark(&h);
        let label = name(&h, "overprintFill");
        let pos = h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(label.as_str())).rect().center();
        let start = h.state().app.session.journal.len();
        pointer(&mut h, pos, true);
        h.state_mut().enabled = false;
        idle(&mut h, 2);
        for row in ROWS {
            assert!(checkbox(&h, row.0).facts.as_ref().unwrap().disabled);
            let label = name(&h, row.0);
            assert!(
                h.get_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(label.as_str()))
                    .accesskit_node()
                    .is_disabled()
            );
        }
        pointer(&mut h, pos, false);
        key(&mut h, Key::Space);
        key(&mut h, Key::Enter);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        h.state_mut().enabled = true;
        h.state_mut().sizing = true;
        idle(&mut h, 2);
        pointer(&mut h, pos, true);
        pointer(&mut h, pos, false);
        key(&mut h, Key::Space);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        h.state_mut().sizing = false;
        idle(&mut h, 2);
        click(&mut h, "overprintStroke");
        journal_one(&h, start, "overprintStroke", true);
        assert_eq!(flags(&h, ids[0]), [false, true, false, false]);
    }

    #[test]
    fn installed_attributes_german_and_arabic_names_remain_complete_and_operable() {
        for language in ["de", "ar"] {
            let (mut app, ids) = fixture();
            app.ui.language = language.to_owned();
            let mut h = harness(app);
            let before = mark(&h);
            let mut seen = HashSet::new();
            for row in ROWS {
                let field = checkbox(&h, row.0);
                assert!(seen.insert(field.id));
                checked(&h, row.0, false);
            }
            idle(&mut h, 2);
            unchanged(&h, &before);
            let start = h.state().app.session.journal.len();
            tab_to(&mut h, "overprintGap");
            key(&mut h, Key::Space);
            journal_one(&h, start, "overprintGap", true);
            assert!(flags(&h, ids[0])[3]);
            checked(&h, "overprintGap", true);
        }
    }

    #[test]
    fn installed_attributes_saved_document_reopens_with_all_four_flags_and_unselected_item_intact() {
        let (app, ids) = fixture();
        let mut h = harness(app);
        let untouched = item(&h, ids[2]);
        for row in ROWS {
            let start = h.state().app.session.journal.len();
            click(&mut h, row.0);
            journal_one(&h, start, row.0, true);
        }
        assert_eq!(flags(&h, ids[0]), [true; 4]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Attributes & α.designcraft");
        h.state_mut().app.run("file.saveAs", json!({"path":path})).unwrap();
        assert!(path.is_file());
        let mut reopened = designcraft_engine::Session::new();
        reopened.execute("file.open", &json!({"path":path})).unwrap();
        let doc = &reopened.active().unwrap().doc;
        let it = doc.item(designcraft_doc::ItemId(ids[0])).unwrap();
        assert!(it.fill.overprint && it.stroke.overprint && it.nonprinting && it.stroke.gap_overprint);
        assert_eq!(doc.item(designcraft_doc::ItemId(ids[2])).unwrap(), &untouched);
    }
}

#[cfg(test)]
mod ui223_text_wrap_mode_invert_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use designcraft_doc::{Content, DocError, Document, ItemId, WrapMode};
    use egui::{Event, Key, Modifiers, PointerButton, UiBuilder};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use serde_json::Value;
    use std::{collections::HashSet, sync::Arc};

    const MODES: [(&str, &str); 5] = [
        ("none", "No Text Wrap"),
        ("boundingBox", "Wrap Around Bounding Box"),
        ("contour", "Wrap Around Object Shape"),
        ("jumpObject", "Jump Object"),
        ("jumpToNextColumn", "Jump to Next Column"),
    ];

    struct Rig {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        enabled: bool,
        sizing: bool,
        visible: bool,
        height: f32,
        viewport: Option<egui::Rect>,
        offset: egui::Vec2,
        content: egui::Vec2,
    }
    struct Snapshot {
        doc: Arc<Document>,
        saved: Arc<Document>,
        owner: (u64, u64),
        revision: (u64, u64),
        selection: String,
        history: (usize, usize),
        journal: usize,
    }

    fn frame(h: &mut Harness<'_, Rig>, event: Option<Event>) {
        let mut raw = std::mem::take(h.input_mut());
        if let Some(event) = event {
            raw.events.push(event);
        }
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn idle(h: &mut Harness<'_, Rig>, frames: usize) {
        for _ in 0..frames {
            frame(h, None);
        }
    }
    fn pointer(h: &mut Harness<'_, Rig>, at: egui::Pos2, pressed: bool) {
        frame(h, Some(Event::PointerMoved(at)));
        frame(h, Some(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }));
    }
    fn key(h: &mut Harness<'_, Rig>, key: Key) {
        for pressed in [true, false] {
            frame(h, Some(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }));
        }
        idle(h, 2);
    }
    fn harness(mut app: DesignApp, width: f32) -> Harness<'static, Rig> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.egui_ctx = Some(ctx.clone());
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut fonts = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(width, 320.0)).with_step_dt(0.05).build_ui_state(
            move |ui, state: &mut Rig| {
                if !fonts {
                    crate::theme::install_fonts(ui.ctx(), &state.app.ui.language);
                    fonts = true;
                    return;
                }
                state.controls = None;
                state.viewport = None;
                if !state.visible {
                    return;
                }
                let builder = if state.sizing { UiBuilder::new().sizing_pass() } else { UiBuilder::new() };
                ui.scope_builder(builder, |ui| {
                    ui.add_enabled_ui(state.enabled, |ui| {
                        state.controls = record(ui, egui::Id::unique("text-wrap-mode-invert-workflow"), |ui| {
                            // This is the shipping panel-body dispatcher and the real Dock body's scroll/margin policy.
                            egui::Frame::NONE.inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                                let output = egui::ScrollArea::vertical()
                                    .id_salt(("shared-panel-body", "textWrap"))
                                    .max_height(state.height)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| crate::dock::panel_body(&mut state.app, ui, "textWrap"));
                                state.viewport = Some(output.inner_rect);
                                state.offset = output.state.clamped_offset();
                                state.content = output.content_size;
                            });
                        })
                        .1;
                    });
                });
            },
            Rig {
                app,
                controls: None,
                enabled: true,
                sizing: false,
                visible: true,
                height: 240.0,
                viewport: None,
                offset: egui::Vec2::ZERO,
                content: egui::Vec2::ZERO,
            },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn fixture() -> (DesignApp, [u64; 3]) {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let mut ids = Vec::new();
        for rect in [[10, 10, 40, 40], [60, 10, 90, 40], [110, 10, 140, 40]] {
            ids.push(session.execute("frame.create", &json!({"rect": rect})).unwrap()["id"].as_u64().unwrap());
        }
        session
            .execute("object.textWrap", &json!({"ids":[ids[0]], "mode":"contour", "offset":[1,2,3,4], "side":"leftSide", "contour":"graphicFrame"}))
            .unwrap();
        session
            .execute("object.textWrap", &json!({"ids":[ids[1]], "mode":"jumpObject", "invert":true, "offset":[5,6,7,8], "side":"rightSide"}))
            .unwrap();
        session.execute("object.textWrap", &json!({"ids":[ids[2]], "mode":"boundingBox", "invert":true, "offset":9})).unwrap();
        session.execute("object.attributes", &json!({"ids":[ids[2]], "nonprinting":true})).unwrap();
        // Real imported-boundary state: mode/Invert must not clear it like an offset/contour edit would.
        session
            .edit(|doc, _| {
                let it = doc.item_mut(ItemId(ids[0])).ok_or(DocError::NoItem(ItemId(ids[0])))?;
                it.wrap.path = Some(Box::new(it.path.clone()));
                Ok(())
            })
            .unwrap();
        session.execute("selection.set", &json!({"ids":[ids[0],ids[1]]})).unwrap();
        session.execute("frame.create", &json!({"rect":[160,10,190,40]})).unwrap();
        session.execute("edit.undo", &json!({})).unwrap();
        assert!(!session.active().unwrap().history.undo.is_empty());
        assert_eq!(session.active().unwrap().history.redo.len(), 1);
        (DesignApp::new_for_panel_tests(session, crate::Services::default()), ids.try_into().unwrap())
    }
    fn graphic_fixture() -> (DesignApp, [u64; 3]) {
        let (mut app, ids) = fixture();
        let png = designcraft_render::Rendered { width: 40, height: 20, pixels: vec![200; 40 * 20 * 4] }.to_png();
        app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name":"wrap-target.png", "frame":ids[0]})).unwrap();
        app.run("selection.set", json!({"ids":[ids[0]], "content":true})).unwrap();
        app.run("object.textWrap", json!({"mode":"jumpObject", "offset":[11,12,13,14], "invert":false, "side":"rightSide"})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.item(ItemId(ids[0])).unwrap().wrap.mode, WrapMode::Contour);
        (app, ids)
    }
    fn snapshot(h: &Harness<'_, Rig>) -> Snapshot {
        let st = h.state().app.session.active().unwrap();
        Snapshot {
            doc: st.doc.clone(),
            saved: st.saved_doc.clone(),
            owner: (st.uid, st.identity_epoch),
            revision: (st.revision, st.saved_revision),
            selection: format!("{:?}", st.selection),
            history: (st.history.undo.len(), st.history.redo.len()),
            journal: h.state().app.session.journal.len(),
        }
    }
    fn unchanged(h: &Harness<'_, Rig>, old: &Snapshot) {
        let now = snapshot(h);
        assert!(Arc::ptr_eq(&old.doc, &now.doc), "refused/retired/idle input must not COW the document");
        assert!(Arc::ptr_eq(&old.saved, &now.saved));
        assert_eq!(
            (now.owner, now.revision, now.selection, now.history, now.journal),
            (old.owner, old.revision, old.selection.clone(), old.history, old.journal)
        );
    }
    fn domain(h: &Harness<'_, Rig>, expected: &Document, owner: &Snapshot, history: (usize, usize)) {
        let now = snapshot(h);
        assert_eq!(now.doc.as_ref(), expected, "complete document, not only the displayed first item");
        assert_eq!((now.owner, now.selection, now.history), (owner.owner, owner.selection.clone(), history));
        assert!(Arc::ptr_eq(&now.saved, &owner.saved));
    }
    fn expected(doc: &Document, ids: &[u64], content: bool, mode: Option<&str>, invert: Option<bool>) -> Document {
        let mut doc = doc.clone();
        for id in ids {
            let it = doc.item_mut(ItemId(*id)).unwrap();
            let wrap = if content {
                let Content::Graphic(graphic) = &mut it.content else { panic!("the real placed graphic is the target") };
                &mut graphic.wrap
            } else {
                &mut it.wrap
            };
            if let Some(mode) = mode {
                wrap.mode = serde_json::from_value(json!(mode)).unwrap();
            }
            if let Some(invert) = invert {
                wrap.invert = invert;
            }
        }
        doc
    }
    fn calls(h: &Harness<'_, Rig>, from: usize) -> Vec<Value> {
        h.state().app.session.journal[from..].iter().filter(|(id, _)| id == "object.textWrap").map(|(_, params)| params.clone()).collect()
    }
    fn label(h: &Harness<'_, Rig>, action: &str) -> String {
        let english = if action == "invert" { "Invert" } else { MODES.iter().find(|(mode, _)| *mode == action).unwrap().1 };
        crate::i18n::tr(&h.state().app.ui.language, english).to_owned()
    }
    fn role(action: &str) -> egui::accesskit::Role {
        if action == "invert" { egui::accesskit::Role::CheckBox } else { egui::accesskit::Role::Button }
    }
    fn position(h: &Harness<'_, Rig>, action: &str) -> egui::Pos2 {
        let name = label(h, action);
        assert_eq!(h.query_all_by(|n| n.role() == role(action) && n.label().as_deref() == Some(name.as_str())).count(), 1, "one full AX label");
        let rect = h.get_by(|n| n.role() == role(action) && n.label().as_deref() == Some(name.as_str())).rect();
        assert!(rect.is_finite() && rect.width() > 0.0 && rect.height() > 0.0);
        assert!(h.state().viewport.unwrap().contains(rect.center()), "the actual control must be visible, not a fabricated offscreen click");
        rect.center()
    }
    fn control(h: &Harness<'_, Rig>, action: &str) -> Element {
        let name = label(h, action);
        let component = if action == "invert" { "Checkbox" } else { "Button" };
        let found: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| e.component == component && e.part.is_none() && e.facts.as_ref().is_some_and(|f| f.name.as_deref() == Some(name.as_str())))
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one real public SDK {component} for the complete name {name}");
        let field = found.into_iter().next().unwrap();
        assert_eq!(field.facts.as_ref().unwrap().role, format!("{:?}", role(action)));
        assert!(field.rect.is_finite() && field.rect.width() > 0.0 && field.rect.height() > 0.0);
        field
    }
    fn click(h: &mut Harness<'_, Rig>, action: &str) {
        let at = position(h, action);
        pointer(h, at, true);
        pointer(h, at, false);
        idle(h, 2);
    }
    fn shown(h: &Harness<'_, Rig>, mode: &str, invert: bool, disabled: bool) {
        for (key, _) in MODES {
            let name = label(h, key);
            let node = h.get_by(|n| n.role() == role(key) && n.label().as_deref() == Some(name.as_str()));
            // The current mode's button is pressed: a button marked selected reports its two-state value as toggled
            // (pressed on, the others pressed off), not as a selected item.
            let pressed = if key == mode { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False };
            assert_eq!(node.accesskit_node().toggled(), Some(pressed), "{key} pressed only while it is the mode");
        }
        let name = label(h, "invert");
        let node = h.get_by(|n| n.role() == role("invert") && n.label().as_deref() == Some(name.as_str()));
        assert_eq!(node.accesskit_node().toggled(), Some(if invert { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False }));
        assert_eq!(node.accesskit_node().is_disabled(), disabled);
    }
    fn tab_to(h: &mut Harness<'_, Rig>, action: &str) {
        let name = label(h, action);
        let id = control(h, action).id;
        let mut seen = HashSet::new();
        loop {
            assert_eq!(control(h, action).id, id);
            let node = h.get_by(|n| n.role() == role(action) && n.label().as_deref() == Some(name.as_str()));
            assert!(!node.accesskit_node().is_disabled());
            if node.accesskit_node().is_focused() {
                return;
            }
            let focused: Vec<_> = {
                let root = h.queryable_node();
                std::iter::once(root)
                    .chain(root.children_recursive())
                    .filter(|n| n.accesskit_node().is_focused())
                    .map(|n| format!("{:?}", n.accesskit_node().id()))
                    .collect()
            };
            assert!(seen.insert(focused.clone()), "natural Tab must reach {name} before repeating actual AX focus {focused:?}");
            key(h, Key::Tab);
        }
    }
    fn undo(h: &mut Harness<'_, Rig>) {
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(h, 2);
    }

    #[test]
    fn installed_mode_then_invert_then_undo_redo_preserves_the_complete_document_and_idle_identity() {
        let (app, ids) = fixture();
        let mut h = harness(app, 360.0);
        let before = snapshot(&h);
        let original_ids: Vec<_> = MODES.iter().map(|(mode, _)| control(&h, mode).id).chain([control(&h, "invert").id]).collect();
        assert_eq!(original_ids.iter().copied().collect::<HashSet<_>>().len(), 6);
        shown(&h, "contour", false, false);
        click(&mut h, "boundingBox");
        let modes = expected(&before.doc, &ids[..2], false, Some("boundingBox"), None);
        domain(&h, &modes, &before, (before.history.0 + 1, 0));
        shown(&h, "boundingBox", false, false);
        click(&mut h, "invert");
        let inverted = expected(&modes, &ids[..2], false, Some("boundingBox"), Some(true));
        domain(&h, &inverted, &before, (before.history.0 + 2, 0));
        shown(&h, "boundingBox", true, false);
        assert_eq!(calls(&h, before.journal), [json!({"mode":"boundingBox"}), json!({"mode":"boundingBox","invert":true})]);
        let after = snapshot(&h);
        idle(&mut h, 4);
        unchanged(&h, &after);
        assert_eq!(original_ids, MODES.iter().map(|(mode, _)| control(&h, mode).id).chain([control(&h, "invert").id]).collect::<Vec<_>>());
        undo(&mut h);
        domain(&h, &modes, &before, (before.history.0 + 1, 1));
        undo(&mut h);
        domain(&h, &before.doc, &before, (before.history.0, 2));
        shown(&h, "contour", false, false);
        for _ in 0..2 {
            h.state_mut().app.run("edit.redo", json!({})).unwrap();
            idle(&mut h, 2);
        }
        domain(&h, &inverted, &before, (before.history.0 + 2, 0));
        assert_eq!(calls(&h, before.journal).len(), 2, "Undo/Redo is not replayed UI input");
    }

    #[test]
    fn installed_all_five_mode_actions_keep_offsets_custom_boundary_and_unselected_items_with_one_undo_each() {
        for (mode, _) in MODES {
            let (app, ids) = fixture();
            let mut h = harness(app, 280.0);
            let before = snapshot(&h);
            for (action, _) in MODES {
                let button = control(&h, action);
                let center = position(&h, action);
                assert_eq!(button.rect.size(), vec2(26.0, 26.0), "the full labels are not painted as wide mode buttons");
                assert!(button.rect.contains(center));
            }
            click(&mut h, mode);
            let changed = expected(&before.doc, &ids[..2], false, Some(mode), None);
            domain(&h, &changed, &before, (before.history.0 + 1, 0));
            shown(&h, mode, false, mode == "none");
            assert_eq!(calls(&h, before.journal), [json!({"mode":mode})]);
            let settled = snapshot(&h);
            idle(&mut h, 4);
            unchanged(&h, &settled);
            undo(&mut h);
            domain(&h, &before.doc, &before, (before.history.0, 1));
        }
    }

    #[test]
    fn installed_natural_tab_enter_and_space_drive_mode_invert_and_two_real_undos() {
        let (app, ids) = fixture();
        let mut h = harness(app, 360.0);
        let before = snapshot(&h);
        tab_to(&mut h, "jumpToNextColumn");
        key(&mut h, Key::Enter);
        let changed = expected(&before.doc, &ids[..2], false, Some("jumpToNextColumn"), None);
        domain(&h, &changed, &before, (before.history.0 + 1, 0));
        tab_to(&mut h, "invert");
        key(&mut h, Key::Space);
        let inverted = expected(&changed, &ids[..2], false, Some("jumpToNextColumn"), Some(true));
        domain(&h, &inverted, &before, (before.history.0 + 2, 0));
        assert_eq!(calls(&h, before.journal), [json!({"mode":"jumpToNextColumn"}), json!({"mode":"jumpToNextColumn","invert":true})]);
        undo(&mut h);
        domain(&h, &changed, &before, (before.history.0 + 1, 1));
        undo(&mut h);
        domain(&h, &before.doc, &before, (before.history.0, 2));
    }

    #[test]
    fn installed_real_graphic_content_and_frame_are_distinct_live_mode_invert_targets_with_full_undo() {
        let (app, ids) = graphic_fixture();
        let mut h = harness(app, 360.0);
        let content = snapshot(&h);
        let content_id = control(&h, "boundingBox").id;
        shown(&h, "jumpObject", false, false);
        click(&mut h, "boundingBox");
        click(&mut h, "invert");
        let changed = expected(&content.doc, &ids[..1], true, Some("boundingBox"), Some(true));
        domain(&h, &changed, &content, (content.history.0 + 2, 0));
        assert_eq!(calls(&h, content.journal), [json!({"mode":"boundingBox"}), json!({"mode":"boundingBox","invert":true})]);
        undo(&mut h);
        undo(&mut h);
        domain(&h, &content.doc, &content, (content.history.0, 2));
        h.state_mut().app.run("selection.set", json!({"ids":[ids[0]],"content":false})).unwrap();
        idle(&mut h, 2);
        let frame = snapshot(&h);
        assert_ne!(content_id, control(&h, "boundingBox").id);
        shown(&h, "contour", false, false);
        click(&mut h, "jumpToNextColumn");
        click(&mut h, "invert");
        let changed = expected(&frame.doc, &ids[..1], false, Some("jumpToNextColumn"), Some(true));
        domain(&h, &changed, &frame, (frame.history.0 + 2, 0));
        undo(&mut h);
        undo(&mut h);
        domain(&h, &frame.doc, &frame, (frame.history.0, 2));
    }

    #[test]
    fn installed_held_mode_and_invert_presses_retire_on_selection_content_document_and_same_uid_epoch_replacement() {
        for action in ["boundingBox", "invert"] {
            for change in ["selection", "content", "document", "epoch", "no-selection"] {
                let (app, ids) = graphic_fixture();
                let mut h = harness(app, 360.0);
                let original = snapshot(&h);
                let old = control(&h, action);
                let at = position(&h, action);
                pointer(&mut h, at, true);
                match change {
                    "selection" => {
                        h.state_mut().app.run("selection.set", json!({"ids":[ids[2]]})).unwrap();
                    }
                    "content" => {
                        h.state_mut().app.run("selection.set", json!({"ids":[ids[0]],"content":false})).unwrap();
                    }
                    "document" => {
                        h.state_mut().app.run("file.new", json!({})).unwrap();
                        let other = h.state_mut().app.run("frame.create", json!({"rect":[10,10,40,40]})).unwrap()["id"].as_u64().unwrap();
                        assert_eq!(other, ids[0], "document-local IDs really are reused");
                    }
                    "epoch" => {
                        let old = h.state().app.session.active().unwrap();
                        let mut replacement = designcraft_engine::DocState::new((*old.doc).clone(), old.path.clone());
                        replacement.uid = old.uid;
                        replacement.selection = old.selection.clone();
                        assert_ne!(replacement.identity_epoch, old.identity_epoch);
                        *h.state_mut().app.session.active_mut().unwrap() = replacement;
                    }
                    "no-selection" => {
                        h.state_mut().app.run("selection.set", json!({"ids":[]})).unwrap();
                    }
                    _ => panic!("unknown case {change:?}"),
                }
                let retired = snapshot(&h);
                idle(&mut h, 2);
                unchanged(&h, &retired);
                assert_ne!(control(&h, action).id, old.id);
                pointer(&mut h, at, false);
                idle(&mut h, 2);
                unchanged(&h, &retired);
                assert!(calls(&h, retired.journal).is_empty());
                if change == "document" {
                    h.state_mut().app.session.execute("file.close", &json!({})).unwrap();
                    idle(&mut h, 2);
                    domain(&h, &original.doc, &original, original.history);
                }
            }
        }
    }

    #[test]
    fn installed_hidden_disabled_and_sizing_parents_cannot_commit_held_or_keyboard_input_then_recover() {
        for held_action in ["boundingBox", "invert"] {
            for phase in ["hidden", "disabled", "sizing"] {
                let (app, ids) = fixture();
                let mut h = harness(app, 360.0);
                let before = snapshot(&h);
                let at = position(&h, held_action);
                pointer(&mut h, at, true);
                match phase {
                    "hidden" => h.state_mut().visible = false,
                    "disabled" => h.state_mut().enabled = false,
                    _ => h.state_mut().sizing = true,
                }
                idle(&mut h, 2);
                if phase == "disabled" {
                    for action in ["none", "boundingBox", "contour", "jumpObject", "jumpToNextColumn", "invert"] {
                        assert!(control(&h, action).facts.as_ref().unwrap().disabled);
                        let name = label(&h, action);
                        assert!(h.get_by(|n| n.role() == role(action) && n.label().as_deref() == Some(name.as_str())).accesskit_node().is_disabled());
                    }
                } else {
                    assert!(h.state().controls.is_none(), "no stale record is reused for hidden/measuring input");
                }
                pointer(&mut h, at, false);
                key(&mut h, Key::Space);
                key(&mut h, Key::Enter);
                idle(&mut h, 2);
                unchanged(&h, &before);
                h.state_mut().visible = true;
                h.state_mut().enabled = true;
                h.state_mut().sizing = false;
                idle(&mut h, 2);
                unchanged(&h, &before);
                click(&mut h, "boundingBox");
                let changed = expected(&before.doc, &ids[..2], false, Some("boundingBox"), None);
                domain(&h, &changed, &before, (before.history.0 + 1, 0));
                assert_eq!(calls(&h, before.journal), [json!({"mode":"boundingBox"})]);
            }
        }
    }

    #[test]
    fn installed_closing_the_document_retires_both_held_input_types_without_recreating_an_owner() {
        for action in ["boundingBox", "invert"] {
            let (app, _) = fixture();
            let mut h = harness(app, 360.0);
            let old = control(&h, action).id;
            let at = position(&h, action);
            pointer(&mut h, at, true);
            h.state_mut().app.session.execute("file.close", &json!({})).unwrap();
            let journal = h.state().app.session.journal.len();
            idle(&mut h, 2);
            assert!(h.state().app.session.active().is_none());
            assert_ne!(control(&h, action).id, old);
            pointer(&mut h, at, false);
            key(&mut h, Key::Space);
            key(&mut h, Key::Enter);
            idle(&mut h, 2);
            assert!(h.state().app.session.active().is_none());
            assert_eq!(h.state().app.session.journal.len(), journal);
            assert!(calls(&h, journal).is_empty());
        }
    }

    #[test]
    fn installed_none_mode_disables_invert_without_clearing_its_stored_value_or_dispatching_a_second_edit() {
        let (mut app, ids) = fixture();
        app.run("selection.set", json!({"ids":[ids[1]]})).unwrap();
        let mut h = harness(app, 360.0);
        let before = snapshot(&h);
        click(&mut h, "none");
        let none = expected(&before.doc, &ids[1..2], false, Some("none"), None);
        domain(&h, &none, &before, (before.history.0 + 1, 0));
        shown(&h, "none", true, true);
        assert!(control(&h, "invert").facts.as_ref().unwrap().disabled);
        let disabled = snapshot(&h);
        click(&mut h, "invert");
        unchanged(&h, &disabled);
        assert_eq!(calls(&h, before.journal), [json!({"mode":"none"})]);
        undo(&mut h);
        domain(&h, &before.doc, &before, (before.history.0, 1));
        shown(&h, "jumpObject", true, false);
    }

    #[test]
    fn installed_no_selection_and_no_document_keep_the_actual_engine_refusal_and_never_create_history() {
        let (mut app, _) = fixture();
        app.run("selection.set", json!({"ids":[]})).unwrap();
        let mut h = harness(app, 360.0);
        let before = snapshot(&h);
        shown(&h, "none", false, true);
        assert!(!control(&h, "boundingBox").facts.as_ref().unwrap().disabled, "preserve existing active mode/refused-command policy");
        click(&mut h, "boundingBox");
        unchanged(&h, &before);
        assert!(h.state_mut().app.run("object.textWrap", json!({"mode":"boundingBox"})).is_err());
        unchanged(&h, &before);
        let mut empty = harness(DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default()), 360.0);
        let journal = empty.state().app.session.journal.len();
        shown(&empty, "none", false, true);
        click(&mut empty, "boundingBox");
        assert!(empty.state().app.session.active().is_none());
        assert_eq!(empty.state().app.session.journal.len(), journal);
    }

    #[test]
    fn installed_real_parent_wheel_moves_the_same_physical_controls_without_model_edits_then_input_still_works() {
        let (app, ids) = fixture();
        let mut h = harness(app, 360.0);
        h.state_mut().height = 72.0;
        idle(&mut h, 2);
        let viewport = h.state().viewport.unwrap();
        assert!(h.state().content.y > viewport.height(), "real body overflow is the wheel precondition");
        let old = control(&h, "boundingBox");
        let before = snapshot(&h);
        frame(&mut h, Some(Event::PointerMoved(viewport.center())));
        frame(
            &mut h,
            Some(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -100.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            }),
        );
        idle(&mut h, 2);
        let down = control(&h, "boundingBox");
        assert_eq!(down.id, old.id);
        assert!(h.state().offset.y > 0.0);
        assert!(down.rect.top() < old.rect.top());
        unchanged(&h, &before);
        frame(
            &mut h,
            Some(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, 100.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            }),
        );
        idle(&mut h, 2);
        assert_eq!(control(&h, "boundingBox").id, old.id);
        unchanged(&h, &before);
        click(&mut h, "boundingBox");
        let changed = expected(&before.doc, &ids[..2], false, Some("boundingBox"), None);
        domain(&h, &changed, &before, (before.history.0 + 1, 0));
        undo(&mut h);
        domain(&h, &before.doc, &before, (before.history.0, 1));
    }

    #[test]
    fn installed_german_full_names_remain_compact_real_parent_controls_and_drive_the_complete_workflow() {
        let (mut app, ids) = fixture();
        app.ui.language = "de".to_owned();
        let mut h = harness(app, 360.0);
        let before = snapshot(&h);
        let mut rectangles = Vec::new();
        let translated =
            ["Kein Textumfluss", "Umfluss um Begrenzungsrahmen", "Umfluss um Objektform", "Objekt überspringen", "In nächste Spalte springen"];
        for ((mode, english), expected_name) in MODES.into_iter().zip(translated) {
            let name = label(&h, mode);
            assert_eq!(name, expected_name, "the full actual German translation, not a fallback");
            assert_ne!(name, english);
            let button = control(&h, mode);
            assert_eq!(button.rect.size(), vec2(26.0, 26.0));
            position(&h, mode);
            rectangles.push(button.rect);
        }
        for pair in rectangles.windows(2) {
            assert!(!pair[0].intersects(pair[1]), "five actual distinct compact physical inputs");
        }
        assert_eq!(label(&h, "invert"), "Umkehren");
        control(&h, "invert");
        position(&h, "invert");
        click(&mut h, "boundingBox");
        click(&mut h, "invert");
        let changed = expected(&before.doc, &ids[..2], false, Some("boundingBox"), Some(true));
        domain(&h, &changed, &before, (before.history.0 + 2, 0));
        undo(&mut h);
        undo(&mut h);
        domain(&h, &before.doc, &before, (before.history.0, 2));
    }
}

/// The Stroke, Effects, Align and Pathfinder panels on the framework, driven with real pointer and key events.
#[cfg(test)]
mod framework_panel_tests {
    use super::super::framework_test_kit::*;
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    #[test]
    fn the_stroke_panels_weight_and_cap_run_object_stroke_once_each() {
        let mut app = document();
        let id = rectangle(&mut app);
        let mut h = open(app, crate::panels::properties::stroke_panel);
        let steps = undo_steps(&h);
        type_into(&mut h, "Weight:", "3");
        assert_eq!(journal(&h, "object.stroke").last(), Some(&json!({"weight": 3.0})));
        assert_eq!(item(&h, id).stroke.weight, 3.0);
        let at = h.query_all_by_label("Projecting").next().expect("the Projecting cap").rect().center();
        click_at(&mut h, at);
        assert_eq!(journal(&h, "object.stroke").last(), Some(&json!({"cap": "projecting"})));
        assert_eq!(item(&h, id).stroke.cap, designcraft_doc::Cap::Projecting);
        assert_eq!(undo_steps(&h), steps + 2, "one undo step each");
    }

    /// At the docked panel's width (about 242 pt inside its padding) the Cap row's segments show their labels whole:
    /// a segment cut to the row's end would be narrower than its label, so "Projecting" would no longer outgrow
    /// "Round" by more than "Round" outgrows "Butt", as their labels do.
    #[test]
    fn the_stroke_panels_cap_segments_fit_their_labels_at_the_panel_width() {
        let mut app = document();
        rectangle(&mut app);
        let h = open(app, |app, ui| {
            ui.set_max_width(242.0);
            crate::panels::properties::stroke_panel(app, ui);
        });
        let rect = |label: &str| h.query_all_by_label(label).next().unwrap_or_else(|| panic!("the {label} cap")).rect();
        let (butt, projecting) = (rect("Butt"), rect("Projecting"));
        // "Round" is a cap and a join: the cap is the one in Butt's row.
        let round = h
            .query_all_by_label("Round")
            .map(|n| n.rect())
            .min_by(|a, b| (a.center().y - butt.center().y).abs().total_cmp(&(b.center().y - butt.center().y).abs()))
            .expect("the Round cap");
        assert!(butt.max.x <= round.min.x && round.max.x <= projecting.min.x, "the segments run in order without overlapping");
        assert!(projecting.width() - round.width() > round.width() - butt.width(), "Projecting is shown whole: {butt:?} {round:?} {projecting:?}");
    }

    /// At the docked panel's width every Cap, Join and Align Stroke segment paints its whole label on one line, the
    /// picked ones too, and the "Align Stroke:" caption stays on one line: what is painted, not the segments' rects,
    /// which hold their measure even when the face paints in other padding and cuts its label.
    #[test]
    fn the_stroke_panels_segments_and_captions_paint_their_whole_labels() {
        fn collect(shape: &egui::Shape, texts: &mut Vec<(String, bool, usize)>) {
            match shape {
                egui::Shape::Text(t) => texts.push((t.galley.job.text.clone(), t.galley.elided, t.galley.rows.len())),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, texts)),
                _ => {}
            }
        }
        let mut app = document();
        rectangle(&mut app);
        let h = open(app, |app, ui| {
            ui.set_max_width(242.0);
            crate::panels::properties::stroke_panel(app, ui);
        });
        let mut texts = Vec::new();
        h.output().shapes.iter().for_each(|shape| collect(&shape.shape, &mut texts));
        for label in ["Butt", "Round", "Projecting", "Miter", "Bevel", "Center", "Inside", "Outside", "Align Stroke:"] {
            let painted: Vec<_> = texts.iter().filter(|(text, ..)| text == label).collect();
            assert!(!painted.is_empty(), "{label} is painted: {texts:?}");
            for (_, elided, rows) in painted {
                assert!(!elided && *rows == 1, "{label} is painted whole on one line: elided {elided}, {rows} rows");
            }
        }
    }

    #[test]
    fn the_effects_panels_drop_shadow_check_box_turns_it_on() {
        let mut app = document();
        let id = rectangle(&mut app);
        let mut h = open(app, crate::panels::properties::effects_panel);
        click(&mut h, Role::CheckBox, "Drop Shadow");
        assert_eq!(journal(&h, "object.dropShadow").last(), Some(&json!({"on": true})));
        assert!(item(&h, id).effects.drop_shadow.on);
        assert!(has(&h, Role::CheckBox, "Use Global Light"), "the shadow's options show once it is on");
    }

    /// The Effects panel's level rows, top to bottom: their accessible names.
    fn level_rows(h: &Window) -> Vec<String> {
        let mut rows: Vec<(f32, String)> =
            h.query_all_by_role(Role::ListItem).filter_map(|n| n.accesskit_node().label().map(|l| (n.rect().top(), l.to_string()))).collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|(_, l)| l).collect()
    }

    #[test]
    fn the_effects_panel_lists_the_levels_and_types_into_the_chosen_one() {
        let mut app = document();
        let (frame, _) = text_frame(&mut app, "Levels");
        let a = app.run("frame.create", json!({"rect": [300, 300, 340, 340]})).expect("a frame")["id"].as_u64().expect("an id");
        let b = app.run("frame.create", json!({"rect": [360, 300, 400, 340]})).expect("a frame")["id"].as_u64().expect("an id");
        let g = app.run("object.group", json!({"ids": [a, b]})).expect("a group")["id"].as_u64().expect("an id");
        app.run("selection.set", json!({"ids": [frame]})).expect("the text frame is selected");
        let mut h = open(app, crate::panels::properties::effects_panel);
        let rows = level_rows(&h);
        let order: Vec<&str> = rows.iter().map(|r| r.split(':').next().unwrap_or("")).collect();
        assert_eq!(order, ["Object", "Stroke", "Fill", "Text"], "a text frame's levels in panel order: {rows:?}");
        // Choosing Fill and typing 40 sets the fill level alone.
        let fill = h
            .query_all_by_role(Role::ListItem)
            .find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Fill:")))
            .expect("the Fill row")
            .rect()
            .center();
        click_at(&mut h, fill);
        type_into(&mut h, "Opacity", "40");
        assert_eq!(journal(&h, "object.opacity").last().map(|p| p["level"].clone()), Some(json!("fill")), "the edit names the chosen level");
        let it = item(&h, frame);
        assert!(it.levels.fill.opacity < it.opacity && it.levels.fill.opacity < it.levels.stroke.opacity, "only the fill is lighter");
        // A group has its Group level only.
        h.state_mut().run("selection.set", json!({"ids": [g]})).expect("the group is selected");
        steps(&mut h, 3);
        let rows = level_rows(&h);
        assert!(rows.len() == 1 && rows[0].starts_with("Group:"), "a group has one level: {rows:?}");
    }

    #[test]
    fn the_effects_panel_shows_mixed_for_differing_opacities() {
        let mut app = document();
        let a = rectangle(&mut app);
        let b = app.run("frame.create", json!({"rect": [300, 300, 400, 400]})).expect("a frame")["id"].as_u64().expect("an id");
        app.run("object.opacity", json!({"opacity": 0.4, "ids": [a]})).expect("a at 40 %");
        app.run("object.opacity", json!({"opacity": 0.8, "ids": [b]})).expect("b at 80 %");
        app.run("selection.set", json!({"ids": [a, b]})).expect("both are selected");
        let h = open(app, crate::panels::properties::effects_panel);
        let rows = level_rows(&h);
        assert!(rows.first().is_some_and(|r| r.starts_with("Object:") && r.contains("Mixed")), "the object level reads Mixed: {rows:?}");
        assert!(rows.iter().skip(1).all(|r| !r.contains("Mixed")), "levels that agree show their value: {rows:?}");
        // The field reads as mixed rather than as an empty value, so it paints the Mixed placeholder.
        let field = h.get_by(|n| n.role() == Role::SpinButton && n.label().as_deref() == Some("Opacity"));
        let node = field.accesskit_node();
        assert_eq!(node.toggled(), Some(egui::accesskit::Toggled::Mixed), "the Opacity field reports a mixed state");
        assert!(node.value().as_deref().is_none_or(str::is_empty), "a mixed Opacity field holds no value");
    }

    #[test]
    fn the_align_panels_left_edges_button_aligns_the_selection() {
        let mut app = document();
        let a = rectangle(&mut app);
        let b = app.run("frame.create", serde_json::json!({"rect": [120, 200, 220, 260]})).expect("a frame")["id"].as_u64().expect("an id");
        app.run("selection.set", serde_json::json!({"ids": [a, b]})).expect("both are selected");
        let mut h = open(app, crate::panels::properties::align_panel);
        click(&mut h, Role::Button, "Align left edges");
        assert_eq!(journal(&h, "object.align").last(), Some(&json!({"edge": "left", "to": "selection"})));
    }

    #[test]
    fn the_align_panels_buttons_move_one_object_with_a_stored_key_object_target() {
        let mut app = document();
        let a = rectangle(&mut app);
        app.run("selection.set", serde_json::json!({"ids": [a]})).expect("the frame is selected");
        app.ui.align_to = "keyObject".into();
        let mut h = open(app, crate::panels::properties::align_panel);
        let before = item(&h, a).bounds();
        click(&mut h, Role::Button, "Align left edges");
        assert_ne!(item(&h, a).bounds(), before, "the object moved to the page's edge");
    }

    #[test]
    fn the_align_panel_offers_align_to_with_nothing_selected() {
        let h = open(document(), crate::panels::properties::align_panel);
        assert!(h.query_all_by_label("Align To: Selection").next().is_some(), "the Align To control is shown");
        assert!(has(&h, Role::Button, "Distribute horizontal space"), "the Distribute Spacing buttons are shown");
    }

    #[test]
    fn the_align_panels_distribute_spacing_uses_the_typed_spacing() {
        let mut app = document();
        let ids: Vec<u64> = [[72, 72, 122, 122], [150, 72, 250, 122], [400, 72, 430, 122]]
            .into_iter()
            .map(|rect| app.run("frame.create", serde_json::json!({"rect": rect})).expect("a frame")["id"].as_u64().expect("an id"))
            .collect();
        app.run("selection.set", serde_json::json!({"ids": ids})).expect("all three are selected");
        let mut h = open(app, crate::panels::properties::align_panel);
        let at = h.query_all_by_role_and_label(Role::CheckBox, "Use Spacing").nth(1).expect("Distribute Spacing's Use Spacing").rect().center();
        click_at(&mut h, at);
        assert!(h.state().ui.use_spacing && !h.state().ui.use_object_spacing, "only Distribute Spacing's Use Spacing is on");
        type_into_nth(&mut h, "Spacing", 1, "12pt");
        click(&mut h, Role::Button, "Distribute horizontal space");
        let mut spans: Vec<(f64, f64)> = ids.iter().map(|id| item(&h, *id).bounds()).map(|r| (r.x0, r.x1)).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in spans.windows(2) {
            let gap = pair[1].0 - pair[0].1;
            assert!((gap - 12.0).abs() < 0.01, "each gap is the typed spacing, not {gap}");
        }
    }

    #[test]
    fn the_align_panels_distribute_objects_ignores_distribute_spacings_use_spacing() {
        let mut app = document();
        let ids: Vec<u64> = [[72, 72, 122, 122], [150, 72, 250, 122], [400, 72, 430, 122]]
            .into_iter()
            .map(|rect| app.run("frame.create", serde_json::json!({"rect": rect})).expect("a frame")["id"].as_u64().expect("an id"))
            .collect();
        app.run("selection.set", serde_json::json!({"ids": ids})).expect("all three are selected");
        app.ui.use_spacing = true;
        app.ui.spacing = 12.0;
        let mut h = open(app, crate::panels::properties::align_panel);
        click(&mut h, Role::Button, "Distribute left edges");
        assert_eq!(journal(&h, "object.distribute").last(), Some(&json!({"edge": "left", "to": "selection"})));
        let at = h.query_all_by_role_and_label(Role::CheckBox, "Use Spacing").next().expect("Distribute Objects' Use Spacing").rect().center();
        click_at(&mut h, at);
        type_into(&mut h, "Spacing", "90pt");
        click(&mut h, Role::Button, "Distribute left edges");
        assert_eq!(journal(&h, "object.distribute").last(), Some(&json!({"edge": "left", "to": "selection", "spacing": 90.0})));
    }

    #[test]
    fn the_pathfinder_panels_buttons_are_framework_buttons_that_run_their_commands() {
        let mut app = document();
        let a = rectangle(&mut app);
        let b = app.run("frame.create", serde_json::json!({"rect": [120, 100, 320, 200]})).expect("a frame")["id"].as_u64().expect("an id");
        app.run("selection.set", serde_json::json!({"ids": [a, b]})).expect("both are selected");
        let mut h = open(app, crate::panels::properties::pathfinder_panel);
        for label in ["Join Path", "Add", "Rectangle", "Smooth"] {
            assert!(has(&h, Role::Button, label), "{label}");
        }
        click(&mut h, Role::Button, "Add");
        assert_eq!(journal(&h, "object.pathfinder").last(), Some(&json!({"op": "add"})));
    }
}
