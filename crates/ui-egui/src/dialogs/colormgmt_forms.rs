//! Framework forms of Edit › Assign Profiles, Object › Image Color Settings and the profile alert that File › Open and
//! Paste show when a document or pasted content carries other colour profiles than the working spaces (or none). Each
//! form edits its draft; OK goes through the host's `confirm`, which runs one command (`color.assignProfiles`,
//! `object.imageColorSettings` or `edit.paste`), and Cancel runs nothing.

use super::Dialog;
use super::frame_forms::{field, message};
use super::framework::Form;
use crate::DesignApp;
use craft_ui_widgets::choice::{Radio, RadioGroup};
use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft_ui_widgets::display::Text;
use craft_ui_widgets::form::FieldGroup;
use craft_ui_widgets::layout_components::Stack;
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::runtime::focus::Initial;
use designcraft_color::cms::Intent;
use egui::Ui;
use serde_json::{Map, Value, json};

/// Edit › Assign Profiles.
pub(crate) const ASSIGN_PROFILES: Form = Form::new(assign_profiles).width(560.0).initial_focus(Initial::First);
/// Object › Image Color Settings.
pub(crate) const IMAGE_COLOR_SETTINGS: Form = Form::new(image_color_settings).width(500.0).initial_focus(Initial::First);
/// The profile questions of an open or a paste.
pub(crate) const PROFILE_ALERT: Form = Form::new(profile_alert).width(560.0).initial_focus(Initial::First).fixed_size();

/// The document colour models a profile is tagged for: the command key and its caption.
const MODELS: [(&str, &str); 2] = [("rgb", "RGB"), ("cmyk", "CMYK")];

/// The intent keys of `color.assignProfiles` and `color.documentProfiles`, with their captions.
const DOC_INTENTS: [(&str, &str); 3] =
    [("solidIntent", "Solid Color Intent:"), ("imageIntent", "Default Image Intent:"), ("blendIntent", "After-Blending Intent:")];

/// How a picker shows: its placeholder for a value none of its entries has, whether it takes input, and its accessible
/// description.
#[derive(Default)]
struct Look {
    placeholder: Option<String>,
    enabled: bool,
    description: Option<String>,
}

impl Look {
    fn on(enabled: bool) -> Self {
        Look { enabled, ..Look::default() }
    }
}

/// A picker over the draft string of `key`, from `options` as (value, caption).
fn pick(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str, options: &[(String, String)], look: Look) {
    let current = d.s(key);
    let entries: Vec<Entry<String>> = options.iter().map(|(value, caption)| Entry::new(value.clone(), caption.clone())).collect();
    let mut select = Select::new(label.to_owned(), Bind::given(current.clone()), &entries)
        .keeps_name(true)
        .id_salt(("colormgmt_select", key.to_owned()))
        .enabled(look.enabled);
    if !options.iter().any(|(value, _)| *value == current) {
        select = select.placeholder(look.placeholder.unwrap_or_else(|| current.clone()));
    }
    if let Some(description) = look.description {
        select = select.description(description);
    }
    if let Some(next) = select.show(ui).events.committed().cloned().filter(|next| *next != current) {
        d.fields.insert(key.into(), json!(next));
    }
}

/// A radio group named `group` over the draft string of `key`, one radio per (value, caption) of `options`, top to
/// bottom; the arrow keys move between them.
fn radios(ui: &mut Ui, d: &mut Dialog, key: &str, group: &str, options: &[(&str, String)]) {
    let before = d.s(key);
    let shown = RadioGroup::new(group.to_owned(), Bind::given(before.clone())).id_salt(("colormgmt_radios", key.to_owned())).show(ui, |ui, _| {
        Stack::new().id_salt(("colormgmt_radio_column", key.to_owned())).show(ui, |ui, _| {
            for (value, caption) in options {
                Radio::new((*value).to_owned()).label(caption.clone()).id_salt(("colormgmt_radio", key.to_owned(), *value)).show(ui);
            }
        });
    });
    if let Some(next) = shown.output.events.landed().filter(|next| **next != before).cloned() {
        d.fields.insert(key.into(), json!(next));
    }
}

