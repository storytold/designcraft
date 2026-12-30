//! Print › Advanced: Print as Bitmap ([`bitmap`]), the transparency flattener and, on CUPS, the options the chosen
//! printer's own driver has. An option's choice other than the queue's default is kept in the draft's `driverOptions`
//! (keyword to value) and goes with this job only.

use craft_ui::patterns::form_dialogs::{Param, ParamKind};
use serde_json::{Value, json};

use super::host::choice;
use super::{SectionSpec, bitmap, print_choice, seed_field};
use crate::DesignApp;
use crate::dialogs::Dialog;

const ID: &str = "advanced";
const FIELD: &str = "driverOptions";
/// The most pages in each job, which only a document or a script sets, and the check box that keeps it.
const PER_JOB: &str = "pagesPerJob";
const SPLIT: &str = "splitJobs";

/// The rows' button actions.
const RESET: &str = "resetOptions";
#[cfg(unix)]
const RETRY: &str = "retryOptions";

pub(super) const SECTION: SectionSpec = SectionSpec {
    keys: &[bitmap::KEYS[0], bitmap::KEYS[1], "flatten", PER_JOB, FIELD],
    seed,
    params,
    check: bitmap::check,
    action,
    announcement: bitmap::announcement,
    ..SectionSpec::new(ID, "Advanced", rows)
};

/// The key of the row of the option `keyword`.
pub(super) fn row_key(keyword: &str) -> String {
    format!("{FIELD}.{keyword}")
}

/// The option keyword of the row `key`, when it is an option's.
pub(super) fn keyword_of(key: &str) -> Option<&str> {
    key.strip_prefix(FIELD)?.strip_prefix('.')
}

fn seed(d: &mut Dialog, p: &Value) {
    bitmap::seed(d, p);
    match p.get("flatten") {
        Some(Value::Bool(false)) => {
            d.fields.insert("flatten".into(), json!(""));
        }
        _ => seed_field(d, p, "flatten"),
    }
    seed_field(d, p, PER_JOB);
}

/// The most pages in each job of the draft, unless its check box is off.
pub(super) fn pages_per_job(d: &Dialog) -> Option<&Value> {
    d.fields.get(PER_JOB).filter(|v| !v.is_null() && d.fields.get(SPLIT) != Some(&json!(false)))
}

/// The check box that takes a stored number of pages in each job away. A draft without one has no such row.
fn split_rows(lang: &str, d: &Dialog) -> Vec<Param> {
    let Some(pages) = d.fields.get(PER_JOB).filter(|v| !v.is_null()) else { return Vec::new() };
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let pages = pages.as_str().map_or_else(|| pages.to_string(), str::to_owned);
    vec![
        Param::section(tr("Jobs")),
        Param::new(SPLIT, tr("Split into jobs of {count} pages").replace("{count}", &pages), ParamKind::bool(true)),
        Param::content_line("splitJobsNote", tr("Turn this off to send all pages in one job.")),
    ]
}

fn params(d: &Dialog, p: &mut Value) {
    bitmap::params(d, p);
    p["flatten"] = print_choice(d, "flatten", json!(false));
    if let Some(pages) = pages_per_job(d) {
        p[PER_JOB] = pages.clone();
    }
    if let Some(options) = d.fields.get(FIELD).filter(|v| v.as_object().is_none_or(|options| !options.is_empty())) {
        p[FIELD] = options.clone();
    }
}

/// Puts the choice `value` of the option `keyword` into the draft; the queue's default or null takes the option out of
/// the job.
#[cfg(unix)]
pub(super) fn set_option(d: &mut Dialog, keyword: &str, value: &Value) {
    let default = d.print_queue.options().iter().find(|option| option.key == keyword).map(default_choice).unwrap_or_default();
    let mut options = d.fields.get(FIELD).and_then(Value::as_object).cloned().unwrap_or_default();
    if value.is_null() || value.as_str() == Some(default.as_str()) {
        options.remove(keyword);
    } else {
        options.insert(keyword.to_owned(), value.clone());
    }
    if options.is_empty() {
        d.fields.remove(FIELD);
    } else {
        d.fields.insert(FIELD.into(), Value::Object(options));
    }
}

/// Only a CUPS queue has option rows.
#[cfg(not(unix))]
pub(super) fn set_option(_: &mut Dialog, _: &str, _: &Value) {}

/// The choice that stands for the queue's default: its keyword, or empty for a queue that names none of the choices.
#[cfg(unix)]
fn default_choice(option: &craft_print::PrinterOption) -> String {
    if option.choices.iter().any(|(value, _)| *value == option.default) { option.default.clone() } else { String::new() }
}

/// The menu of one driver option, the queue's default marked.
#[cfg(unix)]
fn option_row(lang: &str, option: &craft_print::PrinterOption) -> Param {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let default = default_choice(option);
    let mut choices = Vec::with_capacity(option.choices.len() + 1);
    if default.is_empty() {
        choices.push((String::new(), tr("Printer default").into()));
    }
    choices.extend(option.choices.iter().map(|(value, label)| {
        let label = if *value == default { format!("{label} {}", tr("(default)")) } else { label.clone() };
        (value.clone(), label.into())
    }));
    Param::new(row_key(&option.key), option.label.clone(), ParamKind::choice(choices, Some(default)))
}

