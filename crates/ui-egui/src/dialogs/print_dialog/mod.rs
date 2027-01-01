//! File › Print: the table of the dialog's sections, the `file.print` parameters its draft stands
//! for, and what Print and Done do.
//!
//! The draft is the app's [`Dialog`] with the id [`ID`]: the control channel sets its fields and
//! confirms it. [`host`] shows it in the window [`shell`] draws. A section is one [`SectionSpec`] in
//! [`PRINT_SECTIONS`] and one file here; a new one needs both and nothing else.

use craft_ui::patterns::form_dialogs::{Param, ParamKind};
use designcraft_engine::cmd::{DEFAULT_PRINT_BITMAP_RESOLUTION, DEFAULT_PRINT_PLATE_RESOLUTION, check_print_types};
use serde_json::{Map, Value, json};

use super::print_controls::PaperDraft;
use super::{Dialog, page_numbering_param};
use crate::DesignApp;

mod advanced;
mod bitmap;
mod clamped;
mod color;
mod general;
mod graphics;
pub(crate) mod host;
mod marks_bleed;
mod output;
#[cfg(test)]
mod parameter_tests;
mod preview;
mod separations;
mod settings;
pub(super) mod setup;
#[cfg(test)]
mod setup_tests;
mod shell;
mod summary;
#[cfg(test)]
mod tests;
mod textures;

pub(super) use clamped::Clamped;

/// The dialog's id.
pub(crate) const ID: &str = "print";

/// The draft field that makes the confirm keep the settings with the document instead of printing.
const SAVE: &str = "save";

/// Stored settings no section has a control for, kept as they are: see [`print_seed`].
const CARRIED: &str = "carriedSettings";

/// The document the draft belongs to: see [`document`].
const DOCUMENT: &str = "doc";

/// The key of the row in the section `statusSection` whose value `status` refuses, where one is at fault alone.
const REFUSED: &str = "_refused";

/// Whether the printer was picked for this job; otherwise it is the one used last, or none yet, and gives way to the
/// system's default when the spooler doesn't list it.
const PRINTER_CHOSEN: &str = "printerChosen";

/// The draft's own notes. The control channel reads them and is refused when it sets one: see
/// [`field_refusal`].
const BOOKKEEPING: [&str; 5] = [DOCUMENT, PRINTER_CHOSEN, CARRIED, REFUSED, settings::OPENED];

/// Whether the draft field `key` is a note of the dialog itself, no setting.
fn is_note(key: &str) -> bool {
    BOOKKEEPING.contains(&key)
}

/// Why the control channel can't set `fields` in the dialog `id`: one of them is a note of this dialog, a control
/// that stands for another field, or the row of a printer option where no printer has any.
pub(crate) fn field_refusal(id: &str, fields: impl IntoIterator<Item = impl AsRef<str>>) -> Option<String> {
    fields.into_iter().filter(|_| id == ID).find_map(|field| {
        let field = field.as_ref();
        if is_note(field) {
            Some(format!("`{field}` is the dialog's own note and can't be set"))
        } else if setup::TILE_ROWS.contains(&field) {
            Some(format!("`{field}` can't be set: it follows `tile`"))
        } else if cfg!(not(unix)) && advanced::keyword_of(field).is_some() {
            Some(format!("`{field}` can't be set: only CUPS printers have options"))
        } else {
            None
        }
    })
}

/// One section of the dialog. Its fields in the draft have the names of its rows' keys; no other
/// section writes them.
pub(crate) struct SectionSpec {
    /// The value of the draft's `section` while it shows, and the id of its `file.printSummary` group.
    pub(crate) id: &'static str,
    /// Its name in the list, an i18n key.
    pub(crate) label: &'static str,
    /// The `file.print` keys it writes and reads back. A refusal that names one shows this section.
    pub(crate) keys: &'static [&'static str],
    /// Whether it is listed: a section without a control is not.
    pub(crate) shown: fn(&DesignApp, &Dialog) -> bool,
    /// Its rows, made again every pass.
    pub(crate) rows: fn(&mut DesignApp, &Dialog) -> Vec<Param>,
    /// Sets its fields from the `file.print` parameters it finds; a key that is missing leaves its fields.
    pub(crate) seed: fn(&mut Dialog, &Value),
    /// Adds its fields to the `file.print` parameters. Runs whether or not the section is listed.
    pub(crate) params: fn(&Dialog, &mut Value),
    /// Why its fields can't print, an i18n key: keeps the dialog open.
    pub(crate) check: fn(&Dialog) -> Option<String>,
    /// Like `check`, for what takes the document to say: asked when the dialog is confirmed.
    pub(crate) verify: fn(&DesignApp, &Dialog) -> Option<String>,
    /// Runs the action a button of its rows asked for ([`Param::action`]). The sections layout draws
    /// no title-row buttons, so a section's buttons stand in its rows.
    pub(crate) action: fn(&mut DesignApp, &mut Dialog, &str),
    /// What to say through the polite live region when an edit turned the first draft into the second: a
    /// change of its rows away from the control edited, in the interface language given.
    pub(crate) announcement: fn(&str, &Dialog, &Dialog) -> Option<String>,
}