/// The names of the profiles of `kind` (`rgb`, `cmyk`) in a `color.settings` `profiles` list, as picker entries.
fn profiles_of(profiles: Option<&Value>, kind: &str) -> Vec<(String, String)> {
    profiles
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|p| p["kind"] == kind)
        .filter_map(|p| p["name"].as_str())
        .map(|name| (name.to_owned(), name.to_owned()))
        .collect()
}

/// The four intents as picker entries after `first` (value, caption).
fn intent_options(lang: &str, first: (&str, &str)) -> Vec<(String, String)> {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    std::iter::once((first.0.to_owned(), tr(first.1))).chain(Intent::ALL.iter().map(|i| (i.id().to_owned(), tr(i.label())))).collect()
}

/// The dialog's refusal under the form, when there is one.
fn status(ui: &mut Ui, d: &Dialog, lang: &str) {
    let status = d.s("status");
    if !status.is_empty() {
        message(ui, crate::i18n::tr(lang, &status));
    }
}

/// A refused confirm keeps the dialog open with the reason, announced once.
fn keep_with_error(app: &mut DesignApp, mut d: Dialog, error: &str) {
    d.fields.insert("status".into(), json!(error));
    d.announce_status = true;
    app.ui.dialog = Some(d);
}

/// The `doc` field: the document `[uid, identity_epoch]` a dialog asks about. A field rather than
/// [`Dialog::document`], because an open's profile alert waits as JSON in a later alert's `after`.
const DOC: &str = "doc";

/// Binds `f` to the active document.
fn bind(app: &DesignApp, f: &mut Map<String, Value>) {
    if let Some(st) = app.session.active() {
        f.insert(DOC.into(), json!([st.uid, st.identity_epoch]));
    }
}

/// The index of the open document `d` is bound to; `None` when it was closed or replaced.
fn bound_index(app: &DesignApp, d: &Dialog) -> Option<usize> {
    let doc = d.fields.get(DOC)?;
    app.session.documents().iter().position(|st| *doc == json!([st.uid, st.identity_epoch]))
}

