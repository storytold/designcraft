//! The marks, bleed and slug rows that Print and Export PDF share.
//!
//! The draft's fields: `marksCrop`, `marksBleed`, `marksRegistration`, `marksColorBars`, `marksPageInfo`, `marksType`
//! (`default` or `japanese`), `marksWeight`, `marksOffset`; `bleed` (Use Document Bleed Settings) and the job's own
//! `bleedTop`, `bleedBottom`, `bleedInside`, `bleedOutside`; `slug` (Include Slug Area) and `slugTop` and so on;
//! `bleedLinked` and `slugLinked`, on when the draft lacks them. A side the draft lacks is 0 for the bleed and the document's for
//! the slug. The slug's sides have fields only while the draft has one of them, which a script or stored settings give.
//!
//! A dialog calls [`open`] once the draft is made, shows [`rows`] over [`shown`] (or calls [`show`], which does both), and
//! takes [`params`], [`check`] and [`seed`].

use craft_ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind, ParamRows, open_fields};
use craft_ui_widgets::contract::{Bind, Politeness, Props as _, Show as _, announce};
use craft_ui_widgets::text::link_toggle;
use designcraft_doc::Document;
use designcraft_engine::cmd::{DEFAULT_MARK_OFFSET, DEFAULT_MARK_WEIGHT, MAX_MARK_OFFSET, MAX_MARK_WEIGHT, MAX_OWN_EDGE};
use designcraft_geom::{Unit, format_measure, parse_measure};
use egui::Ui;
use serde_json::{Value, json};

use super::Dialog;
use crate::i18n::tr;

/// The fields of the marks and the member of `marks` each one is.
pub(super) const MARKS: [(&str, &str); 5] = [
    ("marksCrop", "crop"),
    ("marksBleed", "bleed"),
    ("marksRegistration", "registration"),
    ("marksColorBars", "colorBars"),
    ("marksPageInfo", "pageInfo"),
];
/// The marks `marks: true` stands for.
const PLAIN_MARKS: [&str; 3] = ["marksCrop", "marksBleed", "marksPageInfo"];

/// The All Printer's Marks box: true, false, or [`MIXED`]. It follows the five marks and is no setting.
pub(super) const ALL_MARKS: &str = "marksAll";
pub(super) const MIXED: &str = "mixed";

/// The weights the menu lists, in points.
const WEIGHTS: [f64; 5] = [0.125, 0.25, 0.5, 0.75, 1.0];

/// The ends of the side fields' names, in the order of `bleed` and `slug`.
const SIDES: [&str; 4] = ["Top", "Bottom", "Inside", "Outside"];

/// How many characters wide a measure asks to be.
const MEASURE_CHARS: u16 = 8;

/// Where the draft keeps what the rows show of the document.
const DOCUMENT: &str = "_document";

/// What the rows show of the document.
struct DocumentEdges {
    facing: bool,
    bleed: [f64; 4],
    slug: [f64; 4],
}

fn document(d: &Dialog) -> Option<DocumentEdges> {
    let doc = d.fields.get(DOCUMENT)?;
    let edges = |key: &str| four(&doc[key]);
    Some(DocumentEdges { facing: doc["facing"] == true, bleed: edges("bleed")?, slug: edges("slug")? })
}

/// The four numbers of a list.
fn four(v: &Value) -> Option<[f64; 4]> {
    let list: Vec<f64> = v.as_array()?.iter().filter_map(Value::as_f64).collect();
    list.try_into().ok()
}

/// Notes in the draft `d` the document its job is on (`None`: several documents), whose bleed and slug the rows show.
pub(crate) fn bind(d: &mut Dialog, doc: Option<&Document>) {
    match doc {
        Some(doc) => {
            let st = &doc.settings;
            d.fields.insert(DOCUMENT.into(), json!({"facing": st.facing_pages, "bleed": st.bleed, "slug": st.slug}));
        }
        None => {
            d.fields.remove(DOCUMENT);
        }
    }
}