impl SectionSpec {
    /// A section that is always listed, with no fields of its own yet.
    pub(crate) const fn new(id: &'static str, label: &'static str, rows: fn(&mut DesignApp, &Dialog) -> Vec<Param>) -> Self {
        SectionSpec {
            id,
            label,
            keys: &[],
            shown: |_, _| true,
            rows,
            seed: |_, _| {},
            params: |_, _| {},
            check: |_| None,
            verify: |_, _| None,
            action: |_, _, _| {},
            announcement: |_, _, _| None,
        }
    }
}

/// The sections, in list order.
pub(crate) const PRINT_SECTIONS: &[SectionSpec] = &[
    general::SECTION,
    setup::SECTION,
    marks_bleed::SECTION,
    output::SECTION,
    graphics::SECTION,
    color::SECTION,
    advanced::SECTION,
    summary::SECTION,
];

/// The section listed under `id`.
fn section(id: &str) -> Option<&'static SectionSpec> {
    PRINT_SECTIONS.iter().find(|spec| spec.id == id)
}

/// The fields a new draft starts with.
pub(super) fn defaults() -> Value {
    let mut fields = json!({
        "section": "general",
        "copies": 1,
        "collate": true,
        "colorMode": "unchanged",
        "textAsBlack": false,
        "colorHandling": "app",
        "printerProfile": "",
        "preserveRgb": false,
        "preserveCmyk": false,
        "range": "all",
        "pages": "1",
        "sequence": "all",
        "reverseOrder": false,
        "spreads": false,
        "separateSizes": false,
        "parentPages": false,
        "printBlankPages": true,
        "layers": "visiblePrintable",
        "nonPrinting": false,
        "guidesOn": false,
        "paperSize": "",
        "paperWidth": "",
        "paperHeight": "",
        "paperOffset": "0 pt",
        "paperGap": "0 pt",
        "paperTransverse": false,
        "orientation": "auto",
        "position": "center",
        "scaling": "shrinkToFit",
        "scaleWidth": 100,
        "scaleHeight": 100,
        "constrain": true,
        "tile": "off",
        "overlap": "0 pt",
        "thumbnails": false,
        "perSheet": "4",
        "duplex": "default",
    });
    // An object of its own: with every field in one, `json!` passes the compiler's recursion limit.
    let output = json!({
        "bleed": false,
        "slug": false,
        "marksCrop": false,
        "marksBleed": false,
        "marksRegistration": false,
        "marksColorBars": false,
        "marksPageInfo": false,
        "marksType": "default",
        "marksWeight": "0.25 pt",
        "marksOffset": "6 pt",
        "standard": "none",
        "separationsOutput": "plates",
        "plateResolution": DEFAULT_PRINT_PLATE_RESOLUTION,
        "screening": "default",
        "inks": [],
        "flip": "none",
        "negative": false,
        "simulateOverprint": false,
        "compressImages": false,
        "sendData": "all",
        "fonts": "subset",
        "asBitmap": false,
        "bitmapResolution": DEFAULT_PRINT_BITMAP_RESOLUTION,
        "flatten": "",
    });
    if let (Some(fields), Value::Object(output)) = (fields.as_object_mut(), output) {
        fields.extend(output);
    }
    fields
}

