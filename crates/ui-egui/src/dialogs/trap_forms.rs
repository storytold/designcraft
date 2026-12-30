//! The dialogs of trap presets: New Trap Preset and Modify Trap Preset Options, Delete Trap Preset, and the question
//! Load Trap Presets asks when the document has presets of the names it brings. Every change runs a `trap.*` command,
//! one undo step each.
//!
//! The options form also edits the presets of the preset manager, which are the user's and not a document's (`user` in
//! the draft): OK then runs `preset.save`, and the dialog goes back to the manager.

use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::contract::{Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::{Icon, Shade, Text};
use craft_ui_widgets::form::{Field, Help};
use craft_ui_widgets::layout_components::{Row, Stack};
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::style::TypeRole;
use designcraft_doc::presets::same_name;
use designcraft_engine::presets::PresetKind as _;
use designcraft_engine::trapping::{self, DEFAULT, EndStyle, JoinStyle, NO_TRAP, Placement, TrapSettings};
use designcraft_geom::format_measure;
use egui::Ui;
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::Dialog;
use super::framework::Form;
use super::text_forms::{Attrs, Spec, captioned, check, choice, field, line, measure_edit_held, number_edit_held, pick, push, text};
use crate::DesignApp;
use crate::app::file_dialogs::Bound;
use crate::i18n::tr;

/// New Trap Preset and Modify Trap Preset Options.
pub(crate) const OPTIONS_ID: &str = "trapPresetOptions";
/// Delete Trap Preset.
pub(crate) const DELETE_ID: &str = "trapPresetDelete";
/// Load Trap Presets, when names are taken.
pub(crate) const LOAD_ID: &str = "trapPresetLoad";

pub(crate) const OPTIONS: Form = Form::new(options).width(460.0);
pub(crate) const DELETE: Form = Form::new(delete).width(420.0).fixed_size();
pub(crate) const LOAD: Form = Form::new(load).width(420.0).fixed_size();

/// What the panel and the options say while this version doesn't trap: of the document's presets, and of the user's,
/// which no document gets by itself.
const NO_ENGINE: &str = "Note: trapping isn't built into this version yet. Presets are saved with the document but change no output.";
const NO_ENGINE_USER: &str = "Note: trapping isn't built into this version yet. Trap presets change no output.";
/// The prefix of the draft fields that hold edited settings.
const EDIT: &str = "s.";
/// The fields of the preset manager the options were opened from.
const MANAGER: &str = "returnTo";
/// The widest trap the built-in engine makes, in points.
const ENGINE_MAX_WIDTH: f64 = 4.0;

/// A dialog's title.
pub(crate) fn title(d: &Dialog) -> &'static str {
    match d.id.as_str() {
        OPTIONS_ID if d.b("new") => "New Trap Preset",
        OPTIONS_ID => "Modify Trap Preset Options",
        LOAD_ID => "Load Trap Presets",
        _ => "Delete Trap Preset",
    }
}

/// The line that says the document's trap presets change no output, while that is so.
pub(crate) fn engine_note(ui: &mut Ui, lang: &str) {
    note_line(ui, lang, NO_ENGINE);
}

fn note_line(ui: &mut Ui, lang: &str, note: &str) {
    if trapping::AVAILABLE {
        return;
    }
    let note = tr(lang, note).to_owned();
    Row::new().id_salt("trap_engine_note").fill_width().show(ui, |ui, _| {
        Icon::new(IconSpec::svg(crate::icons::id("info"))).id_salt("trap_engine_note_icon").show(ui);
        let shown = Text::new(note.clone()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
        ui.ctx().accesskit_node_builder(shown.id, |b| b.set_role(egui::accesskit::Role::Status));
    });
}

fn active_document(app: &DesignApp) -> Option<(u64, u64)> {
    app.session.active().map(|st| (st.uid, st.identity_epoch))
}

/// `make`'s value for one state of the active document, under `id`: worked out again only when `state`
/// (the document's uid, epoch and revision, and what else the value depends on) is another one. For what the panel and
/// the dialogs show in every pass and a walk over the pages works out.
pub(crate) fn kept<T: Send + Sync + 'static>(
    ctx: &egui::Context,
    id: &'static str,
    state: (u64, u64, u64, &str),
    make: impl FnOnce() -> T,
) -> std::sync::Arc<T> {
    type Kept<T> = ((u64, u64, u64, String), std::sync::Arc<T>);
    let id = egui::Id::unique(id);
    let state = (state.0, state.1, state.2, state.3.to_owned());
    if let Some((held, value)) = ctx.data(|d| d.get_temp::<Kept<T>>(id))
        && held == state
    {
        return value;
    }
    let value = std::sync::Arc::new(make());
    ctx.data_mut(|d| d.insert_temp::<Kept<T>>(id, (state, value.clone())));
    value
}