/// Prepares the new draft `d` of a job on `doc`, as [`bind`] takes it. Remembered measures are shown in the draft's unit; a
/// bare number among them is in points.
pub(crate) fn open(d: &mut Dialog, doc: Option<&Document>) {
    bind(d, doc);
    let sides = ["bleed", "slug"].into_iter().flat_map(|group| SIDES.map(|side| format!("{group}{side}")));
    for key in sides.chain(["marksOffset".to_owned()]) {
        match d.pt(&key).filter(|points| points.is_finite()) {
            Some(points) => {
                d.set_measure(&key, points);
            }
            // Nothing remembered: the side starts from its default.
            None if d.s(&key).trim().is_empty() => {
                d.fields.remove(&key);
            }
            None => {}
        }
    }
    unlink_unequal(d);
}

/// Whether one of the marks is ticked.
fn any_mark(d: &Dialog) -> bool {
    MARKS.iter().any(|(field, _)| d.b(field))
}

/// Side `side` of the job's own bleed or slug (`group`), in points; `None` for text that is no measure. A slug side that reads
/// as the document's is the document's: its text is rounded.
fn own_side(d: &Dialog, group: &str, side: usize) -> Option<f64> {
    let key = format!("{group}{}", SIDES[side]);
    match d.fields.get(&key) {
        None | Some(Value::Null) if group == "slug" => document(d).map(|doc| doc.slug[side]),
        None | Some(Value::Null) => Some(0.0),
        Some(_) => {
            let points = d.m(&key).filter(|points| points.is_finite())?;
            let documents = document(d).map(|doc| doc.slug[side]).filter(|_| group == "slug");
            Some(documents.filter(|of| format_measure(*of, d.unit) == format_measure(points, d.unit)).unwrap_or(points))
        }
    }
}

/// Whether the draft has sides of a slug of its own, which then have fields.
fn has_slug_sides(d: &Dialog) -> bool {
    SIDES.iter().any(|side| d.fields.get(&format!("slug{side}")).is_some_and(|v| !v.is_null()))
}

/// The four sides of the job's own bleed or slug, when each is a measure.
fn own_sides(d: &Dialog, group: &str) -> Option<[f64; 4]> {
    let sides: Vec<f64> = (0..SIDES.len()).filter_map(|side| own_side(d, group, side)).collect();
    sides.try_into().ok()
}

/// Whether the sides of `group` change together. Only its button, or sides that are set to different measures, end it.
fn linked(d: &Dialog, group: &str) -> bool {
    d.fields.get(&format!("{group}Linked")).and_then(Value::as_bool).unwrap_or(true)
}

/// Ends the link of sides that are measures and differ, as another source than the linked fields set them. Text that is no
/// measure, which a field holds on the way to one, says nothing about the sides.
fn unlink_unequal(d: &mut Dialog) {
    for group in ["bleed", "slug"] {
        let differ = |sides: [f64; 4]| sides.iter().any(|side| format_measure(*side, d.unit) != format_measure(sides[0], d.unit));
        if linked(d, group) && own_sides(d, group).is_some_and(differ) {
            d.fields.insert(format!("{group}Linked"), json!(false));
        }
    }
}

/// `points`, or the limit `max` it passes only by the rounding of another unit.
fn at_most(points: f64, max: f64) -> f64 {
    if points > max && points < max + 1e-6 { max } else { points }
}

/// The sides as a list; text that is no measure stays text, which the command refuses.
fn side_list(d: &Dialog, group: &str) -> Value {
    let sides = SIDES.iter().enumerate().map(|(at, side)| match own_side(d, group, at) {
        Some(points) => json!(at_most(points, MAX_OWN_EDGE)),
        None => json!(d.s(&format!("{group}{side}"))),
    });
    sides.collect()
}