/// A draft for the active document: its stored print settings over the defaults, on the printer and
/// the section used last, with the fields `given` over that; null is a field left out. Every way of
/// opening the dialog makes its draft here.
pub(crate) fn draft(app: &mut DesignApp, given: Value) -> Dialog {
    let mut d = Dialog::new(ID, json!({}));
    d.unit = super::doc_unit(app);
    d.fields.insert(DOCUMENT.into(), crate::object_style_dialog::document_key(app));
    // The printer's name is checked once the spooler has listed its queues.
    d.fields.insert("printer".into(), json!(app.ui.print_printer));
    super::marks_bleed::open(&mut d, app.session.active().map(|st| &*st.doc));
    settings::recall(app, &mut d);
    general::note_current_page(app, &mut d);
    if let Some(spec) = section(&app.ui.print_section).filter(|spec| (spec.shown)(app, &d)) {
        d.fields.insert("section".into(), json!(spec.id));
    }
    let Value::Object(mut given) = given else { return d };
    given.retain(|key, value| !value.is_null() && !is_note(key));
    d.print_given.extend(given.keys().cloned());
    if given.contains_key("printer") {
        d.fields.insert(PRINTER_CHOSEN.into(), json!(true));
    }
    // What names several settings, or one the draft has under another name, first: the others count over it.
    for key in ["marks", "grayscale", "sequence"] {
        if let Some(value) = given.remove(key) {
            give(&mut d, key, value);
        }
    }
    let (options, given): (Map<String, Value>, Map<String, Value>) = given.into_iter().partition(|(key, _)| advanced::keyword_of(key).is_some());
    d.fields.extend(given);
    // Over `driverOptions`, which has them all.
    for (key, value) in options {
        give(&mut d, &key, value);
    }
    setup::settle(&mut d);
    separations::settle(app, &mut d);
    d
}

/// Puts the field `key` a client gives into the draft; as in `file.print`, null leaves the setting out. It counts over
/// what the document stores, also where the stored setting is in other fields: `marks` for the three marks, `grayscale`
/// for the color mode, and odd or even pages, which stored spreads have none of. `marks` and `sequence` leave a mark or
/// spreads that were given or edited themselves, also where that is the stored value. A printer option's row key sets
/// that option.
pub(super) fn give(d: &mut Dialog, key: &str, value: Value) {
    if let Some(keyword) = advanced::keyword_of(key) {
        advanced::set_option(d, keyword, &value);
        return;
    }
    claim(d, key);
    // The draft has no `grayscale` to take away, only the color mode it stands for.
    let value = if key == "grayscale" && value.is_null() { json!(false) } else { value };
    if value.is_null() {
        d.fields.remove(key);
        return;
    }
    match key {
        "marks" if value.is_boolean() => marks_bleed::drop_stored(d),
        "sequence" if value == "odd" || value == "even" => general::drop_stored_spreads(d),
        _ => {}
    }
    d.fields.insert(key.into(), value);
    if key == "grayscale" {
        color::adopt_grayscale(d);
    }
}

/// Counts the field `key` as given or edited from now on. Returns whether it was neither before: then its value is only
/// what the document stores, or the default.
fn claim(d: &mut Dialog, key: &str) -> bool {
    d.print_given.insert(key.to_owned())
}

/// File › Print.
pub fn open_print(app: &mut DesignApp) {
    let d = draft(app, Value::Null);
    app.ui.dialog = Some(d);
}

/// `file.printDialog {section?}`: opens the dialog, on `section` when one is named.
pub(crate) fn open_command(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    const COMMAND: &str = "file.printDialog";
    let mut given = json!({});
    if let Some(v) = p.get("section").filter(|v| !v.is_null()) {
        let spec = v.as_str().and_then(section).ok_or_else(|| {
            let ids: Vec<&str> = PRINT_SECTIONS.iter().map(|spec| spec.id).collect();
            format!("{COMMAND}: `section` is one of {}, not {v}", ids.join(", "))
        })?;
        given["section"] = json!(spec.id);
    }
    if app.session.active().is_none() {
        return Err(format!("{COMMAND}: no document is open"));
    }
    super::cancel(app);
    let d = draft(app, given);
    app.ui.dialog = Some(d);
    Ok(Value::Null)
}

/// The document the draft `d` was opened on, while it is the active one and was not reverted since.
/// What the dialog shows and does about a document goes through this, so it never mixes two.
fn document<'a>(app: &'a DesignApp, d: &Dialog) -> Option<&'a designcraft_engine::DocState> {
    let key = crate::object_style_dialog::document_key(app);
    app.session.active().filter(|_| d.fields.get(DOCUMENT) == Some(&key))
}

