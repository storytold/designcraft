//! The framework forms of the text dialogs: Footnote Options, Paragraph Rules, Justification, Hyphenation Settings and New
//! Cross-Reference. Each form edits the draft the native body edits (the same `{prefix}{attribute}` fields over the same
//! `current` values) and leaves OK, Cancel, the live preview and every command to the existing controller, so documents,
//! undo and saved settings are what they were.
//!
//! The controls over the draft (`Attrs`, `number`, `measure`, `check`, `select_attr`, …) are shared with the paragraph
//! forms of `paragraph_forms`, and the Justification, Hyphenation and Paragraph Rules bodies take the prefix and the
//! resolved values the Paragraph Style Options sections use, so those sections can show the same bodies.
//!
//! A measure is a text field whose committed text is resolved with `parse_measure` and written back with
//! `format_measure` in the document's unit (the framework's number field reads decimal picas only and has no kind for
//! every unit the document offers), as the native spinner fields did.

use super::Dialog;
use super::framework::Form;
use crate::DesignApp;
use craft_behavior::{ColumnWidth, DisplayOrder, EditEvent, ItemSource, Mixed, Selection};
use craft_theme::variant::Tone;
use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::buttons::{Button, IconButton};
use craft_ui_widgets::choice::{Checkbox, Segmented};
use craft_ui_widgets::contract::Pages;
use craft_ui_widgets::contract::{
    Bind, Entry, Gap, LeastHeight, Pad, PopupKind, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
    Trigger,
};
use craft_ui_widgets::display::{Divider, Shade, Text};
use craft_ui_widgets::form::{Field, FieldGroup};
use craft_ui_widgets::layout::empty_cell;
use craft_ui_widgets::layout_components::{Grid, Row, Stack};
use craft_ui_widgets::list::{List, ListRow};
use craft_ui_widgets::menu::{Menu, MenuItem};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::runtime::env::{LengthUnits, UnitKind};
use craft_ui_widgets::style::SurfaceKind;
use craft_ui_widgets::text::{NumberField, StepArrows, TextField};
use craft_ui_widgets::value_drag::Slider;
use designcraft_geom::{Unit, format_measure, units::parse_measure};
use egui::Ui;
use serde_json::{Value, json};

/// Document › Footnote Options.
pub(crate) const FOOTNOTE_OPTIONS: Form = Form::new(footnote_options).opens_at_width();
/// Type › Paragraph Rules.
pub(crate) const PARAGRAPH_RULES: Form = Form::new(paragraph_rules);
/// Type › Justification.
pub(crate) const JUSTIFICATION: Form = Form::new(justification);
/// Type › Hyphenation Settings, with its live preview.
pub(crate) const HYPHENATION: Form = Form::new(hyphenation);
/// Type › Insert Cross-Reference.
pub(crate) const INSERT_XREF: Form = Form::new(insert_xref);
/// Type › Hyperlinks & Cross-References › Define Cross-Reference Format…
pub(crate) const XREF_FORMATS: Form = Form::new(xref_formats).width(700.0).opens_at_width();

// ---------------------------------------------------------------------------------------------------------------------
// Controls over the draft

/// Where a form reads and writes a group of attributes: an edit is stored in the draft as `{prefix}{key}`, and an
/// attribute not edited shows `base[key]` (`null` where the selected paragraphs differ).
#[derive(Clone, Copy)]
pub(super) struct Attrs<'a> {
    prefix: &'a str,
    base: &'a Value,
}

impl<'a> Attrs<'a> {
    pub(super) fn new(prefix: &'a str, base: &'a Value) -> Self {
        Attrs { prefix, base }
    }

    /// The draft field of attribute `key`.
    pub(super) fn field(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }

    /// The value shown for `key`: the edit, else the base value.
    pub(super) fn get(&self, d: &Dialog, key: &str) -> Value {
        d.fields.get(&self.field(key)).cloned().unwrap_or_else(|| self.base.get(key).cloned().unwrap_or(Value::Null))
    }

    /// Edits `key`; the value is the whole attribute.
    pub(super) fn set(&self, d: &mut Dialog, key: &str, value: Value) {
        d.fields.insert(self.field(key), value);
    }
}

/// The text a draft value shows in a text field (`Dialog::s`'s reading of it).
pub(super) fn text_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// What a number field holds: its range, the factor from the stored value to the shown one (100 for a fraction shown as
/// a percentage), whether it takes whole numbers only, and its unit text.
#[derive(Clone)]
pub(super) struct Spec {
    range: (f64, f64),
    scale: f64,
    whole: bool,
    unit: Option<String>,
    /// Emptying the field is an edit (an attribute that may be unset).
    clearable: bool,
}

impl Spec {
    /// Whole numbers from `least` to `most`.
    pub(super) fn whole(least: f64, most: f64) -> Self {
        Spec { range: (least, most), scale: 1.0, whole: true, unit: None, clearable: false }
    }

    /// Numbers from `least` to `most`.
    pub(super) fn real(least: f64, most: f64) -> Self {
        Spec { range: (least, most), scale: 1.0, whole: false, unit: None, clearable: false }
    }

    /// Shown `scale` times the stored value.
    pub(super) fn scaled(mut self, scale: f64) -> Self {
        self.scale = scale;
        self
    }

    /// Whether the field takes whole numbers only.
    pub(super) fn is_whole(&self) -> bool {
        self.whole
    }

    /// An emptied field reports an edit (`Some(None)`) instead of none.
    pub(super) fn clearable(mut self) -> Self {
        self.clearable = true;
        self
    }

    /// With `unit` after the number.
    pub(super) fn unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = Some(unit.into());
        self
    }
}

/// `body` under the side label `label`, which names it.
pub(super) fn field(ui: &mut Ui, label: &str, salt: &str, mut body: impl FnMut(&mut Ui)) {
    Field::new(label.to_owned()).id_salt(("text_form_field", salt.to_owned())).show(ui, |ui, _| body(ui));
}

/// A number field over `shown` (in stored units): the value stored after an edit that committed, kept inside the range.
/// The outer `Option` is the edit; the inner one is kept for callers that match `Some(Some(value))`.
pub(super) fn number_edit(ui: &mut Ui, salt: &str, label: &str, shown: Option<f64>, spec: &Spec, enabled: bool) -> Option<Option<f64>> {
    let scaled = shown.map(|v| v * spec.scale);
    let mut field = NumberField::new(label.to_owned(), Bind::given(scaled))
        .id_salt(("text_form_number", salt.to_owned()))
        .range(spec.range.0..=spec.range.1)
        .step(1.0)
        .step_arrows(StepArrows::Leading)
        .enabled(enabled);
    if spec.whole {
        field = field.snap_typed(true).fixed_decimals(0).commit_decimals(0);
    }
    // A points field reads a length typed in mm, cm, in or pt ("5mm").
    match spec.unit.as_deref() {
        Some("pt") => field = field.lengths(LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0)).max_decimals(3),
        Some(unit) => field = field.unit(unit.to_owned()),
        None => {}
    }
    let landed = field.show(ui).edit.events.landed().copied()?;
    match landed {
        Some(value) if value.is_finite() => {
            let value = value.clamp(spec.range.0, spec.range.1);
            // Adding 0.0 turns a rounded -0 into 0.
            let value = if spec.whole { value.round() + 0.0 } else { value };
            scaled.is_none_or(|before| (before - value).abs() > 1e-9).then_some(Some(value / spec.scale))
        }
        None if spec.clearable && scaled.is_some() => Some(None),
        _ => None,
    }
}

/// A number attribute: an edit is stored as the attribute's own number (an integer for a whole count).
pub(super) fn number(ui: &mut Ui, d: &mut Dialog, a: &Attrs, key: &str, label: &str, spec: &Spec, enabled: bool) {
    let shown = a.get(d, key).as_f64().filter(|v| v.is_finite());
    if let Some(edit) = number_edit(ui, &a.field(key), label, shown, spec, enabled) {
        let value = match edit {
            None => Value::Null,
            Some(value) if spec.whole && spec.scale == 1.0 => json!(value.max(0.0) as u64),
            Some(value) => json!(value),
        };
        a.set(d, key, value);
    }
}

/// A measure field over `shown` (points), in `unit`: the points stored after an edit that committed, kept inside
/// `range`. A text that is no measure leaves the value as it was.
pub(super) fn measure_edit(ui: &mut Ui, salt: &str, label: &str, shown: Option<f64>, unit: Unit, range: (f64, f64), enabled: bool) -> Option<f64> {
    let text = shown.map(|v| format_measure(v, unit)).unwrap_or_default();
    // The step halves before the field, as the number fields beside it have.
    let (mut stepped, mut ended) = (None, None);
    Row::new().id_salt(("text_form_measure_row", salt.to_owned())).show(ui, |ui, _| {
        let id = ui.make_persistent_id(("text_form_measure_steps", salt.to_owned()));
        stepped = crate::framework_transform::measure_steps(ui, id, label, unit, enabled);
        let out = TextField::new(label.to_owned(), Bind::given(text.clone()))
            .id_salt(("text_form_measure", salt.to_owned()))
            // As wide as the number fields it stands among.
            .width_chars(8)
            .limit(None::<usize>)
            .enabled(enabled)
            .show(ui);
        ended = match out.events.ended() {
            Some(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => Some(after.clone()),
            _ => None,
        };
    });
    if let Some(by) = stepped {
        let value = (shown.unwrap_or(0.0) + by).clamp(range.0, range.1);
        return shown.is_none_or(|before| (before - value).abs() > 1e-9).then_some(value);
    }
    let after = ended?;
    let value = parse_measure(&after, unit).ok().filter(|v| v.is_finite())?.clamp(range.0, range.1);
    shown.is_none_or(|before| (before - value).abs() > 1e-9).then_some(value)
}

/// A measure attribute, in points.
pub(super) fn measure(ui: &mut Ui, d: &mut Dialog, a: &Attrs, key: &str, label: &str, unit: Unit, enabled: bool) {
    let shown = a.get(d, key).as_f64().filter(|v| v.is_finite());
    if let Some(points) = measure_edit(ui, &a.field(key), label, shown, unit, (f64::MIN, f64::MAX), enabled) {
        a.set(d, key, json!(points));
    }
}

/// A text attribute, written to the draft as it is typed.
pub(super) fn text(ui: &mut Ui, d: &mut Dialog, a: &Attrs, key: &str, label: &str, enabled: bool) {
    let current = text_of(&a.get(d, key));
    let out = TextField::new(label.to_owned(), Bind::given(current.clone()))
        .id_salt(("text_form_text", a.field(key)))
        .limit(None::<usize>)
        .enabled(enabled)
        .show(ui);
    if let Some(next) = out.events.landed().filter(|next| **next != current).cloned() {
        a.set(d, key, json!(next));
    }
}

/// A flag attribute: a missing value is off.
pub(super) fn check(ui: &mut Ui, d: &mut Dialog, a: &Attrs, key: &str, label: &str, enabled: bool) {
    let current = a.get(d, key).as_bool().unwrap_or(false);
    let out = Checkbox::new(Bind::given(current)).label(label.to_owned()).id_salt(("text_form_check", a.field(key))).enabled(enabled).show(ui);
    if let Some(on) = out.events.committed().copied().filter(|on| *on != current) {
        a.set(d, key, json!(on));
    }
}

/// A flag attribute of paragraphs that may differ (`null`): it shows as mixed, and the first click sets it on (off where
/// the flag is on without a value, `default`).
pub(super) fn check_mixed(ui: &mut Ui, d: &mut Dialog, a: &Attrs, key: &str, label: &str, default: bool, enabled: bool) {
    let current = a.get(d, key);
    let mixed = current.is_null();
    let value = if mixed { Mixed::Mixed } else { Mixed::Same(current.as_bool().unwrap_or(false)) };
    let out = Checkbox::new(Bind::given(value)).label(label.to_owned()).id_salt(("text_form_check", a.field(key))).enabled(enabled).show(ui);
    if let Some(on) = out.events.committed().copied() {
        let on = if mixed && default { false } else { on };
        if mixed || Some(on) != current.as_bool() {
            a.set(d, key, json!(on));
        }
    }
}

/// A picker over `captions`, with entry `at` picked: the entry picked in this pass. `placeholder` shows while none is.
pub(super) fn select_at(
    ui: &mut Ui,
    salt: &str,
    label: &str,
    captions: &[String],
    at: Option<usize>,
    placeholder: Option<String>,
    enabled: bool,
) -> Option<usize> {
    let entries: Vec<Entry<usize>> = captions.iter().enumerate().map(|(i, caption)| Entry::new(i, caption.clone())).collect();
    let value = at.map_or(Mixed::Mixed, Mixed::Same);
    let mut picker =
        Select::new(label.to_owned(), Bind::given(value), &entries).keeps_name(true).id_salt(("text_form_select", salt.to_owned())).enabled(enabled);
    if let Some(placeholder) = placeholder.filter(|text| !text.is_empty()) {
        picker = picker.placeholder(placeholder);
    }
    picker.show(ui).events.committed().copied().filter(|picked| Some(*picked) != at)
}

/// A picker over a draft attribute, from `options` as (stored value, caption). A value none of them has shows as the
/// picker's placeholder; a mixed one (`null`) shows blank until a choice is made. The value picked in this pass.
pub(super) fn select_attr(ui: &mut Ui, d: &Dialog, a: &Attrs, key: &str, label: &str, options: &[(Value, String)], enabled: bool) -> Option<Value> {
    let current = a.get(d, key);
    let at = options.iter().position(|(value, _)| *value == current);
    let captions: Vec<String> = options.iter().map(|(_, caption)| caption.clone()).collect();
    let placeholder = if at.is_none() { current.as_str().map(str::to_owned) } else { None };
    let picked = select_at(ui, &a.field(key), label, &captions, at, placeholder, enabled)?;
    options.get(picked).map(|(value, _)| value.clone())
}

/// [`select_attr`] over string values, written to the draft.
pub(super) fn choice(ui: &mut Ui, d: &mut Dialog, a: &Attrs, key: &str, label: &str, options: &[(Value, String)], enabled: bool) {
    if let Some(value) = select_attr(ui, d, a, key, label, options, enabled) {
        a.set(d, key, value);
    }
}

/// The swatches a colour menu offers: the document's, after the text's own colour where the attribute has one, each shown
/// with its colour chip.
pub(super) struct Swatches<'a> {
    options: Vec<(Value, String)>,
    doc: Option<&'a designcraft_doc::Document>,
}