/// The `bleed` parameter: the document's, none, or the job's own.
fn bleed_param(d: &Dialog) -> Value {
    if d.b("bleed") {
        return json!(true);
    }
    if own_sides(d, "bleed") == Some([0.0; 4]) { json!(false) } else { side_list(d, "bleed") }
}

/// The `slug` parameter: none, the document's while the fields hold its values, or the job's own.
fn slug_param(d: &Dialog) -> Option<Value> {
    if !d.b("slug") {
        return None;
    }
    // Without a document to show, empty fields stand for each document's own.
    let unset = |side: &str| {
        let key = format!("slug{side}");
        d.fields.get(&key).is_none_or(Value::is_null) || (document(d).is_none() && d.s(&key).is_empty())
    };
    let documents = SIDES.into_iter().all(unset) || own_sides(d, "slug").zip(document(d)).is_some_and(|(own, doc)| own == doc.slug);
    Some(if documents { json!(true) } else { side_list(d, "slug") })
}

fn weight_fits(points: f64) -> bool {
    points > 0.0 && points <= MAX_MARK_WEIGHT
}

/// The offset in the draft, in points.
fn offset(d: &Dialog) -> Option<f64> {
    d.m("marksOffset").map(|points| at_most(points, MAX_MARK_OFFSET))
}

fn offset_fits(points: f64) -> bool {
    (0.0..=MAX_MARK_OFFSET).contains(&points)
}

/// The `marks` parameter. Registration marks, color bars and the mark type are named only when chosen. Without a mark the rows
/// of the type, weight and offset take no input, so what the command wouldn't take of them is left out.
pub(super) fn marks_params(d: &Dialog) -> Value {
    // The control channel's `marks: true`, before the dialog has shown it as marks.
    let plain = d.b("marks") && !any_mark(d);
    let on = |field: &str| d.b(field) || (plain && PLAIN_MARKS.contains(&field));
    let any = plain || any_mark(d);
    let mut marks = json!({});
    for (field, member) in MARKS {
        if on(field) || PLAIN_MARKS.contains(&field) {
            marks[member] = json!(on(field));
        }
    }
    let weight = d.pt("marksWeight").unwrap_or(DEFAULT_MARK_WEIGHT);
    if any || weight_fits(weight) {
        marks["weight"] = json!(weight);
    }
    let offset = offset(d).unwrap_or(DEFAULT_MARK_OFFSET);
    if any || offset_fits(offset) {
        marks["offset"] = json!(offset);
    }
    let style = d.s("marksType");
    if style == "japanese" || (any && !matches!(style.as_str(), "" | "default")) {
        marks["type"] = json!(style);
    }
    marks
}

/// Adds the `marks`, `bleed` and `slug` parameters. An area left out has no `slug`.
pub(super) fn params(d: &Dialog, p: &mut Value) {
    p["marks"] = marks_params(d);
    p["bleed"] = bleed_param(d);
    if let Some(slug) = slug_param(d) {
        p["slug"] = slug;
    }
}

/// Sets the fields from the parameters `p` names; the others keep theirs.
pub(super) fn seed(d: &mut Dialog, p: &Value) {
    for group in ["bleed", "slug"] {
        let own = match p.get(group) {
            None | Some(Value::Null) => continue,
            Some(Value::Bool(on)) => {
                d.fields.insert(group.into(), json!(on));
                continue;
            }
            Some(Value::Number(n)) => n.as_f64().map(|n| [n; 4]),
            Some(list) => four(list),
        };
        let Some(own) = own else { continue };
        // An own bleed is one that isn't the document's; an own slug is one that prints.
        d.fields.insert(group.into(), json!(group == "slug"));
        for (side, points) in SIDES.iter().zip(own) {
            d.set_measure(&format!("{group}{side}"), points);
        }
        d.fields.remove(&format!("{group}Linked"));
    }
    unlink_unequal(d);
    match p.get("marks") {
        Some(Value::Bool(on)) => {
            for (field, _) in MARKS {
                d.fields.insert(field.into(), json!(*on && PLAIN_MARKS.contains(&field)));
            }
        }
        Some(Value::Object(marks)) => {
            for (field, member) in MARKS {
                d.fields.insert(field.into(), json!(marks.get(member).and_then(Value::as_bool).unwrap_or(false)));
            }
            d.fields.insert("marksType".into(), marks.get("type").filter(|v| v.is_string()).cloned().unwrap_or_else(|| json!("default")));
            if let Some(weight) = marks.get("weight").and_then(Value::as_f64) {
                d.fields.insert("marksWeight".into(), json!(weight_id(weight)));
            }
            if let Some(offset) = marks.get("offset").and_then(Value::as_f64) {
                d.set_measure("marksOffset", offset);
            }
        }
        _ => {}
    }
}

