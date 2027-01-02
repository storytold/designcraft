//! The Preflight Profile Editor: a profile's name and description, the rule groups, and the rules of the selected
//! group, each with its switch, its severity and its limits. Everything about the rules comes from [`RULES`].
//!
//! The draft lives in `app.ui.dialog` like every other dialog's, so the control channel's `ui.dialog.confirm` and
//! `ui.dialog.cancel` work on it: `name`, `description`, and `settings`, the profile's rules as `preset.save` takes
//! them. `stored` names the user profile that Save replaces, and is missing until a new or copied profile is saved.
//! `opened` is the draft as it was opened or last saved. While the dialog asks whether to discard the changes, confirm
//! discards them and cancel goes back to the draft.

use craft_behavior::ColumnWidth;
use craft_theme::variant::Tone;
use craft_ui_widgets::buttons::{Button, IconButton};
use craft_ui_widgets::contract::{Bind, Entry, Gap, LeastHeight, Politeness, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, announce};
use craft_ui_widgets::display::{Divider, Shade, Text};
use craft_ui_widgets::form::{Field, FieldGroup, Help};
use craft_ui_widgets::layout::GridFit;
use craft_ui_widgets::layout_components::{Grid, Row, Stack};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::text::{NumberField, StepArrows, TextField};
use designcraft_doc::presets::same_name;
use designcraft_engine::preflight_profile::{GROUPS, ParamDef, ParamKind, PreflightProfile, RULES, RuleDef, Severity};
use designcraft_engine::presets::{self, PresetKind as _, Source};
use egui::{AsIdSalt, Ui};
use serde_json::{Map, Value, json};

use crate::DesignApp;
use crate::dialogs::Dialog;
use crate::dialogs::framework::{self, Form};
use crate::effects_dialog::form::{check, choose, edited};

/// The dialog's id.
pub const ID: &str = "preflightProfile";

/// The dialog's form. Save acts and keeps the dialog open.
pub(crate) const FORM: Form = Form { actions: &[("Save", SAVE)], ..Form::new(form).width(760.0).opens_at_width().escape_keeps_typing() };

/// The preset kind of the profiles.
pub(crate) const KIND: &str = PreflightProfile::ID;

// Dialog fields; the module's description says what the draft's hold.
const NAME: &str = "name";
const DESCRIPTION: &str = "description";
const SETTINGS: &str = "settings";
const STORED: &str = "stored";
const OPENED: &str = "opened";
/// The group whose rules show: its label in [`GROUPS`].
const GROUP: &str = "group";
/// Why the last save failed.
const STATUS: &str = "status";
/// The dialog asks whether to discard the changes.
const ASKING: &str = "discarding";
/// The Save button was pressed.
const SAVE: &str = "_save";
/// The fields of the preset manager the editor was opened from.
const MANAGER: &str = "returnTo";

/// A rule's switch and its severity.
const RULE_COLUMNS: &[ColumnWidth] = &[ColumnWidth::Fixed(270.0), ColumnWidth::Content];

/// The height the rules keep however few the group has, so the dialog changes size less between groups.
const RULES_HEIGHT: f32 = 340.0;
/// What the name and the description take of the room of the dialog's body.
const HEAD_HEIGHT: f32 = 100.0;
/// The least the rules keep in a small window.
const LEAST_RULES_HEIGHT: f32 = 120.0;

/// The page size a new row of a size list starts with, in points: A4.
const NEW_SIZE: (f64, f64) = (595.276, 841.89);

// ---------------------------------------------------------------------------------------------------------------------
// Opening