impl<'a> Swatches<'a> {
    /// The visible swatches of `doc`; `text_color` names the entry for the text's own colour when there is one.
    pub(super) fn new(doc: Option<&'a designcraft_doc::Document>, text_color: Option<String>) -> Self {
        let mut options = Vec::new();
        if let Some(caption) = text_color {
            options.push((json!(designcraft_doc::TEXT_COLOR), caption));
        }
        options.extend(doc.into_iter().flat_map(|doc| doc.swatches.iter().filter(|w| !w.hidden).map(|w| (json!(w.name), w.name.clone()))));
        Swatches { options, doc }
    }
}

impl<'a> Swatches<'a> {
    /// The visible swatches of `doc` after `first`, entries of the menu's own (a blank one, the text's own colour).
    pub(super) fn with_entries(doc: Option<&'a designcraft_doc::Document>, first: Vec<(Value, String)>) -> Self {
        let mut menu = Swatches::new(doc, None);
        menu.options.splice(0..0, first);
        menu
    }
}

/// A picker over the swatches of `menu` for the draft attribute `key`: the value picked in this pass.
pub(super) fn swatch_choice(ui: &mut Ui, d: &Dialog, a: &Attrs, key: &str, label: &str, menu: &Swatches, enabled: bool) -> Option<Value> {
    swatch_value(ui, &a.field(key), label, menu, &a.get(d, key), enabled)
}

/// A picker over the swatches of `menu` for `current`: the value picked in this pass.
pub(super) fn swatch_value(ui: &mut Ui, salt: &str, label: &str, menu: &Swatches, current: &Value, enabled: bool) -> Option<Value> {
    let current = current.clone();
    let at = menu.options.iter().position(|(value, _)| *value == current);
    let entries: Vec<Entry<usize>> = menu.options.iter().enumerate().map(|(i, (_, caption))| Entry::new(i, caption.clone())).collect();
    let chips: Vec<Option<(Option<egui::Color32>, Option<(egui::Color32, egui::Color32)>)>> = menu
        .options
        .iter()
        .map(|(value, _)| {
            let name = value.as_str().filter(|name| *name != designcraft_doc::TEXT_COLOR)?;
            menu.doc.map(|doc| crate::widgets::swatch_colors(doc, name, 1.0))
        })
        .collect();
    let mut picker = Select::new(label.to_owned(), Bind::given(at.map_or(Mixed::Mixed, Mixed::Same)), &entries)
        .keeps_name(true)
        .id_salt(("text_form_swatch", salt.to_owned()))
        .enabled(enabled)
        .picture(move |index: &usize, cx: &craft_ui_widgets::primitives::ContentPainterCx, rect: egui::Rect| {
            if let Some(Some((color, gradient))) = chips.get(*index) {
                crate::widgets::paint_chip(&cx.painter, rect, *color, *gradient);
            }
        });
    if let Some(name) = current.as_str().filter(|name| at.is_none() && !name.is_empty()) {
        picker = picker.placeholder(name.to_owned());
    }
    let picked = picker.show(ui).events.committed().copied().filter(|picked| Some(*picked) != at)?;
    menu.options.get(picked).map(|(value, _)| value.clone())
}

/// `options` as (stored value, caption in the interface language).
pub(super) fn captioned(lang: &str, options: &[(&str, &str)]) -> Vec<(Value, String)> {
    options.iter().map(|(value, caption)| (json!(value), crate::i18n::tr(lang, caption).to_string())).collect()
}

/// A strip of tabs over `current`: the tab picked in this pass.
pub(super) fn tabs(ui: &mut Ui, salt: &str, label: &str, current: &str, options: &[(&str, String)]) -> Option<String> {
    let entries: Vec<Entry<String>> = options.iter().map(|(id, caption)| Entry::new((*id).to_owned(), caption.clone())).collect();
    let out = Segmented::new(label.to_owned(), Bind::given(current.to_owned()), &entries).id_salt(("text_form_tabs", salt.to_owned())).show(ui);
    out.events.committed().cloned().filter(|next| next != current)
}

/// A message under a form: in the bad tone for a refusal, muted otherwise.
pub(super) fn message(ui: &mut Ui, text: &str, bad: bool) {
    let text = Text::new(text.to_owned());
    if bad {
        text.tone(Tone::Bad).show(ui)
    } else {
        text.shade(Shade::Muted).show(ui)
    };
}

/// A line of text.
pub(super) fn line(ui: &mut Ui, text: &str) {
    Text::new(text.to_owned()).show(ui);
}

/// A bold heading over a group of controls.
pub(super) fn heading(ui: &mut Ui, text: &str) {
    Text::new(text.to_owned()).role(craft_ui_widgets::style::TypeRole::BodyStrong).show(ui);
}

/// A push button; whether it was clicked.
pub(super) fn push(ui: &mut Ui, salt: &str, label: &str, enabled: bool) -> bool {
    craft_ui_widgets::buttons::Button::new(label.to_owned()).id_salt(("text_form_button", salt.to_owned())).enabled(enabled).show(ui).clicked()
}

/// A picker over `options` as (value, caption) for the current `value`; the value picked in this pass. A value none of them
/// has shows as the placeholder.
pub(super) fn pick(ui: &mut Ui, salt: &str, label: &str, value: &str, options: &[(String, String)], enabled: bool) -> Option<String> {
    let captions: Vec<String> = options.iter().map(|(_, caption)| caption.clone()).collect();
    let at = options.iter().position(|(v, _)| v == value);
    let placeholder = at.is_none().then(|| value.to_owned());
    let picked = select_at(ui, salt, label, &captions, at, placeholder, enabled)?;
    options.get(picked).map(|(v, _)| v.clone())
}

/// A check box over a flag that may be unset or mixed (`None`: it shows mixed, and a click sets it on): the state clicked to.
pub(super) fn toggle(ui: &mut Ui, salt: &str, label: &str, value: Option<bool>, enabled: bool) -> Option<bool> {
    let shown = value.map_or(Mixed::Mixed, Mixed::Same);
    let out = Checkbox::new(Bind::given(shown)).label(label.to_owned()).id_salt(("text_form_toggle", salt.to_owned())).enabled(enabled).show(ui);
    out.events.committed().copied().filter(|next| Some(*next) != value)
}

/// A short text that is committed, not typed through: its value when committed.
pub(crate) fn committed_text(ui: &mut Ui, salt: &str, label: &str, current: &str, enabled: bool) -> Option<String> {
    let out = TextField::new(label.to_owned(), Bind::given(current.to_owned()))
        .id_salt(("text_form_commit", salt.to_owned()))
        .limit(None::<usize>)
        .enabled(enabled)
        .show(ui);
    out.events.committed().cloned().filter(|next| next != current)
}

/// The rows of a pick list: their captions.
struct Rows(Vec<String>);

impl DisplayOrder<usize> for Rows {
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
        self.0.get(at).map(|caption| std::borrow::Cow::Borrowed(caption.as_str()))
    }
}

impl ItemSource<usize> for Rows {}

/// The least height of a list well: a few rows, as a list of styles or fonts has in InDesign.
const LIST_LEAST_HEIGHT: f32 = 96.0;

/// The widths of New Cross-Reference's two lists.
const XREF_COLUMNS: &[ColumnWidth] = &[ColumnWidth::Fixed(250.0), ColumnWidth::Fixed(250.0)];

/// The least height of New Cross-Reference's lists, which show many styles and paragraphs.
const XREF_LIST_LEAST_HEIGHT: f32 = 200.0;

/// A list of `items` of which one is picked, at most `max_rows` tall: the row picked in this pass.
pub(super) fn pick_list(ui: &mut Ui, salt: &str, label: &str, items: &[String], current: Option<usize>, max_rows: usize) -> Option<usize> {
    pick_list_at_least(ui, salt, label, items, current, max_rows, LIST_LEAST_HEIGHT)
}

/// [`pick_list`] with a well that is at least `least` tall.
fn pick_list_at_least(ui: &mut Ui, salt: &str, label: &str, items: &[String], current: Option<usize>, max_rows: usize, least: f32) -> Option<usize> {
    let rows = Rows(items.to_vec());
    let mut selected = current.map_or_else(Selection::default, Selection::single);
    // The list sits in a well that keeps its room when the list is empty, so a list with nothing in it still shows where
    // its rows go.
    Row::new().id_salt(("text_form_list_room", salt.to_owned())).fill_width().least_height(LeastHeight::Points(least)).show(ui, |ui, _| {
        Stack::new().id_salt(("text_form_list_well", salt.to_owned())).surface(SurfaceKind::Well).fill().show(ui, |ui, _| {
            let _shown = List::<usize>::new(label.to_owned())
                .id_salt(("text_form_list", salt.to_owned()))
                .select(SelectMode::Single)
                .arrows_select(true)
                .max_rows(u16::try_from(max_rows).unwrap_or(u16::MAX))
                .sizing(Sizing::FillWidth)
                .selection(Bind::bound(&mut selected))
                .show_items(ui, &rows, &mut |at, _| ListRow::new(rows.0.get(*at).cloned().unwrap_or_default()));
        });
    });
    selected.items.first().copied().filter(|at| Some(*at) != current)
}

// ---------------------------------------------------------------------------------------------------------------------
// Footnote Options

/// The names of the document's styles, character (with [No Character Style] first) or paragraph, as (name, caption).
fn style_options(app: &DesignApp, character: bool) -> Vec<(Value, String)> {
    let lang = app.ui.language.as_str();
    let mut names: Vec<String> = app
        .session
        .active()
        .map(|st| {
            if character {
                st.doc.styles.character.iter().map(|s| s.name.clone()).collect()
            } else {
                st.doc.styles.paragraph.iter().map(|s| s.name.clone()).collect()
            }
        })
        .unwrap_or_default();
    if character && !names.iter().any(|n| n == designcraft_doc::NO_CHAR_STYLE) {
        names.insert(0, designcraft_doc::NO_CHAR_STYLE.to_owned());
    }
    names.into_iter().map(|name| (json!(name), crate::i18n::style_name(lang, &name).to_string())).collect()
}

fn footnote_options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let lang = lang.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let none = Value::Null;
    let a = Attrs::new("", &none);
    let tab = if d.s("tab") == "layout" { "layout" } else { "numbering" };
    let tab_list = [("numbering", tr("Numbering and Formatting")), ("layout", tr("Layout"))];
    let styles = captioned(
        lang,
        &[
            ("arabic", "1, 2, 3, 4..."),
            ("upperRoman", "I, II, III, IV..."),
            ("lowerRoman", "i, ii, iii, iv..."),
            ("upperLetters", "A, B, C, D..."),
            ("lowerLetters", "a, b, c, d..."),
            ("arabicLeadingZero", "01, 02, 03..."),
            ("symbols", "*, †, ‡, §..."),
            ("kanji", "一, 二, 三, 四..."),
            (super::CUSTOM_MARKS, "Custom…"),
        ],
    );
    let restarts = captioned(lang, &[("never", "Never (continuous)"), ("page", "Page"), ("spread", "Spread"), ("section", "Section")]);
    let affixes = captioned(lang, &[("none", "None"), ("reference", "Footnote Reference"), ("text", "Footnote Text"), ("both", "Both")]);
    let positions = captioned(
        lang,
        &[
            ("superscript", "Apply Superscript"),
            ("subscript", "Apply Subscript"),
            ("normal", "Apply Normal"),
            ("otSuperscript", "OpenType Superscript"),
        ],
    );
    let baselines = captioned(
        lang,
        &[
            ("ascent", "Ascent"),
            ("capHeight", "Cap Height"),
            ("leading", "Leading"),
            ("xHeight", "x Height"),
            ("emboxHeight", "Em Box Height"),
            ("fixed", "Fixed"),
        ],
    );
    let char_styles = style_options(app, true);
    let para_styles = style_options(app, false);
    let swatches: Vec<(Value, String)> =
        app.session.active().map(|st| st.doc.swatches.iter().map(|s| (json!(s.name), s.name.clone())).collect()).unwrap_or_default();
    let custom = d.s("style") == super::CUSTOM_MARKS;
    if custom {
        super::drop_unusable_mark_styles(app, d);
        start_custom_marks(d);
    }
    Stack::new().id_salt("footnote_options").fill_width().show(ui, |ui, _| {
        if let Some(next) = tabs(ui, "footnote", &tr("Footnote Options"), tab, &tab_list) {
            d.fields.insert("tab".into(), json!(next));
        }
        // The dialog keeps one size whichever page is shown, from when it opens: the pages take turns in one place as
        // large as the largest (Numbering and Formatting with and without the custom marks, and Layout), so a tab switch
        // or Custom… moves neither OK nor Cancel. The marks scroll in a place of their own, so adding marks doesn't
        // either; in a window too small for the pages, the pages scroll and OK and Cancel stay in view.
        let current = if tab == "layout" { FootnotePage::Layout } else { FootnotePage::Numbering { custom } };
        Stack::new().id_salt("footnote_options_scroll").fill_width().scroll(Scroll::vertical()).room_height(FOOTNOTE_PAGE_MOST).show(ui, |ui, _| {
            Pages::new("footnote_options_pages", &FOOTNOTE_PAGES, &current).show(ui, |ui, page| match *page {
                FootnotePage::Layout => {
                    GroupBox::new(tr("Spacing Options"), None).id_salt("footnote_spacing_box").show(ui, |ui, _| {
                        FieldGroup::new(tr("Spacing Options")).id_salt("footnote_spacing").show(ui, |ui, _| {
                            for (key, caption) in
                                [("spaceBefore", "Minimum Space Before First Footnote:"), ("spaceBetween", "Space Between Footnotes:")]
                            {
                                field(ui, &tr(caption), key, |ui| text(ui, d, &a, key, &tr(caption), true));
                            }
                        });
                    });
                    GroupBox::new(tr("First Baseline"), None).id_salt("footnote_baseline_box").show(ui, |ui, _| {
                        FieldGroup::new(tr("First Baseline")).id_salt("footnote_baseline").show(ui, |ui, _| {
                            field(ui, &tr("Offset:"), "firstBaseline", |ui| choice(ui, d, &a, "firstBaseline", &tr("Offset:"), &baselines, true));
                            field(ui, &tr("Min:"), "firstBaselineMin", |ui| text(ui, d, &a, "firstBaselineMin", &tr("Min:"), true));
                        });
                    });
                    check(ui, d, &a, "spanColumns", &tr("Span Footnotes Across Columns"), true);
                    GroupBox::new(tr("Rule Above"), None).id_salt("footnote_rule_box").show(ui, |ui, _| {
                        check(ui, d, &a, "rule.on", &tr("Rule On"), true);
                        FieldGroup::new(tr("Rule Above")).id_salt("footnote_rule").show(ui, |ui, _| {
                            field(ui, &tr("Weight:"), "rule.weight", |ui| text(ui, d, &a, "rule.weight", &tr("Weight:"), true));
                            field(ui, &tr("Color:"), "rule.color", |ui| choice(ui, d, &a, "rule.color", &tr("Color:"), &swatches, true));
                            for (key, caption) in [("rule.width", "Width:"), ("rule.offset", "Offset:"), ("rule.leftIndent", "Left Indent:")] {
                                field(ui, &tr(caption), key, |ui| text(ui, d, &a, key, &tr(caption), true));
                            }
                        });
                    });
                }
                FootnotePage::Numbering { custom } => {
                    // One group over the three boxes: their labels share one column, so the fields line up from box to box.
                    FieldGroup::new(tr("Numbering and Formatting")).id_salt("footnote_fields").show(ui, |ui, _| {
                        GroupBox::new(tr("Numbering"), None).id_salt("footnote_numbering_box").show(ui, |ui, _| {
                            field(ui, &tr("Style:"), "style", |ui| choice(ui, d, &a, "style", &tr("Style:"), &styles, true));
                            field(ui, &tr("Start at:"), "startAt", |ui| text(ui, d, &a, "startAt", &tr("Start at:"), true));
                            field(ui, &tr("Restart Numbering Every:"), "restart", |ui| {
                                choice(ui, d, &a, "restart", &tr("Restart Numbering Every:"), &restarts, true)
                            });
                            field(ui, &tr("Show Prefix/Suffix in:"), "affixIn", |ui| {
                                choice(ui, d, &a, "affixIn", &tr("Show Prefix/Suffix in:"), &affixes, true)
                            });
                            for (key, caption) in [("prefix", "Prefix:"), ("suffix", "Suffix:")] {
                                field(ui, &tr(caption), key, |ui| text(ui, d, &a, key, &tr(caption), true));
                            }
                        });
                        if custom {
                            custom_marks(ui, d, &a, lang, &char_styles);
                        }
                        GroupBox::new(tr("Footnote Reference Number in Text"), None).id_salt("footnote_reference_box").show(ui, |ui, _| {
                            field(ui, &tr("Position:"), "refPosition", |ui| choice(ui, d, &a, "refPosition", &tr("Position:"), &positions, true));
                            field(ui, &tr("Character Style:"), "refCharStyle", |ui| {
                                choice(ui, d, &a, "refCharStyle", &tr("Character Style:"), &char_styles, true)
                            });
                        });
                        GroupBox::new(tr("Footnote Formatting"), None).id_salt("footnote_formatting_box").show(ui, |ui, _| {
                            field(ui, &tr("Paragraph Style:"), "paraStyle", |ui| {
                                choice(ui, d, &a, "paraStyle", &tr("Paragraph Style:"), &para_styles, true)
                            });
                            field(ui, &tr("Separator:"), "separator", |ui| text(ui, d, &a, "separator", &tr("Separator:"), true));
                        });
                    });
                }
            });
        });
    });
    None
}