/// Why the marks, the bleed or the slug can't be used, an i18n key when lengths are in points.
pub(super) fn check(d: &Dialog) -> Option<String> {
    let limit = |max: f64| format_measure(max, d.unit);
    if any_mark(d) || d.b("marks") {
        match d.fields.contains_key("marksWeight").then(|| d.pt("marksWeight")) {
            Some(None) => return Some("Enter the mark weight as a measure.".into()),
            Some(Some(weight)) if !weight_fits(weight) => return Some("The mark weight is from 0.05 to 6 pt.".into()),
            _ => {}
        }
        match d.fields.contains_key("marksOffset").then(|| offset(d)) {
            Some(None) => return Some("Enter the mark offset as a measure.".into()),
            Some(Some(points)) if !offset_fits(points) => {
                return Some(format!("The mark offset is from 0 to {}.", limit(MAX_MARK_OFFSET)));
            }
            _ => {}
        }
    }
    let sides = |group: &str| match own_sides(d, group) {
        None => Some(format!("Enter each side of the {group} as a measure.")),
        Some(own) if own.iter().any(|side| !(0.0..=MAX_OWN_EDGE).contains(&at_most(*side, MAX_OWN_EDGE))) => {
            Some(format!("The {group} on each side is from 0 to {}.", limit(MAX_OWN_EDGE)))
        }
        Some(_) => None,
    };
    if !d.b("bleed")
        && let Some(why) = sides("bleed")
    {
        return Some(why);
    }
    // The document's slug, which is not the job's to check.
    if slug_param(d).is_none_or(|slug| slug == true) { None } else { sides("slug") }
}

/// The value of the weight menu for `points`.
fn weight_id(points: f64) -> String {
    format!("{points} pt")
}

/// The weight as the menu names it: the draft's text when it is no measure.
fn weight_shown(d: &Dialog) -> String {
    if d.fields.contains_key("marksWeight") {
        d.pt("marksWeight").map_or_else(|| d.s("marksWeight"), weight_id)
    } else {
        weight_id(DEFAULT_MARK_WEIGHT)
    }
}

/// Turns a draft's `marks: true`, which the control channel may set, into the marks it stands for, so the check boxes show
/// what prints and unticking them holds; and keeps the All Printer's Marks and link fields right.
pub(super) fn settle(d: &mut Dialog) {
    if d.b("marks") && !any_mark(d) {
        for field in PLAIN_MARKS {
            d.fields.insert(field.into(), json!(true));
        }
    }
    d.fields.remove("marks");
    d.fields.insert(ALL_MARKS.into(), all_marks(d));
    unlink_unequal(d);
}

fn all_marks(d: &Dialog) -> Value {
    match MARKS.iter().filter(|(field, _)| d.b(field)).count() {
        0 => json!(false),
        n if n == MARKS.len() => json!(true),
        _ => json!(MIXED),
    }
}