/// `app.editPreflightProfile {name?}`: a new profile without a name, the user profile of that name, or a copy of the
/// built-in or the document's profile of that name.
pub(crate) fn command(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    match p.get("name").and_then(Value::as_str).map(str::trim).filter(|name| !name.is_empty()) {
        None => open_new(app, None),
        Some(name) => match user_profile(app, name) {
            Some(stored) => open_stored(app, &stored, None)?,
            None => {
                let found = app.run("preset.get", json!({"kind": KIND, "name": name})).map_err(|e| reason(&e))?;
                let name = found["name"].as_str().unwrap_or(name);
                let copy = presets::kind(KIND).and_then(|kind| kind.copy_name(&app.session, name));
                let copy = copy.ok_or_else(|| crate::i18n::tr(&app.ui.language, "No free name for a copy of {name}.").replace("{name}", name))?;
                open(app, &copy, &found["settings"], None, None);
            }
        },
    }
    Ok(Value::Null)
}

/// The preset manager's New….
pub(crate) fn new_from_manager(app: &mut DesignApp) {
    let manager = crate::presets_dialog::open_fields(app);
    open_new(app, manager);
}

/// The preset manager's Edit… on the user profile `name`.
pub(crate) fn edit_from_manager(app: &mut DesignApp, name: &str) {
    let manager = crate::presets_dialog::open_fields(app);
    if let Err(e) = open_stored(app, name, manager) {
        app.status_announced(e);
    }
}

/// The preset manager's Edit a Copy…: the copy is kept once it is saved.
pub(crate) fn copy_from_manager(app: &mut DesignApp, settings: &Value, name: &str) {
    let manager = crate::presets_dialog::open_fields(app);
    open(app, name, settings, None, manager);
}

fn open_new(app: &mut DesignApp, manager: Option<Map<String, Value>>) {
    let settings = serde_json::to_value(PreflightProfile::default()).unwrap_or_default();
    open(app, "", &settings, None, manager);
}

fn open_stored(app: &mut DesignApp, name: &str, manager: Option<Map<String, Value>>) -> Result<(), String> {
    let found = app.run("preset.get", json!({"kind": KIND, "name": name, "source": "user"})).map_err(|e| reason(&e))?;
    open(app, name, &found["settings"], Some(name), manager);
    Ok(())
}

fn open(app: &mut DesignApp, name: &str, settings: &Value, stored: Option<&str>, manager: Option<Map<String, Value>>) {
    let mut d = Dialog::new(ID, Value::Null);
    d.fields.insert(GROUP.into(), json!(GROUPS[0].0));
    fill(&mut d, name, settings);
    if let Some(stored) = stored {
        d.fields.insert(STORED.into(), json!(stored));
    }
    if let Some(manager) = manager {
        d.fields.insert(MANAGER.into(), Value::Object(manager));
    }
    crate::dialogs::replace_dialog(app, d);
}

// ---------------------------------------------------------------------------------------------------------------------
// The draft

/// Puts a profile in the draft, as the state its changes are measured from.
fn fill(d: &mut Dialog, name: &str, settings: &Value) {
    let settings = checked(settings).unwrap_or_else(|_| settings.clone());
    let mut rules = settings.clone();
    let description = rules.as_object_mut().and_then(|map| map.remove(DESCRIPTION));
    d.fields.insert(NAME.into(), json!(name));
    d.fields.insert(DESCRIPTION.into(), description.unwrap_or_else(|| json!("")));
    d.fields.insert(SETTINGS.into(), rules);
    d.fields.insert(OPENED.into(), json!({"name": name, "settings": settings}));
}

/// The drafted profile as `preset.save` takes it.
fn drafted(d: &Dialog) -> Value {
    let mut settings = d.fields.get(SETTINGS).cloned().unwrap_or_else(|| json!({}));
    if let Some(map) = settings.as_object_mut() {
        map.insert(DESCRIPTION.into(), json!(d.s(DESCRIPTION)));
    }
    settings
}

/// `settings` as the engine would store them: every rule, each limit in its range.
fn checked(settings: &Value) -> Result<Value, String> {
    let kind = presets::kind(KIND).ok_or_else(|| presets::unknown_kind(KIND))?;
    kind.normalise("preset.save", settings).map_err(|e| reason(&e.to_string()))
}