/// Refuses the confirm of a dialog whose document is no longer the active one: its answers were about that document.
fn check_bound(app: &DesignApp, d: &Dialog) -> Result<(), String> {
    match bound_index(app, d) {
        Some(i) if app.session.active_index() == Some(i) => Ok(()),
        _ => Err("the document this dialog opened on is no longer active".into()),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Assign Profiles

/// Edit › Assign Profiles…: the dialog over the active document's profiles (`color.documentProfiles`) and the working
/// spaces and profiles of Color Settings.
pub(crate) fn open_assign_profiles(app: &mut DesignApp) -> Result<Value, String> {
    let tags = app.session.execute("color.documentProfiles", &json!({})).map_err(|e| e.to_string())?;
    let settings = app.session.execute("color.settings", &json!({})).map_err(|e| e.to_string())?;
    let mut f = Map::new();
    for (model, _) in MODELS {
        let working = settings[model].as_str().unwrap_or_default().to_owned();
        let (mode, name) = match tags[model].as_str() {
            None => ("discard", working.clone()),
            Some(tag) if tag == working => ("working", working.clone()),
            Some(tag) => ("profile", tag.to_owned()),
        };
        f.insert(format!("{model}Mode"), json!(mode));
        f.insert(format!("{model}Profile"), json!(name));
        f.insert(format!("{model}Working"), json!(working));
    }
    for (key, _) in DOC_INTENTS {
        f.insert(key.into(), json!(tags[key].as_str().unwrap_or("settings")));
    }
    let opened = Value::Object(f.clone());
    f.insert("opened".into(), opened);
    f.insert("missing".into(), tags.get("missing").cloned().unwrap_or_else(|| json!([])));
    f.insert("profiles".into(), settings.get("profiles").cloned().unwrap_or_else(|| json!([])));
    bind(app, &mut f);
    app.ui.dialog = Some(Dialog::new("assignProfiles", Value::Object(f)));
    Ok(Value::Null)
}

fn assign_profiles(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let missing: Vec<String> =
        d.fields.get("missing").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    Stack::new().id_salt("assign_profiles").fill_width().show(ui, |ui, _| {
        for (model, caption) in MODELS {
            let mode_key = format!("{model}Mode");
            let working = d.s(&format!("{model}Working"));
            let options = [
                ("discard", tr("Discard (use current working space)")),
                ("working", tr("Assign current working space: {name}").replace("{name}", &working)),
                ("profile", tr("Assign profile:")),
            ];
            let group = tr("{model} Profile").replace("{model}", caption);
            Text::new(group.clone()).show(ui);
            radios(ui, d, &mode_key, &group, &options);
            let name_key = format!("{model}Profile");
            let chosen = d.s(&name_key);
            let look = Look {
                placeholder: missing.contains(&chosen).then(|| tr("{name} (missing)").replace("{name}", &chosen)),
                ..Look::on(d.s(&mode_key) == "profile")
            };
            let entries = profiles_of(d.fields.get("profiles"), model);
            let label = format!("{} {caption}", tr("Assign profile:"));
            pick(ui, d, &name_key, &label, &entries, look);
        }
        let intents = intent_options(&lang, ("settings", "Use Color Settings Intent"));
        FieldGroup::new(tr("Intents")).id_salt("assign_profiles_intents").show(ui, |ui, _| {
            for (key, caption) in DOC_INTENTS {
                let label = tr(caption);
                field(ui, &label, key, |ui| pick(ui, d, key, &label, &intents, Look::on(true)));
            }
        });
        status(ui, d, &lang);
    });
    None
}

/// What `color.assignProfiles` gets for `model` from the draft fields `f`: `null` discards, `"working"` tags with the
/// working space, a name tags with that profile.
fn tag_value(f: &Map<String, Value>, model: &str) -> Value {
    let s = |key: String| f.get(&key).and_then(Value::as_str).unwrap_or_default().to_owned();
    match s(format!("{model}Mode")).as_str() {
        "discard" => Value::Null,
        "working" => json!("working"),
        _ => json!(s(format!("{model}Profile"))),
    }
}

/// The params of Assign Profiles' OK: only what differs from what the dialog opened with, so a tag whose profile is
/// missing and was left alone is not sent back (the engine would refuse its name).
fn assign_params(d: &Dialog) -> Map<String, Value> {
    let opened = d.fields.get("opened").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut p = Map::new();
    for (model, _) in MODELS {
        let now = tag_value(&d.fields, model);
        if now != tag_value(&opened, model) {
            p.insert(model.into(), now);
        }
    }
    for (key, _) in DOC_INTENTS {
        if d.fields.get(key) != opened.get(key) {
            p.insert(key.into(), json!(d.s(key)));
        }
    }
    p
}

/// Assign Profiles' OK: one `color.assignProfiles` (a call that changes nothing makes no undo step).
pub(super) fn confirm_assign_profiles(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let r = check_bound(app, &d).and_then(|()| app.run("color.assignProfiles", Value::Object(assign_params(&d))));
    if let Err(e) = &r {
        keep_with_error(app, d, e);
    }
    r
}

// ---------------------------------------------------------------------------------------------------------------------
// Image Color Settings

/// The value `of` reads from every one of `graphics` when they all share it; `None` when they differ or there are none.
fn common(graphics: &[Value], of: impl Fn(&Value) -> String) -> Option<String> {
    let mut values = graphics.iter().map(of);
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

/// A graphic's profile setting as the picker holds it: `default`, `embedded` or a name. A graphic without a setting uses
/// its embedded profile when it has one, else the document default.
fn profile_of(g: &Value) -> String {
    match g["profile"].as_str() {
        Some(p) => p.to_owned(),
        None if g["embedded"].is_string() => "embedded".to_owned(),
        None => "default".to_owned(),
    }
}

/// A graphic's intent as the picker holds it: `document` or an intent id.
fn intent_of(g: &Value) -> String {
    g["intent"].as_str().unwrap_or("document").to_owned()
}

/// Object › Image Color Settings…: the dialog over the targeted placed raster images (`object.imageColorSettings {}`).
pub(crate) fn open_image_color_settings(app: &mut DesignApp) -> Result<Value, String> {
    let read = app.session.execute("object.imageColorSettings", &json!({})).map_err(|e| e.to_string())?;
    let settings = app.session.execute("color.settings", &json!({})).unwrap_or_default();
    let graphics = read.get("graphics").and_then(Value::as_array).cloned().unwrap_or_default();
    let profile = common(&graphics, profile_of).unwrap_or_default();
    let intent = common(&graphics, intent_of).unwrap_or_default();
    let mut fields = json!({
        "graphics": graphics,
        "skipped": read.get("skipped").cloned().unwrap_or_else(|| json!([])),
        "profiles": settings.get("profiles").cloned().unwrap_or_else(|| json!([])),
        "profile": profile, "openedProfile": profile,
        "intent": intent, "openedIntent": intent,
    });
    if let Some(f) = fields.as_object_mut() {
        bind(app, f);
        if let Some(st) = app.session.active() {
            f.insert("revision".into(), json!(st.revision));
        }
    }
    app.ui.dialog = Some(Dialog::new("imageColorSettings", fields));
    Ok(Value::Null)
}

/// The Profile choices for `graphics`: Use Document Default; Use Embedded when every target has a usable embedded
/// profile (RGB, CMYK and grey images only); then the profiles of the targets' kind when they are all RGB or all CMYK.
fn image_profile_options(lang: &str, graphics: &[Value], profiles: Option<&Value>) -> Vec<(String, String)> {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_string();
    let mut options = vec![("default".to_owned(), tr("Use Document Default"))];
    let embeddable =
        !graphics.is_empty() && graphics.iter().all(|g| matches!(g["kind"].as_str(), Some("rgb" | "cmyk" | "gray")) && g["embedded"].is_string());
    if embeddable {
        let caption = match common(graphics, |g| g["embedded"].as_str().unwrap_or_default().to_owned()) {
            Some(name) => tr("Use Embedded ({name})").replace("{name}", &name),
            None => tr("Use Embedded"),
        };
        options.push(("embedded".to_owned(), caption));
    }
    if let Some(kind) = common(graphics, |g| g["kind"].as_str().unwrap_or_default().to_owned()).filter(|k| k == "rgb" || k == "cmyk") {
        options.extend(profiles_of(profiles, &kind));
    }
    options
}

fn image_color_settings(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let graphics = d.fields.get("graphics").and_then(Value::as_array).cloned().unwrap_or_default();
    let skipped = d.fields.get("skipped").and_then(Value::as_array).map_or(0, Vec::len);
    let profiles = image_profile_options(&lang, &graphics, d.fields.get("profiles"));
    let intents = intent_options(&lang, ("document", "Use Document Image Intent"));
    let intent_available = graphics.iter().any(|g| g["intentAvailable"] == true);
    let unavailable = tr("Not available for grayscale, bitmap and indexed images");
    Stack::new().id_salt("image_color_settings").fill_width().show(ui, |ui, _| {
        FieldGroup::new(tr("Image Color Settings")).id_salt("image_color_settings_fields").show(ui, |ui, _| {
            let label = tr("Profile:");
            field(ui, &label, "profile", |ui| {
                let look = Look { placeholder: Some(tr("Mixed")), ..Look::on(true) };
                pick(ui, d, "profile", &label, &profiles, look);
            });
            let label = tr("Rendering Intent:");
            field(ui, &label, "intent", |ui| {
                let look =
                    Look { placeholder: Some(tr("Mixed")), enabled: intent_available, description: (!intent_available).then(|| unavailable.clone()) };
                pick(ui, d, "intent", &label, &intents, look);
            });
        });
        if !intent_available {
            message(ui, &unavailable);
        } else if graphics.iter().any(|g| g["intentAvailable"] != true) {
            message(ui, &tr("A rendering intent applies to the RGB and CMYK images only; the grayscale, bitmap and indexed images keep theirs."));
        }
        if skipped > 0 {
            message(
                ui,
                &tr("{count} selected object(s) aren't placed raster images and keep their settings.").replace("{count}", &skipped.to_string()),
            );
        }
        status(ui, d, &lang);
    });
    None
}

/// Image Color Settings' OK: `object.imageColorSettings` with the fields that changed; nothing when none did.
pub(super) fn confirm_image_color_settings(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let mut p = Map::new();
    for (key, opened) in [("profile", "openedProfile"), ("intent", "openedIntent")] {
        let now = d.s(key);
        if !now.is_empty() && now != d.s(opened) {
            p.insert(key.into(), json!(now));
        }
    }
    if p.is_empty() {
        return Ok(Value::Null);
    }
    let ids: Vec<Value> = d.fields.get("graphics").and_then(Value::as_array).into_iter().flatten().map(|g| g["id"].clone()).collect();
    p.insert("ids".into(), Value::Array(ids));
    // The ids name graphics of the document the dialog read them from, as it was then: undo puts back the document's
    // id counter, so an image placed after it can take a stored id.
    let r = check_bound(app, &d)
        .and_then(|()| {
            let unchanged = d.fields.get("revision").and_then(Value::as_u64) == app.session.active().map(|st| st.revision);
            if unchanged { Ok(()) } else { Err("the document changed while the dialog was open".to_owned()) }
        })
        .and_then(|()| app.run("object.imageColorSettings", Value::Object(p)));
    if let Err(e) = &r {
        keep_with_error(app, d, e);
    }
    r
}

// ---------------------------------------------------------------------------------------------------------------------
// Profile alert

/// The draft key of a question's choice.
fn choice_key(model: &str) -> String {
    format!("choice.{model}")
}

/// The draft key of the profile a missing-profile question assigns.
fn profile_key(model: &str) -> String {
    format!("profile.{model}")
}

/// The alert over `questions` (`{model, kind: mismatch|missing|paste, document, working}` each), every choice at its
/// default (nothing changes), about the active document. `extra` adds the fields of an open (`file`, `after`) or a paste
/// (`paste`, `pasteCommand`, `pasteParams`).
pub(crate) fn profile_alert_dialog(app: &DesignApp, questions: Vec<Value>, extra: Map<String, Value>) -> Dialog {
    let mut f = extra;
    bind(app, &mut f);
    for q in &questions {
        let model = q["model"].as_str().unwrap_or_default();
        let default = if q["kind"] == "missing" { "leave" } else { "keep" };
        f.insert(choice_key(model), json!(default));
        f.insert(profile_key(model), q["working"].clone());
    }
    f.insert("questions".into(), Value::Array(questions));
    Dialog::new("profileAlert", Value::Object(f))
}

/// Whether the alert asks about a paste (it has a Cancel that pastes nothing) rather than an open (OK only).
pub(crate) fn asks_paste(d: &Dialog) -> bool {
    d.b("paste")
}

/// The alert's title.
pub(crate) fn profile_alert_title(d: &Dialog) -> &'static str {
    let questions = d.fields.get("questions").and_then(Value::as_array).cloned().unwrap_or_default();
    if asks_paste(d) {
        "Paste Profile Mismatch"
    } else if questions.iter().all(|q| q["kind"] == "missing") {
        "Missing Profile"
    } else {
        "Profile Mismatch"
    }
}

fn profile_alert(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
    let questions = d.fields.get("questions").and_then(Value::as_array).cloned().unwrap_or_default();
    let all_profiles = d.fields.get("profiles").cloned();
    let file = d.s("file");
    Stack::new().id_salt("profile_alert").fill_width().show(ui, |ui, _| {
        if !file.is_empty() {
            Text::new(file.clone()).show(ui);
        }
        for q in &questions {
            let model = q["model"].as_str().unwrap_or_default();
            let caption = MODELS.iter().find(|(m, _)| *m == model).map_or(model, |(_, c)| c);
            let named = |s: &str| tr(s).replace("{model}", caption);
            let document = q["document"].as_str().unwrap_or_default();
            let working = q["working"].as_str().unwrap_or_default();
            let group = named("{model} Profile");
            Stack::new().id_salt(("profile_alert_question", model.to_owned())).fill_width().show(ui, |ui, _| match q["kind"].as_str() {
                Some("missing") => {
                    Text::new(named("The document has no {model} profile.")).show(ui);
                    let options = [
                        ("leave", tr("Leave as is (use the working space)")),
                        ("working", tr("Assign the working space")),
                        ("profile", tr("Assign profile:")),
                    ];
                    radios(ui, d, &choice_key(model), &group, &options);
                    let entries = profiles_of(all_profiles.as_ref(), model);
                    let label = format!("{} {caption}", tr("Assign profile:"));
                    let enabled = d.s(&choice_key(model)) == "profile";
                    pick(ui, d, &profile_key(model), &label, &entries, Look::on(enabled));
                }
                Some("paste") => {
                    Text::new(named("The pasted content's {model} profile doesn't match the document's.")).show(ui);
                    message(ui, &tr("Pasted: {name}").replace("{name}", document));
                    message(ui, &tr("Document: {name}").replace("{name}", working));
                    let options = [("keep", tr("Keep the colour numbers")), ("convert", tr("Convert the colours to the document's profile"))];
                    radios(ui, d, &choice_key(model), &group, &options);
                }
                _ => {
                    Text::new(named("The document's {model} profile doesn't match the working space.")).show(ui);
                    message(ui, &tr("Document: {name}").replace("{name}", document));
                    message(ui, &tr("Working: {name}").replace("{name}", working));
                    let options = [
                        ("keep", tr("Use the embedded profile")),
                        ("convert", tr("Convert the document's colours to the working space")),
                        ("discard", tr("Discard the embedded profile (use the working space)")),
                    ];
                    radios(ui, d, &choice_key(model), &group, &options);
                }
            });
        }
        status(ui, d, &lang);
    });
    None
}

/// The `color.assignProfiles` params of an open's answers; empty when every answer is the default.
fn open_answer_params(d: &Dialog) -> Map<String, Value> {
    let mut p = Map::new();
    for q in d.fields.get("questions").and_then(Value::as_array).into_iter().flatten() {
        let model = q["model"].as_str().unwrap_or_default();
        match (q["kind"].as_str(), d.s(&choice_key(model)).as_str()) {
            (Some("mismatch"), "convert") => {
                p.insert(model.into(), json!("working"));
                let convert = p.entry("convert").or_insert_with(|| json!({}));
                convert[model] = json!(true);
            }
            (Some("mismatch"), "discard") => {
                p.insert(model.into(), Value::Null);
            }
            (Some("missing"), "working") => {
                p.insert(model.into(), json!("working"));
            }
            (Some("missing"), "profile") => {
                let name = d.s(&profile_key(model));
                if !name.is_empty() {
                    p.insert(model.into(), json!(name));
                }
            }
            _ => {}
        }
    }
    p
}

/// The dialog an open queued behind the alert (Import Warnings, Find Font), shown once the alert closes. It is about
/// the document that asked, which comes forward for it; nothing shows once that document was closed.
pub(super) fn show_after_profile_alert(app: &mut DesignApp, d: &Dialog) {
    let Some(after) = d.fields.get("after") else { return };
    let Some(id) = after["id"].as_str() else { return };
    let active = match bound_index(app, d) {
        Some(i) => app.session.active_index() == Some(i) || app.run("file.activate", json!({"index": i})).is_ok(),
        None => false,
    };
    if active {
        app.ui.dialog = Some(Dialog::new(id, after["fields"].clone()));
    }
}

/// The alert's OK. An open's answers run one `color.assignProfiles` (none when all are the defaults) on the document
/// that asked, which comes forward for it; a paste's run the paste again with them, over the objects it asked about.
pub(super) fn confirm_profile_alert(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    if asks_paste(&d) {
        if let Err(e) = check_bound(app, &d) {
            keep_with_error(app, d, &e);
            return Err(e);
        }
        let mut params = d.fields.get("pasteParams").and_then(Value::as_object).cloned().unwrap_or_default();
        let answers: Map<String, Value> = d
            .fields
            .get("questions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|q| q["model"].as_str())
            .map(|model| (model.to_owned(), json!(if d.s(&choice_key(model)) == "convert" { "convert" } else { "keep" })))
            .collect();
        params.insert("profiles".into(), Value::Object(answers));
        let command = d.fields.get("pasteCommand").and_then(Value::as_str).unwrap_or("edit.paste");
        return app.resume_paste(command, Value::Object(params));
    }
    let p = open_answer_params(&d);
    let r = if p.is_empty() {
        Ok(Value::Null)
    } else {
        match bound_index(app, &d) {
            None => Err(format!("{} is no longer open", d.s("file"))),
            Some(i) if app.session.active_index() == Some(i) => app.run("color.assignProfiles", Value::Object(p)),
            Some(i) => app.run("file.activate", json!({"index": i})).and_then(|_| app.run("color.assignProfiles", Value::Object(p))),
        }
    };
    if let Err(e) = &r {
        keep_with_error(app, d, e);
        return r;
    }
    show_after_profile_alert(app, &d);
    r
}

#[cfg(test)]
mod tests {
    use super::super::table_layout_kit as kit;
    use super::*;
    use egui::accesskit::Role;
    use egui::{Key, Modifiers};

    const BUTTON: &[Role] = &[Role::Button];
    const RADIO: &[Role] = &[Role::RadioButton];

    /// An app whose open document is asked about a CMYK mismatch, as `file.open` with `askProfiles` leaves it, with
    /// Import Warnings queued behind the alert.
    fn asked() -> DesignApp {
        let mut app = kit::app(1, false);
        let question = json!({"model": "cmyk", "kind": "mismatch", "document": "Generic CMYK", "working": "Coated FOGRA39"});
        let after = json!({"id": "alert", "fields": {"title": "Import Warnings", "file": "a.idml", "message": "one"}});
        let extra = json!({"file": "a.idml", "after": after}).as_object().cloned().unwrap_or_default();
        app.ui.dialog = Some(profile_alert_dialog(&app, vec![question], extra));
        app
    }

    /// Saves a document tagged with another CMYK profile than the working one as `name` in `dir` → its path.
    fn save_tagged(dir: &std::path::Path, name: &str) -> String {
        use designcraft_color::cms;
        let other = if cms::working().cmyk == cms::GENERIC_CMYK { cms::COATED_FOGRA39 } else { cms::GENERIC_CMYK };
        let mut s = designcraft_engine::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("color.assignProfiles", &json!({"cmyk": other})).unwrap();
        let path = dir.join(name).to_string_lossy().into_owned();
        s.execute("file.saveAs", &json!({"path": path})).unwrap();
        path
    }

    /// Regression: two opens that ask at once each answer their own document. The later open's alert waits behind
    /// the earlier one, and the earlier one's Convert converts its document, not the one shown.
    #[test]
    fn each_open_profile_alert_answers_the_document_that_asked() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (save_tagged(dir.path(), "a.designcraft"), save_tagged(dir.path(), "b.designcraft"));
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        app.session.execute("color.settings", &json!({"askOpenMismatch": true})).unwrap();
        app.open_file("file.open", json!({"path": a})).unwrap();
        app.open_file("file.open", json!({"path": b})).unwrap();
        let cmyk = |app: &DesignApp, i: usize| app.session.documents()[i].doc.color_profiles.cmyk.as_ref().map(|t| t.name.clone());
        let file = |app: &DesignApp| app.ui.dialog.as_ref().map(|d| d.s("file"));
        let tagged = cmyk(&app, 1);
        assert_eq!(file(&app).as_deref(), Some("a.designcraft"), "the first question stays in front");
        app.ui.dialog.as_mut().unwrap().fields.insert(choice_key("cmyk"), json!("convert"));
        crate::dialogs::confirm(&mut app).unwrap();
        assert_ne!(cmyk(&app, 0), tagged, "a.designcraft is converted");
        assert_eq!(cmyk(&app, 1), tagged, "b.designcraft waits for its own answer");
        app.show_queued_open_dialog();
        assert_eq!(file(&app).as_deref(), Some("b.designcraft"), "then b.designcraft asks");
        assert_eq!(app.session.active_index(), Some(1), "b.designcraft comes forward for its question");
    }

    /// Regression: the dialog an open queued behind its alert (Import Warnings, Find Font with that document's fonts)
    /// shows in the document that asked, also when the alert's defaults change nothing and another document became
    /// active meanwhile.
    #[test]
    fn profile_alert_follow_up_shows_in_the_document_that_asked() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut app = asked();
        let asking = app.session.active_index();
        app.run("file.new", json!({})).unwrap();
        assert_ne!(app.session.active_index(), asking);
        crate::dialogs::confirm(&mut app).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("alert"), "Import Warnings follow");
        assert_eq!(app.session.active_index(), asking, "in the document they are about");
    }

    /// Regression: Assign Profiles opened on one document refuses its OK once another document is active, and leaves
    /// that document's profiles alone.
    #[test]
    fn assign_profiles_refuses_once_its_document_is_not_active() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut app = kit::app(1, false);
        open_assign_profiles(&mut app).unwrap();
        app.run("file.new", json!({})).unwrap();
        let tags = |app: &mut DesignApp| app.session.execute("color.documentProfiles", &json!({})).unwrap();
        let before = tags(&mut app);
        let other = if designcraft_color::cms::working().cmyk == designcraft_color::cms::GENERIC_CMYK {
            designcraft_color::cms::COATED_FOGRA39
        } else {
            designcraft_color::cms::GENERIC_CMYK
        };
        let fields = &mut app.ui.dialog.as_mut().unwrap().fields;
        fields.insert("cmykMode".into(), json!("profile"));
        fields.insert("cmykProfile".into(), json!(other));
        assert!(crate::dialogs::confirm(&mut app).is_err());
        assert_eq!(tags(&mut app), before, "the active document keeps its profiles");
        assert!(app.ui.dialog.as_ref().is_some_and(|d| !d.s("status").is_empty()), "the dialog stays with the reason");
    }

    /// Regression: Undo removes the image Image Color Settings holds, and an image placed after it gets an id of its
    /// own. The dialog's OK then refuses and leaves the new image's settings alone.
    #[test]
    fn image_color_settings_refuse_once_an_undo_removes_the_image() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut app = kit::app(1, false);
        let png = designcraft_render::Rendered { width: 8, height: 8, pixels: vec![200; 256] }.to_png();
        let place = |app: &mut DesignApp| {
            app.run("selection.set", json!({"ids": []})).unwrap();
            let r = app.run("file.place", json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "a.png", "x": 0, "y": 0}));
            let id = r.unwrap()["id"].as_u64().unwrap();
            app.run("selection.set", json!({"ids": [id]})).unwrap();
            id
        };
        let first = place(&mut app);
        open_image_color_settings(&mut app).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        let second = place(&mut app);
        assert_ne!(second, first, "the replacement doesn't take the stored id");
        let intent = |app: &mut DesignApp| {
            let read = app.session.execute("object.imageColorSettings", &json!({"ids": [second]})).unwrap();
            read["graphics"][0]["intent"].clone()
        };
        let before = intent(&mut app);
        let d = app.ui.dialog.as_mut().unwrap();
        let other = if d.s("openedIntent") == "perceptual" { "saturation" } else { "perceptual" };
        d.fields.insert("intent".into(), json!(other));
        assert!(crate::dialogs::confirm(&mut app).is_err());
        assert_eq!(intent(&mut app), before, "the replacement image keeps its settings");
    }

    /// Regression: the open alert's Convert choice converts the document's colours into the working space through one
    /// `color.assignProfiles`, then the queued warnings show.
    #[test]
    fn profile_alert_convert_runs_assign_profiles_with_convert() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut h = kit::harness(asked());
        kit::click(&mut h, RADIO, "Convert the document's colours to the working space", 0);
        kit::click(&mut h, BUTTON, "OK", 0);
        let sent = kit::journal(&h, "color.assignProfiles");
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!((sent[0].1["cmyk"].as_str(), sent[0].1["convert"]["cmyk"].as_bool()), (Some("working"), Some(true)));
        assert_eq!(sent[0].1["convert"].get("rgb"), None, "only the converted model's numbers change");
        assert!(sent[0].1.get("rgb").is_none(), "the model not asked about stays");
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("alert"), "Import Warnings follow");
    }

    /// Regression: Escape on the open alert keeps every default: nothing runs, and the queued warnings still show.
    #[test]
    fn profile_alert_escape_runs_nothing() {
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let mut h = kit::harness(asked());
        kit::click(&mut h, RADIO, "Convert the document's colours to the working space", 0);
        kit::key(&mut h, Key::Escape, Modifiers::NONE);
        kit::steps(&mut h, 2);
        assert!(kit::journal(&h, "color.assignProfiles").is_empty());
        assert_eq!(h.state().ui.dialog.as_ref().map(|d| d.id.as_str()), Some("alert"), "Import Warnings follow");
    }
}
