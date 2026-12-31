//! Preflight Options: the working profile, whether new documents keep a copy of it, which profile a document opens with,
//! and which objects are checked. OK runs one `preflight.options` with what changed; Cancel changes nothing. The options
//! are the application's, so the dialog needs no document.
//!
//! The draft's fields are `preflight.options`' parameters, and `opened` holds the options as the dialog opened.

use craft_theme::variant::Tone;
use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::choice::{Radio, RadioGroup};
use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::Text;
use craft_ui_widgets::form::Field;
use craft_ui_widgets::layout_components::Stack;
use designcraft_engine::preflight_profile::PreflightProfile;
use designcraft_engine::presets::{self, Source};
use egui::Ui;
use serde_json::{Map, Value, json};

use crate::DesignApp;
use crate::dialogs::Dialog;
use crate::dialogs::framework::Form;
use crate::effects_dialog::form::{check, choose};

/// The dialog's id.
pub const ID: &str = "preflightOptions";

/// The dialog's form.
pub(crate) const FORM: Form = Form::new(form);

const WORKING_PROFILE: &str = "workingProfile";
const EMBED_WORKING: &str = "embedWorking";
const ON_OPEN: &str = "onOpen";
const LAYERS: &str = "layers";
const NON_PRINTING: &str = "includeNonPrinting";
const PASTEBOARD: &str = "pasteboard";
/// The options the dialog sets.
const OPTIONS: [&str; 6] = [WORKING_PROFILE, EMBED_WORKING, ON_OPEN, LAYERS, NON_PRINTING, PASTEBOARD];

/// The options as the dialog opened.
const OPENED: &str = "opened";
/// Why OK failed.
const STATUS: &str = "status";

/// Opens the dialog on the stored options.
pub(crate) fn open(app: &mut DesignApp) -> Result<Value, String> {
    let opened = app.run("preflight.options", json!({}))?;
    let mut d = Dialog::new(ID, Value::Null);
    for key in OPTIONS {
        d.fields.insert(key.into(), opened[key].clone());
    }
    d.fields.insert(OPENED.into(), opened);
    crate::dialogs::replace_dialog(app, d);
    Ok(Value::Null)
}

/// OK: one `preflight.options` with the options that changed, or nothing when none did. A refused call (the picked
/// profile was deleted meanwhile) stores nothing and keeps the dialog open with the reason.
pub(crate) fn confirm(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let opened = d.fields.get(OPENED).unwrap_or(&Value::Null);
    let changed: Map<String, Value> =
        OPTIONS.into_iter().filter_map(|key| d.fields.get(key).filter(|now| **now != opened[key]).map(|now| (key.to_owned(), now.clone()))).collect();
    if changed.is_empty() {
        return Ok(Value::Null);
    }
    app.run("preflight.options", Value::Object(changed)).inspect_err(|why| {
        let mut d = d.clone();
        d.fields.insert(STATUS.into(), json!(why));
        d.announce_status = true;
        app.status(why.clone());
        app.ui.dialog = Some(d);
    })
}

fn form(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    // The built-ins, then the user's: a document's profile can't be the working one.
    let listed = presets::names::<PreflightProfile>(&app.session);
    let profiles: Vec<Entry<String>> =
        listed.into_iter().filter(|l| l.source != Source::Document).map(|l| Entry::new(l.name.clone(), l.name)).collect();
    let layers = [("all", "All Layers"), ("visible", "Visible Layers"), ("visibleAndPrintable", "Visible & Printable Layers")]
        .map(|(id, label)| Entry::new(id.to_owned(), tr(label)));
    Stack::new().id_salt("preflight_options").fill_width().show(ui, |ui, _| {
        select(ui, d, WORKING_PROFILE, tr("Working Profile:"), &profiles);
        flag(ui, d, EMBED_WORKING, &tr("Embed Working Profile Into New Documents"));
        let opening = tr("When Opening Documents");
        GroupBox::new(opening.clone(), None).id_salt("preflight_options_opening").show(ui, |ui, _| {
            radios(ui, d, ON_OPEN, &opening, &[("useEmbedded", tr("Use Embedded Profile")), ("useWorking", tr("Use Working Profile"))]);
        });
        GroupBox::new(tr("Include"), None).id_salt("preflight_options_include").show(ui, |ui, _| {
            select(ui, d, LAYERS, tr("Layers:"), &layers);
            flag(ui, d, NON_PRINTING, &tr("Non-Printing Objects"));
            flag(ui, d, PASTEBOARD, &tr("Objects On Pasteboard"));
        });
        let status = d.s(STATUS);
        if !status.is_empty() {
            Text::new(status).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
    None
}

fn select(ui: &mut Ui, d: &mut Dialog, key: &str, label: String, entries: &[Entry<String>]) {
    let current = d.s(key);
    let mut picked = None;
    Field::new(label.clone()).id_salt(("preflight_options_field", key.to_owned())).show(ui, |ui, _| {
        picked = choose(ui, ("preflight_options_select", key.to_owned()), &label, current.clone(), entries).or(picked.take());
    });
    if let Some(picked) = picked {
        d.fields.insert(key.into(), json!(picked));
    }
}

fn flag(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str) {
    if let Some(on) = check(ui, ("preflight_options_flag", key.to_owned()), label, d.b(key)) {
        d.fields.insert(key.into(), json!(on));
    }
}

/// One radio button per (value, caption) of `options`, in a group named `group`.
fn radios(ui: &mut Ui, d: &mut Dialog, key: &str, group: &str, options: &[(&str, String)]) {
    let before = d.s(key);
    let shown =
        RadioGroup::new(group.to_owned(), Bind::given(before.clone())).id_salt(("preflight_options_radios", key.to_owned())).show(ui, |ui, _| {
            Stack::new().id_salt("preflight_options_radio_column").show(ui, |ui, _| {
                for (value, caption) in options {
                    Radio::new((*value).to_owned()).label(caption.clone()).id_salt(("preflight_options_radio", (*value).to_owned())).show(ui);
                }
            });
        });
    if let Some(next) = shown.output.events.landed().filter(|next| **next != before).cloned() {
        d.fields.insert(key.into(), json!(next));
    }
}