/// Whether saving would change something. Settings that can't be saved count as changed.
fn changed(d: &Dialog) -> bool {
    let Some(opened) = d.fields.get(OPENED) else { return true };
    let named_same = opened["name"].as_str() == Some(d.s(NAME).trim());
    !(named_same && checked(&drafted(d)).is_ok_and(|now| now == opened["settings"]))
}

/// The user profile the draft was read from or last saved as.
fn stored_name(d: &Dialog) -> Option<&str> {
    d.fields.get(STORED).and_then(Value::as_str)
}

/// The user profile named `name`, ignoring case, in its stored spelling.
fn user_profile(app: &DesignApp, name: &str) -> Option<String> {
    let listed = presets::names::<PreflightProfile>(&app.session);
    listed.into_iter().find(|l| l.source == Source::User && same_name(&l.name, name)).map(|l| l.name)
}

/// A command's error without the words that name the command.
fn reason(error: &str) -> String {
    let message = error.strip_prefix("invalid parameters for `").and_then(|rest| rest.split_once("`: "));
    message.map_or(error, |(_, message)| message).to_owned()
}

/// `value`'s member `key`, making `value` an object when it is none.
fn member<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    if !value.is_object() {
        *value = json!({});
    }
    match value {
        Value::Object(map) => map.entry(key.to_owned()).or_insert(Value::Null),
        other => other,
    }
}

/// The drafted value of `key` (`on`, `severity` or a parameter's id) of a rule.
fn setting<'a>(d: &'a Dialog, def: &RuleDef, key: &str) -> Option<&'a Value> {
    d.fields.get(SETTINGS)?.get(def.category.id())?.get(def.id)?.get(key)
}

fn set(d: &mut Dialog, def: &RuleDef, key: &str, value: Value) {
    let settings = d.fields.entry(SETTINGS).or_insert_with(|| json!({}));
    *member(member(member(settings, def.category.id()), def.id), key) = value;
}

fn is_on(d: &Dialog, def: &RuleDef) -> bool {
    setting(d, def, "on").and_then(Value::as_bool).unwrap_or(def.on)
}

// ---------------------------------------------------------------------------------------------------------------------
// Saving and closing

/// Saves the draft and shows what the engine stored. A profile that was stored before is renamed first when its name
/// was changed, then replaced; any other one must have a free name. The error says which step failed; the steps after it
/// have not run. Returns the warning of a rename that could not change everything that names the profile.
fn save(app: &mut DesignApp, d: &mut Dialog) -> Result<Option<String>, String> {
    let name = d.s(NAME).trim().to_owned();
    if name.is_empty() {
        return Err(crate::i18n::tr(&app.ui.language, "Enter a name for the profile.").to_owned());
    }
    // Settings the engine would refuse are found before the rename.
    let settings = checked(&drafted(d))?;
    // A profile deleted while the editor was open is saved as a new one.
    let stored = stored_name(d).and_then(|stored| user_profile(app, stored));
    let replace = stored.is_some();
    let mut warning = None;
    if let Some(from) = stored.filter(|from| *from != name) {
        let renamed = app.run("preset.rename", json!({"kind": KIND, "name": from, "newName": name})).map_err(|e| reason(&e))?;
        // Kept at once, so another try after a failed save finds the profile under its new name.
        d.fields.insert(STORED.into(), json!(name));
        warning = renamed["warning"].as_str().map(str::to_owned);
    }
    let params = json!({"kind": KIND, "name": name, "settings": settings, "replace": replace});
    let saved = app.run("preset.save", params).map_err(|e| reason(&e))?;
    let name = saved["name"].as_str().unwrap_or(&name).to_owned();
    let kept = app.run("preset.get", json!({"kind": KIND, "name": name, "source": "user"}));
    fill(d, &name, &kept.map_or(settings, |kept| kept["settings"].clone()));
    d.fields.insert(STORED.into(), json!(name));
    d.fields.remove(STATUS);
    Ok(warning)
}