/// Puts what the rows show into `fields`, where it is more than the draft's own values: the state of All Printer's Marks, the
/// weight as its menu names it, numbers as measures, and the links.
pub(super) fn shown(d: &Dialog, fields: &mut DialogFields) {
    match all_marks(d) {
        Value::Bool(on) => fields.set(ALL_MARKS, on),
        _ => fields.set_mixed(ALL_MARKS),
    }
    fields.set("marksWeight", FieldValue::Text(weight_shown(d)));
    let mut measure = |key: String| {
        if let Some(points) = d.fields.get(&key).and_then(Value::as_f64) {
            fields.set(key, FieldValue::Text(format_measure(points, d.unit)));
        }
    };
    measure("marksOffset".to_owned());
    for group in ["bleed", "slug"] {
        SIDES.iter().for_each(|side| measure(format!("{group}{side}")));
    }
    for group in ["bleed", "slug"] {
        fields.set(format!("{group}Linked"), linked(d, group));
    }
}

/// Copies side `from` of `group` to the other sides.
fn copy_side(fields: &mut DialogFields, group: &str, from: &str) {
    let Some(text) = fields.text(&format!("{group}{from}")).map(str::to_owned) else { return };
    for side in SIDES {
        fields.set(format!("{group}{side}"), FieldValue::Text(text.clone()));
    }
}

/// After an edit of side `side`: the others follow while the sides are linked.
fn follow(fields: &mut DialogFields, group: &str, side: &str) {
    if fields.bool(&format!("{group}Linked")) == Some(true) {
        copy_side(fields, group, side);
    }
}

type Rule = fn(&mut DialogFields);

/// The rule of each side's field, in the order of [`SIDES`].
const FOLLOW_BLEED: [Rule; 4] = [
    |fields| follow(fields, "bleed", "Top"),
    |fields| follow(fields, "bleed", "Bottom"),
    |fields| follow(fields, "bleed", "Inside"),
    |fields| follow(fields, "bleed", "Outside"),
];
const FOLLOW_SLUG: [Rule; 4] = [
    |fields| follow(fields, "slug", "Top"),
    |fields| follow(fields, "slug", "Bottom"),
    |fields| follow(fields, "slug", "Inside"),
    |fields| follow(fields, "slug", "Outside"),
];

/// All Printer's Marks sets the five marks.
fn set_all_marks(fields: &mut DialogFields) {
    let on = fields.bool(ALL_MARKS) == Some(true);
    for (field, _) in MARKS {
        fields.set(field, on);
    }
}

/// The rows: the group Marks, then Bleed and Slug.
pub(super) fn rows(lang: &str, d: &Dialog) -> Vec<Param> {
    let text = |s: &str| tr(lang, s).to_owned();
    let mut rows =
        vec![Param::section(text("Marks")), Param::new(ALL_MARKS, text("All Printer's Marks"), ParamKind::bool(false)).on_change(set_all_marks)];
    for ((field, _), label) in MARKS.iter().zip(["Crop Marks", "Bleed Marks", "Registration Marks", "Color Bars", "Page Information"]) {
        rows.push(Param::new(*field, text(label), ParamKind::bool(false)));
    }
    let types = [("default", "Default"), ("japanese", "Japanese")].map(|(id, label)| (id.to_owned(), text(label).into()));
    let mut weights = WEIGHTS.map(weight_id).to_vec();
    let weight = weight_shown(d);
    if !weights.contains(&weight) {
        weights.push(weight);
    }
    let caption =
        |weight: &str| parse_measure(weight, Unit::Points).map_or_else(|_| weight.to_owned(), |points| format_measure(points, Unit::Points));
    let weights = weights.into_iter().map(|weight| (weight.clone(), caption(&weight).into())).collect();
    let on = any_mark(d);
    let marks = [
        Param::new("marksType", text("Type:"), ParamKind::choice(types.to_vec(), None)),
        Param::new("marksWeight", text("Weight:"), ParamKind::choice(weights, Some(weight_id(DEFAULT_MARK_WEIGHT)))),
        Param::new("marksOffset", text("Offset:"), ParamKind::text(format_measure(DEFAULT_MARK_OFFSET, d.unit))).field_chars(MEASURE_CHARS),
    ];
    rows.extend(marks.map(|row| if on { row } else { row.disabled() }));
    if !on {
        rows.push(Param::content_line("marksNote", text(NO_MARKS)));
    }
    rows.push(Param::section(text("Bleed and Slug")));
    let doc = document(d);
    rows.push(Param::new("bleed", text("Use Document Bleed Settings"), ParamKind::bool(false)));
    let zero = [0.0; 4].map(|side: f64| format_measure(side, d.unit));
    rows.extend(side_rows(lang, d, doc.as_ref(), "bleed", !d.b("bleed"), zero, FOLLOW_BLEED));
    rows.push(Param::new("slug", text("Include Slug Area"), ParamKind::bool(false)));
    // The slug is the document's. Sides of the job's own, which only a script or stored settings give, show so they can be changed.
    if has_slug_sides(d) {
        let slug = doc.as_ref().map_or_else(Default::default, |doc| doc.slug.map(|side| format_measure(side, d.unit)));
        rows.extend(side_rows(lang, d, doc.as_ref(), "slug", d.b("slug"), slug, FOLLOW_SLUG));
    }
    rows
}