/// Refuses for a draft whose document isn't the active one ([`document`]).
fn same_document(app: &DesignApp, d: &Dialog) -> Result<(), String> {
    match document(app, d) {
        Some(_) => Ok(()),
        None => Err("The active document changed after Print opened. Go back to it, or open Print again.".to_owned()),
    }
}

/// What follows a change of the draft's settings, whoever made it: a refusal or a notice was about the
/// settings as they were.
pub(super) fn edited(d: &mut Dialog) {
    d.fields.remove("status");
    d.fields.remove("statusSection");
    d.fields.remove(host::NOTICE);
    d.announce_status = false;
}

/// Shows `text`, which is no refusal, above the sections until the next change; the window reads it out.
fn say(d: &mut Dialog, text: String) {
    d.fields.insert(host::NOTICE.into(), json!(text));
}

/// Whether the printer `name` is among the draft's printers.
fn listed(d: &Dialog, name: &str) -> bool {
    d.fields.get("printers").and_then(Value::as_array).is_some_and(|names| names.iter().any(|listed| listed.as_str() == Some(name)))
}

/// The system's default printer, else the first one; empty without printers.
fn system_printer(d: &Dialog) -> String {
    let default = d.fields.get("defaultPrinter").and_then(Value::as_str);
    default.or_else(|| d.fields.get("printers")?.as_array()?.first()?.as_str()).unwrap_or_default().to_owned()
}

/// The printer `name` is chosen for the draft (empty: the system's default queue), also when it is the
/// one the draft has. What belonged to another one goes. Returns whether the printer changed.
pub(super) fn choose_printer(d: &mut Dialog, name: &str) -> bool {
    d.fields.insert(PRINTER_CHOSEN.into(), json!(true));
    if d.s("printer") == name {
        return false;
    }
    forget_printer(d);
    d.fields.insert("printer".into(), json!(name));
    edited(d);
    true
}

/// Drops what belongs to the printer the draft leaves: its paper, its options and its driver settings.
fn forget_printer(d: &mut Dialog) {
    setup::forget_media(d);
    d.fields.remove("driverOptions");
    #[cfg(windows)]
    d.forget_printer_driver();
}

/// A choice field as `file.print` takes it: a text as typed, a boolean or number as given, and `fallback` when it is
/// missing, null or empty.
fn print_choice(d: &Dialog, k: &str, fallback: Value) -> Value {
    match d.fields.get(k) {
        None | Some(Value::Null) => fallback,
        Some(Value::String(s)) if s.is_empty() => fallback,
        Some(v) => v.clone(),
    }
}

/// Puts the parameter `key` of `p` into the field of the same name, when `p` has it.
fn seed_field(d: &mut Dialog, p: &Value, key: &str) {
    if let Some(v) = p.get(key).filter(|v| !v.is_null()) {
        d.fields.insert(key.into(), v.clone());
    }
}

/// The `file.print` parameters the draft stands for: the printer, then each section's own.
pub(crate) fn print_params(d: &Dialog) -> Value {
    let mut params = d.fields.get(CARRIED).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
    let printer = d.s("printer");
    params["printer"] = if printer.is_empty() { Value::Null } else { json!(printer) };
    for spec in PRINT_SECTIONS {
        (spec.params)(d, &mut params);
    }
    params
}

/// The inverse of [`print_params`] for stored settings: fills the draft from the `file.print`
/// parameters `params`. A stored key no section has is carried, so printing or saving from the
/// dialog keeps it; the Summary names it.
pub(crate) fn print_seed(d: &mut Dialog, params: &Value) {
    for spec in PRINT_SECTIONS {
        (spec.seed)(d, params);
    }
    let carried: Map<String, Value> = params
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| !PRINT_SECTIONS.iter().any(|spec| spec.keys.contains(&key.as_str())))
        .filter(|(key, _)| designcraft_engine::cmd::print_stored_keys().contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    if carried.is_empty() {
        d.fields.remove(CARRIED);
    } else {
        d.fields.insert(CARRIED.into(), Value::Object(carried));
    }
}

