//! Find/Change › Object: the Find Object Format and Change Object Format boxes, and the Find and Change Object Format
//! Options dialog that sets them.
//!
//! A format is a dialog field holding what the engine's `find.objects` criteria or `find.changeObjects` `change` take:
//! `{attrs?: {path: value}, effectsOn?: {effect: bool}, objectStyle?}` (no object style for Change). While the options
//! dialog is open, [`EDIT`] holds its fields: `for` (find|change), `section`, `a.<path>` per attribute,
//! `e.<effect>` per effect switch and `objectStyle`. Only what the person set is there, so only touched controls become
//! criteria or changes.

use super::Dialog;
use super::frame_forms::field;
use crate::DesignApp;
use craft_behavior::Mixed;
use craft_ui_panels::dialog::Dialog as FrameworkDialog;
use craft_ui_panels::sections::{DialogRole, FooterButton};
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::choice::{Checkbox, Segmented};
use craft_ui_widgets::contract::{Bind, Entry, Gap, LeastHeight, Pad, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::{Divider, Text};
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::runtime::env::UnitKind;
use craft_ui_widgets::runtime::overlay::Backdrop;
use craft_ui_widgets::style::{SurfaceKind, TypeRole};
use craft_ui_widgets::text::{NumberField, StepArrows};
use designcraft_geom::corners::CornerShape;
use egui::Ui;
use serde_json::{Map, Value, json};

/// The dialog field of the Find Object Format.
pub(super) const FIND: &str = "objFind";
/// The dialog field of the Change Object Format.
pub(super) const CHANGE: &str = "objChange";
/// The fields of the options dialog while it is open.
pub(super) const EDIT: &str = "objEdit";

/// Prefix of an attribute's field in [`EDIT`].
const ATTR: &str = "a.";
/// Prefix of an effect switch's field in [`EDIT`].
const EFFECT: &str = "e.";
const OBJECT_STYLE: &str = "objectStyle";

/// The height of a format box: room for a few lines of what is specified.
const FORMAT_BOX_HEIGHT: f32 = 50.0;
/// The closed face of a picker whose attribute is not set.
const BLANK: &str = "\u{2014}";
/// What a size, width, weight or distance field takes, in points.
const LENGTH_RANGE: (f64, f64) = (0.0, 1000.0);

/// The categories of the options dialog: id and caption. An effect category's id is its `effectsOn` name.
const SECTIONS: [(&str, &str); 16] = [
    ("fill", "Fill"),
    ("stroke", "Stroke"),
    ("strokeOptions", "Stroke Options"),
    ("corners", "Corner Options"),
    ("wrap", "Text Wrap"),
    ("transparency", "Transparency"),
    ("dropShadow", "Drop Shadow"),
    ("innerShadow", "Inner Shadow"),
    ("outerGlow", "Outer Glow"),
    ("innerGlow", "Inner Glow"),
    ("bevel", "Bevel and Emboss"),
    ("satin", "Satin"),
    ("basicFeather", "Basic Feather"),
    ("directionalFeather", "Directional Feather"),
    ("gradientFeather", "Gradient Feather"),
    ("general", "General"),
];

/// The categories with an On / Off / Ignore (Leave) switch.
const EFFECTS: [&str; 9] =
    ["dropShadow", "innerShadow", "outerGlow", "innerGlow", "bevel", "satin", "basicFeather", "directionalFeather", "gradientFeather"];

/// How a control reads and shows its attribute.
#[derive(Clone, Copy)]
enum Kind {
    /// A swatch name of the document.
    Swatch,
    /// A fraction 0–1, shown as 0–100 %.
    Fraction,
    /// A percentage 0–100, kept as it is.
    Percent,
    /// A length in points.
    Length,
    /// Degrees.
    Angle,
    /// One of (value, caption).
    Pick(&'static [(&'static str, &'static str)]),
    StrokeType,
    CornerShape,
    Blend,
    /// Gradient Feather's type: linear (false) or radial (true).
    Radial,
    /// On or off, as a check box with a third, unset state.
    Flag,
}

const ALIGNS: [(&str, &str); 3] = [("center", "Center"), ("inside", "Inside"), ("outside", "Outside")];
const CAPS: [(&str, &str); 3] = [("butt", "Butt"), ("round", "Round"), ("projecting", "Projecting")];
const JOINS: [(&str, &str); 3] = [("miter", "Miter"), ("round", "Round"), ("bevel", "Bevel")];
const WRAPS: [(&str, &str); 5] = [
    ("none", "No Text Wrap"),
    ("boundingBox", "Wrap Around Bounding Box"),
    ("contour", "Wrap Around Object Shape"),
    ("jumpObject", "Jump Object"),
    ("jumpToNextColumn", "Jump to Next Column"),
];
const TECHNIQUES: [(&str, &str); 2] = [("softer", "Softer"), ("precise", "Precise")];
const FEATHER_CORNERS: [(&str, &str); 3] = [("sharp", "Sharp"), ("rounded", "Rounded"), ("diffused", "Diffused")];
/// The stroke types a criterion or change can name (a dashed stroke needs its dashes, which this dialog has no field for).
const STROKE_KINDS: [&str; 10] =
    ["solid", "dotted", "thickThin", "thinThick", "thinThin", "thickThick", "thinThickThin", "thickThinThick", "wavy", "hashed"];

/// Every attribute control: its category, `attrs` path, label and kind, in the order a category shows them.
const FIELDS: &[(&str, &str, &str, Kind)] = &[
    ("fill", "fill.swatch", "Swatch:", Kind::Swatch),
    ("fill", "fill.tint", "Tint:", Kind::Fraction),
    ("stroke", "stroke.swatch", "Swatch:", Kind::Swatch),
    ("stroke", "stroke.tint", "Tint:", Kind::Fraction),
    ("stroke", "stroke.weight", "Weight:", Kind::Length),
    ("strokeOptions", "stroke.kind", "Type:", Kind::StrokeType),
    ("strokeOptions", "stroke.align", "Align Stroke:", Kind::Pick(&ALIGNS)),
    ("strokeOptions", "stroke.cap", "Cap:", Kind::Pick(&CAPS)),
    ("strokeOptions", "stroke.join", "Join:", Kind::Pick(&JOINS)),
    ("corners", "corners.shape", "Shape:", Kind::CornerShape),
    ("corners", "corners.size", "Size:", Kind::Length),
    ("wrap", "wrap.mode", "Wrap:", Kind::Pick(&WRAPS)),
    ("transparency", "opacity", "Opacity:", Kind::Fraction),
    ("transparency", "blend", "Mode:", Kind::Blend),
    ("dropShadow", "effects.dropShadow.color", "Color:", Kind::Swatch),
    ("dropShadow", "effects.dropShadow.opacity", "Opacity:", Kind::Fraction),
    ("dropShadow", "effects.dropShadow.angle", "Angle:", Kind::Angle),
    ("dropShadow", "effects.dropShadow.distance", "Distance:", Kind::Length),
    ("dropShadow", "effects.dropShadow.size", "Size:", Kind::Length),
    ("dropShadow", "effects.dropShadow.spread", "Spread:", Kind::Percent),
    ("dropShadow", "effects.dropShadow.mode", "Mode:", Kind::Blend),
    ("innerShadow", "effects.innerShadow.color", "Color:", Kind::Swatch),
    ("innerShadow", "effects.innerShadow.opacity", "Opacity:", Kind::Fraction),
    ("innerShadow", "effects.innerShadow.angle", "Angle:", Kind::Angle),
    ("innerShadow", "effects.innerShadow.distance", "Distance:", Kind::Length),
    ("innerShadow", "effects.innerShadow.size", "Size:", Kind::Length),
    ("innerShadow", "effects.innerShadow.choke", "Choke:", Kind::Percent),
    ("innerShadow", "effects.innerShadow.mode", "Mode:", Kind::Blend),
    ("outerGlow", "effects.outerGlow.color", "Color:", Kind::Swatch),
    ("outerGlow", "effects.outerGlow.opacity", "Opacity:", Kind::Fraction),
    ("outerGlow", "effects.outerGlow.size", "Size:", Kind::Length),
    ("outerGlow", "effects.outerGlow.spread", "Spread:", Kind::Percent),
    ("outerGlow", "effects.outerGlow.mode", "Mode:", Kind::Blend),
    ("innerGlow", "effects.innerGlow.color", "Color:", Kind::Swatch),
    ("innerGlow", "effects.innerGlow.opacity", "Opacity:", Kind::Fraction),
    ("innerGlow", "effects.innerGlow.size", "Size:", Kind::Length),
    ("innerGlow", "effects.innerGlow.choke", "Choke:", Kind::Percent),
    ("innerGlow", "effects.innerGlow.mode", "Mode:", Kind::Blend),
    ("innerGlow", "effects.innerGlow.technique", "Technique:", Kind::Pick(&TECHNIQUES)),
    ("bevel", "effects.bevel.size", "Size:", Kind::Length),
    ("bevel", "effects.bevel.depth", "Depth:", Kind::Percent),
    ("bevel", "effects.bevel.angle", "Angle:", Kind::Angle),
    ("bevel", "effects.bevel.highlight", "Highlight:", Kind::Swatch),
    ("bevel", "effects.bevel.highlightOpacity", "Highlight Opacity:", Kind::Fraction),
    ("bevel", "effects.bevel.shadow", "Shadow:", Kind::Swatch),
    ("bevel", "effects.bevel.shadowOpacity", "Shadow Opacity:", Kind::Fraction),
    ("satin", "effects.satin.color", "Color:", Kind::Swatch),
    ("satin", "effects.satin.opacity", "Opacity:", Kind::Fraction),
    ("satin", "effects.satin.angle", "Angle:", Kind::Angle),
    ("satin", "effects.satin.distance", "Distance:", Kind::Length),
    ("satin", "effects.satin.size", "Size:", Kind::Length),
    ("satin", "effects.satin.invert", "Invert", Kind::Flag),
    ("basicFeather", "effects.feather", "Feather Width:", Kind::Length),
    ("basicFeather", "effects.featherOptions.choke", "Choke:", Kind::Percent),
    ("basicFeather", "effects.featherOptions.corners", "Corners:", Kind::Pick(&FEATHER_CORNERS)),
    ("directionalFeather", "effects.directionalFeather.widths.0", "Top:", Kind::Length),
    ("directionalFeather", "effects.directionalFeather.widths.1", "Left:", Kind::Length),
    ("directionalFeather", "effects.directionalFeather.widths.2", "Bottom:", Kind::Length),
    ("directionalFeather", "effects.directionalFeather.widths.3", "Right:", Kind::Length),
    ("gradientFeather", "effects.gradientFeather.radial", "Type:", Kind::Radial),
    ("gradientFeather", "effects.gradientFeather.angle", "Angle:", Kind::Angle),
];

fn tr(lang: &str, s: &str) -> String {
    crate::i18n::tr(lang, s).to_string()
}

/// The caption of category `id`.
fn section_caption(id: &str) -> &'static str {
    SECTIONS.iter().find(|(s, _)| *s == id).map_or("", |(_, caption)| caption)
}

/// The `find.objects` criteria of the Object page: the Find Object Format with the kind, layer and label fields.
pub(super) fn criteria(d: &Dialog) -> Value {
    let mut c = d.fields.get(FIND).and_then(Value::as_object).cloned().unwrap_or_default();
    for (field, key) in [("objKind", "kind"), ("objLayer", "layer"), ("objLabel", "label")] {
        let v = d.s(field);
        if !v.is_empty() {
            c.insert(key.into(), json!(v));
        }
    }
    Value::Object(c)
}

/// The `find.changeObjects` `change` of the Change Object Format; `None` while nothing is set.
pub(super) fn change(d: &Dialog) -> Option<Value> {
    d.fields.get(CHANGE).filter(|c| c.as_object().is_some_and(|o| !o.is_empty())).cloned()
}

/// A number as the summary shows it: whole numbers without decimals, others with up to three.
fn number_text(v: f64) -> String {
    let text = format!("{v:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The options of a pick control, as (value, caption in `lang`).
fn options(lang: &str, kind: Kind, swatches: &[String]) -> Vec<(Value, String)> {
    match kind {
        Kind::Swatch => swatches.iter().map(|name| (json!(name), name.clone())).collect(),
        Kind::Pick(table) => table.iter().map(|(v, caption)| (json!(v), tr(lang, caption))).collect(),
        Kind::StrokeType => STROKE_KINDS
            .iter()
            .map(|k| {
                let label = serde_json::from_value::<designcraft_doc::StrokeType>(json!({"kind": k})).map_or("", |t| t.label());
                (json!(k), tr(lang, label))
            })
            .collect(),
        Kind::CornerShape => CornerShape::ALL.iter().map(|s| (serde_json::to_value(s).unwrap_or_default(), tr(lang, s.label()))).collect(),
        Kind::Blend => designcraft_color::BlendMode::ALL.iter().map(|m| (serde_json::to_value(m).unwrap_or_default(), tr(lang, m.label()))).collect(),
        Kind::Radial => vec![(json!(false), tr(lang, "Linear")), (json!(true), tr(lang, "Radial"))],
        Kind::Fraction | Kind::Percent | Kind::Length | Kind::Angle | Kind::Flag => Vec::new(),
    }
}

/// An attribute value as the summary shows it.
fn value_text(lang: &str, kind: Kind, v: &Value) -> String {
    let n = v.as_f64().unwrap_or(0.0);
    match kind {
        Kind::Swatch => v.as_str().unwrap_or("").to_owned(),
        Kind::Fraction => format!("{}%", number_text(n * 100.0)),
        Kind::Percent => format!("{}%", number_text(n)),
        Kind::Length => format!("{} pt", number_text(n)),
        Kind::Angle => format!("{}°", number_text(n)),
        Kind::Flag => tr(lang, if v.as_bool() == Some(true) { "On" } else { "Off" }),
        _ => options(lang, kind, &[]).into_iter().find(|(value, _)| value == v).map_or_else(|| v.to_string(), |(_, caption)| caption),
    }
}

/// What a format box shows: "Drop Shadow: On + Stroke › Weight: 2 pt + …".
fn summary(lang: &str, format: Option<&Value>) -> String {
    let Some(f) = format else { return String::new() };
    let mut parts = Vec::new();
    if let Some(name) = f.get(OBJECT_STYLE).and_then(Value::as_str) {
        parts.push(format!("{} {}", tr(lang, "Object Style:"), crate::i18n::style_name(lang, name)));
    }
    for (effect, on) in f.get("effectsOn").and_then(Value::as_object).into_iter().flatten() {
        if let Some(on) = on.as_bool() {
            parts.push(format!("{}: {}", tr(lang, section_caption(effect)), tr(lang, if on { "On" } else { "Off" })));
        }
    }
    for (path, v) in f.get("attrs").and_then(Value::as_object).into_iter().flatten() {
        match FIELDS.iter().find(|(_, p, _, _)| p == path) {
            Some((section, _, label, kind)) => {
                parts.push(format!("{} › {} {}", tr(lang, section_caption(section)), tr(lang, label), value_text(lang, *kind, v)));
            }
            None => parts.push(format!("{path}: {v}")),
        }
    }
    parts.join(" + ")
}

/// The Find Object Format (`find`) or Change Object Format box: a read-only summary of what is set, with a button that
/// opens the options dialog and one that clears it.
pub(super) fn format_box(ui: &mut Ui, d: &mut Dialog, lang: &str, find: bool) {
    let (key, label, specify, clear_description) = if find {
        (FIND, "Find Object Format:", "Specify Attributes to Find…", "Clear the Find Object Format")
    } else {
        (CHANGE, "Change Object Format:", "Specify Attributes to Change…", "Clear the Change Object Format")
    };
    let summary = summary(lang, d.fields.get(key));
    Stack::new().id_salt(("obj_format_box", key)).fill_width().show(ui, |ui, _| {
        Text::new(tr(lang, label)).show(ui);
        Row::new().id_salt(("obj_format_row", key)).fill_width().least_height(LeastHeight::Points(FORMAT_BOX_HEIGHT)).show(ui, |ui, _| {
            Stack::new().id_salt(("obj_format_summary", key)).surface(SurfaceKind::Sunken).pad(Pad::Regular).fill().show(ui, |ui, _| {
                if !summary.is_empty() {
                    Text::new(summary.clone()).sizing(Sizing::FillWidth).show(ui);
                }
            });
            Stack::new().id_salt(("obj_format_buttons", key)).show(ui, |ui, _| {
                if Button::new(tr(lang, specify)).id_salt(("obj_format_specify", key)).show(ui).clicked() {
                    let edit = open_fields(d.fields.get(key), find);
                    d.fields.insert(EDIT.into(), edit);
                }
                if Button::new(tr(lang, "Clear"))
                    .id_salt(("obj_format_clear", key))
                    .description(tr(lang, clear_description))
                    .enabled(!summary.is_empty())
                    .show(ui)
                    .clicked()
                {
                    d.fields.remove(key);
                }
            });
        });
    });
}

/// The options dialog's fields for a stored format.
fn open_fields(format: Option<&Value>, find: bool) -> Value {
    let mut edit = Map::new();
    edit.insert("for".into(), json!(if find { "find" } else { "change" }));
    edit.insert("section".into(), json!(SECTIONS[0].0));
    if let Some(f) = format {
        for (path, v) in f.get("attrs").and_then(Value::as_object).into_iter().flatten() {
            edit.insert(format!("{ATTR}{path}"), v.clone());
        }
        for (effect, on) in f.get("effectsOn").and_then(Value::as_object).into_iter().flatten() {
            edit.insert(format!("{EFFECT}{effect}"), on.clone());
        }
        if let Some(style) = f.get(OBJECT_STYLE).filter(|v| v.is_string()) {
            edit.insert(OBJECT_STYLE.into(), style.clone());
        }
    }
    Value::Object(edit)
}

/// The format the options dialog's fields `fields` set (empty when nothing is).
fn format_of(fields: &Map<String, Value>, find: bool) -> Map<String, Value> {
    let collect = |prefix: &str| -> Map<String, Value> {
        fields.iter().filter(|(_, v)| !v.is_null()).filter_map(|(k, v)| Some((k.strip_prefix(prefix)?.to_owned(), v.clone()))).collect()
    };
    let mut format = Map::new();
    let (attrs, effects) = (collect(ATTR), collect(EFFECT));
    if !attrs.is_empty() {
        format.insert("attrs".into(), Value::Object(attrs));
    }
    if !effects.is_empty() {
        format.insert("effectsOn".into(), Value::Object(effects));
    }
    if find && let Some(style) = fields.get(OBJECT_STYLE).filter(|v| v.as_str().is_some_and(|s| !s.is_empty())) {
        format.insert(OBJECT_STYLE.into(), style.clone());
    }
    format
}

/// Find or Change Object Format Options, over Find/Change: the categories on the left, the settings of the picked one on
/// the right. OK makes what was set the Find or Change Object Format; Cancel keeps the format as it was.
pub(super) fn options_dialog(app: &DesignApp, ui: &mut Ui, d: &mut Dialog) {
    let lang = app.ui.language.as_str();
    let Some((swatches, styles)) = app.session.active().map(|st| {
        let swatches: Vec<String> = st.doc.swatches.iter().filter(|w| !w.hidden).map(|w| w.name.clone()).collect();
        let styles: Vec<String> = st.doc.styles.object.iter().map(|s| s.name.clone()).collect();
        (swatches, styles)
    }) else {
        d.fields.remove(EDIT);
        return;
    };
    let mut fd = Dialog::new("objectFormat", d.fields.get(EDIT).cloned().unwrap_or_default());
    let find = fd.s("for") == "find";
    // Change Object Format has no General category: find.changeObjects can't apply an object style.
    let sections: Vec<(&str, String)> =
        SECTIONS.iter().filter(|(id, _)| find || *id != "general").map(|(id, caption)| (*id, tr(lang, caption))).collect();
    let mut opened = true;
    let title = if find { "Find Object Format Options" } else { "Change Object Format Options" };
    let dialog = FrameworkDialog::new(tr(lang, title))
        .id_salt("obj_format_options")
        .opened(Bind::bound(&mut opened))
        .enabled(ui.is_enabled())
        .backdrop(Backdrop::None)
        .closable(false)
        .outer_gesture(false)
        .close_on_enter(true)
        .buttons([FooterButton::new(tr(lang, "OK"), DialogRole::Accept).stays_open(true), FooterButton::new(tr(lang, "Cancel"), DialogRole::Cancel)]);
    let out = super::framework::in_own_window(dialog, super::framework::own_windows(app), true)
        .show(ui, |ui, _| {
            let section = sections.iter().find(|(id, _)| *id == fd.s("section")).map_or(sections[0].0, |(id, _)| *id);
            Row::new().id_salt("obj_format_layout").fill_width().gap(Gap::Section).show(ui, |ui, _| {
                if let Some(next) = super::framework::section_list(ui, "obj_format_sections", tr(lang, title), &sections, section) {
                    fd.fields.insert("section".into(), json!(next));
                    ui.ctx().request_repaint();
                }
                Divider::vertical().show(ui);
                Stack::new().id_salt("obj_format_page").fill_width().show(ui, |ui, _| page(lang, ui, &mut fd, section, find, &swatches, &styles));
            });
        })
        .output;
    if out.picked == Some(0) {
        d.fields.remove(EDIT);
        let key = if find { FIND } else { CHANGE };
        let format = format_of(&fd.fields, find);
        if format.is_empty() {
            d.fields.remove(key);
        } else {
            d.fields.insert(key.into(), Value::Object(format));
        }
    } else if out.closed.is_some() {
        d.fields.remove(EDIT);
    } else {
        d.fields.insert(EDIT.into(), Value::Object(fd.fields));
    }
}

/// The settings of category `section`.
fn page(lang: &str, ui: &mut Ui, fd: &mut Dialog, section: &str, find: bool, swatches: &[String], styles: &[String]) {
    let caption = tr(lang, section_caption(section));
    Text::new(caption.clone()).role(TypeRole::BodyStrong).show(ui);
    if EFFECTS.contains(&section) {
        effect_switch(lang, ui, fd, section, &caption, find);
    }
    FieldGroup::new(caption).id_salt(("obj_format_fields", section.to_owned())).show(ui, |ui, _| {
        if section == "general" {
            let any = tr(lang, "[Any Style]");
            let mut entries = vec![Entry::new(String::new(), any)];
            entries.extend(styles.iter().map(|name| Entry::new(name.clone(), crate::i18n::style_name(lang, name).to_owned())));
            let label = tr(lang, "Object Style:");
            let current = fd.s(OBJECT_STYLE);
            field(ui, &label, "obj_format_style", |ui| {
                let picker = Select::new(label.clone(), Bind::given(current.clone()), &entries).keeps_name(true).id_salt("obj_format_style");
                if let Some(next) = picker.show(ui).events.committed().cloned().filter(|next| *next != current) {
                    if next.is_empty() {
                        fd.fields.remove(OBJECT_STYLE);
                    } else {
                        fd.fields.insert(OBJECT_STYLE.into(), json!(next));
                    }
                }
            });
        }
        for (_, path, label, kind) in FIELDS.iter().filter(|(s, _, _, _)| *s == section) {
            let label = tr(lang, label);
            match kind {
                Kind::Fraction | Kind::Percent | Kind::Length | Kind::Angle => field(ui, &label, path, |ui| number(ui, fd, path, &label, *kind)),
                Kind::Flag => flag(ui, fd, path, &label),
                _ => {
                    let options = options(lang, *kind, swatches);
                    field(ui, &label, path, |ui| choice(lang, ui, fd, path, &label, &options));
                }
            }
        }
    });
}

/// An effect category's three-way switch, a radio group named for the category: On, Off, and Ignore (Find) or Leave
/// (Change), which leaves the effect out of `effectsOn`.
fn effect_switch(lang: &str, ui: &mut Ui, fd: &mut Dialog, effect: &str, caption: &str, find: bool) {
    let key = format!("{EFFECT}{effect}");
    let current = match fd.fields.get(&key).and_then(Value::as_bool) {
        Some(true) => "on",
        Some(false) => "off",
        None => "",
    };
    let entries = [
        Entry::new("on".to_owned(), tr(lang, "On")),
        Entry::new("off".to_owned(), tr(lang, "Off")),
        Entry::new(String::new(), tr(lang, if find { "Ignore" } else { "Leave" })),
    ];
    let out =
        Segmented::new(caption.to_owned(), Bind::given(current.to_owned()), &entries).id_salt(("obj_format_effect", effect.to_owned())).show(ui);
    if let Some(next) = out.events.committed().cloned().filter(|next| next != current) {
        match next.as_str() {
            "on" => fd.fields.insert(key, json!(true)),
            "off" => fd.fields.insert(key, json!(false)),
            _ => fd.fields.remove(&key),
        };
    }
}

/// A number attribute; an emptied field unsets it.
fn number(ui: &mut Ui, fd: &mut Dialog, path: &str, label: &str, kind: Kind) {
    let key = format!("{ATTR}{path}");
    let (scale, range) = match kind {
        Kind::Fraction => (100.0, (0.0, 100.0)),
        // Bevel depth runs past 100 %.
        Kind::Percent if path.ends_with(".depth") => (1.0, (0.0, 1000.0)),
        Kind::Percent => (1.0, (0.0, 100.0)),
        Kind::Angle => (1.0, (-180.0, 180.0)),
        _ => (1.0, LENGTH_RANGE),
    };
    let shown = fd.fields.get(&key).and_then(Value::as_f64).map(|v| v * scale);
    let mut f = NumberField::new(label.to_owned(), Bind::given(shown))
        .id_salt(("obj_format_number", path.to_owned()))
        .range(range.0..=range.1)
        .step_arrows(StepArrows::Leading);
    f = match kind {
        Kind::Length => f.unit_kind(UnitKind::Points),
        Kind::Angle => f.unit_kind(UnitKind::Degrees),
        _ => f.unit("%"),
    };
    match f.show(ui).edit.events.committed().copied() {
        Some(Some(n)) if n.is_finite() && Some(n) != shown => {
            fd.fields.insert(key, json!(n.clamp(range.0, range.1) / scale));
        }
        Some(None) if shown.is_some() => {
            fd.fields.remove(&key);
        }
        _ => {}
    }
}

/// An attribute chosen from `options` (value, caption), with a clear entry that unsets it.
fn choice(lang: &str, ui: &mut Ui, fd: &mut Dialog, path: &str, label: &str, options: &[(Value, String)]) {
    let key = format!("{ATTR}{path}");
    let current = fd.fields.get(&key).cloned().unwrap_or(Value::Null);
    let mut entries: Vec<Entry<i32>> = vec![Entry::new(-1, format!("{BLANK} ({})", tr(lang, "Clear"))).closed_label(BLANK)];
    entries.extend(options.iter().enumerate().map(|(at, (_, caption))| Entry::new(at as i32, caption.clone())));
    let at = options.iter().position(|(value, _)| *value == current).map_or(-1, |at| at as i32);
    let out = Select::new(label.to_owned(), Bind::given(at), &entries).keeps_name(true).id_salt(("obj_format_choice", path.to_owned())).show(ui);
    if let Some(picked) = out.events.committed().copied().filter(|picked| *picked != at) {
        match usize::try_from(picked).ok().and_then(|at| options.get(at)) {
            Some((value, _)) => fd.fields.insert(key, value.clone()),
            None => fd.fields.remove(&key),
        };
    }
}

/// An on/off attribute with a third, unset state: clicks go unset, on, off, unset.
fn flag(ui: &mut Ui, fd: &mut Dialog, path: &str, label: &str) {
    let key = format!("{ATTR}{path}");
    let current = fd.fields.get(&key).cloned().unwrap_or(Value::Null);
    let bind = if current.is_null() { Bind::given(Mixed::<bool>::Mixed) } else { Bind::given(current.as_bool().unwrap_or(false)) };
    let out = Checkbox::new(bind).label(label.to_owned()).id_salt(("obj_format_flag", path.to_owned())).show(ui);
    if out.events.committed().is_some() {
        match current.as_bool() {
            None => fd.fields.insert(key, json!(true)),
            Some(true) => fd.fields.insert(key, json!(false)),
            Some(false) => fd.fields.remove(&key),
        };
    }
}