/// Shows why a save failed under the name, on the status line and to a screen reader.
fn refuse(app: &mut DesignApp, d: &mut Dialog, why: &str) {
    d.fields.insert(STATUS.into(), json!(why));
    d.announce_status = true;
    app.status(why);
}

/// OK: saves a new or changed profile and closes; a failed save keeps the dialog open. While the dialog asks whether to
/// discard the changes, closes without saving.
pub(crate) fn confirm(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let mut d = d.clone();
    if d.b(ASKING) {
        close(app, &d);
        return Ok(Value::Null);
    }
    if stored_name(&d).is_none() || changed(&d) {
        match save(app, &mut d) {
            Ok(Some(warning)) => app.status(warning),
            Ok(None) => {}
            Err(why) => {
                refuse(app, &mut d, &why);
                app.ui.dialog = Some(d);
                return Err(why);
            }
        }
    }
    close(app, &d);
    Ok(json!({"name": d.s(NAME)}))
}

/// Cancel and Escape: closes an unchanged draft and asks about a changed one; from the question, goes back to the draft.
pub(crate) fn cancelled(app: &mut DesignApp, mut d: Dialog) {
    if d.fields.remove(ASKING).is_some() {
        app.ui.dialog = Some(d);
    } else if changed(&d) {
        d.fields.insert(ASKING.into(), json!(true));
        app.ui.dialog = Some(d);
    } else {
        close(app, &d);
    }
}