/// Footnote Options' pages: Layout, and Numbering and Formatting with or without the custom marks.
#[derive(Clone, Copy, Hash, PartialEq)]
enum FootnotePage {
    Numbering { custom: bool },
    Layout,
}

/// Every page of Footnote Options, so the place they share is as large as the largest from the first frame.
const FOOTNOTE_PAGES: [FootnotePage; 3] = [FootnotePage::Numbering { custom: false }, FootnotePage::Numbering { custom: true }, FootnotePage::Layout];
/// The most height the pages take before they scroll.
const FOOTNOTE_PAGE_MOST: f32 = 560.0;
/// The height of the custom marks' rows; more rows than fit scroll.
const MARK_ROWS_ROOM: f32 = 120.0;

/// Custom… numbering starts with one row of marks, and a row without a character style has none: set up before the pages
/// show, which only read the draft (a page measured while hidden changes nothing).
fn start_custom_marks(d: &mut Dialog) {
    if d.n("markCount").unwrap_or(0.0) < 1.0 {
        super::add_mark_row(d);
    }
    let n = d.n("markCount").unwrap_or(0.0).clamp(0.0, designcraft_doc::MAX_CUSTOM_MARKS as f64) as usize;
    for i in 0..n {
        let style_key = format!("mark.{i}.charStyle");
        if d.s(&style_key).is_empty() {
            d.fields.insert(style_key, json!(designcraft_doc::NO_CHAR_STYLE));
        }
    }
}