/// The rows every printer has, with those of stored page groups, then the printer's own options.
fn rows(app: &mut DesignApp, d: &Dialog) -> Vec<Param> {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let mut rows = bitmap::rows(lang, d);
    let flatteners = [("", "None"), ("high", "High Resolution"), ("medium", "Medium Resolution"), ("low", "Low Resolution")];
    rows.extend([Param::section(tr("Transparency Flattener")), Param::new("flatten", tr("Preset:"), choice(lang, &flatteners, ParamKind::choice))]);
    rows.extend(split_rows(lang, d));
    rows.extend(printer_rows(app, d));
    rows
}

/// The Printer Options group, while the queue has options, is being asked for them, or couldn't say.
#[cfg(unix)]
fn printer_rows(app: &DesignApp, d: &Dialog) -> Vec<Param> {
    if d.print_queue.options().is_empty() && !d.print_queue.options_failed() && !d.print_queue.options_loading() {
        return Vec::new();
    }
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    let mut rows = vec![Param::section(tr("Printer Options"))];
    if d.print_queue.options_loading() {
        rows.push(Param::content_line("printerOptions.loading", tr("Loading printer options...")));
    }
    if d.print_queue.options_failed() {
        rows.push(Param::content_line("printerOptions.failed", tr(crate::dialogs::print_controls::OPTIONS_FAILED)).action(RETRY, tr("Retry")));
    }
    let options = d.print_queue.options();
    let mut groups: Vec<&str> = Vec::new();
    for option in options {
        if !groups.contains(&option.group.as_str()) {
            groups.push(&option.group);
        }
    }
    // Options outside a group stand first, under Printer Options itself.
    groups.sort_by_key(|group| !group.is_empty());
    for group in groups {
        if !group.is_empty() {
            rows.push(Param::section(group.to_owned()));
        }
        for option in options.iter().filter(|option| option.group == group) {
            rows.push(option_row(&app.ui.language, option));
        }
    }
    let changed = d.fields.get(FIELD).and_then(Value::as_object).map_or(0, |options| options.len());
    if changed > 0 {
        rows.push(Param::section_end("printerOptions.end"));
        let count = tr("Changed for this job: {count}").replace("{count}", &changed.to_string());
        rows.push(Param::content_line("printerOptions.changed", count).action(RESET, tr("Reset to printer defaults")));
    }
    rows
}

#[cfg(not(unix))]
fn printer_rows(_: &DesignApp, _: &Dialog) -> Vec<Param> {
    Vec::new()
}

fn action(_: &mut DesignApp, d: &mut Dialog, id: &str) {
    match id {
        RESET => {
            d.fields.remove(FIELD);
        }
        #[cfg(unix)]
        RETRY => d.print_queue.ask_options_again(),
        _ => {}
    }
}

/// The option rows' values: each option the draft sets, under its row's key.
pub(super) fn chosen(d: &Dialog) -> Vec<(String, String)> {
    let options = d.fields.get(FIELD).and_then(Value::as_object);
    options.into_iter().flatten().filter_map(|(keyword, value)| Some((row_key(keyword), value.as_str()?.to_owned()))).collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::dialogs::print_controls::QueueDraft;

    /// Only choices that differ from the queue's defaults go with the job, and the options other sections set are not
    /// listed.
    #[test]
    fn a_job_carries_only_the_changed_options() {
        let option = |key: &str, group: &str, default: &str| craft_print::PrinterOption {
            key: key.into(),
            label: key.into(),
            group: group.into(),
            choices: vec![("Draft".into(), "Draft".into()), ("Photo".into(), "Photo".into())],
            default: default.into(),
        };
        let mut d = Dialog::new("print", json!({"printer": "Office"}));
        d.print_queue = QueueDraft::answered(
            "Office",
            vec![
                option("OutputMode", "Quality", "Draft"),
                option("Duplex", "", "Draft"),
                option("Media", "", "Draft"),
                option("Tray", "", "Unnamed"),
            ],
        );
        let mut app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        let keys: Vec<String> = rows(&mut app, &d).into_iter().map(|row| row.key).collect();
        assert!(keys.contains(&row_key("OutputMode")) && keys.contains(&row_key("Tray")));
        assert!(!keys.contains(&row_key("Duplex")) && !keys.contains(&row_key("Media")), "{keys:?}");

        let sent = |d: &Dialog| super::super::print_params(d).get(FIELD).cloned();
        set_option(&mut d, "OutputMode", &json!("Photo"));
        set_option(&mut d, "Tray", &json!("Draft"));
        assert_eq!(sent(&d), Some(json!({"OutputMode": "Photo", "Tray": "Draft"})));
        set_option(&mut d, "OutputMode", &json!("Draft"));
        set_option(&mut d, "Tray", &json!(""));
        assert_eq!(sent(&d), None, "the defaults are the queue's own");
        set_option(&mut d, "OutputMode", &json!("Photo"));
        d.set_field("printer", json!("Press"));
        assert_eq!(sent(&d), None, "another printer has other options");
    }
}
