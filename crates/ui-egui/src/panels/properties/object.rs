use super::{
    CornerShape, DesignApp, FIELD_H, Rect, SelInfo, Stroke, StrokeKind, Tokens, Ui, Value, block, frame_fitting_section_shown, full_width, json,
    pos2, set_temp_bool, show_panel, sub, temp_bool, units, vec2, widgets,
};
#[cfg(test)]
use egui::Sense;

// ---------------------------------------------------------------- Objects
//
// Every section here is drawn whole by the craft UI framework (`framework` below): every control is a framework
// component, so Tab, Escape and focus run through one order.

/// The stroke types Properties › Appearance offers, as InDesign's list names them, with their engine kinds.
const STROKE_TYPES: &[(&str, &str)] = &[
    ("Solid", "solid"),
    ("Dashed", "dashed"),
    ("Dotted", "dotted"),
    ("Thick - Thin", "thickThin"),
    ("Thin - Thick", "thinThick"),
    ("Thin - Thin", "thinThin"),
    ("Thick - Thick", "thickThick"),
];

/// The stroke weights the weight field's presets list offers, in points.
const STROKE_WEIGHTS: &[f64] = &[0.0, 0.25, 0.5, 0.75, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 20.0, 30.0, 40.0, 50.0, 100.0];

/// The `object.stroke` params that set the stroke type `kind`: a dashed stroke takes InDesign's default dashes.
fn stroke_type_params(kind: &str) -> Value {
    let ty = if kind == "dashed" { json!({"kind": "dashed", "pattern": [12.0, 4.0]}) } else { json!({"kind": kind}) };
    json!({"type": ty})
}

/// The `object.cornerOptions` params a picked corner shape runs with: the current size, or InDesign's 12 pt for
/// corners that had none.
fn corner_shape_params(shape: CornerShape, size: f64) -> Value {
    json!({"shape": shape, "size": if size > 0.0 { size } else { 12.0 }})
}

/// The `object.cornerOptions` params a typed corner size runs with: square corners become rounded ones.
fn corner_size_params(shape: CornerShape, size: f64) -> Value {
    let shape = if shape == CornerShape::None { CornerShape::Rounded } else { shape };
    json!({"shape": shape, "size": size})
}

/// Transform's angle and scale rows: icon, its tooltip, the `transform.info` key, the shown suffix and the native id.
const ANGLE_ROWS: [[(&str, &str, &str, &str, &str); 2]; 2] = [
    [("tool-rotate", "Rotation Angle", "rotation", "°", "p_rot"), ("tool-scale", "Scale X Percentage", "scaleX", "%", "p_sx")],
    [("tool-shear", "Shear X Angle", "shear", "°", "p_shear"), ("tool-scale", "Scale Y Percentage", "scaleY", "%", "p_sy")],
];

/// The quarter turns and flips under Transform's angles: icon, name, command and its params.
fn rotate_flip() -> [(&'static str, &'static str, &'static str, Value); 4] {
    [
        ("rotate-clockwise", "Rotate 90° Clockwise", "transform.rotate", json!({"angle": -90})),
        ("tool-rotate", "Rotate 90° Counterclockwise", "transform.rotate", json!({"angle": 90})),
        ("flip-horizontal", "Flip Horizontal", "transform.flip", json!({"axis": "horizontal"})),
        ("flip-vertical", "Flip Vertical", "transform.flip", json!({"axis": "vertical"})),
    ]
}

/// The Align To menu's rows: label and target.
const ALIGN_TO: [(&str, &str); 5] = [
    ("Align to Selection", "selection"),
    ("Align to Key Object", "keyObject"),
    ("Align to Margins", "margins"),
    ("Align to Page", "page"),
    ("Align to Spread", "spread"),
];

/// The align buttons after Align To: edge, icon and name.
const ALIGN_EDGES: [(&str, &str, &str); 6] = [
    ("left", "objalign-left", "Align left edges"),
    ("hcenter", "objalign-hcenter", "Align horizontal centers"),
    ("right", "objalign-right", "Align right edges"),
    ("top", "objalign-top", "Align top edges"),
    ("vcenter", "objalign-vcenter", "Align vertical centers"),
    ("bottom", "objalign-bottom", "Align bottom edges"),
];

/// The Distribute Objects buttons: the edge or centre line each object is spaced by, icon and name.
const DISTRIBUTE_EDGES: [(&str, &str, &str); 6] = [
    ("top", "dist-top", "Distribute top edges"),
    ("vcenter", "dist-vcenter", "Distribute vertical centers"),
    ("bottom", "dist-bottom", "Distribute bottom edges"),
    ("left", "dist-left", "Distribute left edges"),
    ("hcenter", "dist-hcenter", "Distribute horizontal centers"),
    ("right", "dist-right", "Distribute right edges"),
];

/// The Distribute Spacing buttons, which make the gaps between objects equal: axis, icon and name.
const DISTRIBUTE_SPACING: [(&str, &str, &str); 2] =
    [("vertical", "objdistribute-v", "Distribute vertical space"), ("horizontal", "objdistribute-h", "Distribute horizontal space")];

/// The text wrap buttons: icon, mode and name.
const WRAP_MODES: [(&str, &str, &str); 5] = [
    ("wrap-none", "none", "No Text Wrap"),
    ("wrap-bbox", "boundingBox", "Wrap Around Bounding Box"),
    ("wrap-contour", "contour", "Wrap Around Object Shape"),
    ("wrap-jump", "jumpObject", "Jump Object"),
    ("wrap-next", "jumpToNextColumn", "Jump to Next Column"),
];

/// The wrap offset fields: the offset's index in `[top, left, bottom, right]`, its key, icon and name, and where the
/// field's icon sits in the block.
const WRAP_OFFSETS: [(usize, &str, &str, &str, f32, f32); 4] = [
    (0, "wrapTop", "margin-top", "Top", 0.0, 0.0),
    (2, "wrapBottom", "margin-bottom", "Bottom", 0.0, FIELD_H + 5.0),
    (1, "wrapLeft", "margin-inside", "Left", 140.0, 0.0),
    (3, "wrapRight", "margin-outside", "Right", 140.0, FIELD_H + 5.0),
];

/// The Arrange menu's rows: label and command.
const ARRANGE: [(&str, &str); 4] = [
    ("Bring to Front", "object.bringToFront"),
    ("Bring Forward", "object.bringForward"),
    ("Send Backward", "object.sendBackward"),
    ("Send to Back", "object.sendToBack"),
];

/// The Convert Shape menu's rows: label and target shape.
const CONVERT_SHAPES: [(&str, &str); 9] = [
    ("Rectangle", "rectangle"),
    ("Rounded Rectangle", "roundedRectangle"),
    ("Beveled Rectangle", "beveledRectangle"),
    ("Inverse Rounded Rectangle", "inverseRoundedRectangle"),
    ("Ellipse", "ellipse"),
    ("Triangle", "triangle"),
    ("Polygon", "polygon"),
    ("Line", "line"),
    ("Orthogonal Line", "orthogonalLine"),
];

/// The reference point's position on the selection's bounds `r`, in page coordinates.
fn reference_position(r: designcraft_geom::Rect, rp: u8) -> (f64, f64) {
    let (fx, fy) = ((rp % 3) as f64 / 2.0, (rp / 3) as f64 / 2.0);
    (r.x0 + r.width() * fx, r.y0 + r.height() * fy)
}

pub(super) fn transform_section(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
    framework::transform_section(app, ui, i);
}

/// Properties › Transform for points selected with Direct Selection: X/Y/W/H of the points'
/// bounds (from the reference point); X and Y move the points, W and H spread or gather them
/// about the reference point. No angles: those turn objects.
pub(super) fn anchor_transform_section(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
    framework::anchor_transform_section(app, ui, i);
}

/// Whether one point is selected, and the width and height the anchor fields show: a single point has no size, so
/// as InDesign W and H show its object's, greyed out.
fn anchor_size(app: &DesignApp, i: &SelInfo) -> (bool, f64, f64) {
    let single = crate::panels::selected_anchor_points(app).len() == 1;
    let (w, h) = if single { i.object_size } else { (i.page_rect.width(), i.page_rect.height()) };
    (single, w, h)
}

/// Move the selected points as Properties › Transform's `set` asks ({x?, y?, width?, height?},
/// in the page coordinates the fields show, from the reference point): one `path.moveAnchors`
/// step, each point by its own movement. A width or height of a single point (0) can't scale.
pub(crate) fn transform_anchors(app: &mut DesignApp, set: &Value) -> Result<Value, String> {
    let points = crate::panels::selected_anchor_points(app);
    let Some(i) = crate::panels::sel_info(app) else { return Ok(Value::Null) };
    if points.is_empty() {
        return Ok(Value::Null);
    }
    let rp = app.ui.ref_point;
    let r = i.page_rect;
    let (fx, fy) = ((rp % 3) as f64 / 2.0, (rp / 3) as f64 / 2.0);
    // Page coordinates and spread coordinates differ by the ruler origin only.
    let b = points.iter().skip(1).fold(designcraft_geom::Rect::from_points(points[0].1, points[0].1), |b, (_, p)| b.union_pt(*p));
    let origin = (b.x0 - r.x0, b.y0 - r.y0);
    let reference = (r.x0 + r.width() * fx + origin.0, r.y0 + r.height() * fy + origin.1);
    let num = |k: &str| set.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
    let scale = |new: Option<f64>, old: f64| new.filter(|_| old > 1e-9).map_or(1.0, |v| v.max(0.0) / old);
    let (kx, ky) = (scale(num("width"), r.width()), scale(num("height"), r.height()));
    let shift = (num("x").map_or(0.0, |v| v - (r.x0 + r.width() * fx)), num("y").map_or(0.0, |v| v - (r.y0 + r.height() * fy)));
    let moved: Vec<Value> = points
        .iter()
        .map(|&((id, s, a), p)| {
            let nx = reference.0 + (p.x - reference.0) * kx + shift.0;
            let ny = reference.1 + (p.y - reference.1) * ky + shift.1;
            json!([id.0, s, a, nx - p.x, ny - p.y])
        })
        .collect();
    app.run("path.moveAnchors", json!({"points": moved}))
}

/// Properties › Transform for selected ruler guides: X for one vertical guide, Y for one
/// horizontal guide; with several guides both fields are empty.
pub(super) fn guide_section(app: &mut DesignApp, ui: &mut Ui) {
    framework::guide_section(app, ui);
}

fn paint_stroke_type(p: &egui::Painter, r: Rect, kind: &str, c: egui::Color32) {
    let (x0, x1, y) = (r.min.x + 5.0, r.max.x - 5.0, r.center().y);
    match kind {
        "dashed" => {
            let mut x = x0;
            while x < x1 {
                p.line_segment([pos2(x, y), pos2((x + 6.0).min(x1), y)], Stroke::new(4.0, c));
                x += 9.0;
            }
        }
        "dotted" => {
            let mut x = x0 + 2.0;
            while x < x1 {
                p.circle_filled(pos2(x, y), 2.0, c);
                x += 6.0;
            }
        }
        "thickThin" | "thinThick" | "thinThin" | "thickThick" => {
            let (a, b) = match kind {
                "thickThin" => (3.0, 1.0),
                "thinThick" => (1.0, 3.0),
                "thinThin" => (1.0, 1.0),
                _ => (2.5, 2.5),
            };
            p.line_segment([pos2(x0, y - 3.0), pos2(x1, y - 3.0)], Stroke::new(a, c));
            p.line_segment([pos2(x0, y + 3.0), pos2(x1, y + 3.0)], Stroke::new(b, c));
        }
        _ => {
            p.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(5.0, c));
        }
    }
}