/// The parameters of the job the draft stands for in the active document, whose page names a typed
/// range may use. A carried setting of the wrong type counts as left out, as it does where the document's settings are used: the
/// command refuses it from the job itself.
fn job_params(app: &DesignApp, d: &Dialog) -> Value {
    let mut params = print_params(d);
    if let (Some(Value::Object(carried)), Some(params)) = (d.fields.get(CARRIED), params.as_object_mut()) {
        params.retain(|key, value| !carried.contains_key(key) || check_print_types(&json!({ key: value })).is_ok());
    }
    params["pageNumbering"] = page_numbering_param(app);
    general::settle_params(app, d, &mut params);
    params
}

/// Adds to `params` what the dialog knows of the job's paper, for a query that would otherwise ask the printer or do without.
fn add_paper(paper: &PaperDraft, params: &mut Value) {
    if let Some(known) = &paper.paper {
        params["paperSize"] = json!([known.width, known.height]);
        // Margins that make no sense count as not known.
        params["imageable"] = json!(known.margins.filter(|_| known.printable().is_some()));
    }
}

/// The first section, in table order, whose fields can't print, and why.
fn refusal(d: &Dialog) -> Option<(&'static SectionSpec, String)> {
    PRINT_SECTIONS.iter().find_map(|spec| (spec.check)(d).map(|why| (spec, why)))
}

/// Whether the dialog says already that the job is refused for `why`, so that a note needn't repeat it.
fn refused_for(d: &Dialog, why: &str) -> bool {
    d.s("status") == why
}

/// Keeps the dialog open, saying `why` on the section `spec`, or on the shown one.
fn refuse(app: &mut DesignApp, mut d: Dialog, spec: Option<&SectionSpec>, why: String) -> Result<Value, String> {
    match spec {
        Some(spec) => {
            d.fields.insert("section".into(), json!(spec.id));
            d.fields.insert("statusSection".into(), json!(spec.id));
        }
        None => {
            d.fields.remove("statusSection");
        }
    }
    match spec.and_then(|spec| row_at_fault(app, &d, spec, &why)) {
        Some(key) => d.fields.insert(REFUSED.into(), json!(key)),
        None => d.fields.remove(REFUSED),
    };
    let why = plain(&why).to_owned();
    d.fields.insert("status".into(), json!(why));
    d.announce_status = true;
    app.ui.dialog = Some(d);
    Err(why)
}

/// The row of `spec` that the refusal `why` is about: the one whose name or value it has in backquotes, else the first one,
/// those that are typed in before the others, without whose value the section's own check says something else.
fn row_at_fault(app: &mut DesignApp, d: &Dialog, spec: &SectionSpec, why: &str) -> Option<String> {
    let rows = (spec.rows)(app, d);
    let quoted: Vec<&str> = why.split('`').skip(1).step_by(2).filter(|quoted| !quoted.is_empty()).collect();
    let named = quoted.iter().find_map(|name| rows.iter().find(|row| row.key == *name));
    let holding = || quoted.iter().find_map(|value| rows.iter().find(|row| d.fields.get(&row.key).and_then(Value::as_str) == Some(value)));
    if let Some(row) = named.or_else(holding) {
        return Some(row.key.clone());
    }
    let says = |d: &Dialog| (spec.check)(d).or_else(|| (spec.verify)(app, d)).is_some_and(|said| said == why);
    if !says(d) {
        return None;
    }
    let typed = |row: &&Param| matches!(row.kind, ParamKind::Text { .. } | ParamKind::Int { .. } | ParamKind::Number { .. });
    let (first, last): (Vec<&Param>, Vec<&Param>) = rows.iter().filter(|row| d.fields.contains_key(&row.key)).partition(typed);
    let at_fault = |row: &&&Param| {
        [Value::Null, json!("1")].into_iter().any(|value| {
            let mut other = d.clone();
            other.fields.insert(row.key.clone(), value);
            !says(&other)
        })
    };
    first.iter().chain(&last).find(at_fault).map(|row| row.key.clone())
}

/// The refusal `why` of a command without the words that name the command.
pub(super) fn plain(why: &str) -> &str {
    why.strip_prefix("invalid parameters for `").and_then(|rest| rest.split_once("`: ")).map_or(why, |(_, message)| message)
}

/// The section whose parameter, or a member of it, the refusal `why` is about: after the command's own
/// name, a refusal has it in backquotes before any value, which could itself read like a parameter.
/// The checks of the job's PDF name Export PDF as the command. `None` when it names none.
fn named_section(why: &str) -> Option<&'static SectionSpec> {
    let mut quoted = why.split('`').skip(1).step_by(2);
    let key = quoted.find(|name| !["file.print", "file.exportPdf", settings::COMMAND, settings::KEEP].contains(name))?.split('.').next()?;
    PRINT_SECTIONS.iter().find(|spec| spec.keys.contains(&key))
}