/// Footnote Options › Custom: one row per mark (its text and character style, and − to remove it), Add Mark, what follows
/// the last mark, and the first footnotes' marks as they will read.
fn custom_marks(ui: &mut Ui, d: &mut Dialog, a: &Attrs, lang: &str, char_styles: &[(Value, String)]) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let max = designcraft_doc::MAX_CUSTOM_MARKS;
    // At least one row ([`start_custom_marks`] adds it; a page measured before Custom… is chosen has none yet).
    let n = (d.n("markCount").unwrap_or(0.0).clamp(0.0, max as f64) as usize).max(1);
    let afters = captioned(
        lang,
        &[("double", "Double Them (**, ††)"), ("repeat", "Repeat Them"), ("counter", "Add a Count (*2, †2)"), ("numbers", "Then Numbers (1, 2, 3)")],
    );
    GroupBox::new(tr("Custom Marks"), None).id_salt("footnote_marks_box").show(ui, |ui, _| {
        let mut remove = None;
        // The rows scroll in a place of one height, so adding a mark changes the dialog's size no more than its tabs do;
        // each row keeps its remove button (unavailable while it is the only one), so the second row adds no width, and the
        // bar shows over the rows while they overflow, taking no width from them.
        Row::new().id_salt("footnote_mark_rows_room").fill_width().least_height(LeastHeight::Points(MARK_ROWS_ROOM)).show(ui, |ui, _| {
            Stack::new().id_salt("footnote_mark_rows").fill_width().scroll(Scroll::vertical().overlay().at_rest()).room_height(MARK_ROWS_ROOM).show(
                ui,
                |ui, _| {
                    for i in 0..n {
                        let text_key = format!("mark.{i}.text");
                        let style_key = format!("mark.{i}.charStyle");
                        Row::new().id_salt(("footnote_mark", i)).show(ui, |ui, _| {
                            let current = d.s(&text_key);
                            let out = TextField::new(tr("Mark"), Bind::given(current.clone()))
                                .id_salt(("footnote_mark_text", i))
                                .limit(Some(designcraft_doc::MAX_MARK_CHARS))
                                .show(ui);
                            if let Some(next) = out.events.landed().filter(|next| **next != current).cloned() {
                                d.fields.insert(text_key.clone(), json!(next));
                            }
                            choice(ui, d, a, &style_key, &tr("Character Style:"), char_styles, true);
                            if push(ui, &format!("footnote_mark_remove_{i}"), &tr("Remove this mark"), n > 1) {
                                remove = Some(i);
                            }
                        });
                    }
                },
            );
        });
        if let Some(r) = remove {
            super::remove_mark_row(d, r);
        }
        if push(ui, "footnote_mark_add", &tr("Add Mark"), n < max) {
            super::add_mark_row(d);
        }
        FieldGroup::new(tr("Custom Marks")).id_salt("footnote_marks_after").show(ui, |ui, _| {
            field(ui, &tr("After the Last Mark:"), "marksAfter", |ui| choice(ui, d, a, "marksAfter", &tr("After the Last Mark:"), &afters, true));
        });
        let preview = super::marks_preview(d);
        if !preview.is_empty() {
            line(ui, &format!("{} {}", tr("Preview:"), preview.join("  ")));
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------------
// Paragraph Rules

fn paragraph_rules(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let current = d.fields.get("current").cloned().unwrap_or_default();
    rules_form(app, ui, d, "", &current);
    None
}

/// Paragraph Rules (the dialog, and the Paragraph Style Options section): Rule Above or Rule Below, chosen at the top.
/// `current` holds the resolved `ruleAbove` and `ruleBelow`; each edit is stored as `{prefix}{rule}.{field}`, so OK changes
/// only the fields edited.
pub(crate) fn rules_form(app: &DesignApp, ui: &mut Ui, d: &mut Dialog, prefix: &str, current: &Value) {
    use designcraft_doc::StrokeType;
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let (h_units, v_units) =
        app.session.active().map(|st| (st.doc.settings.horizontal_units, st.doc.settings.vertical_units)).unwrap_or((Unit::Points, Unit::Points));
    let which = if d.s("rule") == "ruleBelow" { "ruleBelow" } else { "ruleAbove" };
    let base = current.get(which).cloned().unwrap_or(Value::Null);
    let rule_prefix = format!("{prefix}{which}.");
    let a = Attrs::new(&rule_prefix, &base);
    let on = a.get(d, "on").as_bool().unwrap_or(false);
    let kind: StrokeType = serde_json::from_value(a.get(d, "type")).unwrap_or_default();
    let doc = app.session.active().map(|st| &st.doc);
    let rules: Vec<(Value, String)> = super::RULES.iter().map(|(value, caption)| (json!(value), tr(caption))).collect();
    // The built-in types, then the document's own stroke styles.
    let mut types: Vec<StrokeType> = super::rule_types();
    types.extend(doc.map(|doc| doc.stroke_styles.iter().map(|s| StrokeType::Style { name: s.name.clone() }).collect::<Vec<_>>()).unwrap_or_default());
    let type_captions: Vec<String> = types
        .iter()
        .map(|k| match k {
            StrokeType::Style { name } => name.clone(),
            k => tr(k.label()),
        })
        .collect();
    let type_at = types
        .iter()
        .position(|k| std::mem::discriminant(k) == std::mem::discriminant(&kind) && !matches!(k, StrokeType::Style { .. }))
        .or_else(|| types.iter().position(|k| *k == kind));
    let colors = Swatches::new(doc.map(|d| &**d), Some(tr("Text Color")));
    let swatches = Swatches::new(doc.map(|d| &**d), None);
    let gaps = !matches!(kind, StrokeType::Solid);
    let gap_color = a.get(d, "gapColor").as_str().unwrap_or(designcraft_color::swatch::NONE).to_owned();
    let widths = [(json!(true), tr("Column")), (json!(false), tr("Text"))];
    let tint = |value: Value| value.as_f64().map(|t| (t * 100.0).round() / 100.0);
    Stack::new().id_salt(("paragraph_rules", prefix.to_owned())).fill_width().show(ui, |ui, _| {
        Row::new().id_salt("paragraph_rules_which").show(ui, |ui, _| {
            let at = rules.iter().position(|(value, _)| *value == json!(which));
            let captions: Vec<String> = rules.iter().map(|(_, caption)| caption.clone()).collect();
            if let Some(picked) = select_at(ui, "rule_which", &tr("Rule:"), &captions, at, None, true)
                && let Some((value, _)) = rules.get(picked)
            {
                d.fields.insert("rule".into(), value.clone());
            }
            check(ui, d, &a, "on", &tr("Rule On"), true);
        });
        // Two columns of paired fields, as the native dialog's: Weight beside Type, Color beside Tint, Gap Color beside
        // Gap Tint, Width beside Offset and Left beside Right Indent. Each column lines up its own labels.
        Row::new().id_salt(("paragraph_rules_columns", which)).fill_width().gap(Gap::Section).show(ui, |ui, _| {
            FieldGroup::new(tr("Paragraph Rules")).id_salt(("paragraph_rules_fields", which)).show(ui, |ui, _| {
                field(ui, &tr("Weight:"), "weight", |ui| number(ui, d, &a, "weight", &tr("Weight:"), &Spec::real(0.0, 1000.0).unit("pt"), on));
                field(ui, &tr("Color:"), "color", |ui| {
                    if let Some(picked) = swatch_choice(ui, d, &a, "color", &tr("Color:"), &colors, on) {
                        a.set(d, "color", picked);
                    }
                });
                // A solid rule has no gaps.
                field(ui, &tr("Gap Color:"), "gapColor", |ui| {
                    // A rule with no gap colour has [None] there, as the rule is drawn.
                    if let Some(picked) = swatch_value(ui, &a.field("gapColor"), &tr("Gap Color:"), &swatches, &json!(gap_color), on && gaps) {
                        a.set(d, "gapColor", picked);
                    }
                });
                field(ui, &tr("Width:"), "columnWidth", |ui| {
                    let column = a.get(d, "columnWidth").as_bool().unwrap_or(true);
                    let at = Some(usize::from(!column));
                    let captions: Vec<String> = widths.iter().map(|(_, caption)| caption.clone()).collect();
                    if let Some(picked) = select_at(ui, &a.field("columnWidth"), &tr("Width:"), &captions, at, None, on) {
                        a.set(d, "columnWidth", json!(picked == 0));
                    }
                });
                field(ui, &tr("Left Indent:"), "leftIndent", |ui| measure(ui, d, &a, "leftIndent", &tr("Left Indent:"), h_units, on));
            });
            FieldGroup::new(tr("Paragraph Rules")).id_salt(("paragraph_rules_fields_paired", which)).show(ui, |ui, _| {
                field(ui, &tr("Type:"), "type", |ui| {
                    if let Some(picked) = select_at(ui, &a.field("type"), &tr("Type:"), &type_captions, type_at, None, on)
                        && let Some(kind) = types.get(picked)
                    {
                        a.set(d, "type", serde_json::to_value(kind).unwrap_or_default());
                    }
                });
                field(ui, &tr("Tint:"), "tint", |ui| {
                    let shown = tint(a.get(d, "tint"));
                    if let Some(Some(v)) =
                        number_edit(ui, &a.field("tint"), &tr("Tint:"), shown, &Spec::whole(0.0, 100.0).scaled(100.0).unit("%"), on)
                    {
                        a.set(d, "tint", json!(v.clamp(0.0, 1.0)));
                    }
                });
                field(ui, &tr("Gap Tint:"), "gapTint", |ui| {
                    // A full gap tint is left out of the rule's JSON: it reads 100%.
                    let shown = Some(a.get(d, "gapTint").as_f64().unwrap_or(1.0));
                    let enabled = on && gaps && gap_color != designcraft_color::swatch::NONE;
                    if let Some(Some(v)) =
                        number_edit(ui, &a.field("gapTint"), &tr("Gap Tint:"), shown, &Spec::whole(0.0, 100.0).scaled(100.0).unit("%"), enabled)
                    {
                        a.set(d, "gapTint", json!(v.clamp(0.0, 1.0)));
                    }
                });
                field(ui, &tr("Offset:"), "offset", |ui| measure(ui, d, &a, "offset", &tr("Offset:"), v_units, on));
                field(ui, &tr("Right Indent:"), "rightIndent", |ui| measure(ui, d, &a, "rightIndent", &tr("Right Indent:"), h_units, on));
            });
        });
        if which == "ruleAbove" {
            check(ui, d, &a, "keepInFrame", &tr("Keep In Frame"), on);
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------------
// Justification

fn justification(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let current = d.fields.get("current").cloned().unwrap_or_default();
    justification_form(&app.ui.language, ui, d, "", &current);
    None
}

/// The Justification controls (the Justification dialog, and the Paragraph Style Options section). `current` holds the
/// resolved paragraph attributes, `null` where the selected paragraphs differ (the field shows empty); each edit is stored
/// as `{prefix}{attribute}`, so OK changes only the fields edited.
pub(crate) fn justification_form(lang: &str, ui: &mut Ui, d: &mut Dialog, prefix: &str, current: &Value) {
    let a = Attrs::new(prefix, current);
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let single_words: Vec<(Value, String)> = super::SINGLE_WORD_CHOICES.iter().map(|(value, caption)| (json!(value), tr(caption))).collect();
    Stack::new().id_salt(("justification_form", prefix.to_owned())).fill_width().show(ui, |ui, _| {
        // The spacing table, as the native dialog's: Minimum, Desired and Maximum across, one row each for Word
        // Spacing, Letter Spacing and Glyph Scaling, so the three values of a row compare side by side. Each field is
        // named by its column's caption with the colon a field caption has; the row's caption stands before them.
        const SPACING: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content, ColumnWidth::Content, ColumnWidth::Content];
        const COLUMNS: [(&str, &str); 3] = [("Min", "Minimum"), ("Desired", "Desired"), ("Max", "Maximum")];
        Grid::new(SPACING).id_salt(("justification_spacing", prefix.to_owned())).show(ui, |ui, _| {
            empty_cell(ui);
            for (_, caption) in COLUMNS {
                Text::new(tr(caption)).shade(Shade::Muted).show(ui);
            }
            for (label, stem, (least, most)) in super::JUSTIFY_ROWS {
                Text::new(format!("{}:", tr(label))).show(ui);
                for (suffix, caption) in COLUMNS {
                    let key = format!("{stem}{suffix}");
                    let name = format!("{}:", tr(caption));
                    let spec = Spec::whole(least, most).scaled(100.0).unit("%");
                    number(ui, d, &a, &key, &name, &spec, true);
                }
            }
        });
        FieldGroup::new(tr("Justification")).id_salt(("justification_options", prefix.to_owned())).show(ui, |ui, _| {
            field(ui, &tr("Auto Leading:"), "autoLeading", |ui| {
                let spec = Spec::whole(super::AUTO_LEADING_RANGE.0, super::AUTO_LEADING_RANGE.1).scaled(100.0).unit("%");
                number(ui, d, &a, "autoLeading", &tr("Auto Leading:"), &spec, true);
            });
            field(ui, &tr("Single Word Justification:"), "singleWordJustify", |ui| {
                // Mixed (null) shows blank until a choice is made.
                if let Some(picked) = select_attr(ui, d, &a, "singleWordJustify", &tr("Single Word Justification:"), &single_words, true) {
                    // The paragraphs' own choice is no edit, so OK adds no undo step for it.
                    let key = a.field("singleWordJustify");
                    if current["singleWordJustify"] == picked {
                        d.fields.remove(&key);
                    } else {
                        d.fields.insert(key, picked);
                    }
                }
            });
            field(ui, &tr("Composer:"), "composer", |ui| {
                // InDesign's Composer list: the Paragraph and Single-line Composers and their World-Ready forms, each
                // setting `composer` and `worldReady`. Mixed (null) selects none; a Japanese composer keeps its kind.
                let entries = crate::panels::properties::composer_entries(&a.get(d, "composer"), &a.get(d, "worldReady"));
                let captions: Vec<String> = entries.iter().map(|entry| tr(entry.0)).collect();
                let at = entries.iter().position(|entry| entry.1);
                let picked = select_at(ui, &a.field("composer"), &tr("Composer:"), &captions, at, None, true);
                if let Some(Value::Object(set)) = picked.and_then(|at| entries.get(at)).map(|entry| entry.2.clone()) {
                    for (key, value) in set {
                        a.set(d, &key, value);
                    }
                }
            });
        });
        for (caption, key, label, default) in [
            ("Insert Kashidas:", "kashidas", "In justified Arabic text", true),
            ("Korean Line Breaks:", "koreanCharBreaks", "Between syllables (not only at spaces)", false),
        ] {
            Row::new().id_salt(("justification_flag", key)).show(ui, |ui, _| {
                Text::new(tr(caption)).show(ui);
                check_mixed(ui, d, &a, key, &tr(label), default, true);
            });
        }
        if let Some(error) = d.fields.get("justifyError").and_then(Value::as_str).map(str::to_owned) {
            message(ui, &error, true);
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------------
// Hyphenation Settings

fn hyphenation(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let current = d.fields.get("current").cloned().unwrap_or_default();
    let units = app.session.active().map_or(Unit::Picas, |st| st.doc.settings.horizontal_units);
    let lang = app.ui.language.clone();
    let none = Value::Null;
    let preview = Attrs::new("", &none);
    Stack::new().id_salt("hyphenation").fill_width().show(ui, |ui, _| {
        Row::new().id_salt("hyphenation_body").fill_width().show(ui, |ui, _| {
            Stack::new().id_salt("hyphenation_options").show(ui, |ui, _| hyphenation_form(&lang, ui, d, "", &current, units));
            check(ui, d, &preview, "preview", crate::i18n::tr(&lang, "Preview"), true);
        });
        super::hyphenation_preview(app, d);
        if let Some(status) = d.fields.get("status").and_then(Value::as_str).map(str::to_owned) {
            message(ui, crate::i18n::tr(&lang, &status), true);
        }
    });
    None
}

/// Hyphenation Settings: Hyphenate; Words with at Least, After First and Before Last (letters), Hyphen Limit (hyphens) and
/// Hyphenation Zone; the Better Spacing to Fewer Hyphens slider (0 to 10, as InDesign's hyphen weight); Hyphenate
/// Capitalized Words, Last Word and Across Column. Edited fields are stored as `{prefix}{key}`; the others show `current` (a
/// mixed value is `null` and shows blank). The Hyphenation dialog and Paragraph Style Options › Hyphenation both use it.
pub(crate) fn hyphenation_form(lang: &str, ui: &mut Ui, d: &mut Dialog, prefix: &str, current: &Value, units: Unit) {
    let a = Attrs::new(prefix, current);
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    Stack::new().id_salt(("hyphenation_form", prefix.to_owned())).show(ui, |ui, _| {
        check_mixed(ui, d, &a, "hyphenate", &tr("Hyphenate"), false, true);
        FieldGroup::new(tr("Hyphenation Settings")).id_salt(("hyphenation_fields", prefix.to_owned())).show(ui, |ui, _| {
            // InDesign's ranges.
            for (caption, key, unit, most) in [
                ("Words with at Least:", "hyphMinWord", "letters", 25.0),
                ("After First:", "hyphAfterFirst", "letters", 15.0),
                ("Before Last:", "hyphBeforeLast", "letters", 15.0),
                ("Hyphen Limit:", "hyphLimit", "hyphens", 25.0),
            ] {
                let least = if key == "hyphLimit" { 0.0 } else { 1.0 };
                field(ui, &tr(caption), key, |ui| number(ui, d, &a, key, &tr(caption), &Spec::whole(least, most).unit(tr(unit)), true));
            }
            field(ui, &tr("Hyphenation Zone:"), "hyphZone", |ui| {
                let shown = a.get(d, "hyphZone").as_f64().filter(|v| v.is_finite());
                if let Some(points) = measure_edit(ui, &a.field("hyphZone"), &tr("Hyphenation Zone:"), shown, units, (0.0, 8640.0), true) {
                    a.set(d, "hyphZone", json!(points));
                }
            });
        });
        // Better Spacing to Fewer Hyphens, in InDesign's eleven steps. Mixed across the selection: no knob until a click or
        // a drag sets every paragraph to that step.
        Row::new().id_salt(("hyphenation_weight", prefix.to_owned())).show(ui, |ui, _| {
            Text::new(tr("Better Spacing")).show(ui);
            let weight = a.get(d, "hyphWeight").as_f64();
            let step = weight.map(|w| (w * 10.0).round().clamp(0.0, 10.0));
            let value = step.map_or(Mixed::Mixed, Mixed::Same);
            let out = Slider::new(Bind::given(value), 0.0..=10.0)
                .step(1.0)
                .ticks(10)
                .label(tr("Hyphenation Weight"))
                .id_salt(("hyphenation_slider", prefix.to_owned()))
                .show(ui);
            if let Some(next) = out.events.landed().copied().filter(|next| Some(*next) != step) {
                a.set(d, "hyphWeight", json!(next / 10.0));
            }
            Text::new(tr("Fewer Hyphens")).show(ui);
        });
        Row::new().id_salt(("hyphenation_flags", prefix.to_owned())).show(ui, |ui, _| {
            check_mixed(ui, d, &a, "hyphCapitalized", &tr("Hyphenate Capitalized Words"), false, true);
            check_mixed(ui, d, &a, "hyphLastWord", &tr("Hyphenate Last Word"), false, true);
        });
        check_mixed(ui, d, &a, "hyphAcrossColumn", &tr("Hyphenate Across Column"), false, true);
    });
}

// ---------------------------------------------------------------------------------------------------------------------
// New Cross-Reference

/// The widths of Cross-Reference Formats' two columns (format list and editor).
const XREF_FORMATS_COLUMNS: &[ColumnWidth] = &[ColumnWidth::Fixed(220.0), ColumnWidth::Fixed(420.0)];

/// Building blocks offered by the Insert Building Block menu in Cross-Reference Formats.
const XREF_BUILDING_BLOCKS: &[(&str, &str)] = &[
    ("Full Paragraph", "<fullPara />"),
    ("Paragraph Text", "<paraText />"),
    ("Paragraph Number", "<paraNum />"),
    ("Page Number", "<pageNum />"),
    ("Text Anchor Name", "<txtAnchrName />"),
    ("Chapter Number", "<chapNum />"),
    ("File Name", "<fileName />"),
    ("Partial Paragraph", "<partialPara delim=\":\" includeDelim=\"false\" />"),
];

#[derive(Clone, Debug, Default)]
struct XrefDefCaret {
    text: String,
    caret: usize,
}

/// Preview values for the destination currently chosen in `New Cross-Reference`, if any.
fn xref_target_preview(doc: &designcraft_doc::Document, cache: &designcraft_compose::Cache, d: &Dialog) -> Option<designcraft_doc::xref::XrefValues> {
    let target = d.s("target");
    let anchors = d.s("linkTo") == "anchor";
    match target.split_once(':') {
        Some(("a", id_str)) if anchors => {
            let id = id_str.parse::<u64>().ok()?;
            let mut v = doc.xref_values(id)?;
            v.page = cache.xref_index(doc).page(id).unwrap_or("1").to_string();
            Some(v)
        }
        Some((sid_str, pi_str)) if sid_str != "a" && !anchors => {
            let sid = designcraft_doc::StoryId(sid_str.parse::<u64>().ok()?);
            let pi = pi_str.parse::<usize>().ok()?;
            let st = doc.story(sid)?;
            let ranges = st.para_ranges();
            let r = ranges.get(pi)?.clone();
            let starts = doc.number_starts();
            let mut labels = designcraft_doc::generated::ListLabels::new(doc, st, &ranges);
            let mut para_num = String::new();
            for (k, range) in ranges.iter().enumerate() {
                if let Some(label) = labels.next(k, range, k == pi, &|| &starts)
                    && k == pi
                {
                    para_num = label.trim_end().to_string();
                }
            }
            let spans = doc.visible_spans(st);
            let para = designcraft_doc::xref::clean(&designcraft_doc::Document::visible_text(st, &spans, r.clone()));
            let cs = cache.get(doc, sid, None);
            let page = designcraft_compose::vars::page_of(doc, &cs, r.start).map(|p| doc.page_name(p)).unwrap_or_else(|| "1".to_string());
            let anchor_name = para.chars().take(40).collect();
            Some(designcraft_doc::xref::XrefValues { para, para_num, page, anchor_name, chapter: doc.chapter_label(), file_name: doc.title.clone() })
        }
        _ => None,
    }
}

fn insert_xref(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let lang = lang.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let doc = app.session.active()?.doc.clone();
    let all = "[All Paragraphs]";
    let none = Value::Null;
    let a = Attrs::new("", &none);
    let links = captioned(lang, &[("paragraph", "Paragraph"), ("anchor", "Text Anchor")]);
    let anchors: Vec<(String, String)> =
        doc.stories.values().flat_map(|st| st.anchors.iter().map(|anchor| (format!("a:{}", anchor.id), anchor.name.clone()))).collect();
    let mut styles: Vec<String> = vec![all.to_owned()];
    styles.extend(doc.styles.paragraph.iter().map(|s| s.name.clone()));
    let cur_style = if d.s("style").is_empty() { all.to_owned() } else { d.s("style") };
    // The paragraphs of the chosen style: their destination keys and the text shown for each.
    let mut paragraphs: Vec<(String, String)> = Vec::new();
    for st in doc.stories.values().filter(|s| !s.frames.is_empty()) {
        for (pi, r) in st.para_ranges().into_iter().enumerate() {
            if cur_style != all && st.paras[pi].style != cur_style {
                continue;
            }
            let text = designcraft_doc::xref::clean(&st.text[r]);
            if text.is_empty() {
                continue;
            }
            // A row shows the start of the paragraph: a long text would widen the dialog to fit it.
            let shown = if text.chars().count() > 32 { format!("{}…", text.chars().take(31).collect::<String>()) } else { text };
            paragraphs.push((format!("{}:{pi}", st.id.0), shown));
        }
    }
    let formats: Vec<(Value, String)> = doc.xref_formats.iter().map(|f| (json!(f.name), f.name.clone())).collect();
    if d.s("format").is_empty() || doc.xref_format(&d.s("format")).is_none() {
        d.fields.insert("format".into(), json!(doc.xref_formats.first().map(|f| f.name.clone()).unwrap_or_default()));
    }
    let mut open_formats = false;
    Stack::new().id_salt("insert_xref").fill_width().show(ui, |ui, _| {
        field(ui, &tr("Link To:"), "linkTo", |ui| choice(ui, d, &a, "linkTo", &tr("Link To:"), &links, true));
        if d.s("linkTo") == "anchor" {
            if anchors.is_empty() {
                message(ui, &tr("No text anchors in this document."), false);
            } else {
                let captions: Vec<String> = anchors.iter().map(|(_, name)| name.clone()).collect();
                let at = anchors.iter().position(|(key, _)| *key == d.s("target"));
                if let Some(picked) = pick_list_at_least(ui, "xref_anchors", &tr("Text Anchors"), &captions, at, 10, XREF_LIST_LEAST_HEIGHT) {
                    d.fields.insert("target".into(), json!(anchors[picked].0));
                    d.fields.remove("status");
                    d.contents = Some(doc.clone());
                }
            }
        } else {
            // Two lists side by side, each a definite width: a list that fills would take as much room as the window gives.
            Grid::new(XREF_COLUMNS).id_salt("xref_paragraphs").show(ui, |ui, _| {
                let at = styles.iter().position(|name| *name == cur_style);
                if let Some(picked) = pick_list_at_least(ui, "xref_styles", &tr("Paragraph Styles"), &styles, at, 10, XREF_LIST_LEAST_HEIGHT) {
                    d.fields.insert("style".into(), json!(styles[picked]));
                }
                if paragraphs.is_empty() {
                    return;
                }
                let captions: Vec<String> = paragraphs.iter().map(|(_, text)| text.clone()).collect();
                let at = paragraphs.iter().position(|(key, _)| *key == d.s("target"));
                if let Some(picked) = pick_list_at_least(ui, "xref_paragraph_list", &tr("Paragraphs"), &captions, at, 10, XREF_LIST_LEAST_HEIGHT) {
                    d.fields.insert("target".into(), json!(paragraphs[picked].0));
                    d.fields.remove("status");
                    d.contents = Some(doc.clone());
                }
            });
        }
        GroupBox::new(tr("Cross-Reference Format"), None).id_salt("xref_format_box").show(ui, |ui, _| {
            FieldGroup::new(tr("Cross-Reference Format")).id_salt("xref_format_fields").show(ui, |ui, _| {
                field(ui, &tr("Format:"), "format", |ui| {
                    Row::new().id_salt("insert_xref_format_row").show(ui, |ui, _| {
                        choice(ui, d, &a, "format", &tr("Format:"), &formats, true);
                        let edit_label = tr("Edit Cross-Reference Formats…");
                        if IconButton::new(IconSpec::svg(crate::icons::id("tool-pencil")))
                            .id_salt("insert_xref_edit_formats")
                            .label(edit_label.clone())
                            .tooltip(edit_label)
                            .show(ui)
                            .clicked()
                        {
                            open_formats = true;
                        }
                    });
                });
            });
        });
        if let Some(status) = d.fields.get("status").and_then(Value::as_str).map(str::to_owned) {
            message(ui, &tr(&status), false);
        }
    });
    if open_formats && let Some(st) = app.session.active() {
        if d.document.is_some_and(|bound| bound != (st.uid, st.identity_epoch)) {
            d.fields.insert("status".into(), json!("New Cross-Reference: the document the dialog opened on is no longer active"));
            d.announce_status = true;
        } else {
            if let Some(open_doc) = d.contents.as_ref()
                && !d.s("target").is_empty()
                && !super::xref_target_still_valid(open_doc, &st.doc, &d.s("linkTo"), &d.s("target"))
            {
                d.fields.insert("target".into(), json!(""));
            }
            let preview = xref_target_preview(&doc, &app.session.cache, d);
            let cur_format = d.s("format");
            let saved = d.fields.clone();
            *d = super::xref_formats_dialog(st, Some(&cur_format), preview.as_ref(), Some(saved));
            ui.ctx().request_repaint();
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------
// Cross-Reference Formats

fn xref_unique_name(entries: &[Value], base: &str, suffix: Option<&str>) -> String {
    let taken = |cand: &str| entries.iter().any(|e| e.get("name").and_then(Value::as_str) == Some(cand));
    let first = match suffix {
        Some(suf) => format!("{base} {suf}"),
        None => base.to_owned(),
    };
    if !taken(&first) {
        return first;
    }
    let mut n = 2usize;
    loop {
        let cand = match suffix {
            Some(suf) => format!("{base} {suf} {n}"),
            None => format!("{base} {n}"),
        };
        if !taken(&cand) {
            return cand;
        }
        n += 1;
    }
}

fn xref_preview_values(doc: &designcraft_doc::Document, d: &Dialog) -> designcraft_doc::xref::XrefValues {
    if let Some(p) = d.fields.get("_preview").and_then(Value::as_object) {
        let get = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        return designcraft_doc::xref::XrefValues {
            para: get("para"),
            para_num: get("paraNum"),
            page: get("page"),
            anchor_name: get("anchorName"),
            chapter: get("chapter"),
            file_name: get("fileName"),
        };
    }
    let chapter = doc.chapter_label();
    designcraft_doc::xref::XrefValues {
        para: "Introduction: Overview".into(),
        para_num: "1.".into(),
        page: "4".into(),
        anchor_name: "Intro".into(),
        chapter: if chapter.is_empty() { "1".into() } else { chapter },
        file_name: if doc.title.is_empty() { "Document".into() } else { doc.title.clone() },
    }
}

/// Inserts `token` into `definition` at byte `caret` (clamped to a char boundary), returning the
/// new byte caret position (`inner_offset`, if `Some`, places the caret that many bytes inside
/// `token`, e.g. between `<cs name="…">` and `</cs>`).
fn insert_xref_token(definition: &mut String, caret: usize, token: &str, inner_offset: Option<usize>) -> usize {
    let at = designcraft_doc::story::floor_char_boundary(definition, caret.min(definition.len()));
    definition.insert_str(at, token);
    at + inner_offset.unwrap_or(token.len())
}

fn xref_formats(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let lang = lang.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let doc = {
        let st = app.session.active()?;
        // Bind to the active document even when opened with prefilled formats, and seed formats if absent.
        if d.contents.is_none() {
            d.fields.entry("document".to_string()).or_insert_with(|| json!({"uid": st.uid, "epoch": st.identity_epoch}));
            d.document.get_or_insert((st.uid, st.identity_epoch));
            d.xref_formats_gen.get_or_insert(st.xref_formats_gen);
            d.contents = Some(st.doc.clone());
        }
        if !d.fields.get("formats").is_some_and(Value::is_array) {
            let seeded = super::xref_formats_dialog(st, None, None, None);
            if let Some(f) = seeded.fields.get("formats") {
                d.fields.insert("formats".into(), f.clone());
            }
            d.fields.entry("selected".to_string()).or_insert_with(|| json!(0));
        }
        st.doc.clone()
    };

    let mut entries = d.fields.get("formats").and_then(Value::as_array).cloned().unwrap_or_default();
    if entries.is_empty() {
        entries.push(json!({"name": "New Format", "definition": "<fullPara />", "charStyle": null}));
    }
    let mut selected = d.fields.get("selected").and_then(Value::as_u64).unwrap_or(0) as usize;
    if selected >= entries.len() {
        selected = entries.len().saturating_sub(1);
    }

    let char_styles = style_options(app, true);
    let custom_char_styles: Vec<String> =
        doc.styles.character.iter().filter(|s| s.name != designcraft_doc::NO_CHAR_STYLE).map(|s| s.name.clone()).collect();

    let captions: Vec<String> = entries
        .iter()
        .map(|e| {
            let name = e.get("name").and_then(Value::as_str).unwrap_or("");
            if name.trim().is_empty() { tr("(Unnamed)") } else { name.to_owned() }
        })
        .collect();

    let mut cur_name = entries[selected].get("name").and_then(Value::as_str).unwrap_or("").to_owned();
    let mut cur_def = entries[selected].get("definition").and_then(Value::as_str).unwrap_or("").to_owned();
    let mut cur_char_style = entries[selected].get("charStyle").and_then(Value::as_str).map(str::to_owned);

    let caret_id = ui.make_persistent_id(("xref_def_caret", selected));
    let mut caret_state = ui
        .ctx()
        .data(|data| data.get_temp::<XrefDefCaret>(caret_id))
        .filter(|s| s.text == cur_def)
        .unwrap_or_else(|| XrefDefCaret { text: cur_def.clone(), caret: cur_def.len() });

    let mut action_new = false;
    let mut action_duplicate = false;
    let mut action_delete = false;
    let mut picked_index: Option<usize> = None;
    let mut inserted_token: Option<(String, Option<usize>)> = None;
    let mut edited = false;

    Stack::new().id_salt("xref_formats").fill_width().show(ui, |ui, _| {
        Grid::new(XREF_FORMATS_COLUMNS).id_salt("xref_formats_grid").show(ui, |ui, _| {
            // Left column: format list and New / Duplicate / Delete actions.
            Stack::new().id_salt("xref_formats_left").fill_width().show(ui, |ui, _| {
                if let Some(picked) =
                    pick_list_at_least(ui, "xref_formats_list", &tr("Formats"), &captions, Some(selected), 12, XREF_LIST_LEAST_HEIGHT)
                {
                    picked_index = Some(picked);
                }
                Row::new().id_salt("xref_formats_actions").show(ui, |ui, _| {
                    let new_label = tr("New Format");
                    if IconButton::new(IconSpec::svg(crate::icons::id("plus")))
                        .id_salt("xref_format_new")
                        .label(new_label.clone())
                        .tooltip(new_label)
                        .show(ui)
                        .clicked()
                    {
                        action_new = true;
                    }
                    if Button::new(tr("Duplicate")).id_salt("xref_format_duplicate").show(ui).clicked() {
                        action_duplicate = true;
                    }
                    let del_label = tr("Delete Format");
                    if IconButton::new(IconSpec::svg(crate::icons::id("trash")))
                        .id_salt("xref_format_delete")
                        .label(del_label.clone())
                        .tooltip(del_label)
                        .enabled(entries.len() > 1)
                        .show(ui)
                        .clicked()
                    {
                        action_delete = true;
                    }
                });
            });

            // Right column: editor for the selected format + live preview.
            Stack::new().id_salt("xref_formats_right").fill_width().show(ui, |ui, _| {
                FieldGroup::new(tr("Cross-Reference Format")).id_salt("xref_format_editor").show(ui, |ui, _| {
                    field(ui, &tr("Name:"), "xref_name", |ui| {
                        let out = TextField::new(tr("Name:"), Bind::given(cur_name.clone()))
                            .id_salt(("xref_format_name", selected))
                            .limit(None::<usize>)
                            .show(ui);
                        if let Some(next) = out.events.landed().filter(|next| **next != cur_name).cloned() {
                            cur_name = next;
                            edited = true;
                        }
                    });
                    field(ui, &tr("Definition:"), "xref_definition", |ui| {
                        Row::new().id_salt("xref_definition_row").fill_width().show(ui, |ui, _| {
                            let out = TextField::new(tr("Definition:"), Bind::given(cur_def.clone()))
                                .caret(Bind::bound(&mut caret_state.caret))
                                .id_salt(("xref_format_def", selected))
                                .limit(None::<usize>)
                                .show(ui);
                            if let Some(next) = out.events.landed().filter(|next| **next != cur_def).cloned() {
                                cur_def = next;
                                caret_state.text = cur_def.clone();
                                edited = true;
                            }
                            let insert_label = tr("Insert Building Block");
                            let opener = IconButton::new(IconSpec::svg(crate::icons::id("chevron-right")))
                                .id_salt("xref_insert_block_btn")
                                .label(insert_label.clone())
                                .tooltip(insert_label.clone())
                                .popup(PopupKind::Menu)
                                .show(ui);
                            let _ = Menu::new(insert_label).id_salt("xref_insert_block_menu").opened_by(&opener.response, Trigger::Click).show(
                                ui,
                                |ui, _| {
                                    for &(caption, token) in XREF_BUILDING_BLOCKS {
                                        if MenuItem::new(tr(caption)).id_salt(("xref_block", token)).show(ui).ran {
                                            inserted_token = Some((token.to_owned(), None));
                                        }
                                    }
                                    Divider::horizontal().show(ui);
                                    let _ = Menu::submenu_row(ui, tr("Character Style"), |ui, _| {
                                        if custom_char_styles.is_empty() {
                                            let _ = MenuItem::new(tr("No character styles defined")).id_salt("xref_cs_empty").enabled(false).show(ui);
                                        } else {
                                            for cs in &custom_char_styles {
                                                if MenuItem::new(cs.clone()).id_salt(("xref_cs", cs.clone())).show(ui).ran {
                                                    let open = designcraft_doc::xref::cs_open_tag(cs);
                                                    let inner = open.len();
                                                    inserted_token = Some((format!("{open}</cs>"), Some(inner)));
                                                }
                                            }
                                        }
                                    });
                                    if MenuItem::new(tr("End Character Style")).id_salt("xref_block_end_cs").show(ui).ran {
                                        inserted_token = Some(("</cs>".to_owned(), None));
                                    }
                                },
                            );
                        });
                    });
                    let use_style = cur_char_style.is_some();
                    if let Some(next) = toggle(ui, "xref_use_char_style", &tr("Character Style for Cross-Reference"), Some(use_style), true) {
                        cur_char_style = if next {
                            Some(custom_char_styles.first().cloned().unwrap_or_else(|| designcraft_doc::NO_CHAR_STYLE.to_owned()))
                        } else {
                            None
                        };
                        edited = true;
                    }
                    field(ui, &tr("Character Style:"), "xref_char_style", |ui| {
                        let shown = cur_char_style.as_deref().unwrap_or(designcraft_doc::NO_CHAR_STYLE);
                        let style_pairs: Vec<(String, String)> =
                            char_styles.iter().map(|(v, caption)| (v.as_str().unwrap_or("").to_owned(), caption.clone())).collect();
                        if let Some(picked) = pick(ui, "xref_char_style_picker", &tr("Character Style:"), shown, &style_pairs, use_style) {
                            cur_char_style = Some(picked);
                            edited = true;
                        }
                    });
                });

                // Live Preview.
                let preview_values = xref_preview_values(&doc, d);
                let norm_default = designcraft_doc::xref::normalize_char_style(cur_char_style.as_deref());
                let spans = designcraft_doc::xref::expand_styled_within(&cur_def, norm_default.as_deref(), &preview_values, 4096).unwrap_or_default();
                let preview_text: String = spans.iter().map(|s| s.text.as_str()).collect();
                let styled_summary: Option<String> = {
                    let styled: Vec<&designcraft_doc::xref::XrefSpan> = spans.iter().filter(|s| !s.char_styles.is_empty()).collect();
                    if styled.is_empty() {
                        None
                    } else if styled.len() == spans.len() && styled.windows(2).all(|w| w[0].char_styles == w[1].char_styles) {
                        Some(format!("{} {}", tr("Character Style:"), styled[0].char_styles.join(" + ")))
                    } else {
                        let parts: Vec<String> = styled.iter().map(|s| format!("\"{}\" [{}]", s.text, s.char_styles.join(" + "))).collect();
                        Some(format!("{} {}", tr("Character Style:"), parts.join(", ")))
                    }
                };
                GroupBox::new(tr("Preview"), None).id_salt("xref_format_preview_box").show(ui, |ui, _| {
                    Stack::new().id_salt("xref_format_preview_well").surface(SurfaceKind::Sunken).pad(Pad::Regular).fill_width().show(ui, |ui, _| {
                        if preview_text.is_empty() {
                            message(ui, &tr("(Empty)"), false);
                        } else {
                            Text::new(preview_text.clone()).sizing(Sizing::FillWidth).show(ui);
                        }
                        if let Some(summary) = &styled_summary {
                            message(ui, summary, false);
                        }
                    });
                });
            });
        });

        if let Some(status) = d.fields.get("status").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned) {
            message(ui, &tr(&status), true);
        }
    });

    if let Some((token, inner)) = inserted_token {
        caret_state.caret = insert_xref_token(&mut cur_def, caret_state.caret, &token, inner);
        caret_state.text = cur_def.clone();
        edited = true;
    }
    ui.ctx().data_mut(|data| data.insert_temp(caret_id, caret_state));

    if edited {
        if let Some(obj) = entries[selected].as_object_mut() {
            obj.insert("name".into(), json!(cur_name));
            obj.insert("definition".into(), json!(cur_def));
            obj.insert("charStyle".into(), cur_char_style.map_or(Value::Null, Value::String));
        }
        d.fields.remove("status");
    }

    if let Some(picked) = picked_index {
        selected = picked.min(entries.len().saturating_sub(1));
        d.fields.remove("status");
    } else if action_new {
        let name = xref_unique_name(&entries, &tr("New Format"), None);
        entries.push(json!({"name": name, "definition": "", "charStyle": null, "originalName": null}));
        selected = entries.len().saturating_sub(1);
        d.fields.remove("status");
    } else if action_duplicate {
        let base = entries[selected].get("name").and_then(Value::as_str).unwrap_or("Format").trim();
        let base = if base.is_empty() { "Format" } else { base };
        let name = xref_unique_name(&entries, base, Some("Copy"));
        let mut copy = entries[selected].clone();
        if let Some(obj) = copy.as_object_mut() {
            obj.insert("name".into(), json!(name));
            obj.insert("originalName".into(), Value::Null);
        }
        let insert_at = (selected + 1).min(entries.len());
        entries.insert(insert_at, copy);
        selected = insert_at;
        d.fields.remove("status");
    } else if action_delete && entries.len() > 1 {
        entries.remove(selected);
        selected = selected.min(entries.len().saturating_sub(1));
        d.fields.remove("status");
    }

    d.fields.insert("formats".into(), Value::Array(entries));
    d.fields.insert("selected".into(), json!(selected));
    None
}

#[cfg(test)]
mod tests {
    use super::super::table_layout_kit as kit;
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::Harness;

    /// The resolved Words with at Least of the paragraph `at` of the story.
    fn min_word(h: &Harness<'_, DesignApp>, story: u64, at: usize) -> u32 {
        let doc = &h.state().session.doc().unwrap().doc;
        doc.styles.resolve_para(&doc.story(designcraft_doc::StoryId(story)).unwrap().paras[at]).0.hyph_min_word
    }

    /// Guards the Justification port: a percent typed in the framework form is stored as the fraction the attribute holds,
    /// the paragraphs' own Single Word Justification is no edit, and only OK runs `type.para`, once, with the fields edited.
    #[test]
    fn justification_form_stores_edits_and_ok_applies_them_once() {
        let (mut app, story) = kit::two_paragraphs();
        app.run("app.justificationDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let undo = kit::undo_steps(&h);
        // Word Spacing comes first, then Letter and Glyph Scaling.
        kit::type_and_commit(&mut h, "Maximum:", 0, "150");
        assert_eq!(kit::draft(&h).n("wordSpaceMax"), Some(1.5));
        kit::pick(&mut h, "Single Word Justification:", "Align Center");
        assert_eq!(kit::draft(&h).s("singleWordJustify"), "center");
        kit::pick(&mut h, "Single Word Justification:", "Full Justify");
        assert!(!kit::draft(&h).fields.contains_key("singleWordJustify"), "the paragraph's own choice is no edit");
        assert!(kit::journal(&h, "type.para").len() == 1, "only the setup ran a paragraph command");
        assert_eq!(kit::undo_steps(&h), undo);
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let commands = kit::journal(&h, "type.para");
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[1].1, json!({"attrs": {"wordSpaceMax": 1.5}}));
        assert_eq!(kit::undo_steps(&h), undo + 1, "one undo step");
        assert_eq!(kit::para_attr(&mut h, story, 0, "wordSpaceMax"), json!(1.5));
        assert_eq!(kit::para_attr(&mut h, story, 0, "wordSpaceMin"), json!(0.7), "the minimum stays");
    }

    /// Guards Cancel on the Justification port, and the refusal of a minimum above the desired value: the dialog stays open
    /// with its reason shown and nothing changes.
    #[test]
    fn justification_form_cancel_and_refusal_change_nothing() {
        let (mut app, _) = kit::two_paragraphs();
        app.run("app.justificationDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let before = h.state().session.doc().unwrap().doc.clone();
        let undo = kit::undo_steps(&h);
        kit::type_and_commit(&mut h, "Minimum:", 1, "200");
        assert_eq!(kit::draft(&h).n("letterSpaceMin"), Some(2.0));
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_some(), "a letter spacing minimum above its desired value is refused");
        assert!(!kit::draft(&h).s("justifyError").is_empty());
        assert_eq!(kit::undo_steps(&h), undo);
        kit::click(&mut h, &[Role::Button], "Cancel", 0);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.doc().unwrap().doc, before);
    }

    /// Guards the Hyphenation port and its live preview: Preview shows the typed setting on the page without an undo step,
    /// Cancel puts the paragraph back, and OK sets it once, as one undo step.
    #[test]
    fn hyphenation_form_previews_cancels_and_applies_once() {
        let (mut app, story) = kit::two_paragraphs();
        app.run("app.hyphenationDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let before = h.state().session.doc().unwrap().doc.clone();
        let undo = kit::undo_steps(&h);
        assert_eq!(min_word(&h, story, 0), 5);
        kit::type_and_commit(&mut h, "Words with at Least:", 0, "7");
        assert_eq!(kit::draft(&h).n("hyphMinWord"), Some(7.0));
        assert_eq!(min_word(&h, story, 0), 5, "nothing shows before Preview is on");
        kit::click(&mut h, &[Role::CheckBox], "Preview", 0);
        assert_eq!(min_word(&h, story, 0), 7, "Preview shows the setting");
        assert_eq!(kit::undo_steps(&h), undo, "a preview is no undo step");
        kit::click(&mut h, &[Role::Button], "Cancel", 0);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(h.state().session.doc().unwrap().doc, before, "Cancel puts the paragraph back");

        let (mut app, story) = kit::two_paragraphs();
        app.run("app.hyphenationDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let undo = kit::undo_steps(&h);
        kit::type_and_commit(&mut h, "Words with at Least:", 0, "7");
        kit::click(&mut h, &[Role::CheckBox], "Preview", 0);
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(min_word(&h, story, 0), 7);
        assert_eq!(min_word(&h, story, 1), 5, "only the selected paragraph");
        assert_eq!(kit::undo_steps(&h), undo + 1, "one OK is one undo step");
    }

    /// Guards Paragraph Rules: the form shows the rule the dialog opened on, and OK sends only the fields edited, for that
    /// rule, in one command.
    #[test]
    fn paragraph_rules_form_applies_only_the_edited_fields() {
        let (mut app, story) = kit::two_paragraphs();
        let rule = json!({"on": true, "weight": 3.0, "color": "[Black]", "tint": 0.5, "columnWidth": false, "offset": 4.0, "leftIndent": 6.0, "rightIndent": 2.0});
        app.run("type.para", json!({"attrs": {"ruleBelow": rule}})).unwrap();
        app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
        app.run("app.paragraphRulesDialog", json!({"rule": "ruleBelow"})).unwrap();
        let mut h = kit::harness(app);
        let undo = kit::undo_steps(&h);
        assert!(!kit::disabled(&h, &[Role::SpinButton], "Weight:", 0), "the rule is on");
        kit::type_and_commit(&mut h, "Weight:", 0, "5");
        kit::pick(&mut h, "Color:", "[Registration]");
        assert_eq!(kit::undo_steps(&h), undo);
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let commands = kit::journal(&h, "type.para");
        assert_eq!(commands.last().unwrap().1, json!({"attrs": {"ruleBelow": {"weight": 5.0, "color": "[Registration]"}}}));
        assert_eq!(kit::undo_steps(&h), undo + 1, "one undo step");
        let below = kit::para_attr(&mut h, story, 0, "ruleBelow");
        assert_eq!((below["weight"].as_f64(), below["color"].as_str(), below["offset"].as_f64()), (Some(5.0), Some("[Registration]"), Some(4.0)));
    }

    /// Guards Footnote Options: both tabs edit the draft the document's options came in, and OK runs `footnote.options` once
    /// with the edits, which change the document and undo as one step.
    #[test]
    fn footnote_options_form_edits_both_tabs_and_ok_applies_once() {
        let mut app = kit::app(1, false);
        app.run("app.footnoteOptionsDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let undo = kit::undo_steps(&h);
        kit::type_into(&mut h, "Prefix:", 0, "[");
        kit::pick(&mut h, "Restart Numbering Every:", "Page");
        assert_eq!((kit::draft(&h).s("prefix"), kit::draft(&h).s("restart")), ("[".to_owned(), "page".to_owned()));
        kit::click(&mut h, &[Role::RadioButton, Role::Button, Role::Tab], "Layout", 0);
        assert_eq!(kit::draft(&h).s("tab"), "layout");
        kit::type_into(&mut h, "Space Between Footnotes:", 0, "6");
        kit::click(&mut h, &[Role::CheckBox], "Span Footnotes Across Columns", 0);
        assert!(kit::draft(&h).b("spanColumns"));
        assert!(kit::journal(&h, "footnote.options").is_empty(), "the fields only edit the draft");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let commands = kit::journal(&h, "footnote.options");
        assert_eq!(commands.len(), 1);
        let params = &commands[0].1;
        assert_eq!((params["prefix"].as_str(), params["restart"].as_str(), params["spanColumns"].as_bool()), (Some("["), Some("page"), Some(true)));
        assert_eq!(params["spaceBetween"].as_f64(), Some(6.0));
        let options = &h.state().session.doc().unwrap().doc.footnote_options;
        assert_eq!(options.prefix, "[");
        assert_eq!(kit::undo_steps(&h), undo + 1, "one undo step");
    }

    /// Footnote Options keeps one size from when it opens, in a roomy window and in compact ones: OK and Cancel stay where
    /// they are and in the window on the first switch to each tab, after Custom…, while marks are added (the marks scroll),
    /// and on every switch after.
    #[test]
    fn footnote_options_form_keeps_its_size() {
        for size in [egui::vec2(1000.0, 900.0), egui::vec2(520.0, 480.0), egui::vec2(360.0, 700.0)] {
            let mut app = kit::app(1, false);
            app.run("app.footnoteOptionsDialog", json!({})).unwrap();
            let mut h = kit::harness_sized(app, size);
            let buttons = |h: &Harness<'_, DesignApp>| (kit::rect_of(h, "OK"), kit::rect_of(h, "Cancel"));
            let first = buttons(&h);
            let check = |h: &Harness<'_, DesignApp>, when: &str| {
                assert_eq!(buttons(h), first, "{when}, in {size:?}");
                assert!(kit::in_view(h, "OK") && kit::in_view(h, "Cancel"), "OK and Cancel in the window: {when}, in {size:?}");
            };
            check(&h, "on opening");
            let tab = |h: &mut Harness<'_, DesignApp>, name: &str| {
                kit::click(h, &[Role::RadioButton, Role::Button, Role::Tab], name, 0);
                kit::steps(h, 3);
            };
            tab(&mut h, "Layout");
            check(&h, "first switch to Layout");
            tab(&mut h, "Numbering and Formatting");
            check(&h, "back on Numbering and Formatting");
            // Custom… is the list's last entry, which a short window's list has scrolled out of view: chosen by keyboard.
            kit::reach(&mut h, "Style:");
            kit::click(&mut h, &[Role::ComboBox], "Style:", 0);
            kit::steps(&mut h, 3);
            kit::key(&mut h, egui::Key::End, egui::Modifiers::NONE);
            kit::key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
            kit::steps(&mut h, 3);
            assert_eq!(kit::draft(&h).s("style"), super::super::CUSTOM_MARKS, "Custom… chosen, in {size:?}");
            check(&h, "after Custom…");
            for n in 1..=12 {
                // In a short window the pages scroll: Add Mark is brought into view, as an assistive tool would.
                egui_kittest::kittest::Queryable::get_by_role_and_label(&h, Role::Button, "Add Mark").scroll_to_me();
                kit::steps(&mut h, 3);
                assert!(kit::rect_of(&h, "Add Mark").is_some_and(|r| r.height() > 0.0), "Add Mark in view, in {size:?}");
                kit::click(&mut h, &[Role::Button], "Add Mark", 0);
                kit::steps(&mut h, 3);
                check(&h, &format!("after Add Mark {n}"));
            }
            assert_eq!(kit::draft(&h).n("markCount"), Some(13.0), "every Add Mark added a row");
            tab(&mut h, "Layout");
            check(&h, "Layout with the marks");
            tab(&mut h, "Numbering and Formatting");
            check(&h, "Numbering and Formatting with the marks");
        }
    }

    /// Footnote Options › Style › Custom…: rows of marks with their character styles, added and removed with the form's
    /// buttons, set on OK as the document's custom marks over the built-in style; reopening shows them; another style
    /// clears them.
    #[test]
    fn footnote_options_form_edits_custom_marks() {
        let mut app = kit::app(1, false);
        app.run("style.character.create", json!({"name": "Music"})).unwrap();
        app.run("app.footnoteOptionsDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        assert!(!kit::shows(&h, "Add Mark"), "the marks show only for Custom");
        kit::pick(&mut h, "Style:", "Custom…");
        kit::steps(&mut h, 3);
        assert_eq!(kit::draft(&h).n("markCount"), Some(1.0), "one empty row to start with");
        kit::type_into(&mut h, "Mark", 0, "\u{266A}");
        kit::pick_named_like(&mut h, "Character Style:", 0, "Music");
        kit::steps(&mut h, 3);
        for _ in 0..2 {
            kit::click(&mut h, &[Role::Button], "Add Mark", 0);
            kit::steps(&mut h, 3);
        }
        kit::type_into(&mut h, "Mark", 1, "drop me");
        kit::type_into(&mut h, "Mark", 2, "[ii]");
        // The second row goes: the third moves up.
        kit::click(&mut h, &[Role::Button], "Remove this mark", 1);
        kit::steps(&mut h, 3);
        assert_eq!((kit::draft(&h).n("markCount"), kit::draft(&h).s("mark.1.text")), (Some(2.0), "[ii]".to_owned()));
        kit::pick(&mut h, "After the Last Mark:", "Then Numbers (1, 2, 3)");
        kit::steps(&mut h, 3);
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let o = h.state().session.doc().unwrap().doc.footnote_options.clone();
        assert_eq!(o.style, designcraft_doc::NumberStyle::Arabic, "the built-in style stays underneath");
        assert_eq!([1, 2, 3].map(|n| o.label(n, false)), ["\u{266A}", "[ii]", "1"]);
        assert_eq!(o.mark_style(1).as_deref(), Some("Music"));
        // Reopened: Custom, with its rows.
        kit::reopen(&mut h, "app.footnoteOptionsDialog");
        let d = kit::draft(&h);
        assert_eq!(
            (d.s("style").as_str(), d.n("markCount"), d.s("mark.0.text").as_str(), d.s("mark.0.charStyle").as_str(), d.s("marksAfter").as_str()),
            ("custom", Some(2.0), "\u{266A}", "Music", "numbers")
        );
        // Another style: the custom marks go.
        kit::pick(&mut h, "Style:", "*, †, ‡, §...");
        kit::steps(&mut h, 3);
        assert!(!kit::shows(&h, "Add Mark"));
        kit::click(&mut h, &[Role::Button], "OK", 0);
        let o = h.state().session.doc().unwrap().doc.footnote_options.clone();
        assert_eq!((o.custom_marks.is_none(), o.label(1, false).as_str()), (true, "*"));
    }

    /// A mark field takes no more than the longest mark a footnote takes, so OK sets what was typed up to that length
    /// rather than the command refusing it after the dialog has closed.
    #[test]
    fn footnote_options_form_takes_a_mark_up_to_the_longest_a_footnote_takes() {
        let mut app = kit::app(1, false);
        app.run("app.footnoteOptionsDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        kit::pick(&mut h, "Style:", "Custom…");
        kit::steps(&mut h, 3);
        kit::type_into(&mut h, "Mark", 0, &"\u{2726}".repeat(designcraft_doc::MAX_MARK_CHARS + 8));
        kit::click(&mut h, &[Role::Button], "OK", 0);
        let o = h.state().session.doc().unwrap().doc.footnote_options.clone();
        assert_eq!(o.label(1, false), "\u{2726}".repeat(designcraft_doc::MAX_MARK_CHARS));
    }

    /// A destination of the other kind than Link To shows (a stale key after the user switched, or an anchor key with no
    /// anchors listed) is refused: nothing is inserted and the dialog says what to choose.
    #[test]
    fn insert_xref_form_refuses_a_destination_of_the_other_link_to_kind() {
        let (mut app, story) = kit::two_paragraphs();
        app.run("app.insertXrefDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let undo = kit::undo_steps(&h);
        for (link_to, target) in [("paragraph", "a:7".to_owned()), ("anchor", format!("{story}:1"))] {
            let d = h.state_mut().ui.dialog.as_mut().unwrap();
            d.fields.insert("linkTo".into(), json!(link_to));
            d.fields.insert("target".into(), json!(target));
            kit::steps(&mut h, 2);
            kit::click(&mut h, &[Role::Button], "OK", 0);
            assert!(h.state().ui.dialog.is_some(), "{link_to}: a target of the other kind keeps the dialog open");
            assert!(!kit::draft(&h).s("status").is_empty(), "{link_to}: the dialog says what to choose");
            assert!(kit::journal(&h, "xref.insert").is_empty(), "{link_to}: nothing was inserted");
            assert_eq!(kit::undo_steps(&h), undo);
        }
    }

    /// Guards New Cross-Reference: the destination is picked from the framework lists, OK runs `xref.insert` with it, and
    /// OK without one keeps the dialog open with the reason.
    #[test]
    fn insert_xref_form_picks_a_paragraph_and_ok_inserts_the_reference() {
        let (mut app, story) = kit::two_paragraphs();
        app.run("app.insertXrefDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let undo = kit::undo_steps(&h);
        assert!(!kit::draft(&h).s("format").is_empty(), "the first format is chosen");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_some(), "no destination chosen");
        assert!(!kit::draft(&h).s("status").is_empty());
        assert_eq!(kit::undo_steps(&h), undo);
        kit::click_first(&mut h, "Two");
        assert_eq!(kit::draft(&h).s("target"), format!("{story}:1"));
        kit::click(&mut h, &[Role::Button], "OK", 0);
        assert!(h.state().ui.dialog.is_none());
        let commands = kit::journal(&h, "xref.insert");
        assert_eq!(commands.len(), 1);
        assert_eq!((commands[0].1["story"].as_u64(), commands[0].1["para"].as_u64()), (Some(story), Some(1)));
        assert_eq!(kit::undo_steps(&h), undo + 1, "one undo step");
    }

    /// Clicking the pencil icon next to Format in New Cross-Reference opens Cross-Reference Formats
    /// prepopulated with the chosen format and live preview; OK saves in one undo step and returns
    /// to New Cross-Reference with the edited format selected, while Cancel restores it unchanged.
    #[test]
    fn insert_xref_pencil_opens_format_editor_and_returns_with_edits() {
        let (mut app, story) = kit::two_paragraphs();
        app.run("style.character.create", json!({"name": "RefBold", "chars": {"size": 14}})).unwrap();
        app.run("app.insertXrefDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let undo = kit::undo_steps(&h);

        kit::click_first(&mut h, "Two");
        kit::pick(&mut h, "Format:", "Page Number");
        kit::steps(&mut h, 2);
        kit::click(&mut h, &[Role::Button], "Edit Cross-Reference Formats…", 0);
        kit::steps(&mut h, 3);

        assert_eq!(kit::draft(&h).id, "xrefFormats");
        let idx = kit::draft(&h).fields["selected"].as_u64().unwrap() as usize;
        assert_eq!(kit::draft(&h).fields["formats"][idx]["name"], "Page Number");
        assert_eq!(kit::draft(&h).fields["formats"][idx]["definition"], "page <pageNum />");
        assert!(kit::shows(&h, "page 1"), "live preview shows the chosen destination");

        // Cancel returns to New Cross-Reference without modifying the document.
        kit::click(&mut h, &[Role::Button], "Cancel", 0);
        kit::steps(&mut h, 2);
        assert_eq!(kit::draft(&h).id, "insertXref");
        assert_eq!(kit::draft(&h).s("target"), format!("{story}:1"));
        assert_eq!(kit::undo_steps(&h), undo);

        // Open again, duplicate Page Number, rename it, apply character style, and confirm.
        kit::click(&mut h, &[Role::Button], "Edit Cross-Reference Formats…", 0);
        kit::steps(&mut h, 3);
        kit::click(&mut h, &[Role::Button], "Duplicate", 0);
        kit::steps(&mut h, 2);
        kit::type_and_commit(&mut h, "Name:", 0, "Short Page");
        kit::click(&mut h, &[Role::CheckBox], "Character Style for Cross-Reference", 0);
        kit::steps(&mut h, 2);
        assert!(kit::shows(&h, "Character Style: RefBold"));
        kit::click(&mut h, &[Role::Button], "OK", 0);
        kit::steps(&mut h, 3);

        assert_eq!(kit::draft(&h).id, "insertXref", "returns to New Cross-Reference");
        assert_eq!(kit::draft(&h).s("target"), format!("{story}:1"), "destination stays picked");
        assert_eq!(kit::draft(&h).s("format"), "Short Page", "edited format is selected");
        assert_eq!(kit::undo_steps(&h), undo + 1, "one undo step");
        let saved = h.state().session.doc().unwrap().doc.xref_format("Short Page").expect("format saved").clone();
        assert_eq!(saved.char_style.as_deref(), Some("RefBold"));
    }

    /// Cross-Reference Formats creates, inserts building blocks via the dropdown menu, updates the
    /// live preview, deletes formats, and keeps the dialog open when a name is invalid.
    #[test]
    fn xref_formats_dialog_creates_inserts_building_blocks_and_validates() {
        let (mut app, _) = kit::two_paragraphs();
        app.run("app.xrefFormatsDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let initial_len = h.state().session.doc().unwrap().doc.xref_formats.len();

        kit::click(&mut h, &[Role::Button], "New Format", 0);
        kit::steps(&mut h, 2);
        assert!(kit::shows(&h, "(Empty)"));
        kit::click(&mut h, &[Role::Button], "Insert Building Block", 0);
        kit::steps(&mut h, 2);
        kit::click(&mut h, &[Role::MenuItem], "Page Number", 0);
        kit::steps(&mut h, 2);
        let idx = kit::draft(&h).fields["selected"].as_u64().unwrap() as usize;
        assert_eq!(kit::draft(&h).fields["formats"][idx]["definition"], "<pageNum />");
        assert!(kit::shows(&h, "4"), "live preview updates immediately");

        // Duplicate name is refused while keeping the dialog open.
        kit::type_and_commit(&mut h, "Name:", 0, "Page Number");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        kit::steps(&mut h, 2);
        assert!(h.state().ui.dialog.is_some(), "duplicate name keeps dialog open");
        assert!(!kit::draft(&h).s("status").is_empty());

        // Fix the name and delete one existing format, then confirm.
        kit::type_and_commit(&mut h, "Name:", 0, "Bare Page");
        kit::click(&mut h, &[Role::Button], "OK", 0);
        kit::steps(&mut h, 2);
        assert!(h.state().ui.dialog.is_none());
        let doc = &h.state().session.doc().unwrap().doc;
        assert_eq!(doc.xref_formats.len(), initial_len + 1);
        assert_eq!(doc.xref_format("Bare Page").unwrap().definition, "<pageNum />");
    }

    #[test]
    fn xref_formats_dialog_binds_to_source_document_and_skips_noop_ok() {
        let (mut app, _) = kit::two_paragraphs();
        // Pressing OK without edits must not add an undo step or dirty the document.
        app.run("app.xrefFormatsDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        let undo_before = kit::undo_steps(&h);
        let rev_before = h.state().session.active().unwrap().revision;
        kit::click(&mut h, &[Role::Button], "OK", 0);
        kit::steps(&mut h, 2);
        assert!(h.state().ui.dialog.is_none());
        assert_eq!(kit::undo_steps(&h), undo_before, "no-op OK adds no undo step");
        assert_eq!(h.state().session.active().unwrap().revision, rev_before, "no-op OK does not bump revision");

        // Switching to another document while Cross-Reference Formats is open must refuse OK
        // and leave the other document's formats untouched.
        let mut app2 = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app2.run("file.new", json!({"pages": 1})).unwrap();
        app2.run("xref.defineFormat", json!({"name": "OnlyInDocA", "definition": "A:<pageNum />"})).unwrap();
        app2.run("app.xrefFormatsDialog", json!({})).unwrap();
        app2.run("file.new", json!({"pages": 1})).unwrap();
        assert!(crate::dialogs::confirm(&mut app2).is_err(), "OK rejected after active document changed");
        assert!(app2.ui.dialog.is_some(), "dialog stays open with status on document mismatch");
        assert!(app2.session.active().unwrap().doc.xref_format("OnlyInDocA").is_none(), "doc B was not overwritten");

        // External format edits while the dialog is open: unchanged OK must not delete `Later`,
        // and an edited draft must be refused instead of overwriting `Later`.
        let mut app3 = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app3.run("file.new", json!({"pages": 1})).unwrap();
        app3.run("app.xrefFormatsDialog", json!({})).unwrap();
        app3.run("xref.defineFormat", json!({"name": "Later", "definition": "L:<pageNum />"})).unwrap();
        assert!(crate::dialogs::confirm(&mut app3).is_ok(), "unchanged OK is a no-op and preserves Later");
        assert!(app3.session.active().unwrap().doc.xref_format("Later").is_some());

        app3.run("app.xrefFormatsDialog", json!({})).unwrap();
        if let Some(arr) = app3.ui.dialog.as_mut().and_then(|d| d.fields.get_mut("formats")).and_then(Value::as_array_mut) {
            arr.push(json!({"name": "DraftNew", "definition": "D:<pageNum />", "charStyle": null, "originalName": null}));
        }
        app3.run("xref.defineFormat", json!({"name": "EvenLater", "definition": "E:<pageNum />"})).unwrap();
        assert!(crate::dialogs::confirm(&mut app3).is_err(), "conflicting draft refused when formats changed externally");
        assert!(app3.ui.dialog.is_some(), "conflicting draft stays open with status");
        assert!(app3.session.active().unwrap().doc.xref_format("EvenLater").is_some(), "EvenLater was not overwritten");

        // External in-place delete-and-recreate with identical values still advances xref_formats_gen
        // so an open edited draft refuses instead of renaming/deleting the successor format.
        app3.run("app.xrefFormatsDialog", json!({})).unwrap();
        let identical_replacement: Vec<Value> = app3
            .session
            .active()
            .unwrap()
            .doc
            .xref_formats
            .iter()
            .map(|f| json!({"name": f.name, "definition": f.definition, "charStyle": f.char_style, "originalName": null}))
            .collect();
        if let Some(arr) = app3.ui.dialog.as_mut().and_then(|d| d.fields.get_mut("formats")).and_then(Value::as_array_mut) {
            arr[0]["name"] = json!("RenamedInDraft");
        }
        app3.run("xref.setFormats", json!({"formats": identical_replacement})).unwrap();
        assert!(crate::dialogs::confirm(&mut app3).is_err(), "in-place delete-and-recreate rejected via xref_formats_gen");
        assert!(app3.session.active().unwrap().doc.xref_format("RenamedInDraft").is_none());

        // Control-channel ui.dialog.open rejects unversioned prefilled `formats`, and seeds live
        // formats when opened cleanly so edits apply to the seeded draft.
        assert!(
            crate::dialogs::open_xref_formats_dialog(
                &app3,
                json!({"formats": [{"name": "Only", "definition": "<pageNum />", "originalName": null}]}),
            )
            .is_err(),
            "prefilled formats replacement rejected on ui.dialog.open"
        );
        let mut seeded = crate::dialogs::open_xref_formats_dialog(&app3, json!({})).unwrap();
        seeded.set_field("formats", json!([{"name": "Only", "definition": "<pageNum />", "originalName": null}]));
        app3.ui.dialog = Some(seeded);
        assert!(crate::dialogs::confirm(&mut app3).is_ok(), "edits on seeded xrefFormats save to bound document");
        assert_eq!(app3.session.active().unwrap().doc.xref_formats.len(), 1);
        assert_eq!(app3.session.active().unwrap().doc.xref_formats[0].name, "Only");
    }

    #[test]
    fn insert_xref_handoff_keeps_document_binding_and_revalidates_destination() {
        // 1. Cancel after switching to another document carries the source document binding into
        // the restored insertXref dialog and rejects confirmation on the other document.
        let (mut app, story) = kit::two_paragraphs();
        app.run("app.insertXrefDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        kit::click_first(&mut h, "Two");
        kit::click(&mut h, &[Role::Button], "Edit Cross-Reference Formats…", 0);
        kit::steps(&mut h, 3);
        assert_eq!(kit::draft(&h).id, "xrefFormats");
        // Switch to a second document with its own text insertion point.
        h.state_mut().run("file.new", json!({"pages": 1})).unwrap();
        let f = h.state_mut().run("frame.create", json!({"rect": [72, 72, 300, 200], "content": "text", "text": "Other\nSecond"})).unwrap();
        let other_story =
            h.state().session.active().unwrap().doc.item(designcraft_doc::ItemId(f["id"].as_u64().unwrap())).unwrap().text_frame().unwrap().story;
        h.state_mut().run("text.select", json!({"story": other_story.0, "anchor": 0, "focus": 0})).unwrap();
        crate::dialogs::cancel(h.state_mut());
        assert_eq!(kit::draft(&h).id, "insertXref");
        assert!(crate::dialogs::confirm(h.state_mut()).is_err(), "restored insertXref refuses OK on another document");
        assert!(h.state().ui.dialog.is_some(), "insertXref stays open with status on document mismatch");
        assert!(h.state().session.active().unwrap().doc.story(other_story).unwrap().xrefs.is_empty());

        // 2. If an intervening edit shifts paragraph positions while xrefFormats is open,
        // returning clears the stale target so OK requires choosing a fresh destination.
        let (mut app2, story2) = kit::two_paragraphs();
        app2.run("app.insertXrefDialog", json!({})).unwrap();
        let mut h2 = kit::harness(app2);
        kit::click_first(&mut h2, "Two");
        assert_eq!(kit::draft(&h2).s("target"), format!("{story2}:1"));
        kit::click(&mut h2, &[Role::Button], "Edit Cross-Reference Formats…", 0);
        kit::steps(&mut h2, 3);
        assert_eq!(kit::draft(&h2).id, "xrefFormats");
        // Insert a new paragraph before "Two", shifting paragraph 1 to a different paragraph.
        h2.state_mut().run("text.select", json!({"story": story2, "anchor": 0, "focus": 0})).unwrap();
        h2.state_mut().run("text.insert", json!({"text": "Inserted\n"})).unwrap();
        crate::dialogs::cancel(h2.state_mut());
        assert_eq!(kit::draft(&h2).id, "insertXref");
        assert!(kit::draft(&h2).s("target").is_empty(), "stale shifted paragraph target cleared on return");
        assert!(!kit::draft(&h2).s("status").is_empty(), "status explains why destination was cleared");
        assert!(crate::dialogs::confirm(h2.state_mut()).is_err(), "OK requires a fresh destination");
        let _ = story;
    }

    #[test]
    fn insert_xref_rejects_recreated_anchor_and_keeps_moved_anchor() {
        let ctl = |app: &mut DesignApp, method: &str, params: Value| {
            let (req, _reply) = crate::control::ControlRequest::new(method, params);
            match crate::control::handle(app, &egui::Context::default(), &req) {
                crate::control::Outcome::Done(v) => v,
                crate::control::Outcome::Screenshot { .. } => Value::Null,
            }
        };
        let recreate_anchor = |app: &mut DesignApp, story: u64, old_id: u64, name: &str| -> u64 {
            let sid = designcraft_doc::StoryId(story);
            let pos = app.session.active().unwrap().doc.story(sid).unwrap().anchor_pos(old_id).unwrap();
            let mark_len = designcraft_doc::ANCHOR_MARK.len_utf8();
            app.run("text.select", json!({"story": story, "anchor": pos, "focus": pos + mark_len})).unwrap();
            app.run("text.delete", json!({})).unwrap();
            app.run("text.select", json!({"story": story, "anchor": pos, "focus": pos})).unwrap();
            let created = app.run("anchor.create", json!({"name": name})).unwrap();
            created["id"].as_u64().unwrap()
        };

        // 1. Deleted and recreated anchor reusing the exact same ID is cleared on pencil return.
        let (mut app, story) = kit::two_paragraphs();
        app.run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
        let old_id = app.run("anchor.create", json!({"name": "TargetA"})).unwrap()["id"].as_u64().unwrap();
        app.run("text.select", json!({"story": story, "anchor": app.session.active().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().len(), "focus": app.session.active().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().len()})).unwrap();
        app.run("app.insertXrefDialog", json!({})).unwrap();
        ctl(&mut app, "ui.dialog.set", json!({"field": "linkTo", "value": "anchor"}));
        ctl(&mut app, "ui.dialog.set", json!({"field": "target", "value": format!("a:{old_id}")}));
        let mut h = kit::harness(app);
        kit::click(&mut h, &[Role::Button], "Edit Cross-Reference Formats…", 0);
        kit::steps(&mut h, 3);
        assert_eq!(kit::draft(&h).id, "xrefFormats");
        let new_id = recreate_anchor(h.state_mut(), story, old_id, "TargetB");
        assert_eq!(new_id, old_id, "deleting the sole anchor and creating another reuses its ID");
        crate::dialogs::cancel(h.state_mut());
        assert_eq!(kit::draft(&h).id, "insertXref");
        assert!(kit::draft(&h).s("target").is_empty(), "recreated anchor with reused ID cleared on return");
        assert!(!kit::draft(&h).s("status").is_empty());
        assert!(crate::dialogs::confirm(h.state_mut()).is_err());

        // 2. Direct insertXref confirmation without pencil round-trip also rejects a recreated anchor.
        let (mut app2, story2) = kit::two_paragraphs();
        app2.run("text.select", json!({"story": story2, "anchor": 0, "focus": 0})).unwrap();
        let old_id2 = app2.run("anchor.create", json!({"name": "DirectA"})).unwrap()["id"].as_u64().unwrap();
        let end2 = app2.session.active().unwrap().doc.story(designcraft_doc::StoryId(story2)).unwrap().len();
        app2.run("text.select", json!({"story": story2, "anchor": end2, "focus": end2})).unwrap();
        app2.run("app.insertXrefDialog", json!({})).unwrap();
        ctl(&mut app2, "ui.dialog.set", json!({"field": "linkTo", "value": "anchor"}));
        ctl(&mut app2, "ui.dialog.set", json!({"field": "target", "value": format!("a:{old_id2}")}));
        let new_id2 = recreate_anchor(&mut app2, story2, old_id2, "DirectB");
        assert_eq!(new_id2, old_id2);
        assert!(crate::dialogs::confirm(&mut app2).is_err(), "direct confirm rejects recreated anchor");
        assert!(app2.ui.dialog.as_ref().unwrap().s("target").is_empty());

        // 3. Moving an existing anchor by inserting text before it keeps the target valid on return and OK.
        let (mut app3, story3) = kit::two_paragraphs();
        app3.run("text.select", json!({"story": story3, "anchor": 0, "focus": 0})).unwrap();
        let moved_id = app3.run("anchor.create", json!({"name": "Movable"})).unwrap()["id"].as_u64().unwrap();
        let end3 = app3.session.active().unwrap().doc.story(designcraft_doc::StoryId(story3)).unwrap().len();
        app3.run("text.select", json!({"story": story3, "anchor": end3, "focus": end3})).unwrap();
        app3.run("app.insertXrefDialog", json!({})).unwrap();
        ctl(&mut app3, "ui.dialog.set", json!({"field": "linkTo", "value": "anchor"}));
        ctl(&mut app3, "ui.dialog.set", json!({"field": "target", "value": format!("a:{moved_id}")}));
        let mut h3 = kit::harness(app3);
        kit::click(&mut h3, &[Role::Button], "Edit Cross-Reference Formats…", 0);
        kit::steps(&mut h3, 3);
        h3.state_mut().run("text.select", json!({"story": story3, "anchor": 0, "focus": 0})).unwrap();
        h3.state_mut().run("text.insert", json!({"text": "Prefix "})).unwrap();
        crate::dialogs::cancel(h3.state_mut());
        assert_eq!(kit::draft(&h3).s("target"), format!("a:{moved_id}"), "moved anchor stays valid on return");
        // Move the anchor again before pressing OK.
        h3.state_mut().run("text.select", json!({"story": story3, "anchor": 0, "focus": 0})).unwrap();
        h3.state_mut().run("text.insert", json!({"text": "More "})).unwrap();
        let end_after = h3.state().session.active().unwrap().doc.story(designcraft_doc::StoryId(story3)).unwrap().len();
        h3.state_mut().run("text.select", json!({"story": story3, "anchor": end_after, "focus": end_after})).unwrap();
        assert!(crate::dialogs::confirm(h3.state_mut()).is_ok(), "moved anchor inserts cleanly");
        assert_eq!(h3.state().session.active().unwrap().doc.story(designcraft_doc::StoryId(story3)).unwrap().xrefs[0].target, moved_id);
    }

    #[test]
    fn insert_xref_control_set_refreshes_snapshot_and_validates_document() {
        let ctl = |app: &mut DesignApp, method: &str, params: Value| {
            let (req, _reply) = crate::control::ControlRequest::new(method, params);
            match crate::control::handle(app, &egui::Context::default(), &req) {
                crate::control::Outcome::Done(v) => v,
                crate::control::Outcome::Screenshot { .. } => Value::Null,
            }
        };

        // 1. Return from xrefFormats with an empty target, insert a paragraph, then select that
        // current paragraph via ui.dialog.set: confirm succeeds on the first try.
        let (mut app, story) = kit::two_paragraphs();
        app.run("app.insertXrefDialog", json!({})).unwrap();
        let mut h = kit::harness(app);
        kit::click(&mut h, &[Role::Button], "Edit Cross-Reference Formats…", 0);
        kit::steps(&mut h, 3);
        crate::dialogs::cancel(h.state_mut());
        assert_eq!(kit::draft(&h).id, "insertXref");
        assert!(kit::draft(&h).s("target").is_empty());
        h.state_mut().run("text.select", json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
        h.state_mut().run("text.insert", json!({"text": "Inserted\n"})).unwrap();
        let app_back = h.state_mut();
        let r = ctl(app_back, "ui.dialog.set", json!({"field": "target", "value": format!("{story}:2")}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(crate::dialogs::confirm(app_back).is_ok(), "fresh ui.dialog.set target confirms on first try");

        // 2. Stale-destination rejection is preserved for a target selected before an intervening edit.
        let (mut app2, story2) = kit::two_paragraphs();
        app2.run("app.insertXrefDialog", json!({})).unwrap();
        ctl(&mut app2, "ui.dialog.set", json!({"field": "target", "value": format!("{story2}:1")}));
        app2.run("text.select", json!({"story": story2, "anchor": 0, "focus": 0})).unwrap();
        app2.run("text.insert", json!({"text": "Shifted\n"})).unwrap();
        assert!(crate::dialogs::confirm(&mut app2).is_err(), "target selected before edit is rejected");
        assert!(app2.ui.dialog.as_ref().unwrap().s("target").is_empty());

        // 3. ui.dialog.set refuses to select a target when another document is active.
        let (mut app3, story3) = kit::two_paragraphs();
        ctl(&mut app3, "ui.dialog.open", json!({"id": "insertXref"}));
        let doc_a_target = format!("{story3}:1");
        ctl(&mut app3, "ui.dialog.set", json!({"field": "target", "value": doc_a_target}));
        let snap_before = app3.ui.dialog.as_ref().unwrap().contents.clone().unwrap();
        app3.run("file.new", json!({"pages": 1})).unwrap();
        let err = ctl(&mut app3, "ui.dialog.set", json!({"field": "target", "value": "1:0"}));
        assert_eq!(err["ok"], false, "wrong-document ui.dialog.set rejected: {err}");
        let d = app3.ui.dialog.as_ref().unwrap();
        assert_eq!(d.s("target"), doc_a_target, "target not overwritten on wrong document");
        assert!(std::sync::Arc::ptr_eq(d.contents.as_ref().unwrap(), &snap_before), "snapshot not overwritten on wrong document");
    }

    #[test]
    fn insert_xref_open_rejects_seeded_target_without_document() {
        let ctl = |app: &mut DesignApp, method: &str, params: Value| {
            let (req, _reply) = crate::control::ControlRequest::new(method, params);
            match crate::control::handle(app, &egui::Context::default(), &req) {
                crate::control::Outcome::Done(v) => v,
                crate::control::Outcome::Screenshot { .. } => Value::Null,
            }
        };

        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        assert!(app.session.active().is_none());
        let rejected = ctl(&mut app, "ui.dialog.open", json!({"id": "insertXref", "fields": {"target": "1:0"}}));
        assert_eq!(rejected["ok"], false, "seeded target without open document must fail: {rejected}");
        assert!(app.ui.dialog.is_none());

        let opened = ctl(&mut app, "ui.dialog.open", json!({"id": "insertXref"}));
        assert_eq!(opened["ok"], true, "{opened}");
        let story = app.run("file.new", json!({"pages": 1})).unwrap().is_object();
        assert!(story);
        let frame = app.run("frame.create", json!({"rect": [36, 36, 200, 200], "content": "text", "text": "One\nTwo"})).unwrap();
        let sid = frame["story"].as_u64().unwrap();
        app.run("text.select", json!({"story": sid, "anchor": 0, "focus": 0})).unwrap();
        let set = ctl(&mut app, "ui.dialog.set", json!({"field": "target", "value": format!("{sid}:1")}));
        assert_eq!(set["ok"], true, "{set}");
        let fmt = ctl(&mut app, "ui.dialog.set", json!({"field": "format", "value": "Full Paragraph"}));
        assert_eq!(fmt["ok"], true, "{fmt}");
        assert!(app.ui.dialog.as_ref().unwrap().document.is_some());
        let confirmed = crate::dialogs::confirm(&mut app);
        assert!(confirmed.is_ok(), "{confirmed:?}");
    }
}