/// A dialog bound to the active document.
pub(crate) fn bound(app: &DesignApp, id: &str, fields: Value) -> Dialog {
    let mut d = Dialog::new(id, fields);
    d.document = active_document(app);
    d
}

/// Why the dialog can't act: another document than the one it opened on is active.
pub(crate) fn elsewhere(app: &DesignApp, d: &Dialog) -> Option<String> {
    (active_document(app) != d.document).then(|| tr(&app.ui.language, "The document this dialog opened on is no longer active.").to_owned())
}

/// Opens `d` again with `reason`, announced.
pub(super) fn keep_open(app: &mut DesignApp, mut d: Dialog, reason: &str) {
    d.fields.insert("status".into(), json!(reason));
    d.announce_status = true;
    app.ui.dialog = Some(d);
}

fn status_line(ui: &mut Ui, d: &Dialog, lang: &str) {
    let status = d.s("status");
    if !status.is_empty() {
        line(ui, tr(lang, &status));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Options

/// Modify Trap Preset Options of the document's preset `name`, or New Trap Preset without one.
pub(crate) fn open_options(app: &mut DesignApp, name: Option<&str>) -> Result<Value, String> {
    let Some(st) = app.session.active() else { return Err("no document open".into()) };
    let fields = match name.map(str::trim) {
        None => json!({"new": true, "rename": trapping::new_name(&st.doc)}),
        Some(name) => {
            let row = trapping::rows(&st.doc).into_iter().find(|r| same_name(&r.name, name));
            let Some(row) = row else { return Err(format!("the document has no trap preset `{name}`")) };
            if row.name == NO_TRAP {
                return Err(tr(&app.ui.language, NO_OPTIONS).to_owned());
            }
            json!({"name": row.name, "rename": row.name})
        }
    };
    let d = bound(app, OPTIONS_ID, fields);
    super::replace_dialog(app, d);
    Ok(Value::Null)
}

/// Why `[No Trap Preset]` can't be opened.
pub(crate) const NO_OPTIONS: &str = "[No Trap Preset] has no options";

/// The options form over a user preset, from the preset manager: `name` to change it, or without one a new preset
/// named `new_name` with the settings `base` (`None`: the defaults). The manager opens again when the form closes.
pub(crate) fn open_user(app: &mut DesignApp, name: Option<&str>, new_name: &str, base: Option<Value>) {
    let mut fields = json!({"user": true, MANAGER: crate::presets_dialog::open_fields(app)});
    match name {
        Some(name) => {
            fields["name"] = json!(name);
            fields["rename"] = json!(name);
        }
        None => {
            fields["new"] = json!(true);
            fields["rename"] = json!(new_name);
            fields["base"] = base.unwrap_or_else(|| json!(TrapSettings::default()));
        }
    }
    super::replace_dialog(app, Dialog::new(OPTIONS_ID, fields));
}

/// The settings the form starts from: the preset's as they are now, or those a new one starts with. `None` when the
/// preset is gone.
fn base(app: &DesignApp, d: &Dialog) -> Option<TrapSettings> {
    if let Some(base) = d.fields.get("base") {
        return serde_json::from_value(base.clone()).ok();
    }
    if d.b("user") {
        let name = d.s("name");
        let saved = designcraft_engine::presets::saved::<TrapSettings>(&app.session);
        return saved.into_iter().find(|(n, _)| same_name(n, &name)).map(|(_, settings)| settings);
    }
    let doc = &app.session.active()?.doc;
    if d.b("new") { trapping::settings(doc, DEFAULT) } else { trapping::settings(doc, &d.s("name")) }
}

/// Why the options have nothing to change: the preset was deleted or renamed while they were open.
fn gone(d: &Dialog) -> &'static str {
    if d.b("user") { "This preset is no longer saved." } else { "The document no longer has this preset." }
}

/// `all` as select entries: the value as the settings store it, its caption in the interface language.
fn entries<T: Copy + Serialize>(lang: &str, all: &[T], label: fn(T) -> &'static str) -> Vec<(Value, String)> {
    all.iter().map(|&v| (json!(v), tr(lang, label(v)).to_owned())).collect()
}

/// A number setting of the form: its field name, label, range and the decimals the settings keep.
struct Number {
    key: &'static str,
    label: &'static str,
    range: (f64, f64),
    decimals: usize,
    unit: Option<&'static str>,
}

const PERCENT: Number = Number { key: "", label: "", range: (0.0, 100.0), decimals: 1, unit: Some("%") };
const STEP: Number = Number { key: "step", label: "Step:", range: (1.0, 100.0), ..PERCENT };
const BLACK_COLOR: Number = Number { key: "blackColor", label: "Black Color:", range: (1.0, 100.0), ..PERCENT };
const BLACK_DENSITY: Number =
    Number { key: "blackDensity", label: "Black Density:", range: (trapping::MIN_DENSITY, trapping::MAX_DENSITY), decimals: 3, unit: None };
const SLIDING_TRAP: Number = Number { key: "slidingTrap", label: "Sliding Trap:", ..PERCENT };
const COLOR_REDUCTION: Number = Number { key: "colorReduction", label: "Trap Color Reduction:", ..PERCENT };

/// `label`'s control with `help` under it. The help joins the description of a control that is all of `body`; of a row
/// of several it describes the group, so a body with a row describes its field itself. `body` can run more than once in
/// a pass (a measuring run); the run that saw an edit counts.
fn helped<T>(ui: &mut Ui, label: &str, key: &str, help: Option<&str>, mut body: impl FnMut(&mut Ui) -> (Option<T>, bool)) -> (Option<T>, bool) {
    let mut out = (None, false);
    let mut row = Field::new(label.to_owned()).id_salt(("trap_field", key.to_owned()));
    if let Some(help) = help {
        row = row.help(Help::Text(help.to_owned().into()));
    }
    row.show(ui, |ui, _| {
        let (edit, held) = body(ui);
        out.0 = edit.or(out.0.take());
        out.1 |= held;
    });
    out
}

/// Takes what a number field gave: the edit, and a line that says so when what was typed was held to the range.
fn take(d: &mut Dialog, lang: &str, key: &str, (edit, held): (Option<f64>, bool), told: impl FnOnce() -> [String; 4]) {
    if let Some(value) = edit {
        d.fields.insert(format!("{EDIT}{key}"), json!(value));
    }
    if held {
        let [field, least, most, now] = told();
        let text = tr(lang, "{field} can be {least} to {most}: it is now {value}.")
            .replace("{field}", field.trim_end_matches(':'))
            .replace("{least}", &least)
            .replace("{most}", &most)
            .replace("{value}", &now);
        d.fields.insert("status".into(), json!(text));
        d.announce_status = true;
    } else if edit.is_some() {
        d.fields.remove("status");
    }
}

fn number(ui: &mut Ui, lang: &str, d: &mut Dialog, a: &Attrs, n: &Number, help: Option<&str>, enabled: bool) {
    let label = tr(lang, n.label).to_owned();
    let shown = a.get(d, n.key).as_f64();
    let mut spec = Spec::real(n.range.0, n.range.1).decimals(n.decimals);
    if let Some(unit) = n.unit {
        spec = spec.unit(unit);
    }
    let (edit, held) = helped(ui, &label, n.key, help, |ui| number_edit_held(ui, &a.field(n.key), &label, shown, &spec, enabled));
    let edit = edit.flatten();
    let said = |v: f64| format!("{v}{}", n.unit.unwrap_or_default());
    take(d, lang, n.key, (edit, held), || [label.clone(), said(n.range.0), said(n.range.1), said(edit.or(shown).unwrap_or_default())]);
}

/// A trap width, typed and shown in the document's ruler unit and kept in points.
fn width(ui: &mut Ui, lang: &str, d: &mut Dialog, a: &Attrs, (key, label): (&str, &str), help: Option<&str>) {
    let label = tr(lang, label).to_owned();
    let unit = d.unit;
    let shown = a.get(d, key).as_f64();
    let range = (0.0, trapping::MAX_WIDTH);
    let (edit, held) = helped(ui, &label, key, help, |ui| measure_edit_held(ui, &a.field(key), (label.as_str(), help), shown, unit, range, true));
    let said = |v: f64| format_measure(v, unit);
    // The text a field shows is rounded: leaving the field as it was is no edit.
    let edit = edit.filter(|v| shown.is_none_or(|shown| said(shown) != said(*v)));
    take(d, lang, key, (edit, held), || [label.clone(), said(range.0), said(range.1), said(edit.or(shown).unwrap_or_default())]);
}

/// What is unusual about the settings, by field: hints, never refusals. `{width}` stands for [`ENGINE_MAX_WIDTH`].
struct Hints {
    width_default: Option<&'static str>,
    width_black: Option<&'static str>,
    step: Option<&'static str>,
    black_color: Option<&'static str>,
    black_density: Option<&'static str>,
}

fn hints(s: &TrapSettings) -> Hints {
    const TOO_WIDE: &str = "The built-in engine traps at most {width}; the value stays as typed.";
    const NO_BLACK: &str = "Black width is 0";
    // While nothing traps there is no such engine to speak of.
    let wide = |w: f64| (trapping::AVAILABLE && w > ENGINE_MAX_WIDTH).then_some(TOO_WIDE);
    let black = s.width_black > 0.0;
    let ratio = s.width_black / s.width_default;
    let usual_ratio = !black || s.width_default <= 0.0 || (1.5 - 1e-9..=2.0 + 1e-9).contains(&ratio);
    Hints {
        width_default: wide(s.width_default),
        width_black: wide(s.width_black).or((!usual_ratio).then_some("Black is usually 1.5 to 2 times Default")),
        step: (!(8.0..=20.0).contains(&s.step)).then_some("8 to 20 works best"),
        black_color: if black { (s.black_color < 70.0).then_some("Below 70 is rarely right") } else { Some(NO_BLACK) },
        black_density: if black { ((s.black_density - 1.6).abs() > 0.5).then_some("Usually about 1.6") } else { Some(NO_BLACK) },
    }
}

/// The edited settings in the draft, by field name.
fn edits(d: &Dialog) -> Map<String, Value> {
    d.fields.iter().filter_map(|(k, v)| Some((k.strip_prefix(EDIT)?.to_owned(), v.clone()))).collect()
}

/// `base` with the draft's edits.
fn edited(base: &TrapSettings, d: &Dialog) -> TrapSettings {
    let mut fields = match json!(base) {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    fields.extend(edits(d));
    serde_json::from_value(Value::Object(fields)).unwrap_or_else(|_| base.clone())
}

fn options(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let user = d.b("user");
    if !user && let Some(reason) = elsewhere(app, d) {
        line(ui, &reason);
        return None;
    }
    let lang = app.ui.language.clone();
    let tr = |s: &str| tr(&lang, s).to_owned();
    let Some(base) = base(app, d) else {
        line(ui, &tr(gone(d)));
        return None;
    };
    let is_default = !user && !d.b("new") && d.s("name") == DEFAULT;
    let has_own = is_default && app.session.active().is_some_and(|st| trapping::entry(&st.doc, DEFAULT).is_some());
    // The name of [Default] never changes, and the manager renames the user's presets in its list.
    let renames = !is_default && (!user || d.b("new"));
    let now = edited(&base, d);
    let hints = hints(&now);
    // Set in every pass, so it is the ruler unit whatever opened the form: the panel, the preset manager or a script.
    d.unit = super::doc_unit(app);
    let widest = format_measure(ENGINE_MAX_WIDTH, d.unit);
    let hint = |h: Option<&str>| h.map(|h| tr(h).replace("{width}", &widest));
    let base = json!(base);
    let a = Attrs::new(EDIT, &base);
    let mut reset = false;
    Stack::new().id_salt("trap_preset_options").fill_width().show(ui, |ui, _| {
        note_line(ui, &lang, if user { NO_ENGINE_USER } else { NO_ENGINE });
        let name = tr("Name:");
        field(ui, &name, "trap_name", |ui| text(ui, d, &Attrs::new("", &Value::Null), "rename", &name, renames));
        GroupBox::new(tr("Trap Width"), None).id_salt("trap_width").show(ui, |ui, _| {
            width(ui, &lang, d, &a, ("widthDefault", "Default:"), hint(hints.width_default).as_deref());
            width(ui, &lang, d, &a, ("widthBlack", "Black:"), hint(hints.width_black).as_deref());
            help_line(ui, &tr("Along a thin element, such as a black keyline, a trap is at most half as wide as the element."));
        });
        GroupBox::new(tr("Trap Appearance"), None).id_salt("trap_appearance").show(ui, |ui, _| {
            let (join, end) = (tr("Join Style:"), tr("End Style:"));
            field(ui, &join, "trap_join", |ui| choice(ui, d, &a, "joinStyle", &join, &entries(&lang, &JoinStyle::ALL, JoinStyle::label), true));
            field(ui, &end, "trap_end", |ui| choice(ui, d, &a, "endStyle", &end, &entries(&lang, &EndStyle::ALL, EndStyle::label), true));
            help_line(ui, &tr("Join Style shapes the corners of a trap, End Style the point where three traps meet."));
        });
        GroupBox::new(tr("Image"), None).id_salt("trap_image").show(ui, |ui, _| {
            let placement = tr("Trap Placement:");
            field(ui, &placement, "trap_placement", |ui| {
                choice(ui, d, &a, "placement", &placement, &entries(&lang, &Placement::ALL, Placement::label), true);
            });
            for (key, label) in [
                ("objectsToImages", "Trap Objects To Images"),
                ("imagesToImages", "Trap Images To Images"),
                ("imagesInternally", "Trap Images Internally"),
                ("oneBitImages", "Trap 1-Bit Images"),
            ] {
                check(ui, d, &a, key, &tr(label), true);
            }
            help_line(ui, &tr("Trap Placement is for the edge between an object and an image. 1-bit images don't use it."));
        });
        GroupBox::new(tr("Trap Thresholds"), None).id_salt("trap_thresholds").show(ui, |ui, _| {
            let black = now.width_black > 0.0;
            number(ui, &lang, d, &a, &STEP, hint(hints.step).as_deref(), true);
            number(ui, &lang, d, &a, &BLACK_COLOR, hint(hints.black_color).as_deref(), black);
            number(ui, &lang, d, &a, &BLACK_DENSITY, hint(hints.black_density).as_deref(), black);
            number(ui, &lang, d, &a, &SLIDING_TRAP, None, true);
            number(ui, &lang, d, &a, &COLOR_REDUCTION, None, true);
            help_line(ui, &tr("A lower Step traps smaller color differences. A lower Trap Color Reduction makes lighter traps."));
        });
        if is_default {
            reset |= push(ui, "trap_reset", &tr("Reset to Built-in Values"), has_own);
        }
        status_line(ui, d, &lang);
    });
    if reset {
        d.fields.retain(|k, _| !k.starts_with(EDIT));
        let said = match app.run("trap.presetReset", json!({})) {
            Ok(_) => tr("[Default] has its built-in values again."),
            Err(e) => e,
        };
        d.fields.insert("status".into(), json!(said));
        d.announce_status = true;
    }
    None
}

/// The line of help under a group.
fn help_line(ui: &mut Ui, text: &str) {
    Text::new(text.to_owned()).role(TypeRole::Caption).shade(Shade::Muted).sizing(Sizing::FillWidth).show(ui);
}

/// Keeps `d` open with the reason `why` gives, in the interface language.
fn refuse(app: &mut DesignApp, d: Dialog, why: fn(&Dialog) -> &'static str) -> Result<Value, String> {
    let reason = tr(&app.ui.language, why(&d)).to_owned();
    keep_open(app, d, &reason);
    Err(reason)
}

/// OK of the options: one `trap.presetSave`. A refusal keeps the dialog open.
fn confirm_options(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    if d.b("user") {
        return confirm_user(app, d);
    }
    if let Some(reason) = elsewhere(app, &d) {
        keep_open(app, d, &reason);
        return Err(reason);
    }
    // A save of its name would make another preset, with other settings than the form showed.
    if base(app, &d).is_none() {
        return refuse(app, d, gone);
    }
    let rename = d.s("rename").trim().to_owned();
    let params = if d.b("new") {
        // A name the document has makes no second preset, and changes none.
        json!({"name": rename, "settings": edits(&d), "replace": false})
    } else {
        let name = d.s("name");
        let mut params = json!({"name": name, "settings": edits(&d)});
        if rename != name {
            params["newName"] = json!(rename);
        }
        params
    };
    let done = app.run("trap.presetSave", params);
    match &done {
        Ok(r) => {
            if let Some(name) = r["name"].as_str() {
                crate::panels::trap_presets::select(app, vec![name.to_owned()]);
            }
        }
        Err(e) => keep_open(app, d, e),
    }
    done
}

/// OK over a user preset: `preset.save`, then the preset manager with the preset selected.
fn confirm_user(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let Some(base) = base(app, &d) else { return refuse(app, d, gone) };
    let name = d.s("rename").trim().to_owned();
    let params = json!({"kind": TrapSettings::ID, "name": name, "settings": edited(&base, &d), "replace": !d.b("new")});
    let done = app.run("preset.save", params);
    match &done {
        Ok(_) => reopen_manager(app, &d, &name),
        Err(e) => keep_open(app, d, e),
    }
    done
}

/// The preset manager the options `d` were opened from, with the user preset `name` selected when there is one.
fn reopen_manager(app: &mut DesignApp, d: &Dialog, name: &str) {
    let manager = d.fields.get(MANAGER).and_then(Value::as_object).cloned().unwrap_or_default();
    crate::presets_dialog::reopen(app, &manager, TrapSettings::ID, Some(name));
}

/// After Cancel: options opened from the preset manager go back to it.
pub(crate) fn cancelled(app: &mut DesignApp, d: &Dialog) {
    if d.id == OPTIONS_ID && d.b("user") {
        reopen_manager(app, d, &d.s("name"));
    }
    if d.id == LOAD_ID {
        app.ui.trap_load = None;
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Delete

/// Delete Trap Preset for the document's presets among `names`. The built-ins stay; with nothing else named, the
/// reason is said and no dialog opens.
pub(crate) fn open_delete(app: &mut DesignApp, names: &[String]) -> Result<Value, String> {
    let (own, builtins): (Vec<String>, Vec<String>) = names.iter().cloned().partition(|n| !trapping::is_builtin(n));
    if app.session.active().is_none() {
        return Err("no document open".into());
    }
    if own.is_empty() {
        let reason = if builtins.is_empty() { SELECT_TO_DELETE } else { BUILT_IN };
        let reason = tr(&app.ui.language, reason).to_owned();
        app.status_announced(reason.clone());
        return Err(reason);
    }
    let fields = json!({"names": own, "skipped": !builtins.is_empty(), "replacement": DEFAULT});
    let d = bound(app, DELETE_ID, fields);
    super::replace_dialog(app, d);
    Ok(Value::Null)
}

/// Why Delete does nothing with only built-ins selected, and with nothing selected.
pub(crate) const BUILT_IN: &str = "The built-in presets can't be deleted";
pub(crate) const SELECT_TO_DELETE: &str = "Select a preset to delete";

fn names_in(d: &Dialog) -> Vec<String> {
    d.fields.get("names").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// The presets among `names` that pages of the active document use, with how many pages.
fn used(app: &DesignApp, names: &[String]) -> Vec<(String, usize)> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let usage = trapping::Usage::of(&st.doc);
    names.iter().map(|n| (n.clone(), usage.pages(n))).filter(|(_, pages)| *pages > 0).collect()
}

/// Whether pages of the active document use preset `name`, so deleting it asks for a replacement.
pub(crate) fn in_use(app: &DesignApp, name: &str) -> bool {
    !used(app, &[name.to_owned()]).is_empty()
}

/// "Used by 1 page" or "Used by {n} pages".
pub(crate) fn used_by(lang: &str, pages: usize) -> String {
    if pages == 1 { tr(lang, "Used by 1 page").to_owned() } else { tr(lang, "Used by {n} pages").replace("{n}", &pages.to_string()) }
}

fn delete(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    if let Some(reason) = elsewhere(app, d) {
        line(ui, &reason);
        return None;
    }
    let lang = app.ui.language.clone();
    let names = names_in(d);
    let used = used(app, &names);
    d.fields.insert(SHOWN_USE.into(), json!(used));
    let question = match names.as_slice() {
        [name] => tr(&lang, "Delete the trap preset \"{name}\"?").replace("{name}", name),
        _ => tr(&lang, "Delete {n} trap presets?").replace("{n}", &names.len().to_string()),
    };
    let left: Vec<(String, String)> = app
        .session
        .active()
        .map(|st| trapping::rows(&st.doc).into_iter().filter(|r| !names.contains(&r.name)).map(|r| (r.name.clone(), r.name)).collect())
        .unwrap_or_default();
    Stack::new().id_salt("trap_preset_delete").fill_width().show(ui, |ui, _| {
        line(ui, &question);
        if !used.is_empty() {
            for (name, pages) in &used {
                line(ui, &format!("{name}: {}", used_by(&lang, *pages)));
            }
            let label = tr(&lang, "Replace with:").to_owned();
            let mut picked = None;
            let now = d.s("replacement");
            field(ui, &label, "trap_replacement", |ui| picked = pick(ui, "trap_replacement", &label, &now, &left, true).or(picked.take()));
            if let Some(picked) = picked {
                d.fields.insert("replacement".into(), json!(picked));
            }
        }
        status_line(ui, d, &lang);
    });
    None
}

/// The draft field with the use of the presets as the dialog last showed it.
const SHOWN_USE: &str = "shownUse";

fn confirm_delete(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    if let Some(reason) = elsewhere(app, &d) {
        keep_open(app, d, &reason);
        return Err(reason);
    }
    let names = names_in(&d);
    let used = used(app, &names);
    // Without the choice of a replacement on screen, no pages are given one.
    if !used.is_empty() && d.fields.get(SHOWN_USE) != Some(&json!(used)) {
        return refuse(app, d, |_| "The pages that use these presets changed. Check the replacement.");
    }
    let rows = |app: &DesignApp| -> Vec<String> {
        app.session.active().map(|st| trapping::rows(&st.doc).into_iter().map(|r| r.name).collect()).unwrap_or_default()
    };
    let at = rows(app).iter().position(|n| names.contains(n)).unwrap_or(0);
    let mut params = json!({"names": names});
    if !used.is_empty() {
        params["replacement"] = json!(d.s("replacement"));
    }
    let done = app.run("trap.presetDelete", params);
    match &done {
        Ok(_) => {
            // The row that took the place of the first one deleted, else the last row.
            let left = rows(app);
            let next = left.get(at).or(left.last()).cloned();
            crate::panels::trap_presets::select(app, next.into_iter().collect());
            let lang = &app.ui.language;
            let mut said = match names.as_slice() {
                [name] => tr(lang, "Deleted {name}.").replace("{name}", name),
                _ => tr(lang, "Deleted {n} presets.").replace("{n}", &names.len().to_string()),
            };
            if d.b("skipped") {
                said = format!("{said} {}", tr(lang, "The built-in presets were left: they can't be deleted."));
            }
            app.status_announced(said);
        }
        Err(e) => keep_open(app, d, e),
    }
    done
}

// ---------------------------------------------------------------------------------------------------------------------
// Load

/// The purpose of a file a browser delivers for Load Trap Presets; the web shell offers preset files and documents for
/// every purpose that starts with `presets:`.
pub(crate) const LOAD_PURPOSE: &str = "presets:trap:document";

/// Load Trap Presets…: the file chosen, or `path`.
pub(crate) fn pick_file(app: &mut DesignApp, path: Option<&str>) -> Result<Value, String> {
    if app.session.active().is_none() {
        return Err("no document open".into());
    }
    if let Some(path) = path {
        return load_from(app, json!({"path": path}));
    }
    let request = app.import_request(LOAD_PURPOSE);
    if let Some(open) = app.services.open_async.as_mut() {
        open(request);
        return Ok(Value::Null);
    }
    app.ask_open("presets", Bound::Document, |app, path| load_from(app, json!({"path": path})))
}

/// Loads the presets of `source` (`path`, or `base64` and `name`), asking first when the document has presets of their
/// names with other settings.
pub(crate) fn load_from(app: &mut DesignApp, source: Value) -> Result<Value, String> {
    let conflicts = conflicts(app, &source).inspect_err(|e| app_says(app, e))?;
    if conflicts.as_array().is_none_or(Vec::is_empty) {
        return load_now(app, source, "rename").inspect_err(|e| app_says(app, e));
    }
    // Kept beside the dialog: its draft is copied every pass, and a delivered file can be large.
    app.ui.trap_load = Some(std::sync::Arc::new(source));
    let d = bound(app, LOAD_ID, json!({"names": conflicts, "onConflict": "rename"}));
    super::replace_dialog(app, d);
    Ok(Value::Null)
}

/// The names the presets of `source` would meet in the document, as a list.
fn conflicts(app: &mut DesignApp, source: &Value) -> Result<Value, String> {
    let mut probe = source.clone();
    probe["dryRun"] = json!(true);
    app.run("trap.presetLoad", probe).map(|found| found["conflicts"].clone())
}

fn app_says(app: &mut DesignApp, text: &str) {
    app.status_announced(text.to_owned());
}

fn load_now(app: &mut DesignApp, mut params: Value, on_conflict: &str) -> Result<Value, String> {
    params["onConflict"] = json!(on_conflict);
    let r = app.run("trap.presetLoad", params)?;
    let mut loaded: Vec<String> =
        ["added", "replaced"].iter().flat_map(|k| r[*k].as_array().into_iter().flatten()).filter_map(Value::as_str).map(str::to_owned).collect();
    loaded.extend(r["renamed"].as_array().into_iter().flatten().filter_map(|v| v["to"].as_str()).map(str::to_owned));
    if !loaded.is_empty() {
        crate::panels::trap_presets::select(app, loaded);
    }
    let mut said = crate::presets_dialog::import_summary(&app.ui.language, &r);
    for warning in r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        // The panel's note says this one.
        if warning != trapping::UNAVAILABLE {
            said = format!("{said} {warning}.");
        }
    }
    app_says(app, &said);
    Ok(r)
}

/// The most names the question lists.
const LISTED: usize = 10;

fn load(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    if let Some(reason) = elsewhere(app, d) {
        line(ui, &reason);
        return None;
    }
    let lang = app.ui.language.clone();
    let names = names_in(d);
    let mut listed = names.iter().take(LISTED).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > LISTED {
        listed.push('…');
    }
    let options: Vec<(Value, String)> = captioned(&lang, &[("rename", "Keep Both"), ("replace", "Replace"), ("skip", "Skip")]);
    Stack::new().id_salt("trap_preset_load").fill_width().show(ui, |ui, _| {
        line(ui, &tr(&lang, "The document already has presets with these names: {names}").replace("{names}", &listed));
        let label = tr(&lang, "For these names:").to_owned();
        field(ui, &label, "trap_conflict", |ui| choice(ui, d, &Attrs::new("", &Value::Null), "onConflict", &label, &options, true));
        status_line(ui, d, &lang);
    });
    None
}

fn confirm_load(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    if let Some(reason) = elsewhere(app, &d) {
        keep_open(app, d, &reason);
        return Err(reason);
    }
    let Some(source) = app.ui.trap_load.clone() else { return Err("no file to load".into()) };
    // The answer is for the names the question listed: with others it is asked again.
    let done = match conflicts(app, &source) {
        Ok(now) if Some(&now) != d.fields.get("names") && now.as_array().is_some_and(|names| !names.is_empty()) => {
            let mut d = d;
            d.fields.insert("names".into(), now);
            return refuse(app, d, |_| "The presets of the document changed. Check the names again.");
        }
        Ok(_) => load_now(app, (*source).clone(), &d.s("onConflict")),
        Err(e) => Err(e),
    };
    match &done {
        Ok(_) => app.ui.trap_load = None,
        Err(e) => keep_open(app, d, e),
    }
    done
}

/// OK of the trap preset dialogs.
pub(crate) fn confirm(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    match d.id.as_str() {
        OPTIONS_ID => confirm_options(app, d),
        LOAD_ID => confirm_load(app, d),
        _ => confirm_delete(app, d),
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod tests {
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use serde_json::{Value, json};

    use crate::dialogs::table_layout_kit as kit;

    fn status(h: &egui_kittest::Harness<'_, crate::DesignApp>) -> String {
        kit::draft(h).s("status")
    }

    fn settings(h: &mut egui_kittest::Harness<'_, crate::DesignApp>, name: &str) -> Value {
        let found = h.state_mut().run("preset.get", json!({"kind": "trap", "name": name, "source": "document"})).unwrap();
        found["settings"].clone()
    }

    /// A number outside its range is held to it and the dialog says so. A width the field shows rounded in the ruler
    /// unit stays as it was when the field is only passed through, so OK then adds no undo step.
    #[test]
    fn numbers_are_held_to_their_range_and_untouched_widths_stay() {
        let mut app = kit::app(1, false);
        app.run("document.preferences", json!({"horizontalUnits": "millimeters", "verticalUnits": "millimeters"})).unwrap();
        app.run("trap.presetSave", json!({"name": "Coated"})).unwrap();
        super::open_options(&mut app, Some("Coated")).unwrap();
        let mut h = kit::harness(app);
        let (before, steps) = (settings(&mut h, "Coated"), kit::undo_steps(&h));
        kit::click(&mut h, kit::FIELD, "Default:", 0);
        kit::key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
        crate::dialogs::confirm(h.state_mut()).unwrap();
        kit::steps(&mut h, 2);
        assert_eq!((settings(&mut h, "Coated"), kit::undo_steps(&h)), (before, steps));

        super::open_options(h.state_mut(), Some("Coated")).unwrap();
        kit::steps(&mut h, 3);
        kit::type_and_commit(&mut h, "Step:", 0, "150");
        assert_eq!(edit(&h, "step"), Some(100.0));
        assert!(!status(&h).is_empty(), "the dialog says what it did");
        kit::type_and_commit(&mut h, "Default:", 0, "120 pt");
        assert_eq!(edit(&h, "widthDefault"), Some(designcraft_engine::trapping::MAX_WIDTH));
        assert!(!status(&h).is_empty());
        // The limit as the field shows it is a little over the exact one.
        kit::type_and_commit(&mut h, "Black:", 0, "35.278");
        assert_eq!(edit(&h, "widthBlack"), Some(designcraft_engine::trapping::MAX_WIDTH));
        assert_eq!(status(&h), "");
    }

    /// OK on a preset deleted while its options were open makes no other preset of that name: the dialog stays and says
    /// so.
    #[test]
    fn ok_on_a_deleted_preset_keeps_the_dialog_open() {
        let mut app = kit::app(1, false);
        app.run("trap.presetSave", json!({"name": "Coated", "settings": {"widthDefault": 2}})).unwrap();
        super::open_options(&mut app, Some("Coated")).unwrap();
        app.ui.dialog.as_mut().unwrap().fields.insert(format!("{}step", super::EDIT), json!(20));
        app.run("trap.presetDelete", json!({"names": ["Coated"]})).unwrap();
        assert!(crate::dialogs::confirm(&mut app).is_err());
        assert!(!app.ui.dialog.as_ref().unwrap().s("status").is_empty());
        assert_eq!(app.run("trap.presetUnused", json!({})).unwrap(), json!([]));
    }

    /// The hint under a field is the description of the field that takes the focus, of a width as of a number, and goes
    /// when the value no longer calls for it.
    #[test]
    fn the_hint_under_a_field_describes_the_field() {
        let mut app = kit::app(1, false);
        // Each value calls for another hint; Default has none.
        let odd = json!({"widthDefault": 1, "widthBlack": 3, "blackColor": 50, "blackDensity": 3});
        app.run("trap.presetSave", json!({"name": "Coated", "settings": odd})).unwrap();
        super::open_options(&mut app, Some("Coated")).unwrap();
        let mut h = kit::harness(app);
        kit::steps(&mut h, 3);
        let described = |h: &egui_kittest::Harness<'_, crate::DesignApp>, label: &str| {
            let field = h.query_all_by_label(label).find(|n| kit::FIELD.contains(&n.accesskit_node().role()));
            field.unwrap_or_else(|| panic!("no field named {label}")).accesskit_node().description().unwrap_or_default()
        };
        let base: super::TrapSettings = serde_json::from_value(settings(&mut h, "Coated")).unwrap();
        let hints = super::hints(&base);
        for (label, hint) in [("Black:", hints.width_black), ("Black Color:", hints.black_color), ("Black Density:", hints.black_density)] {
            let hint = hint.unwrap_or_else(|| panic!("{label} has a hint"));
            assert!(described(&h, label).contains(hint), "{label} {}", described(&h, label));
        }
        assert_eq!(described(&h, "Default:"), "");
        kit::type_and_commit(&mut h, "Black:", 0, "2 pt");
        assert_eq!(described(&h, "Black:"), "");
    }

    fn edit(h: &egui_kittest::Harness<'_, crate::DesignApp>, key: &str) -> Option<f64> {
        super::edits(kit::draft(h)).get(key).and_then(Value::as_f64)
    }
}