/// A row of a preview dropdown's list, as InDesign's: a small preview of the choice (`preview_w`
/// wide), then its name. Selected rows are highlighted.
#[cfg(test)]
pub(crate) fn preview_row(
    ui: &mut Ui,
    selected: bool,
    label: &str,
    preview_w: f32,
    paint: impl FnOnce(&egui::Painter, Rect, egui::Color32),
) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    // As wide as the preview and its name, translated (at least 130 pt for the name), and as the
    // popup once its widest row has set it: the rows' highlights then end together.
    let font = egui::FontId::proportional(12.0);
    let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font, egui::Color32::WHITE).size().x);
    let w = (preview_w + 12.0 + text_w + 12.0).max(preview_w + 130.0).max(ui.available_width().min(600.0));
    let (r, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
    if selected || resp.hovered() {
        ui.painter().rect_filled(r, 2.0, if selected { t.row_selected } else { t.hover });
    }
    let ink = if selected { t.text_strong } else { t.text };
    paint(ui.painter(), Rect::from_min_size(r.min + vec2(4.0, 0.0), vec2(preview_w, 22.0)), ink);
    crate::rtl::paint(
        ui.painter(),
        pos2(r.min.x + preview_w + 12.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.0),
        ink,
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    resp
}

/// A corner shape's glyph, as InDesign draws it in its corner lists: the top edge running into the
/// corner and the right edge leaving it, in a square centred in `r`.
pub(crate) fn paint_corner_shape(p: &egui::Painter, r: Rect, shape: CornerShape, c: egui::Color32) {
    let side = (r.width() - 3.0).min(r.height() - 3.0).max(4.0);
    let o = pos2(r.center().x - side / 2.0, r.center().y - side / 2.0);
    let at = |x: f32, y: f32| pos2(o.x + x * side, o.y + y * side);
    let quarter = |cx: f32, cy: f32, rad: f32, from: f32, to: f32| -> Vec<egui::Pos2> {
        (0..=10).map(|i| from + (to - from) * i as f32 / 10.0).map(|a| at(cx + rad * a.cos(), cy + rad * a.sin())).collect()
    };
    use std::f32::consts::{FRAC_PI_2, PI};
    let stroke = Stroke::new(1.6, c);
    let line = |pts: Vec<egui::Pos2>| {
        p.add(egui::Shape::line(pts, stroke));
    };
    match shape {
        CornerShape::None => line(vec![at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0)]),
        // The corner cut by a diagonal, half the side.
        CornerShape::Bevel => line(vec![at(0.0, 0.0), at(0.5, 0.0), at(1.0, 0.5), at(1.0, 1.0)]),
        // A square notch.
        CornerShape::Inset => line(vec![at(0.0, 0.0), at(0.5, 0.0), at(0.5, 0.45), at(1.0, 0.45), at(1.0, 1.0)]),
        // A concave quarter circle centred on the corner.
        CornerShape::InverseRounded => {
            let mut v = vec![at(0.0, 0.0)];
            v.extend(quarter(1.0, 0.0, 0.5, PI, FRAC_PI_2));
            v.push(at(1.0, 1.0));
            line(v)
        }
        // A large convex arc.
        CornerShape::Rounded => {
            let mut v = vec![at(0.0, 0.0)];
            v.extend(quarter(0.08, 0.92, 0.92, -FRAC_PI_2, 0.0));
            v.push(at(1.0, 1.0));
            line(v)
        }
        // Steps into the corner with a small square loop between them.
        CornerShape::Fancy => {
            line(vec![at(0.0, 0.0), at(0.38, 0.0), at(0.38, 0.2), at(0.52, 0.2)]);
            p.rect_stroke(Rect::from_min_max(at(0.52, 0.06), at(0.76, 0.3)), 0.0, stroke, StrokeKind::Middle);
            line(vec![at(0.76, 0.3), at(0.76, 0.48), at(1.0, 0.48), at(1.0, 1.0)]);
        }
    }
}

pub(super) fn appearance_section(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
    framework::appearance_section(app, ui, i);
}

/// Properties › Object Style: the style of the selected objects, with a button to its panel.
pub(super) fn object_style_section(app: &mut DesignApp, ui: &mut Ui) {
    framework::object_style_section(app, ui);
}

/// Whether every selected object is a text frame: the Fill and Stroke popups then offer Apply To Frame or Text, for
/// one frame or several, as InDesign's do.
fn all_text_frames(app: &DesignApp, i: &SelInfo) -> bool {
    i.is_text && app.session.active().is_some_and(|st| st.selection.items.iter().all(|id| st.doc.item(*id).is_some_and(|it| it.is_text_frame())))
}

/// The Color Picker for a Fill or Stroke chip (a double-click on it, as in InDesign), with the
/// chip's colour: the objects', or with `text` the selected text's.
pub(super) fn open_color_picker(app: &mut DesignApp, doc: &designcraft_doc::Document, swatch: &str, stroke: bool, text: bool) {
    let mut fields = crate::panels::swatches::picker_fields(doc.resolve_color(swatch, 1.0), stroke);
    fields["text"] = json!(text);
    app.ui.dialog = Some(crate::dialogs::Dialog::new("colorPicker", fields));
}

/// The key under which a Fill (`stroke` false) or Stroke popup remembers that it colours a text frame's text.
fn apply_to_text_key(stroke: bool) -> egui::Id {
    egui::Id::unique(("swatch_apply_to_text", stroke))
}

/// What a Fill (or Stroke) popup shows and changes: the swatch and tint of the frames (`cur` is theirs), or with
/// `to_text` those of their text.
fn swatch_target(app: &mut DesignApp, cur: &str, stroke: bool, to_text: bool) -> (String, f64) {
    let (key, tint_key) = if stroke { ("stroke", "strokeTint") } else { ("fill", "fillTint") };
    if to_text {
        let chars = crate::panels::text_attrs(app).map(|a| a["chars"].clone()).unwrap_or_default();
        (chars[key].as_str().unwrap_or("").to_string(), chars[tint_key].as_f64().unwrap_or(1.0))
    } else {
        (cur.to_string(), f64::from(crate::panels::sel_tint(app, stroke)))
    }
}

/// Applies what a Fill (or Stroke) popup picked: the swatch `swatch`, else the tint `tint`, to the text (`to_text`)
/// or to the frames.
fn apply_swatch(app: &mut DesignApp, stroke: bool, to_text: bool, swatch: Option<String>, tint: Option<f64>) {
    let (key, tint_key) = if stroke { ("stroke", "strokeTint") } else { ("fill", "fillTint") };
    let attrs = match (swatch, tint) {
        (Some(name), _) => json!({ key: name }),
        (None, Some(tint)) => json!({ tint_key: tint }),
        (None, None) => return,
    };
    if to_text {
        let _ = app.run("type.char", json!({ "attrs": attrs }));
    } else {
        let mut p = attrs.as_object().cloned().unwrap_or_default();
        // object.fill / object.stroke name the swatch `swatch` and the tint `tint`.
        if let Some(v) = p.remove(key) {
            p.insert("swatch".into(), v);
        }
        if let Some(v) = p.remove(tint_key) {
            p.insert("tint".into(), v);
        }
        let _ = app.run(if stroke { "object.stroke" } else { "object.fill" }, Value::Object(p));
    }
}