/// The editor closed: the preset manager opens again when it came from there, with the profile selected.
fn close(app: &mut DesignApp, d: &Dialog) {
    if let Some(Value::Object(manager)) = d.fields.get(MANAGER) {
        crate::presets_dialog::reopen(app, manager, KIND, stored_name(d));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The form

fn form(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    Stack::new().id_salt("preflight_profile").fill_width().gap(Gap::Section).show(ui, |ui, _| {
        head(&lang, ui, d);
        body(&lang, ui, d);
    });
    let answer = if d.b(ASKING) { ask_discard(app, ui, d) } else { None };
    // After the fields, so an edit that ends in this pass is saved too; a measuring run ends no edit.
    let measuring = ui.is_sizing_pass() || craft_ui_widgets::runtime::measure::active(ui.ctx());
    if !measuring && d.fields.remove(SAVE).is_some() {
        match save(app, d) {
            Ok(warning) => {
                let said = warning.unwrap_or_else(|| crate::i18n::tr(&lang, "Preset saved.").to_owned());
                announce(ui.ctx(), said.clone(), Politeness::Polite);
                app.status(said);
            }
            Err(why) => refuse(app, d, &why),
        }
        ui.ctx().request_repaint();
    }
    answer
}

/// The name, with the reason of a failed save under it, and the description.
fn head(lang: &str, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    FieldGroup::new(tr("Preflight Profile Editor")).id_salt("preflight_profile_head").show(ui, |ui, _| {
        let status = Some(d.s(STATUS)).filter(|status| !status.is_empty());
        if text(ui, d, NAME, &tr("Name:"), status) {
            d.fields.remove(STATUS);
        }
        text(ui, d, DESCRIPTION, &tr("Description:"), None);
    });
}

/// A text field over the draft text of `key`, with `error` under it. The draft follows the text as it is typed. Returns
/// whether it changed.
fn text(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, error: Option<String>) -> bool {
    let before = d.s(key);
    let mut now = before.clone();
    let field = Field::new(label.to_owned()).id_salt(("preflight_profile_field", key.to_owned()));
    let field = match error {
        Some(error) => field.help(Help::Status(Tone::Bad, error.into())),
        None => field,
    };
    field.show(ui, |ui, _| {
        let out = TextField::new(label.to_owned(), Bind::given(before.clone()))
            .id_salt(("preflight_profile_text", key.to_owned()))
            .limit(None::<usize>)
            .sizing(Sizing::FillWidth)
            .show(ui);
        if let Some(next) = out.events.landed() {
            now.clone_from(next);
        }
    });
    let edited = now != before;
    if edited {
        d.fields.insert(key.into(), json!(now));
    }
    edited
}

/// The groups, each with how many of its rules are on, beside the rules of the selected one.
fn body(lang: &str, ui: &mut Ui, d: &mut Dialog) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let count = tr("{group}: {n} of {m} on");
    let all = &GROUPS;
    let groups: Vec<(&str, String)> = all
        .iter()
        .map(|(label, categories)| {
            let rules: Vec<&RuleDef> = RULES.iter().filter(|def| categories.contains(&def.category)).collect();
            let on = rules.iter().filter(|def| is_on(d, def)).count();
            (*label, count.replace("{group}", &tr(label)).replace("{n}", &on.to_string()).replace("{m}", &rules.len().to_string()))
        })
        .collect();
    let picked = d.s(GROUP);
    let (current, categories) = all.iter().find(|(label, _)| *label == picked).unwrap_or(&all[0]);
    let room = (framework::body_room(ui) - HEAD_HEIGHT).max(LEAST_RULES_HEIGHT);
    let least = LeastHeight::Points(RULES_HEIGHT.min(room));
    Row::new().id_salt("preflight_profile_body").fill_width().gap(Gap::Section).least_height(least).show(ui, |ui, _| {
        Stack::new().id_salt("preflight_profile_groups_column").show(ui, |ui, _| {
            if let Some(next) = framework::section_list(ui, "preflight_profile_groups", tr("Categories"), &groups, current) {
                d.fields.insert(GROUP.into(), json!(next));
                ui.ctx().request_repaint();
            }
        });
        Divider::vertical().show(ui);
        let rules = Stack::new().id_salt(("preflight_profile_rules", *current)).fill_width().scroll(Scroll::vertical()).room_height(room);
        rules.show(ui, |ui, _| {
            for def in RULES.iter().filter(|def| categories.contains(&def.category)) {
                rule(lang, ui, d, def);
            }
        });
    });
}

/// A rule: its switch and severity, and under them its parameters.
fn rule(lang: &str, ui: &mut Ui, d: &mut Dialog, def: &RuleDef) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let label = tr(def.label);
    let at = (def.category.id(), def.id);
    Stack::new().id_salt(("preflight_rule", at)).fill_width().show(ui, |ui, _| {
        Grid::new(RULE_COLUMNS).id_salt(("preflight_rule_row", at)).fit(GridFit::Fixed).show(ui, |ui, _| {
            if let Some(on) = check(ui, ("preflight_rule_on", at), &label, is_on(d, def)) {
                set(d, def, "on", json!(on));
            }
            let severity = setting(d, def, "severity").and_then(Value::as_str).unwrap_or(def.severity.id()).to_owned();
            let entries = [(Severity::Error, "Error"), (Severity::Warning, "Warning")].map(|(s, name)| Entry::new(s.id().to_owned(), tr(name)));
            let name = tr("Severity: {rule}").replace("{rule}", &label);
            if let Some(next) = choose(ui, ("preflight_rule_severity", at), &name, severity, &entries) {
                set(d, def, "severity", json!(next));
            }
        });
        if def.live && def.params.is_empty() {
            return;
        }
        Stack::new().id_salt(("preflight_rule_settings", at)).indent(2).fill_width().show(ui, |ui, _| {
            if !def.live {
                Text::new(tr("Not checked live")).shade(Shade::Muted).show(ui);
            }
            FieldGroup::new(label.clone()).id_salt(("preflight_rule_params", at)).show(ui, |ui, _| {
                for p in def.params {
                    param(lang, ui, d, def, p, &label);
                }
            });
        });
    });
}

