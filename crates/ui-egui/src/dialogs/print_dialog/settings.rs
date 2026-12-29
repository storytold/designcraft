//! The document's stored print settings: read when the dialog opens, written by Done and by a
//! successful Print. Done saves them with `document.outputSettings`, one undo step when they differ from
//! the stored ones; Print keeps them with `document.keepPrintSettings`, outside the undo history.
//!
//! Settings that decide something together are a group ([`GROUPS`]). A group whose result in the draft
//! is what it was when the dialog opened keeps what the document stores for it, as it is written there,
//! known to this build or not. A group with another result is written from the draft, whole. What prints
//! is always the draft; when the document says something else, the dialog says so as it opens.

use designcraft_doc::OutputKind;
use designcraft_engine::Session;
use designcraft_engine::cmd::{UnknownOutputSetting, output_settings_from_params, print_stored_keys};
use serde_json::{Map, Value, json};

use super::{plain, print_params, print_seed};
use crate::DesignApp;
use crate::dialogs::Dialog;

pub(super) const COMMAND: &str = "document.outputSettings";

/// What a successful Print stores the settings with: no undo step.
pub(super) const KEEP: &str = "document.keepPrintSettings";

/// The draft field with the parameters the draft stood for when the dialog opened.
pub(super) const OPENED: &str = "openedSettings";

/// The settings a document keeps, each in one group.
pub(super) const GROUPS: &[&[&str]] = &[
    // What the colors print as.
    &["colorMode", "grayscale", "output", "colorManagement", "textAsBlack"],
    // Odd and even pages, which spreads have none of.
    &["spreads", "sequence"],
    &["bleed"],
    &["marks"],
    &["standard"],
    &["compressImages"],
    &["compression"],
    &["flatten"],
    &["tagged"],
    &["copies"],
    &["collate"],
    &["duplex"],
    &["scaling"],
    &["reverseOrder"],
    &["sendData"],
    &["outputResolution"],
    &["fonts"],
    &["asBitmap"],
    &["bitmapResolution"],
    &["pagesPerJob"],
];

/// The group of the setting `key`; `None` for a key no document of this build keeps, such as one chosen
/// per job.
fn group(key: &str) -> Option<&'static [&'static str]> {
    GROUPS.iter().copied().find(|group| group.contains(&key))
}

/// Fills the draft `d` from the document's stored print settings, and says which of them the dialog
/// shows otherwise than they are stored. Those leave their controls at the defaults, except that `marks`
/// shows the marks this build knows.
pub(super) fn recall(app: &mut DesignApp, d: &mut Dialog) {
    let stored = stored(app);
    let given_back = |settings: &Map<String, Value>| {
        let mut untouched = d.clone();
        print_seed(&mut untouched, &Value::Object(settings.clone()));
        print_params(&untouched)
    };
    let (mut usable, mut otherwise) = usable(&app.session, &stored, given_back);
    let shown = given_back(&usable);
    for (key, value) in stored.iter().filter(|(key, _)| usable.contains_key(*key)) {
        if understood(key, value, &shown) {
            continue;
        }
        let mut alone = partners(key, &shown);
        alone.insert(key.clone(), value.clone());
        let why =
            if understood(key, value, &given_back(&alone)) { "contradicts another saved setting" } else { "this version doesn't know all of it" };
        otherwise.push((key.clone(), format!("`{key}` ({why})")));
    }
    usable.retain(|key, _| key == "marks" || !otherwise.iter().any(|(name, _)| name == key));
    print_seed(d, &Value::Object(usable));
    let opened = print_params(d);
    d.fields.insert(OPENED.into(), opened);
    if otherwise.is_empty() {
        return;
    }
    let whys: Vec<&str> = otherwise.iter().map(|(_, why)| why.as_str()).collect();
    let said = "Some saved print settings could not be used here. They stay saved with the document until you change them: {message}";
    super::say(d, crate::i18n::tr(&app.ui.language, said).replace("{message}", &whys.join("; ")));
}

/// The print settings stored with the active document; empty without any.
fn stored(app: &mut DesignApp) -> Map<String, Value> {
    let answer = app.session.execute(COMMAND, &json!({"kind": OutputKind::Print.id()})).unwrap_or_default();
    answer["settings"].as_object().cloned().unwrap_or_default()
}

/// The settings that say whether the setting `key` applies.
fn judged_with(key: &str) -> &'static [&'static str] {
    match key {
        // A profile is for one color mode.
        "colorManagement" => &["colorMode"],
        _ => &[],
    }
}

/// The settings `key` is [`judged_with`], as a draft with the parameters `shown` has them.
fn partners(key: &str, shown: &Value) -> Map<String, Value> {
    judged_with(key).iter().map(|partner| ((*partner).to_owned(), shown[*partner].clone())).collect()
}