/// The Align To button's glyph shows what the objects align to, as InDesign's.
pub(super) fn align_to_icon(to: &str) -> &'static str {
    match to {
        "keyObject" => "align-to-key",
        "margins" => "align-to-margins",
        "page" => "align-to-page",
        "spread" => "align-to-spread",
        _ => "align-to",
    }
}

/// What Align To shows: the key object (a key object switches it to Key Object while several objects are selected),
/// else the panel's target; the key object, if any; and the button's tooltip.
fn align_target(app: &DesignApp) -> (String, Option<designcraft_doc::ItemId>, String) {
    let key = app.session.active().and_then(|st| st.selection.key.filter(|_| st.selection.items.len() > 1));
    let to = if key.is_some() { "keyObject".to_string() } else { app.ui.align_to.clone() };
    let to_label = match to.as_str() {
        "selection" => "Selection",
        "keyObject" => "Key Object",
        "margins" => "Margins",
        "page" => "Page",
        "spread" => "Spread",
        other => other,
    };
    let tip = format!("{}: {}", crate::i18n::tr(&app.ui.language, "Align To"), crate::i18n::tr(&app.ui.language, to_label));
    (to, key, tip)
}

/// Picks the Align To target `id`: choosing another target than Key Object drops the key object.
fn pick_align_to(app: &mut DesignApp, key: Option<designcraft_doc::ItemId>, id: &str) {
    if let Some(k) = key.filter(|_| id != "keyObject") {
        let _ = app.run("selection.key", json!({"id": k.0}));
    }
    app.ui.align_to = id.into();
}

/// The number of selected objects.
fn selected_count(app: &DesignApp) -> usize {
    app.session.active().map_or(0, |st| st.selection.items.len())
}

/// Why the align buttons can't run, if they can't.
fn align_blocker(app: &DesignApp) -> Option<&'static str> {
    (selected_count(app) == 0).then_some("Select one or more objects.")
}

/// Why the distribute buttons can't run, if they can't: they need three objects, or two with Use Spacing on or with
/// margins, the page or the spread to spread them across.
fn distribute_blocker(app: &DesignApp, use_spacing: bool) -> Option<&'static str> {
    let (to, _, _) = align_target(app);
    let two_do = use_spacing || matches!(to.as_str(), "margins" | "page" | "spread");
    let needed = if two_do { 2 } else { 3 };
    let why = if two_do { "Select two or more objects." } else { "Select three or more objects, or use spacing." };
    (selected_count(app) < needed).then_some(why)
}

/// Runs `object.distribute` with `params`, the Align To target and the `spacing` of the row's Use Spacing, if it is on.
fn run_distribute(app: &mut DesignApp, mut params: serde_json::Map<String, Value>, spacing: Option<f64>) {
    let (to, _, _) = align_target(app);
    params.insert("to".into(), json!(to));
    if let Some(spacing) = spacing {
        params.insert("spacing".into(), json!(spacing));
    }
    if let Err(e) = app.run("object.distribute", Value::Object(params)) {
        app.status_error("Distribute", e);
    }
}

pub(super) fn align_row(app: &mut DesignApp, ui: &mut Ui) {
    framework::align_row(app, ui);
}

pub(super) fn wrap_section(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
    framework::wrap_section(app, ui, i);
}

/// The key under which the wrap offsets' link remembers its state. It belongs to the selection: another selection
/// starts linked again when its four offsets are the same.
fn wrap_link_key(app: &DesignApp) -> egui::Id {
    let selected: Vec<u64> = app.session.active().map(|st| st.selection.items.iter().map(|i| i.0).collect()).unwrap_or_default();
    egui::Id::unique(("prop_wrap_linked", selected))
}

/// The offsets an edit of the offset at `k` sets: linked, all four; else that side alone, each object keeping its
/// other offsets. Offsets are `[top, left, bottom, right]`.
fn wrap_offsets_set(linked: bool, k: usize, v: f64) -> [Option<f64>; 4] {
    if linked {
        [Some(v); 4]
    } else {
        let mut o = [None; 4];
        o[k] = Some(v);
        o
    }
}

/// Converts the selection to the shape `to`; a shape that cannot be converted says why in the status bar.
fn convert_shape(app: &mut DesignApp, to: &str) {
    if let Err(e) = app.run("object.convertShape", json!({"to": to})) {
        app.status_error("Convert Shape", e);
    }
}

pub(super) fn quick_actions_object(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
    framework::quick_actions_object(app, ui, i);
}

/// The second quick action of an object selection: Group for several objects, else Lock; label and command.
fn group_or_lock(i: &SelInfo) -> (&'static str, &'static str) {
    if i.count > 1 { ("Group", "object.group") } else { ("Lock", "object.lock") }
}

/// The object sections on the craft UI framework: every control a framework component.
pub(super) mod framework {
    use super::{
        ALIGN_EDGES, ALIGN_TO, ANGLE_ROWS, ARRANGE, CONVERT_SHAPES, CornerShape, DISTRIBUTE_EDGES, DISTRIBUTE_SPACING, DesignApp, FIELD_H, Rect,
        STROKE_TYPES, STROKE_WEIGHTS, SelInfo, Stroke, StrokeKind, Tokens, Ui, Value, WRAP_MODES, WRAP_OFFSETS, align_blocker, align_target,
        align_to_icon, all_text_frames, anchor_size, apply_swatch, apply_to_text_key, block, convert_shape, corner_shape_params, corner_size_params,
        distribute_blocker, frame_fitting_section_shown, full_width, group_or_lock, json, open_color_picker, paint_corner_shape, paint_stroke_type,
        pick_align_to, reference_position, rotate_flip, run_distribute, selected_count, set_temp_bool, show_panel, stroke_type_params, sub,
        swatch_target, temp_bool, transform_anchors, units, vec2, widgets, wrap_link_key, wrap_offsets_set,
    };
    use crate::framework_transform::{
        Artwork, Length, check, guide_edit_target, icon, icon_button, length_field, length_field_for_target, object_edit_target, swatch_icon,
    };
    use craft_behavior::{Anchor9, Mixed, Selection};
    use craft_theme::variant::Tone;
    use craft_ui_widgets::buttons::{Button, ButtonOutput, IconButton, Link};
    use craft_ui_widgets::choice::{Checkbox, Segmented};
    use craft_ui_widgets::contract::{
        Bind, Entry, PopupKind, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, TooltipSpec, Trigger,
    };
    use craft_ui_widgets::display::{Divider, Icon, Text};
    use craft_ui_widgets::layout_components::Row;
    use craft_ui_widgets::list::{List, ListRow};
    use craft_ui_widgets::menu::{Menu, MenuItem};
    use craft_ui_widgets::pickers::{ReferencePoint, Select};
    use craft_ui_widgets::popover::Popover;
    use craft_ui_widgets::primitives::{ContentPainterCx, Glyph, IconSpec};
    use craft_ui_widgets::runtime::env::{LengthUnits, UnitKind};
    use craft_ui_widgets::style::{GlyphRole, UiTokens};
    use craft_ui_widgets::text::{NumberField, NumberPick, StepArrows, link_toggle};

    /// A Fill or Stroke chip as the panel has always drawn it: the swatch's colour or gradient, a stroke as a ring
    /// around a dark centre, inside the field edge.
    #[derive(craft_ui::contract::MemoProps)]
    struct Chip {
        color: Option<egui::Color32>,
        gradient: Option<(egui::Color32, egui::Color32)>,
        stroke: bool,
        /// The "T" that marks a chip of the text's own colours.
        text: bool,
    }