/// A parameter's field, by its kind. Its name says which rule it belongs to, after the label it shows.
fn param(lang: &str, ui: &mut Ui, d: &mut Dialog, def: &RuleDef, p: &ParamDef, rule: &str) {
    let caption = crate::i18n::tr(lang, p.label).to_owned();
    if matches!(p.kind, ParamKind::Sizes) {
        sizes(lang, ui, d, def, p, &caption);
        return;
    }
    let name = format!("{caption}: {rule}");
    let at = (def.category.id(), def.id, p.id);
    let mut next = None;
    Field::new(caption).id_salt(("preflight_param", at)).show(ui, |ui, _| {
        let held = setting(d, def, p.id);
        let number = held.and_then(Value::as_f64);
        let salt = ("preflight_param_value", at);
        match &p.kind {
            ParamKind::Number { default, min, max } => {
                let step = if default.fract() == 0.0 { 1.0 } else { 0.1 };
                let look = Look { range: Some((*min, *max)), step, unit: p.unit, whole: false };
                // An emptied field goes back to the number it had.
                if let Some(Some(n)) = number_field(ui, salt, &name, Some(number.unwrap_or(*default)), &look) {
                    next = Some(json!(n));
                }
            }
            ParamKind::Count { default, min, max } => {
                let look = Look { range: Some((f64::from(*min), f64::from(*max))), step: 1.0, unit: p.unit, whole: true };
                match number_field(ui, salt, &name, number.or(default.map(f64::from)), &look) {
                    Some(Some(n)) => next = Some(json!(n.round())),
                    Some(None) if default.is_none() => next = Some(Value::Null),
                    _ => {}
                }
            }
            ParamKind::Choice { options } => {
                let current = held.and_then(Value::as_str).or(options.first().map(|o| o.0)).unwrap_or_default().to_owned();
                let entries: Vec<Entry<String>> =
                    options.iter().map(|(id, label)| Entry::new((*id).to_owned(), crate::i18n::tr(lang, label).to_owned())).collect();
                let out = Select::new(name.clone(), Bind::given(current.clone()), &entries).keeps_name(true).id_salt(salt).show(ui);
                if let Some(id) = edited(out.events, current) {
                    next = Some(json!(id));
                }
            }
            ParamKind::Sizes => {}
        }
    });
    if let Some(next) = next {
        set(d, def, p.id, next);
    }
}

/// How a number field reads and steps.
struct Look {
    /// Without one the engine's range applies when the profile is saved.
    range: Option<(f64, f64)>,
    step: f64,
    unit: &'static str,
    whole: bool,
}

/// A number field with a name of its own inside a labelled row: what it holds after an edit, `None` when it was emptied.
fn number_field(ui: &mut Ui, salt: impl AsIdSalt, name: &str, value: Option<f64>, look: &Look) -> Option<Option<f64>> {
    let mut field =
        NumberField::new(name.to_owned(), Bind::given(value)).keeps_name(true).id_salt(salt).step(look.step).step_arrows(StepArrows::Leading);
    if let Some((min, max)) = look.range {
        field = field.range(min..=max);
    }
    if look.whole {
        field = field.snap_typed(true).fixed_decimals(0).commit_decimals(0);
    }
    if !look.unit.is_empty() {
        field = field.unit(look.unit);
    }
    edited(field.show(ui).edit.events, value).filter(|next| next.is_none_or(f64::is_finite))
}