const NO_MARKS: &str = "Select a mark to set its type, weight and offset.";

/// The four sides of `group` with the button that links them: the job's `own`, starting from `start`, else the document's,
/// which take no input. A job on several documents has no document's values to show.
fn side_rows(
    lang: &str,
    d: &Dialog,
    doc: Option<&DocumentEdges>,
    group: &'static str,
    own: bool,
    start: [String; 4],
    follow: [Rule; 4],
) -> Vec<Param> {
    if !own && doc.is_none() {
        return Vec::new();
    }
    let text = |s: &str| tr(lang, s).to_owned();
    // A page of a document without facing pages has a left and a right side.
    let labels = if doc.is_none_or(|doc| doc.facing) { ["Top:", "Bottom:", "Inside:", "Outside:"] } else { ["Top:", "Bottom:", "Left:", "Right:"] };
    let documents = doc.map_or([0.0; 4], |doc| if group == "slug" { doc.slug } else { doc.bleed });
    let mut rows = Vec::with_capacity(5);
    for (at, label) in labels.into_iter().enumerate() {
        let side = SIDES[at];
        let row = if own {
            Param::new(format!("{group}{side}"), text(label), ParamKind::text(start[at].clone())).on_change(follow[at])
        } else {
            let shown = format_measure(documents[at], d.unit);
            let of = if group == "slug" { "documentSlug" } else { "documentBleed" };
            Param::new(format!("{of}{side}"), text(label), ParamKind::text(shown)).disabled()
        };
        let row = row.field_chars(MEASURE_CHARS);
        rows.push(if at % 2 == 1 { row.beside_previous() } else { row });
        if at == 1 {
            let link = link_row(text("Make all settings the same"), group);
            rows.push(if own { link } else { link.disabled() });
        }
    }
    rows
}

/// The button that links the sides of `group`. Linking them gives the others the top's value.
fn link_row(label: String, group: &'static str) -> Param {
    let key = format!("{group}Linked");
    let field = key.clone();
    let name = label.clone();
    Param::custom(key, label, move |ui, fields, _| {
        let linked = fields.bool(&field) == Some(true);
        let out = link_toggle(name.clone(), Bind::given(linked)).id_salt(field.clone()).show(ui);
        if let Some(next) = out.events.committed().copied().filter(|next| *next != linked) {
            fields.set(field.as_str(), next);
            if next {
                copy_side(fields, group, "Top");
            }
        }
        out.response.clone()
    })
    .hide_caption()
    .beside_previous()
}