    impl Glyph for Chip {
        fn paint(&self, painter: &egui::Painter, _tokens: &UiTokens, rect: Rect, _color: egui::Color32, _mirrored: bool) {
            if self.stroke {
                widgets::paint_stroke_chip(painter, rect, self.color, egui::Color32::from_gray(20));
            } else {
                widgets::paint_chip(painter, rect, self.color, self.gradient);
            }
            painter.rect_stroke(rect, 0.0, Stroke::new(1.0, Tokens::get(painter.ctx()).field_border), StrokeKind::Inside);
            if self.text && !self.stroke {
                let light = self.color.is_some_and(|c| u32::from(c.r()) + u32::from(c.g()) + u32::from(c.b()) > 380);
                let ink = if light { egui::Color32::BLACK } else { egui::Color32::WHITE };
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, "T", crate::theme::semibold(12.0), ink);
            }
        }
    }

    /// What a Fill or Stroke chip colours: the selected frames (Apply To offered when they are all text frames), or
    /// the selected text.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(in crate::panels::properties) enum SwatchFor {
        /// The selected objects; `text_frames` when every one is a text frame.
        Frames { text_frames: bool },
        /// The selected text.
        Text,
    }

    /// The id of the control `key` of the section the panel's `ui` shows.
    fn control_id(ui: &Ui, key: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
        ui.scope_id().with(("properties-object", key))
    }

    /// A link to another panel at `at`: whether it was clicked this pass.
    fn link(ui: &mut Ui, at: Rect, id: egui::Id, label: &str) -> bool {
        Link::new(label.to_owned()).id(id).show_at(ui, at).clicked()
    }

    /// The `•••` button at the end of its own row under the section `section`, `shown` while the section's extras are:
    /// whether it was clicked this pass.
    fn more_options(app: &DesignApp, ui: &mut Ui, section: &'static str, shown: bool) -> bool {
        let id = control_id(ui, ("more-options", section));
        crate::framework_transform::more_options(ui, &app.ui.language, id, shown)
    }

    /// The reference-point picker at `at` with the id `id` over the point `current` (0..8, row-major), named in
    /// `language`: the point picked this pass. Properties › Transform and the Control bar share it.
    pub(crate) fn reference_point(ui: &mut Ui, at: Rect, id: egui::Id, language: &str, current: u8) -> Option<u8> {
        let held = Anchor9::ALL.get(usize::from(current)).copied();
        let out = ReferencePoint::new(crate::i18n::tr(language, "Reference Point").to_owned(), Bind::given(held)).id(id).show_at(ui, at);
        let picked = out.events.committed().copied().flatten()?;
        Anchor9::ALL.iter().position(|point| *point == picked).and_then(|at| u8::try_from(at).ok())
    }

    /// The Object Style row: a dropdown of the document's object styles (`+` after the current one when the
    /// selection overrides it, blank when the objects have different styles) and a button to the Object Styles panel.
    pub(super) fn object_style_section(app: &mut DesignApp, ui: &mut Ui) {
        let lang = app.ui.language.clone();
        let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
        let (names, held, locked) = {
            let Some(st) = app.session.active() else { return };
            let selected = || st.selection.items.iter().filter_map(|id| st.doc.item(*id));
            // A locked object keeps its look, as its Transform fields do.
            let locked = selected().any(|it| it.locked);
            let mut current = selected().map(|it| it.object_style.clone());
            let held = match current.next() {
                Some(f) if current.all(|n| n == f) => Mixed::Same(f),
                _ => Mixed::Mixed,
            };
            (st.doc.styles.object.iter().map(|o| o.name.clone()).collect::<Vec<_>>(), held, locked)
        };
        let overridden = crate::panels::styles::selection_overrides_styles(app);
        let entries: Vec<Entry<String>> = names
            .iter()
            .map(|n| {
                let shown = crate::i18n::style_name(&lang, n).to_owned();
                let entry = Entry::new(n.clone(), shown.clone());
                if overridden && matches!(&held, Mixed::Same(h) if h == n) { entry.closed_label(format!("{shown}+")) } else { entry }
            })
            .collect();
        let held = match held {
            Mixed::Same(h) if names.contains(&h) => Mixed::Same(h),
            _ => Mixed::Mixed,
        };
        let b = block(ui, FIELD_H);
        let fw = full_width(ui);
        let id = control_id(ui, "object-style");
        let pick = Select::new(tr("Object Style"), Bind::given(held), &entries)
            .id(id)
            .enabled(!locked)
            .show_at(ui, sub(b, 0.0, 0.0, fw - 27.0, FIELD_H))
            .events
            .committed()
            .cloned();
        if let Some(n) = pick {
            let _ = app.run("style.object.apply", json!({"name": n}));
        }
        let id = control_id(ui, "object-styles-panel");
        if icon_button(ui, sub(b, fw - 23.0, 0.0, 23.0, 21.0), id, "style-load", &tr("Object Styles panel"), false) {
            show_panel(app, "objectStyles");
        }
    }

    pub(super) fn transform_section(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
        let lang = app.ui.language.clone();
        let rp = app.ui.ref_point;
        let b = block(ui, 2.0 * FIELD_H + 4.0);
        let id = control_id(ui, "reference-point");
        if let Some(p) = reference_point(ui, sub(b, 5.0, 10.0, 26.0, 26.0), id, &lang, rp) {
            app.ui.ref_point = p;
        }
        let constrain = temp_bool(ui, "constrain_wh", false);
        let mut set = crate::framework_transform::rows(app, ui, b, i, rp, constrain);
        let tip = crate::i18n::tr(&lang, "Constrain proportions for width and height").to_owned();
        let toggled = link_toggle(tip.clone(), Bind::given(constrain))
            .id(control_id(ui, "constrain"))
            .tooltip(tip)
            .show_at(ui, sub(b, 200.0, 12.0, 22.0, FIELD_H))
            .events
            .committed()
            .copied();
        if let Some(on) = toggled {
            set_temp_bool(ui, "constrain_wh", on);
        }
        if !set.is_empty() {
            set.insert("ref".into(), json!(rp));
            let _ = app.run("transform.set", Value::Object(set));
        }
        let shown = app.ui.properties_more.transform;
        if shown {
            transform_angles(app, ui, rp);
        }
        if more_options(app, ui, "transform", shown) {
            app.ui.properties_more.transform = !shown;
        }
    }

    /// The X/Y/W/H captions and fields of an anchor or guide block row: the caption `caption` at `x`, its field after
    /// it.
    fn caption(ui: &mut Ui, b: Rect, x: f32, y: f32, width: f32, text: &'static str) {
        Text::new(text).show_at(ui, sub(b, x, y, width, FIELD_H));
    }

    pub(super) fn anchor_transform_section(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
        let lang = app.ui.language.clone();
        let u = units(app);
        let rp = app.ui.ref_point;
        let b = block(ui, 2.0 * FIELD_H + 4.0);
        let (x, y) = reference_position(i.page_rect, rp);
        let id = control_id(ui, "reference-point");
        if let Some(p) = reference_point(ui, sub(b, 5.0, 10.0, 26.0, 26.0), id, &lang, rp) {
            app.ui.ref_point = p;
        }
        let mut set = serde_json::Map::new();
        let (single, w, h) = anchor_size(app, i);
        let target = object_edit_target(app);
        for (row, (lx, vx, kx, lw, vw, kw)) in [("X:", x, "x", "W:", w, "width"), ("Y:", y, "y", "H:", h, "height")].into_iter().enumerate() {
            let yy = row as f32 * 25.0;
            for (caption_x, caption_w, field_x, text, value, key, enabled) in
                [(40.0, 18.0, 59.0, lx, vx, kx, true), (120.0, 19.0, 140.0, lw, vw, kw, !single)]
            {
                caption(ui, b, caption_x, yy, caption_w, text);
                let label = crate::i18n::tr(&lang, text.trim_end_matches(':')).to_owned();
                let id = control_id(ui, ("anchor", key));
                let length = Length { value: Some(value), unit: u, range: None };
                if let (Some(v), _) = length_field_for_target(ui, sub(b, field_x, yy, 54.0, FIELD_H), id, &label, length, enabled, target) {
                    set.insert(key.into(), json!(v));
                }
            }
        }
        if !set.is_empty() {
            let _ = transform_anchors(app, &Value::Object(set));
        }
        if more_options(app, ui, "anchors", false) {
            show_panel(app, "info");
        }
    }

    pub(super) fn guide_section(app: &mut DesignApp, ui: &mut Ui) {
        let lang = app.ui.language.clone();
        let guide = crate::panels::guide_field(app);
        let target = guide.and_then(|g| guide_edit_target(app, g));
        let b = block(ui, 2.0 * FIELD_H + 4.0);
        for (row, (text, key)) in [("X:", "gx"), ("Y:", "gy")].into_iter().enumerate() {
            let yy = row as f32 * 25.0;
            let on = guide.filter(|g| g.row() == row);
            caption(ui, b, 40.0, yy, 18.0, text);
            let label = crate::i18n::tr(&lang, text.trim_end_matches(':')).to_owned();
            let length = Length { value: on.map(|g| g.value), unit: on.map_or_else(|| units(app), |g| g.unit), range: None };
            let id = control_id(ui, ("guide", key));
            let (typed, _) = length_field_for_target(ui, sub(b, 59.0, yy, 135.0, FIELD_H), id, &label, length, on.is_some(), target);
            if let (Some(v), Some(g)) = (typed, on) {
                let _ = app.run("guide.move", g.move_to(v));
            }
        }
    }

    /// Transform's angles and scales, then the quarter turns and flips.
    fn transform_angles(app: &mut DesignApp, ui: &mut Ui, rp: u8) {
        let lang = app.ui.language.clone();
        let tv = app.session.execute("transform.info", &json!({})).ok();
        let target = object_edit_target(app);
        let tv_get = |k: &str| tv.as_ref().and_then(|v| v[k].as_f64());
        ui.add_space(4.0);
        let b = block(ui, 2.0 * FIELD_H + 4.0);
        let mut set = serde_json::Map::new();
        for (row, cells) in ANGLE_ROWS.into_iter().enumerate() {
            let yy = row as f32 * 25.0;
            for (col, (artwork, tip, key, suffix, _)) in cells.into_iter().enumerate() {
                let x = if col == 0 { 40.0 } else { 120.0 };
                let tip = crate::i18n::tr(&lang, tip);
                icon(ui, sub(b, x, yy + 2.0, 17.0, 17.0), artwork, Some(tip), true);
                let kind = if suffix == "%" { UnitKind::Percent } else { UnitKind::Degrees };
                let mut field = NumberField::new(tip.to_owned(), Bind::given(tv_get(key)))
                    .id(control_id(ui, ("angle", key)))
                    .unit_kind(kind)
                    .step_arrows(StepArrows::Leading);
                if let Some(target) = target {
                    field = field.edit_target(target);
                }
                let out = field.show_at(ui, sub(b, x + 19.0, yy, 54.0, FIELD_H));
                if let Some(v) = out.edit.events.committed().copied().flatten().filter(|v| v.is_finite()) {
                    set.insert(key.into(), json!(v));
                }
            }
        }
        if !set.is_empty() {
            set.insert("ref".into(), json!(rp));
            let _ = app.run("transform.set", Value::Object(set));
        }
        ui.add_space(2.0);
        let b = block(ui, 21.0);
        for (k, (artwork, tip, cmd, params)) in rotate_flip().into_iter().enumerate() {
            let (at, id) = (sub(b, 36.0 + k as f32 * 33.0, 0.0, 23.0, 21.0), control_id(ui, ("rotate-flip", k)));
            if icon_button(ui, at, id, artwork, crate::i18n::tr(&lang, tip), false) {
                let _ = app.run(cmd, params);
            }
        }
    }

    pub(super) fn appearance_section(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
        let Some(doc) = app.session.active().map(|d| d.doc.clone()) else { return };
        let lang = app.ui.language.clone();
        let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
        let text_frames = all_text_frames(app, i);
        // Fill.
        let b = block(ui, FIELD_H);
        swatch_chip(app, ui, sub(b, 4.0, 2.0, 17.0, 17.0), &doc, &i.fill, false, SwatchFor::Frames { text_frames });
        Text::new(tr("Fill")).show_at(ui, sub(b, 34.0, 0.0, 56.0, FIELD_H));
        ui.add_space(4.0);
        // Stroke.
        let b = block(ui, FIELD_H);
        swatch_chip(app, ui, sub(b, 4.0, 2.0, 17.0, 17.0), &doc, &i.stroke, true, SwatchFor::Frames { text_frames });
        let id = control_id(ui, "stroke-link");
        if link(ui, sub(b, 34.0, 0.0, 56.0, FIELD_H), id, &tr("Stroke")) {
            show_panel(app, "stroke");
        }
        let presets: Vec<Entry<NumberPick>> =
            STROKE_WEIGHTS.iter().map(|&w| Entry::new(NumberPick::Number(w), widgets::NumKind::Points { decimals: 3 }.format(w))).collect();
        let weight =
            NumberField::length(tr("Stroke Weight"), Bind::given(Some(i.stroke_weight)), LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0))
                .id(control_id(ui, "stroke-weight"))
                .range(0.0..=800.0)
                .step_arrows(StepArrows::Leading)
                .presets(&presets)
                .show_at(ui, sub(b, 96.0, 0.0, 69.0, FIELD_H));
        let picked = match weight.preset {
            Some(NumberPick::Number(w)) => Some(w),
            _ => None,
        };
        if let Some(v) = weight.edit.events.committed().copied().flatten().or(picked).filter(|v| v.is_finite()) {
            let _ = app.run("object.stroke", json!({"weight": v}));
        }
        let id = control_id(ui, "stroke-type");
        stroke_type_select(app, ui, sub(b, 171.0, 0.0, 54.0, FIELD_H), id, &i.stroke_kind);
        ui.add_space(4.0);
        // Corner: lines and text frames have none.
        if has_corners(app) {
            let b = block(ui, FIELD_H);
            Icon::new(IconSpec::glyph(&Artwork("corner"))).tone(Tone::Accent).show_at(ui, sub(b, 3.0, 1.0, 19.0, 19.0));
            let id = control_id(ui, "corner-link");
            if link(ui, sub(b, 34.0, 0.0, 56.0, FIELD_H), id, &tr("Corner")) {
                // Corner Options, as Object › Corner Options… opens it.
                crate::menus::activate(app, "object.cornerOptions", &Value::Null);
            }
            let (shape, size) = i.corner;
            let corner = NumberField::length(tr("Corner Size"), Bind::given(Some(size)), LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0))
                .id(control_id(ui, "corner-size"))
                .range(0.0..=1000.0)
                .step_arrows(StepArrows::Leading)
                .show_at(ui, sub(b, 96.0, 0.0, 69.0, FIELD_H));
            if let Some(v) = corner.edit.events.committed().copied().flatten().filter(|v| v.is_finite()) {
                let _ = app.run("object.cornerOptions", corner_size_params(shape, v));
            }
            let id = control_id(ui, "corner-shape");
            corner_shape_select(app, ui, sub(b, 171.0, 0.0, 54.0, FIELD_H), id, shape, size);
            ui.add_space(4.0);
        }
        // Opacity.
        let b = block(ui, FIELD_H);
        icon(ui, sub(b, 3.0, 1.0, 19.0, 19.0), "opacity", None, true);
        let id = control_id(ui, "opacity-link");
        if link(ui, sub(b, 34.0, 0.0, 56.0, FIELD_H), id, &tr("Opacity")) {
            show_panel(app, "effects");
        }
        if let Some(v) = crate::framework_opacity::row(app, ui, b, &tr("Opacity"), i.opacity) {
            let _ = app.run("object.opacity", json!({"opacity": v}));
        }
        ui.add_space(6.0);
        // Frame fitting and effects. The Frame Fitting section has the fitting buttons where it shows; elsewhere the
        // icon opens Frame Fitting Options.
        let b = block(ui, FIELD_H);
        let mut x = 0.0;
        if !frame_fitting_section_shown(i) && i.kind != "<line>" {
            let id = control_id(ui, "frame-fitting");
            if icon_button(ui, sub(b, x, 0.0, 23.0, 21.0), id, "frame-dashed", &tr("Frame Fitting"), false) {
                crate::menus::activate(app, "app.fittingOptions", &Value::Null);
            }
            x += 33.0;
        }
        let id = control_id(ui, "effects");
        if icon_button(ui, sub(b, x, 0.0, 23.0, 21.0), id, "fx", &tr("Effects: Drop Shadow"), i.shadow) {
            let _ = app.run("object.dropShadow", json!({"on": !i.shadow}));
        }
    }

    /// Whether a selected object has corners: a line or a text frame has none.
    fn has_corners(app: &DesignApp) -> bool {
        let Some(st) = app.session.active() else { return false };
        st.selection.items.iter().filter_map(|id| st.doc.item(*id)).any(|it| !it.is_text_frame() && it.default_label() != "<line>")
    }

    /// The stroke type picker at `at` with the id `id`: the face is the current type's line, the list each type's line
    /// and name. A pick runs `object.stroke`. Properties › Appearance and the Control bar share it.
    pub(crate) fn stroke_type_select(app: &mut DesignApp, ui: &mut Ui, at: Rect, id: egui::Id, current: &str) {
        let lang = app.ui.language.clone();
        let entries: Vec<Entry<&'static str>> =
            STROKE_TYPES.iter().map(|&(label, kind)| Entry::new(kind, crate::i18n::tr(&lang, label).to_owned())).collect();
        let held = STROKE_TYPES.iter().find(|(_, kind)| *kind == current).map_or(Mixed::Mixed, |&(_, kind)| Mixed::Same(kind));
        let picked = Select::new(crate::i18n::tr(&lang, "Stroke Type").to_owned(), Bind::given(held), &entries)
            .id(id)
            .picture(|kind: &&'static str, cx: &ContentPainterCx<'_>, rect: Rect| {
                paint_stroke_type(&cx.painter, sample_tile(&cx.painter, rect), kind, SAMPLE_INK)
            })
            .picture_only()
            .show_at(ui, at);
        // The face's own picture is a square thumbnail; the current type reads at a glance only as a line across the
        // face, as the app has always shown it.
        if let Some(&(_, kind)) = STROKE_TYPES.iter().find(|(_, kind)| *kind == current) {
            let tile = face_sample(ui, picked.response.rect);
            paint_stroke_type(ui.painter(), tile, kind, SAMPLE_INK);
        }
        let picked = picked.events.committed().copied();
        if let Some(kind) = picked {
            let _ = app.run("object.stroke", stroke_type_params(kind));
        }
    }

    /// The ink a stroke type or corner shape sample draws in, on its white tile.
    const SAMPLE_INK: egui::Color32 = egui::Color32::BLACK;

    /// The white sample tile across a stroke type or corner shape select's face at `face`, its chevron left clear: the
    /// rect inside it the sample draws in.
    fn face_sample(ui: &Ui, face: Rect) -> Rect {
        let tile = Rect::from_min_max(face.min + vec2(4.0, 4.0), egui::pos2(face.max.x - 18.0, face.max.y - 4.0));
        ui.painter().rect_filled(tile, 2.0, egui::Color32::WHITE);
        tile.shrink(1.0)
    }

    /// The white tile a stroke type or corner shape sample sits on, as the app's pickers have always shown them, painted
    /// over `rect`: the rect inside it the sample draws in.
    fn sample_tile(painter: &egui::Painter, rect: Rect) -> Rect {
        let tile = rect.shrink2(vec2(1.0, (rect.height() - 14.0).max(0.0) / 2.0));
        painter.rect_filled(tile, 2.0, egui::Color32::WHITE);
        tile.shrink(2.0)
    }

    /// The corner shape picker at `at` with the id `id`: the face is the current shape's glyph, the list each shape's
    /// glyph and name. A pick runs `object.cornerOptions` with the corner `size`. Properties › Appearance and the
    /// Control bar share it.
    pub(crate) fn corner_shape_select(app: &mut DesignApp, ui: &mut Ui, at: Rect, id: egui::Id, shape: CornerShape, size: f64) {
        let lang = app.ui.language.clone();
        let entries: Vec<Entry<CornerShape>> =
            CornerShape::ALL.into_iter().map(|s| Entry::new(s, crate::i18n::tr(&lang, s.label()).to_owned())).collect();
        let picked = Select::new(crate::i18n::tr(&lang, "Corner Shape").to_owned(), Bind::given(shape), &entries)
            .id(id)
            .picture(|shape: &CornerShape, cx: &ContentPainterCx<'_>, rect: Rect| {
                paint_corner_shape(&cx.painter, sample_tile(&cx.painter, rect), *shape, SAMPLE_INK)
            })
            .picture_only()
            .show_at(ui, at);
        // The current shape across the face, as the stroke type's line is.
        let tile = face_sample(ui, picked.response.rect);
        paint_corner_shape(ui.painter(), tile, shape, SAMPLE_INK);
        let picked = picked.events.committed().copied();
        if let Some(s) = picked {
            let _ = app.run("object.cornerOptions", corner_shape_params(s, size));
        }
    }

    /// A Fill (`stroke` false) or Stroke chip at `at` of `target`: a click opens and closes its swatch popover, a double
    /// click opens the Color Picker, as InDesign's do.
    pub(in crate::panels::properties) fn swatch_chip(
        app: &mut DesignApp,
        ui: &mut Ui,
        at: Rect,
        doc: &designcraft_doc::Document,
        swatch: &str,
        stroke: bool,
        target: SwatchFor,
    ) {
        let text = target == SwatchFor::Text;
        let (color, gradient) = widgets::swatch_colors(doc, swatch, 1.0);
        let chip = Chip { color, gradient: if stroke { None } else { gradient }, stroke, text };
        let name = crate::i18n::tr(&app.ui.language, if stroke { "Stroke" } else { "Fill" }).to_owned();
        let label = match (text, stroke) {
            (false, false) => "Fill swatch",
            (false, true) => "Stroke swatch",
            (true, false) => "Text fill swatch",
            (true, true) => "Text stroke swatch",
        };
        let id = control_id(ui, ("swatch", stroke, text));
        let out =
            IconButton::new(IconSpec::glyph(&chip)).id(id).label(label).tooltip(format!("{name}: {swatch}")).popup(PopupKind::Dialog).show_at(ui, at);
        // The popover's open state is the chip's: a pick closes it, as a swatch menu does.
        let open_id = id.with("open");
        let mut open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
        if out.clicks >= 2 {
            open = false;
            open_color_picker(app, doc, swatch, stroke, text);
        } else if out.clicked() {
            open = !open;
        }
        if open {
            open = swatch_popover(app, ui, &out, doc, swatch, stroke, target);
        }
        ui.data_mut(|d| d.insert_temp(open_id, open));
    }

    /// The document's swatches, by position, as the swatch popover's list shows them.
    struct SwatchNames<'a>(&'a [String]);

    impl craft_behavior::DisplayOrder<usize> for SwatchNames<'_> {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn index_of(&self, key: &usize) -> Option<usize> {
            (*key < self.0.len()).then_some(*key)
        }
        fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
            self.0.get(at).map(|name| std::borrow::Cow::Borrowed(name.as_str()))
        }
    }

    impl craft_behavior::ItemSource<usize> for SwatchNames<'_> {}

    /// The Fill (or Stroke) popover hung from `opener`, as InDesign's: Apply To (a text frame's frame or its text), the
    /// tint, then the swatches. `cur` is the frames' swatch. Whether it is still open after this pass.
    fn swatch_popover(
        app: &mut DesignApp,
        ui: &mut Ui,
        opener: &ButtonOutput,
        doc: &designcraft_doc::Document,
        cur: &str,
        stroke: bool,
        target: SwatchFor,
    ) -> bool {
        let lang = app.ui.language.clone();
        let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
        let to_text_id = apply_to_text_key(stroke);
        // Text frames offer Apply To Frame or Text; selected text is always coloured as text.
        let text_frame = target == (SwatchFor::Frames { text_frames: true });
        let to_text = target == SwatchFor::Text || text_frame && ui.data(|d| d.get_temp::<bool>(to_text_id)).unwrap_or(false);
        let (cur, tint) = swatch_target(app, cur, stroke, to_text);
        let names: Vec<String> = doc.swatches.iter().map(|sw| sw.name.clone()).collect();
        let current = names.iter().position(|name| *name == cur);
        let id = control_id(ui, ("swatch-popover", stroke, target == SwatchFor::Text));
        let mut open = true;
        let shown =
            Popover::new(tr(if stroke { "Stroke" } else { "Fill" }), Bind::bound(&mut open)).id(id).opened_by(&opener.response).show(ui, |ui, _| {
                // As wide as the native swatch menu was, so a swatch row is the full width, chip and name.
                ui.set_min_width(200.0);
                let (mut switch, mut new_tint, mut picked) = (None, None, None);
                if text_frame {
                    Row::new().id(id.with("apply-to")).show(ui, |ui, _| {
                        Text::new(tr("Apply To:")).show(ui);
                        let entries = [Entry::new(false, tr("Frame")), Entry::new(true, tr("Text"))];
                        let out = Segmented::new(tr("Apply To:"), Bind::given(to_text), &entries).id(id.with("apply-to-choice")).show(ui);
                        if let Some(&text) = out.events.committed() {
                            switch = Some(text);
                        }
                    });
                }
                Row::new().id(id.with("tint")).show(ui, |ui, _| {
                    Text::new(tr("Tint:")).show(ui);
                    let out = NumberField::new(tr("Tint:"), Bind::given(Some((tint * 100.0).round())))
                        .id(id.with("tint-field"))
                        .unit_kind(UnitKind::Percent)
                        .range(0.0..=100.0)
                        .step(1.0)
                        // Whole percents, as "100%": not the one-decimal percent look.
                        .fixed_decimals(0)
                        .commit_decimals(0)
                        .show(ui);
                    if let Some(v) = out.edit.events.committed().copied().flatten().filter(|v| v.is_finite()) {
                        new_tint = Some(v / 100.0);
                    }
                });
                Divider::horizontal().show(ui);
                let source = SwatchNames(&names);
                let mut selection = current.map_or_else(|| Selection::new(Vec::new(), None, None), Selection::single);
                List::<usize>::new(tr("Swatches"))
                    .id(id.with("swatches"))
                    .select(SelectMode::Single)
                    .max_rows(14)
                    .selection(Bind::bound(&mut selection))
                    .show_items(ui, &source, &mut |key, _| ListRow::new(names[*key].clone()).icon(swatch_icon(doc, &names[*key])));
                let now = selection.items.first().copied();
                if now != current {
                    picked = now.and_then(|at| names.get(at).cloned());
                }
                (switch, new_tint, picked)
            });
        // The body's last run is the pass's real one: what it picked is what to apply.
        let (switch, new_tint, picked) = shown.inner.unwrap_or((None, None, None));
        if let Some(text) = switch.filter(|text| *text != to_text) {
            ui.data_mut(|d| d.insert_temp(to_text_id, text));
        }
        if picked.is_some() {
            // A swatch picked closes the popover, as a pick from the native list closes its menu.
            open = false;
        }
        apply_swatch(app, stroke, to_text, picked, new_tint);
        open
    }

    /// How a row of align or distribute buttons is laid out: the first button's left edge, the distance from one
    /// button to the next, the buttons' height, and whether they show their artwork at the tool glyph size.
    #[derive(Clone, Copy)]
    pub(in crate::panels::properties) struct Strip {
        pub(in crate::panels::properties) x0: f32,
        pub(in crate::panels::properties) pitch: f32,
        pub(in crate::panels::properties) h: f32,
        pub(in crate::panels::properties) tool: bool,
    }

    impl Strip {
        /// The rect of the button at `k` in the row `b`.
        fn at(self, b: Rect, k: usize) -> Rect {
            sub(b, self.x0 + k as f32 * self.pitch, 0.0, 23.0, self.h)
        }
    }

    /// An icon button named `label`; while `blocked` says why it can't run, it is disabled and its tooltip says why.
    /// Whether it was clicked this pass.
    fn strip_button(ui: &mut Ui, strip: Strip, at: Rect, id: egui::Id, artwork: &'static str, label: &str, blocked: Option<&str>) -> bool {
        let glyph = Artwork(artwork);
        let mut button = IconButton::new(IconSpec::glyph(&glyph)).id(id).label(label.to_owned());
        button = match blocked {
            None => button.tooltip(label.to_owned()),
            Some(why) => button.enabled(false).tooltip(TooltipSpec::new(label.to_owned()).disabled_text(why.to_owned())),
        };
        if strip.tool {
            button = button.glyphs(GlyphRole::Tool);
        }
        button.show_at(ui, at).clicked()
    }

    /// The Align To button at `at`, named and tipped with its target, and the menu it opens; `id` and `menu_id` are
    /// the caller's ids for them.
    pub(in crate::panels::properties) fn align_to_button(app: &mut DesignApp, ui: &mut Ui, at: Rect, id: egui::Id, menu_id: egui::Id) {
        let lang = app.ui.language.clone();
        let (to, key, tip) = align_target(app);
        let opener = IconButton::new(IconSpec::glyph(&Artwork(align_to_icon(&to))))
            .id(id)
            .label(tip.clone())
            .tooltip(tip)
            .popup(PopupKind::Menu)
            .show_at(ui, at);
        let picked = Menu::new(crate::i18n::tr(&lang, "Align To").to_owned())
            .id(menu_id)
            .opened_by(&opener, Trigger::Click)
            .show(ui, |ui, _| {
                let mut picked = None;
                for (label, id) in ALIGN_TO {
                    if MenuItem::new(crate::i18n::tr(&lang, label).to_owned()).id_salt(id).radio_mark(to == id).show(ui).ran {
                        picked = Some(id);
                    }
                }
                picked
            })
            .inner
            .flatten();
        if let Some(id) = picked {
            pick_align_to(app, key, id);
        }
    }

    /// The six align buttons in the row `b`, each aligning the selection to the Align To target; `id` is the
    /// caller's id for the row.
    pub(in crate::panels::properties) fn align_buttons(app: &mut DesignApp, ui: &mut Ui, b: Rect, strip: Strip, id: egui::Id) {
        let lang = app.ui.language.clone();
        let blocked = align_blocker(app).map(|why| crate::i18n::tr(&lang, why).to_owned());
        for (k, (edge, artwork, tip)) in ALIGN_EDGES.into_iter().enumerate() {
            if strip_button(ui, strip, strip.at(b, k), id.with(edge), artwork, crate::i18n::tr(&lang, tip), blocked.as_deref()) {
                let (to, key, _) = align_target(app);
                // A stored Key Object with no key object among the selection aligns to the selection.
                let to = if to == "keyObject" && key.is_none() { "selection".to_string() } else { to };
                // One object aligned to the selection would stay put: the command's default, the page, applies.
                let params = if to == "selection" && selected_count(app) == 1 { json!({"edge": edge}) } else { json!({"edge": edge, "to": to}) };
                let _ = app.run("object.align", params);
            }
        }
    }

    /// The six Distribute Objects buttons in the row `b`; `id` is the caller's id for the row.
    pub(in crate::panels::properties) fn distribute_objects_buttons(app: &mut DesignApp, ui: &mut Ui, b: Rect, strip: Strip, id: egui::Id) {
        let lang = app.ui.language.clone();
        let blocked = distribute_blocker(app, app.ui.use_object_spacing).map(|why| crate::i18n::tr(&lang, why).to_owned());
        for (k, (edge, artwork, tip)) in DISTRIBUTE_EDGES.into_iter().enumerate() {
            if strip_button(ui, strip, strip.at(b, k), id.with(edge), artwork, crate::i18n::tr(&lang, tip), blocked.as_deref()) {
                let mut params = serde_json::Map::new();
                params.insert("edge".into(), json!(edge));
                run_distribute(app, params, app.ui.use_object_spacing.then_some(app.ui.object_spacing));
            }
        }
    }

    /// The two Distribute Spacing buttons in the row `b`; `id` is the caller's id for the row.
    pub(in crate::panels::properties) fn distribute_spacing_buttons(app: &mut DesignApp, ui: &mut Ui, b: Rect, strip: Strip, id: egui::Id) {
        let lang = app.ui.language.clone();
        let blocked = distribute_blocker(app, app.ui.use_spacing).map(|why| crate::i18n::tr(&lang, why).to_owned());
        for (k, (axis, artwork, tip)) in DISTRIBUTE_SPACING.into_iter().enumerate() {
            if strip_button(ui, strip, strip.at(b, k), id.with(axis), artwork, crate::i18n::tr(&lang, tip), blocked.as_deref()) {
                let mut params = serde_json::Map::new();
                params.insert("axis".into(), json!(axis));
                params.insert("by".into(), json!("spacing"));
                run_distribute(app, params, app.ui.use_spacing.then_some(app.ui.spacing));
            }
        }
    }

    /// The Use Spacing check box and, after it, its Spacing field in the document's unit, off while the box is off;
    /// `id` is the caller's id for the row. They edit the Distribute Objects setting when `objects`, else the
    /// Distribute Spacing one; the Align panel and Properties share both.
    pub(in crate::panels::properties) fn use_spacing_row(app: &mut DesignApp, ui: &mut Ui, id: egui::Id, objects: bool) {
        const FIELD_W: f32 = 76.0;
        let lang = app.ui.language.clone();
        let b = block(ui, FIELD_H);
        let field_x = (b.width() - FIELD_W).clamp(0.0, 150.0);
        let (on, value) = if objects { (app.ui.use_object_spacing, app.ui.object_spacing) } else { (app.ui.use_spacing, app.ui.spacing) };
        let box_at = sub(b, 0.0, 0.0, (field_x - 6.0).max(0.0), FIELD_H);
        if let Some(on) = check(ui, Some(box_at), id.with("use"), crate::i18n::tr(&lang, "Use Spacing"), on, true) {
            *(if objects { &mut app.ui.use_object_spacing } else { &mut app.ui.use_spacing }) = on;
        }
        let length = Length { value: Some(value), unit: units(app), range: Some(-8000.0..=8000.0) };
        let field_at = sub(b, field_x, 0.0, FIELD_W, FIELD_H);
        if let (Some(v), _) = length_field(ui, field_at, id.with("spacing"), crate::i18n::tr(&lang, "Spacing"), length, on) {
            *(if objects { &mut app.ui.object_spacing } else { &mut app.ui.spacing }) = v;
        }
    }

    pub(super) fn align_row(app: &mut DesignApp, ui: &mut Ui) {
        let b = block(ui, FIELD_H);
        align_to_button(app, ui, sub(b, 0.0, 0.0, 23.0, FIELD_H), control_id(ui, "align-to"), control_id(ui, "align-to-menu"));
        Divider::vertical().show_at(ui, sub(b, 31.0, 0.0, 1.0, FIELD_H));
        let strip = Strip { x0: 40.0, pitch: 31.0, h: FIELD_H, tool: false };
        align_buttons(app, ui, b, strip, control_id(ui, "align"));
        if selected_count(app) < 2 {
            return;
        }
        ui.add_space(4.0);
        let b = block(ui, FIELD_H);
        distribute_objects_buttons(app, ui, b, strip, control_id(ui, "distribute"));
        ui.add_space(4.0);
        use_spacing_row(app, ui, control_id(ui, "use-object-spacing"), true);
        ui.add_space(4.0);
        let b = block(ui, FIELD_H);
        distribute_spacing_buttons(app, ui, b, strip, control_id(ui, "distribute-spacing"));
        ui.add_space(4.0);
        use_spacing_row(app, ui, control_id(ui, "use-spacing"), false);
    }

    pub(super) fn wrap_section(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
        let lang = app.ui.language.clone();
        let b = block(ui, FIELD_H);
        for (k, (artwork, mode, tip)) in WRAP_MODES.into_iter().enumerate() {
            let (at, id) = (sub(b, k as f32 * 30.0, 0.0, 23.0, FIELD_H), control_id(ui, ("wrap", mode)));
            if icon_button(ui, at, id, artwork, crate::i18n::tr(&lang, tip), i.wrap == mode) {
                let _ = app.run("object.textWrap", json!({"mode": mode}));
            }
        }
        let shown = app.ui.properties_more.text_wrap;
        if shown {
            ui.add_space(4.0);
            let b = block(ui, FIELD_H);
            let invert = Checkbox::new(Bind::given(i.wrap_invert))
                .id(control_id(ui, "wrap-invert"))
                .label(crate::i18n::tr(&lang, "Invert").to_owned())
                .enabled(i.wrap != "none")
                .show_at(ui, b);
            if let Some(&inv) = invert.events.committed().filter(|inv| **inv != i.wrap_invert) {
                // Each object keeps its own mode.
                let _ = app.run("object.textWrap", json!({"mode": null, "invert": inv}));
            }
            wrap_offsets(app, ui, i);
        }
        if more_options(app, ui, "wrap", shown) {
            app.ui.properties_more.text_wrap = !shown;
        }
    }

    /// The wrap offsets, Top and Bottom, the link that makes all four the same, then Left and Right; disabled with no
    /// wrap.
    fn wrap_offsets(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
        let lang = app.ui.language.clone();
        let u = units(app);
        let enabled = i.wrap != "none";
        let offsets = i.wrap_offsets;
        let target = object_edit_target(app);
        ui.add_space(4.0);
        let b = block(ui, 2.0 * FIELD_H + 5.0);
        let link_id = wrap_link_key(app);
        // Linked while the four are the same, until the link is clicked.
        let same = offsets.iter().all(|v| (v - offsets[0]).abs() < 1e-9);
        let linked = ui.data(|d| d.get_temp::<bool>(link_id)).unwrap_or(same);
        let mut set = None;
        for (k, key, artwork, tip, x, y) in WRAP_OFFSETS {
            let tip = crate::i18n::tr(&lang, tip);
            icon(ui, sub(b, x, y + 2.0, 17.0, 17.0), artwork, Some(tip), enabled);
            let length = Length { value: Some(offsets[k]), unit: u, range: Some(-8000.0..=8000.0) };
            let id = control_id(ui, ("wrap-offset", key));
            if let (Some(v), _) = length_field_for_target(ui, sub(b, x + 20.0, y, 76.0, FIELD_H), id, tip, length, enabled, target) {
                set = Some(wrap_offsets_set(linked, k, v));
            }
        }
        let tip = crate::i18n::tr(&lang, "Make all settings the same").to_owned();
        let toggled = link_toggle(tip.clone(), Bind::given(linked))
            .id(control_id(ui, "wrap-link"))
            .tooltip(tip)
            .enabled(enabled)
            .show_at(ui, sub(b, 106.0, (FIELD_H + 5.0) / 2.0, 22.0, FIELD_H))
            .events
            .committed()
            .copied();
        if let Some(on) = toggled {
            ui.data_mut(|d| d.insert_temp(link_id, on));
        }
        if let Some(o) = set {
            // Each object keeps its own mode: only the offsets change.
            let _ = app.run("object.textWrap", json!({"mode": null, "offset": o}));
        }
    }

    /// The quick action button `key` at `at`.
    fn action(ui: &mut Ui, at: Rect, key: &'static str, label: &str) -> ButtonOutput {
        let id = control_id(ui, ("action", key));
        Button::new(label.to_owned()).id(id).show_at(ui, at)
    }

    /// Quick Actions for a placed image: Import File (place another file in the frame), Embed, Edit Original (the
    /// linked file in its default application) and Reveal in Explorer / Finder (the folder it's in). The linked-file
    /// actions are greyed without a link.
    fn image_actions(app: &mut DesignApp, ui: &mut Ui, half: f32) {
        let lang = app.ui.language.clone();
        let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
        let asset = app.session.active().and_then(|st| {
            let g = st.selection.items.first().and_then(|id| st.doc.item(*id)).and_then(|it| it.graphic())?;
            st.doc.assets.get(&g.asset).map(|a| (a.id, a.link.clone()))
        });
        let link = asset.as_ref().and_then(|(_, l)| l.clone()).filter(|l| !l.is_empty());
        // Edit Original and Reveal need the system's opener: a browser won't open file:// URLs, so the web build greys
        // them out.
        let can_open = link.is_some() && app.services.open_path.is_some();
        let reveal = if cfg!(target_os = "macos") {
            "Reveal in Finder"
        } else if cfg!(target_os = "windows") {
            "Reveal in Explorer"
        } else {
            "Show in Folder"
        };
        let h = widgets::BUTTON_H;
        let mut clicked = [false; 4];
        let b = block(ui, h);
        clicked[0] = action(ui, sub(b, 0.0, 0.0, half, h), "import-file", &tr("Import File")).clicked();
        ui.add_enabled_ui(link.is_some(), |ui| {
            clicked[1] = action(ui, sub(b, half + 10.0, 0.0, half, h), "embed", &tr("Embed")).clicked();
        });
        ui.add_space(4.0);
        let b = block(ui, h);
        ui.add_enabled_ui(can_open, |ui| {
            clicked[2] = action(ui, sub(b, 0.0, 0.0, half, h), "edit-original", &tr("Edit Original")).clicked();
            clicked[3] = action(ui, sub(b, half + 10.0, 0.0, half, h), "reveal", &tr(reveal)).clicked();
        });
        if clicked[0] {
            // With the frame selected, the file placed replaces the image (File › Place).
            if let Err(e) = app.pick_and_open("place") {
                app.status(e);
            }
        }
        if clicked[1]
            && let Some((id, _)) = asset
        {
            let _ = app.run("links.embed", json!({"asset": id.0}));
        }
        if let Some(path) = link.filter(|_| clicked[2] || clicked[3]) {
            // A relative link belongs to the document: resolved against its folder, not the app's working directory. A
            // link that can't be followed (another computer, a device) says so.
            let document = app.session.active().and_then(|st| st.path.clone());
            let file = match designcraft_engine::io::document_path(&path, document.as_deref().map(std::path::Path::new)) {
                Ok(file) => file,
                Err(e) => {
                    app.status(e.to_string());
                    return;
                }
            };
            // The link comes from the document, so it isn't trusted: only an existing file goes to the system's opener,
            // and Edit Original only opens what File › Place takes (not a program).
            if let Err(e) = super::super::text::openable(&file, clicked[3]) {
                let msg = crate::i18n::tr(&app.ui.language, e).to_string();
                app.status(msg);
                return;
            }
            // The system's opener: the file in its application, or selected in the file manager.
            if let Some(open) = app.services.open_path.as_mut()
                && let Err(e) = open(&file, clicked[3])
            {
                app.status(e);
            }
        }
    }

    /// The Arrange menu hung from `opener`.
    fn arrange_menu(app: &mut DesignApp, ui: &mut Ui, opener: &ButtonOutput) {
        let lang = app.ui.language.clone();
        let picked = Menu::new(crate::i18n::tr(&lang, "Arrange").to_owned())
            .id(control_id(ui, "arrange-menu"))
            .opened_by(opener, Trigger::Click)
            .show(ui, |ui, _| {
                let mut picked = None;
                for (label, cmd) in ARRANGE {
                    if MenuItem::new(crate::i18n::tr(&lang, label).to_owned()).id_salt(cmd).show(ui).ran {
                        picked = Some(cmd);
                    }
                }
                picked
            })
            .inner
            .flatten();
        if let Some(cmd) = picked {
            let _ = app.run(cmd, json!({}));
        }
    }

    /// The Convert Shape menu hung from `opener`.
    fn convert_shape_menu(app: &mut DesignApp, ui: &mut Ui, opener: &ButtonOutput) {
        let lang = app.ui.language.clone();
        let picked = Menu::new(crate::i18n::tr(&lang, "Convert Shape").to_owned())
            .id(control_id(ui, "convert-shape-menu"))
            .opened_by(opener, Trigger::Click)
            .show(ui, |ui, _| {
                let mut picked = None;
                for (label, to) in CONVERT_SHAPES {
                    if MenuItem::new(crate::i18n::tr(&lang, label).to_owned()).id_salt(to).show(ui).ran {
                        picked = Some(to);
                    }
                }
                picked
            })
            .inner
            .flatten();
        if let Some(to) = picked {
            convert_shape(app, to);
        }
    }

    pub(super) fn quick_actions_object(app: &mut DesignApp, ui: &mut Ui, i: &SelInfo) {
        let lang = app.ui.language.clone();
        let tr = |s: &'static str| crate::i18n::tr(&lang, s).to_owned();
        let full = full_width(ui);
        let half = (full - 10.0) / 2.0;
        let h = widgets::BUTTON_H;
        if i.is_graphic && i.count == 1 {
            image_actions(app, ui, half);
            return;
        }
        if i.is_text {
            let b = block(ui, h);
            let convert = action(ui, sub(b, 0.0, 0.0, half, h), "convert-shape", &tr("Convert Shape"));
            convert_shape_menu(app, ui, &convert);
            let arrange = action(ui, sub(b, half + 10.0, 0.0, half, h), "arrange", &tr("Arrange"));
            arrange_menu(app, ui, &arrange);
            ui.add_space(4.0);
            let b = block(ui, h);
            if action(ui, sub(b, 0.0, 0.0, full, h), "placeholder", &tr("Fill with Placeholder Text")).clicked() {
                let _ = app.run("type.fillWithPlaceholder", json!({}));
            }
            ui.add_space(4.0);
            let b = block(ui, h);
            if action(ui, sub(b, 0.0, 0.0, full, h), "story-editor", &tr("Edit in Story Editor")).clicked() {
                let _ = app.run("app.storyEditor", json!({}));
            }
            return;
        }
        let b = block(ui, h);
        let arrange = action(ui, sub(b, 0.0, 0.0, half, h), "arrange", &tr("Arrange"));
        arrange_menu(app, ui, &arrange);
        let (label, cmd) = group_or_lock(i);
        if action(ui, sub(b, half + 10.0, 0.0, half, h), "group-or-lock", &tr(label)).clicked() {
            let _ = app.run(cmd, json!({}));
        }
        ui.add_space(4.0);
        let b = block(ui, h);
        if i.kind == "<group>" {
            if action(ui, sub(b, 0.0, 0.0, full, h), "ungroup", &tr("Ungroup")).clicked() {
                let _ = app.run("object.ungroup", json!({}));
            }
        } else {
            let convert = action(ui, sub(b, 0.0, 0.0, full, h), "convert-shape", &tr("Convert Shape"));
            convert_shape_menu(app, ui, &convert);
        }
    }
}