/// A list of page sizes: Add Size, then a row for each size with its sides and a button that removes it.
fn sizes(lang: &str, ui: &mut Ui, d: &mut Dialog, def: &RuleDef, p: &ParamDef, caption: &str) {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let list = setting(d, def, p.id).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut next = list.clone();
    let (mut add, mut added, mut removed) = (None, false, None);
    Field::new(caption.to_owned()).id_salt(("preflight_sizes", p.id)).show(ui, |ui, _| {
        Row::new().id_salt("preflight_sizes_row").show(ui, |ui, _| {
            let button = Button::new(tr("Add Size")).keeps_name(true).id_salt("preflight_sizes_add").show(ui);
            added |= button.clicked();
            add = Some(button.response);
            if list.is_empty() {
                Text::new(tr("Any size")).shade(Shade::Muted).show(ui);
            }
        });
    });
    let look = Look { range: None, step: 1.0, unit: p.unit, whole: false };
    for (at, size) in list.iter().enumerate() {
        let number = (at + 1).to_string();
        let row = tr("Size {n}").replace("{n}", &number);
        Field::new(row.clone()).id_salt(("preflight_size", at)).show(ui, |ui, _| {
            Row::new().id_salt(("preflight_size_row", at)).show(ui, |ui, _| {
                for (key, side) in [("width", "Width"), ("height", "Height")] {
                    if key == "height" {
                        Text::new("\u{d7}").show(ui);
                    }
                    let name = format!("{row}: {}", tr(side));
                    if let Some(Some(n)) = number_field(ui, ("preflight_size_side", at, key), &name, size[key].as_f64(), &look)
                        && let Some(size) = next.get_mut(at)
                    {
                        *member(size, key) = json!(n);
                    }
                }
                let remove = tr("Remove size {n}").replace("{n}", &number);
                let button = IconButton::new(IconSpec::svg(crate::icons::id("trash")))
                    .keeps_name(true)
                    .id_salt(("preflight_size_remove", at))
                    .label(remove.clone())
                    .tooltip(remove)
                    .show(ui);
                if button.clicked() {
                    removed = Some(at);
                }
            });
        });
    }
    if let Some(at) = removed.filter(|at| *at < next.len()) {
        next.remove(at);
        // The pressed button is gone with its row.
        if let Some(add) = add {
            add.request_focus();
        }
    }
    if added {
        next.push(json!({"width": NEW_SIZE.0, "height": NEW_SIZE.1}));
    }
    if next != list {
        set(d, def, p.id, Value::Array(next));
    }
}