/// Print, or Done when the draft has [`SAVE`]: the sections' checks, then the job or the store. A
/// refusal keeps the dialog open, saying why.
pub(super) fn confirm(app: &mut DesignApp, mut d: Dialog) -> Result<Value, String> {
    // Taken off the draft, so a refused Done doesn't turn the next Print into one.
    let save = d.fields.remove(SAVE).is_some_and(|v| v == true);
    if let Err(why) = same_document(app, &d) {
        return refuse(app, d, None, why);
    }
    host::settle_unshown(app, &mut d);
    if let Some((spec, why)) = clamped::refusal(app, &mut d) {
        return refuse(app, d, Some(spec), why);
    }
    if let Some((spec, why)) = refusal(&d) {
        return refuse(app, d, Some(spec), why);
    }
    if let Some((spec, why)) = PRINT_SECTIONS.iter().find_map(|spec| (spec.verify)(app, &d).map(|why| (spec, why))) {
        return refuse(app, d, Some(spec), why);
    }
    if save {
        return match settings::store(app, &d, settings::COMMAND) {
            Ok(stored) => {
                app.status(crate::i18n::tr(&app.ui.language, "Print settings saved with the document").to_owned());
                Ok(stored)
            }
            Err(why) => refuse(app, d, named_section(&why), why),
        };
    }
    // Missing or modified links and preflight errors are said before printing, not after.
    let d = match crate::preflight_output::hold_links_and_preflight(app, d) {
        Ok(d) => d,
        Err(held) => return held,
    };
    let params = job_params(app, &d);
    submit(app, d, params)
}

/// Sends the job `params`.
fn submit(app: &mut DesignApp, d: Dialog, params: Value) -> Result<Value, String> {
    #[cfg(windows)]
    if let Some(error) = d.print_driver.error.clone() {
        return refuse(app, d, None, error);
    }
    #[cfg(windows)]
    app.session.stage_print_driver_settings(d.print_driver.settings.clone());
    let result = app.run("file.print", params.clone());
    #[cfg(windows)]
    app.session.stage_print_driver_settings(None);
    finish(app, d, &params, result)
}

/// What follows the job `params`, by its `result`. A job that was sent keeps its settings with the
/// document, and says what it left out or changed. A refusal, or a failure after some of the jobs went
/// out, keeps the dialog open and stores nothing.
fn finish(app: &mut DesignApp, d: Dialog, params: &Value, result: Result<Value, String>) -> Result<Value, String> {
    let r = match result {
        Ok(r) => r,
        Err(why) => return refuse(app, d, named_section(&why), why),
    };
    // The printer of this job is the one Print opens on next; none named is the system's default queue.
    app.ui.print_printer = params["printer"].as_str().unwrap_or_default().to_owned();
    // What only follows from the settings is the same at every print: the Summary has what can be told without making the
    // pages, and the result has all of it.
    let of_settings = r["settingWarnings"].as_array().map_or(&[][..], Vec::as_slice);
    let warnings = r["warnings"].as_array().into_iter().flatten().filter(|warning| !of_settings.contains(warning));
    let mut notes: Vec<String> = warnings.filter_map(Value::as_str).map(str::to_owned).collect();
    // The job is on its way: what couldn't be kept is said beside it.
    notes.extend(settings::store(app, &d, settings::KEEP).err().map(|why| plain(&why).to_owned()));
    let printer = r["printer"].as_str().unwrap_or_else(|| crate::i18n::tr(&app.ui.language, "the default printer"));
    let said = crate::i18n::tr(&app.ui.language, "Submitted {count} page(s) to {printer}")
        .replace("{count}", &r["pages"].to_string())
        .replace("{printer}", printer);
    let said = app.with_hidden_note(&said, &r);
    if !notes.is_empty() {
        let title = app.session.active().map(|st| st.doc.title.clone()).unwrap_or_default();
        app.show_warnings("Print Warnings", &title, &json!({"warnings": notes}));
    }
    app.status(said.clone());
    notes.insert(0, said.trim_end_matches('.').to_owned());
    app.ui.status_announce = Some(notes.join(". "));
    Ok(r)
}