/// The members of `stored` the command accepts, each judged by itself or with its [`partners`], and the
/// others with why each was refused. `given_back` says which parameters a draft of some of them has.
fn usable(
    s: &Session,
    stored: &Map<String, Value>,
    given_back: impl Fn(&Map<String, Value>) -> Value,
) -> (Map<String, Value>, Vec<(String, String)>) {
    let mut usable = Map::new();
    let mut refused = Vec::new();
    let (paired, alone): (Vec<_>, Vec<_>) = stored.iter().partition(|(key, _)| !judged_with(key).is_empty());
    for members in [alone, paired] {
        // The draft shows one of two settings that contradict each other: that one is the partner.
        let shown = given_back(&usable);
        for (key, value) in members {
            let mut one = partners(key, &shown);
            one.insert(key.clone(), value.clone());
            match output_settings_from_params(s, OutputKind::Print, "file.print", &Value::Object(one), UnknownOutputSetting::Refuse) {
                Ok(valid) => usable.extend(valid.0.into_iter().filter(|(member, _)| member == key)),
                Err(e) => refused.push((key.clone(), format!("`{key}` ({})", plain(&e.to_string())))),
            }
        }
    }
    (usable, refused)
}

/// Whether a draft whose parameters are `shown` gives back the stored member `key` as the setting it
/// was: `value`, however it was written.
fn understood(key: &str, value: &Value, shown: &Value) -> bool {
    if key == "grayscale" {
        // Composite Gray, by its older name.
        return *value == json!(false) || (*value == json!(true) && shown["colorMode"] == "gray");
    }
    let value = in_full(key, value);
    // Nothing in it, nothing to show.
    value.is_null() || is_blank(&value) || value.as_object().is_some_and(Map::is_empty) || same(&value, &in_full(key, &shown[key]))
}

/// Whether `value` is a text with nothing to read in it.
fn is_blank(value: &Value) -> bool {
    value.as_str().is_some_and(|text| text.trim().is_empty())
}

/// `value` of the setting `key` as the dialog writes it: without null members, those that `marks` or `colorManagement`
/// leaves out at their defaults, a standard as its row names it, no conversion named by a word for none, and no profile
/// that is the color mode's default.
/// Members this build doesn't know stay.
fn in_full(key: &str, value: &Value) -> Value {
    let mut full = match key {
        "marks" => json!({"crop": false, "bleed": false, "pageInfo": false, "weight": 0.25, "offset": 6.0}),
        "colorManagement" => json!({"handling": "app", "preserveRgb": false, "preserveCmyk": false}),
        "output" => json!({}),
        "standard" if value.is_string() || *value == json!(false) => return super::output::standard_choice(value),
        // The command prints one copy.
        "copies" if value.as_f64() == Some(0.0) => return json!(1),
        _ => return without_nulls(value),
    };
    match without_nulls(value) {
        Value::Bool(on) if key == "marks" => {
            for mark in ["crop", "bleed", "pageInfo"] {
                full[mark] = json!(on);
            }
        }
        Value::Object(given) => {
            let none = |member: &str, v: &Value| match member {
                "profile" => is_blank(v) || *v == designcraft_engine::cmd::DOCUMENT_CMYK || *v == designcraft_color::cms::SRGB,
                "conversion" => *v == "none",
                "destination" => is_blank(v),
                _ => false,
            };
            for (member, v) in given.into_iter().filter(|(member, v)| !none(member, v)) {
                full[member.as_str()] = v;
            }
        }
        other => return other,
    }
    full
}

/// `value` without its null members, at any depth: null is a setting left out.
fn without_nulls(value: &Value) -> Value {
    match value {
        Value::Object(members) => {
            Value::Object(members.iter().filter(|(_, v)| !v.is_null()).map(|(key, v)| (key.clone(), without_nulls(v))).collect())
        }
        other => other.clone(),
    }
}

/// Whether two values are one setting, however their numbers are written. A field keeps the exact length
/// it was given, so the least change of one counts.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| a == b),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(key, v)| b.get(key).is_some_and(|other| same(v, other))),
        _ => a == b,
    }
}

/// Keeps the settings of the job `params` of the draft `d` with the document. What is stored for a group
/// stays, and nothing is added beside it, while the draft gives the group the result it had when the
/// dialog opened; the other groups are written from `params`. A stored key of no group always stays. The
/// `command`, [`COMMAND`] or [`KEEP`], gets the draft's settings whole, so whatever the draft can print can be stored.
pub(super) fn store(app: &mut DesignApp, d: &Dialog, params: &Value, command: &str) -> Result<Value, String> {
    let stored = stored(app);
    let (now, opened) = (print_params(d), d.fields.get(OPENED).cloned().unwrap_or_default());
    let stays = |group: &[&str]| group.iter().any(|key| stored.contains_key(*key)) && group.iter().all(|key| same(&opened[*key], &now[*key]));
    let of_groups = GROUPS.iter().copied().filter(|group| stays(group)).flatten().copied();
    let keep: Vec<&str> = of_groups.chain(stored.keys().map(String::as_str).filter(|key| group(key).is_none())).collect();
    app.run(command, json!({"kind": OutputKind::Print.id(), "settings": stored_form(params), "keep": keep}))
}

/// The members of `params` a document keeps.
pub(super) fn stored_form(params: &Value) -> Value {
    let kept = params.as_object().into_iter().flatten().filter(|(key, value)| print_stored_keys().contains(&key.as_str()) && !value.is_null());
    Value::Object(kept.map(|(key, value)| (key.clone(), value.clone())).collect())
}