/// Shows the rows over the draft in a dialog that is not made of them, and writes the edits back.
pub(super) fn show(ui: &mut Ui, d: &mut Dialog, lang: &str) {
    unlink_unequal(d);
    let rows = rows(lang, d);
    let mut fields = DialogFields::default();
    for row in &rows {
        match d.fields.get(&row.key) {
            Some(Value::Bool(on)) => fields.set(row.key.as_str(), *on),
            Some(Value::String(text)) => fields.set(row.key.as_str(), FieldValue::Text(text.clone())),
            _ => {}
        }
    }
    shown(d, &mut fields);
    // A default the draft lacks is no edit.
    open_fields(&rows, &mut fields);
    let out = ParamRows::new(tr(lang, "Marks and Bleeds").to_owned(), &rows, Bind::given(fields.clone())).show(ui);
    let Some(now) = out.values else { return };
    let before = d.clone();
    for (key, value) in now.iter().filter(|(key, value)| *key != ALL_MARKS && fields.get(key) != Some(*value)) {
        d.fields.insert(key.to_owned(), serde_json::to_value(value).unwrap_or_default());
    }
    if let Some(said) = announcement(lang, &before, d) {
        announce(ui.ctx(), said, Politeness::Polite);
    }
    ui.ctx().request_repaint();
}

/// What to say through the polite live region when an edit turned `before` into `after`: what changed away from the control
/// edited.
pub(super) fn announcement(lang: &str, before: &Dialog, after: &Dialog) -> Option<String> {
    let text = |s: &str| Some(tr(lang, s).to_owned());
    let changed = |key: &str| (before.b(key) != after.b(key)).then(|| after.b(key));
    match (changed("bleed"), changed("slug")) {
        (Some(true), _) => return text("Bleed fields show the document values"),
        (Some(false), _) => return text("Bleed fields are editable"),
        (_, Some(true)) if has_slug_sides(after) => return text("Slug fields are editable"),
        (_, Some(false)) if has_slug_sides(after) => return text("Slug fields show the document values"),
        _ => {}
    }
    let flipped = MARKS.iter().filter(|(field, _)| changed(field).is_some()).count();
    if flipped > 1 {
        let on = MARKS.iter().filter(|(field, _)| after.b(field)).count();
        return Some(tr(lang, "{count} marks on").replace("{count}", &on.to_string()));
    }
    match (any_mark(before), any_mark(after)) {
        (false, true) => text("Type, Weight and Offset available"),
        (true, false) => text(NO_MARKS),
        _ => None,
    }
}

/// Keeps the marks, bleed and slug of an export for the next one. Sides that are the document's are not kept, so the next
/// document shows its own; the others keep their unit.
pub(super) fn remember(d: &Dialog, kept: &mut crate::PdfExportSettings) {
    kept.marks_crop = d.b("marksCrop");
    kept.marks_bleed = d.b("marksBleed");
    kept.marks_registration = d.b("marksRegistration");
    kept.marks_color_bars = d.b("marksColorBars");
    kept.marks_page_info = d.b("marksPageInfo");
    kept.marks_type = d.s("marksType");
    kept.marks_weight = d.s("marksWeight");
    kept.marks_offset = d.m("marksOffset").map_or_else(|| d.s("marksOffset"), |points| format_measure(points, d.unit));
    kept.bleed = d.b("bleed");
    kept.slug = d.b("slug");
    let sides = |group: &str, own: bool| {
        let own = own_sides(d, group).filter(|_| own);
        own.map_or_else(Default::default, |sides| sides.map(|points| format_measure(points, d.unit)))
    };
    [kept.bleed_top, kept.bleed_bottom, kept.bleed_inside, kept.bleed_outside] = sides("bleed", !kept.bleed);
    let own_slug = slug_param(d).is_some_and(|slug| slug != true);
    [kept.slug_top, kept.slug_bottom, kept.slug_inside, kept.slug_outside] = sides("slug", own_slug);
}