/// Asks whether to discard the changes, over the editor: `Some(true)` for Discard, `Some(false)` for Cancel, Enter or
/// Escape, `None` while it stays open. Cancel is the default button, so no single key press after Escape drops the edits.
fn ask_discard(app: &DesignApp, ui: &mut Ui, d: &Dialog) -> Option<bool> {
    use craft_ui_panels::dialog::Dialog as FrameworkDialog;
    use craft_ui_panels::sections::{DialogRole, FooterButton};
    use craft_ui_widgets::runtime::overlay::Backdrop;

    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    let draft = d.s(NAME);
    let name = Some(draft.trim()).filter(|name| !name.is_empty()).or(stored_name(d));
    let question = match name {
        Some(name) => tr("Discard changes to '{name}'?").replace("{name}", name),
        None => tr("Discard the new profile?"),
    };
    let dialog = FrameworkDialog::new(tr("Discard Changes"))
        .id_salt("preflight_profile_discard")
        .opened(Bind::given(true))
        .enabled(ui.is_enabled())
        .backdrop(Backdrop::None)
        .outer_gesture(false)
        .buttons([FooterButton::new(tr("Discard"), DialogRole::Destructive), FooterButton::new(tr("Cancel"), DialogRole::Accept)]);
    let out = framework::in_own_window(dialog, framework::own_windows(app), false)
        .show(ui, |ui, _| {
            Text::new(question.clone()).show(ui);
        })
        .output;
    match (out.picked, out.closed) {
        (Some(0), _) => Some(true),
        (Some(_), _) | (None, Some(_)) => Some(false),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::table_layout_kit as kit;
    use designcraft_engine::preflight_profile::Rule;

    /// An app whose user profiles are `names`, each as `[Basic]`.
    fn app(names: &[&str]) -> DesignApp {
        let mut app = kit::app(1, false);
        for name in names {
            app.run("preset.save", json!({"kind": KIND, "name": name, "settings": {}})).unwrap();
        }
        app
    }

    fn user_names(app: &DesignApp) -> Vec<String> {
        presets::saved::<PreflightProfile>(&app.session).into_iter().map(|(name, _)| name).collect()
    }

    /// Changes the open draft as its fields do.
    fn edit(app: &mut DesignApp, change: impl FnOnce(&mut Dialog)) {
        change(app.ui.dialog.as_mut().filter(|d| d.id == ID).expect("the editor is open"));
    }

    fn missing_links_on(app: &DesignApp, name: &str) -> bool {
        presets::get::<PreflightProfile>(&app.session, name).expect("the profile exists").on(Rule::MissingLinks)
    }

    /// A changed name moves the profile instead of leaving a copy under the old one, and a name another profile has
    /// saves nothing and keeps the draft.
    #[test]
    fn a_renamed_profile_is_moved_and_a_taken_name_saves_nothing() {
        let mut app = app(&["Other", "Proof"]);
        app.run("app.editPreflightProfile", json!({"name": "Proof"})).unwrap();
        edit(&mut app, |d| {
            set(d, Rule::MissingLinks.def(), "on", json!(false));
            d.fields.insert(NAME.into(), json!("Other"));
        });
        assert!(crate::dialogs::confirm(&mut app).is_err());
        assert_eq!(user_names(&app), ["Other", "Proof"]);
        assert!(missing_links_on(&app, "Other") && missing_links_on(&app, "Proof"), "nothing was saved");

        edit(&mut app, |d| {
            assert!(!d.s(STATUS).is_empty(), "the dialog says why");
            d.fields.insert(NAME.into(), json!("Final"));
        });
        crate::dialogs::confirm(&mut app).unwrap();
        assert!(app.ui.dialog.is_none());
        assert_eq!(user_names(&app), ["Final", "Other"]);
        assert!(!missing_links_on(&app, "Final"), "the edit went with the rename");
    }

    /// Save shows a limit as the engine stored it, and saving a new profile again replaces it.
    #[test]
    fn save_shows_the_stored_limit_and_can_be_repeated() {
        let mut app = app(&[]);
        app.run("app.editPreflightProfile", json!({})).unwrap();
        let mut d = app.ui.dialog.clone().unwrap();
        d.fields.insert(NAME.into(), json!("Proof"));
        let def = Rule::LowResolution.def();
        set(&mut d, def, "minPpi", json!(99999));
        save(&mut app, &mut d).unwrap();
        let stored = presets::get::<PreflightProfile>(&app.session, "Proof").unwrap().number(Rule::LowResolution, "minPpi");
        assert!(stored < 99999.0);
        assert_eq!(setting(&d, def, "minPpi").and_then(Value::as_f64), Some(stored));

        d.fields.insert(DESCRIPTION.into(), json!("For the printer"));
        save(&mut app, &mut d).unwrap();
        assert_eq!(user_names(&app), ["Proof"]);
    }

    /// Cancel asks before it drops edits: a second Cancel keeps them, Discard saves nothing and goes back to the manager
    /// the editor was opened from.
    #[test]
    fn cancel_asks_before_it_drops_edits() {
        let mut app = app(&["Proof"]);
        app.run("app.defineProfiles", json!({})).unwrap();
        edit_from_manager(&mut app, "Proof");
        edit(&mut app, |d| set(d, Rule::MissingLinks.def(), "on", json!(false)));
        crate::dialogs::cancel(&mut app);
        crate::dialogs::cancel(&mut app);
        edit(&mut app, |d| assert!(!is_on(d, Rule::MissingLinks.def()) && !d.b(ASKING), "back in the draft"));

        crate::dialogs::cancel(&mut app);
        crate::dialogs::confirm(&mut app).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(crate::presets_dialog::ID));
        assert!(missing_links_on(&app, "Proof"), "nothing was saved");
    }
}
