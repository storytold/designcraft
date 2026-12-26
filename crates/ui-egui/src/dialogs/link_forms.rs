//! Missing or Modified Links (`linkWarning`), shown once when a document opens, and Links Need
//! Attention (`linkCheckOutput`), asked before PDF and EPUB export and before printing.
//!
//! Each has one footer button, its default (Close; Cancel before output), which Enter and Escape
//! answer. The fixes are the Links panel's own, as buttons in the body after the text. Before
//! output the export or print dialog is held ([`crate::app::link_open::LinkOpen::held_output`]):
//! continuing confirms it again, past this check; cancelling shows it again with its settings.

use super::Dialog;
use super::framework::Form;
use crate::DesignApp;
use crate::app::link_open::{HeldOutput, LinkProblems};
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::choice::Checkbox;
use craft_ui_widgets::contract::{Bind, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::Text;
use craft_ui_widgets::layout_components::Stack;
use craft_ui_widgets::list::{List, ListRow};
use egui::Ui;
use serde_json::{Value, json};

/// The open warning's dialog id.
pub(crate) const WARNING: &str = "linkWarning";
/// The output check's dialog id.
pub(crate) const OUTPUT: &str = "linkCheckOutput";
/// Set on an output dialog confirmed from the output check, so its confirm goes on to the output.
const CHECKED: &str = "linksChecked";
/// Names listed per group before "and {k} more".
const SHOWN_NAMES: usize = 10;

pub(crate) const LINK_WARNING: Form = Form::new(link_warning).width(460.0).fixed_size();
pub(crate) const LINK_CHECK_OUTPUT: Form = Form::new(link_check_output).width(460.0).fixed_size();

/// The dialog's title (an i18n key).
pub(crate) fn title(id: &str) -> &'static str {
    if id == OUTPUT { "Links Need Attention" } else { "Missing or Modified Links" }
}

/// The label of the dialog's one footer button (an i18n key): its default, which Escape also answers.
pub(crate) fn accept_label(id: &str) -> &'static str {
    if id == OUTPUT { "Cancel" } else { "Close" }
}

/// Whether `id` is one of these dialogs, which show no Cancel button beside their default one.
pub(crate) fn is_link_dialog(id: &str) -> bool {
    id == WARNING || id == OUTPUT
}

fn tr(app: &DesignApp, s: &str) -> String {
    crate::i18n::tr(&app.ui.language, s).to_owned()
}

fn fields(uid: u64, problems: &LinkProblems) -> serde_json::Map<String, Value> {
    let missing: Vec<&str> = problems.missing.iter().map(|(_, name)| name.as_str()).collect();
    let mut fields = serde_json::Map::new();
    fields.insert("uid".into(), json!(uid));
    fields.insert("missing".into(), json!(missing));
    fields.insert("modified".into(), json!(problems.modified));
    fields
}

/// The open warning for document `uid`. `offer_search`: Search Near Document is offered
/// (`Prefs::find_missing_links` is `ask`, on the desktop).
pub(crate) fn warning_dialog(uid: u64, problems: &LinkProblems, offer_search: bool) -> Dialog {
    let mut fields = fields(uid, problems);
    fields.insert("offerSearch".into(), json!(offer_search));
    fields.insert("checkLinksOnOpen".into(), json!(true));
    Dialog::new(WARNING, Value::Object(fields))
}

/// The check before output, from the confirm of the output dialog `d`: when the active
/// document's links are missing or modified, holds `d` and asks first. `Err` is the confirm's
/// answer while it asks; `Ok` gives `d` back to go ahead with the output (no problem, `d` already
/// checked, or the statuses still being checked: the export's own warnings report what it finds).
/// The statuses are those of the files as they are now ([`current_rows`]): the links worker's
/// last rows lag behind an edit or a file changed since they were made. Those rows decide only
/// when the files don't answer in time, and only when they are of a check in the automation roots
/// in force here.
/// A pass through the check holds for this attempt only: `d` comes back without its mark, so a
/// copy of it kept to be shown again after a failed output asks again.
pub(crate) fn hold_output(app: &mut DesignApp, mut d: Dialog) -> Result<Dialog, Result<Value, String>> {
    if d.fields.remove(CHECKED).is_some_and(|checked| checked == true) {
        return Ok(d);
    }
    let Some(uid) = app.session.active().map(|st| st.uid) else { return Ok(d) };
    let problems = current_rows(app)
        .and_then(|rows| LinkProblems::from_rows(&rows))
        .or_else(|| app.link_problems_within(uid, designcraft_engine::file_access::current().as_ref()));
    let Some(problems) = problems.filter(|problems| !problems.is_empty()) else { return Ok(d) };
    app.link_open.held_output = Some(HeldOutput { dialog: d, asker: designcraft_engine::file_access::current() });
    app.ui.dialog = Some(Dialog::new(OUTPUT, Value::Object(fields(uid, &problems))));
    Err(Ok(Value::Null))
}

/// How long OK waits for the files before output. A share that doesn't answer holds the UI this
/// long at most; the check goes on alone and is told to stop before its next file.
#[cfg(not(target_arch = "wasm32"))]
const OUTPUT_CHECK_WAIT: std::time::Duration = std::time::Duration::from_millis(300);

/// The active document's link rows with its files asked now, on a thread of their own (see
/// [`crate::links_worker`] for why not on this one) inside the automation roots in force here;
/// `None` when they don't answer within [`OUTPUT_CHECK_WAIT`].
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn current_rows(app: &DesignApp) -> Option<Vec<Value>> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let st = app.session.active()?;
    if !st.doc.assets.values().any(|a| a.link.is_some()) && !st.doc.stories.values().any(|s| s.file_link.is_some()) {
        return Some(Vec::new());
    }
    let (doc, cache, document) = (Arc::clone(&st.doc), Arc::clone(&app.session.cache), st.path.as_ref().map(std::path::PathBuf::from));
    let (tx, rx) = std::sync::mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let roots = designcraft_engine::file_access::current();
    std::thread::Builder::new()
        .name("designcraft-output-links".into())
        .spawn(move || {
            let mut checks = designcraft_engine::cmd::LinkListChecks::default();
            let rows = designcraft_engine::file_access::confine(roots.as_ref(), || {
                designcraft_engine::cmd::list_document_links(&doc, &cache, document.as_deref(), &mut checks, &stopped)
            });
            let _ = tx.send(rows);
        })
        .ok()?;
    let rows = rx.recv_timeout(OUTPUT_CHECK_WAIT).ok().flatten();
    stop.store(true, Ordering::Relaxed);
    rows
}

/// On the web no file is asked: the rows are the engine's.
#[cfg(target_arch = "wasm32")]
fn current_rows(app: &mut DesignApp) -> Option<Vec<Value>> {
    app.session.execute("links.list", &json!({})).ok()?.as_array().cloned()
}

fn names(d: &Dialog, key: &str) -> Vec<String> {
    d.fields.get(key).and_then(Value::as_array).map(|names| names.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default()
}

/// The names of a group in the dialog, as a list.
struct Names(Vec<String>);

impl craft_behavior::DisplayOrder<usize> for Names {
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
        self.0.get(at).map(|text| std::borrow::Cow::Borrowed(text.as_str()))
    }
}
impl craft_behavior::ItemSource<usize> for Names {}

/// One group: its sentence (static text, read first), up to [`SHOWN_NAMES`] names as a list
/// named by the sentence, then how many more.
fn group(app: &DesignApp, ui: &mut Ui, salt: &str, sentence: String, all: &[String]) {
    Text::new(sentence.clone()).sizing(Sizing::FillWidth).show(ui);
    let shown = Names(all.iter().take(SHOWN_NAMES).cloned().collect());
    let _ = List::<usize>::new(sentence)
        .id_salt(("link_dialog_names", salt.to_owned()))
        .select(SelectMode::None)
        .header(false)
        .natural_height(true)
        .sizing(Sizing::FillWidth)
        .show_items(ui, &shown, &mut |key, _| ListRow::new(shown.0.get(*key).cloned().unwrap_or_default()));
    if all.len() > SHOWN_NAMES {
        Text::new(tr(app, "and {k} more").replace("{k}", &(all.len() - SHOWN_NAMES).to_string())).sizing(Sizing::FillWidth).show(ui);
    }
}

/// What is missing and what changed, in words and counts.
fn problems_text(app: &DesignApp, ui: &mut Ui, d: &Dialog, salt: &str) {
    let (missing, modified) = (names(d, "missing"), names(d, "modified"));
    if !missing.is_empty() {
        let sentence =
            tr(app, "{n} linked graphics are missing. They show and export at preview resolution.").replace("{n}", &missing.len().to_string());
        group(app, ui, &format!("{salt}_missing"), sentence, &missing);
        if d.id == OUTPUT {
            Text::new(tr(app, "Missing graphics will be output at preview resolution.")).sizing(Sizing::FillWidth).show(ui);
        }
    }
    if !modified.is_empty() {
        let sentence = tr(app, "{m} linked files have changed since they were placed.").replace("{m}", &modified.len().to_string());
        group(app, ui, &format!("{salt}_modified"), sentence, &modified);
    }
}

/// A body button that answers the dialog with `action`.
fn action(app: &DesignApp, ui: &mut Ui, label: &str, action: &'static str, chosen: &mut Option<&'static str>) {
    if Button::new(tr(app, label)).id_salt(("link_dialog_action", action)).show(ui).clicked() {
        *chosen = Some(action);
    }
}

fn link_warning(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let mut chosen = None;
    let (missing, modified) = (!names(d, "missing").is_empty(), !names(d, "modified").is_empty());
    let check_label = tr(app, "Check links when opening documents");
    Stack::new().id_salt("link_warning").fill_width().show(ui, |ui, _| {
        problems_text(app, ui, d, "link_warning");
        if modified {
            action(app, ui, "Update Modified Links", "update", &mut chosen);
        }
        if d.b("offerSearch") {
            action(app, ui, "Search Near Document", "search", &mut chosen);
        }
        if missing && cfg!(not(target_arch = "wasm32")) {
            action(app, ui, "Find Missing Links…", "find", &mut chosen);
        }
        if missing {
            action(app, ui, "Relink to Folder…", "relinkFolder", &mut chosen);
        }
        let mut on = d.b("checkLinksOnOpen");
        let out = Checkbox::new(Bind::given(on)).label(check_label.clone()).id_salt("link_warning_check").show(ui);
        for event in out.events {
            event.apply(&mut on);
        }
        d.fields.insert("checkLinksOnOpen".into(), json!(on));
    });
    // The check box is a preference, kept however the dialog closes (Escape included). Compared
    // with the preference, so a measuring run of the body sends nothing more.
    let on = d.b("checkLinksOnOpen");
    if on != app.session.prefs.check_links_on_open
        && let Err(e) = app.run("prefs.set", json!({"checkLinksOnOpen": on}))
    {
        app.status(e);
    }
    chosen.map(|chosen| {
        d.fields.insert("action".into(), json!(chosen));
        true
    })
}

fn link_check_output(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let mut chosen = None;
    let modified = !names(d, "modified").is_empty();
    Stack::new().id_salt("link_check_output").fill_width().show(ui, |ui, _| {
        problems_text(app, ui, d, "link_check_output");
        if modified {
            action(app, ui, "Update and Continue", "update", &mut chosen);
        }
        action(app, ui, "Continue Anyway", "continue", &mut chosen);
    });
    chosen.map(|chosen| {
        d.fields.insert("action".into(), json!(chosen));
        true
    })
}

/// The open warning's answer: Close, or one of the Links panel's fixes, for the document the
/// warning is about.
pub(crate) fn confirm_warning(app: &mut DesignApp, d: Dialog) -> Result<Value, String> {
    let chosen = d.s("action");
    if chosen.is_empty() {
        return Ok(Value::Null);
    }
    let uid = d.fields.get("uid").and_then(Value::as_u64);
    activate_checked(app, &d)?;
    match chosen.as_str() {
        "update" => crate::panels::properties::update_links(app, json!({})),
        "search" => {
            if let Some(uid) = uid {
                app.search_near_document(uid);
            }
        }
        "find" => {
            if let Err(e) = app.run("links.findMissingDialog", json!({})) {
                app.status_error("Find Missing Links", e);
            }
        }
        "relinkFolder" => {
            #[cfg(not(target_arch = "wasm32"))]
            if let Err(e) = crate::panels::properties::relink_to_folder(app, None) {
                app.status_error("Relink to Folder", e);
            }
            #[cfg(target_arch = "wasm32")]
            app.request_files("relinkFiles");
        }
        _ => {}
    }
    Ok(Value::Null)
}

/// Makes the document the dialog `d` is about (its `uid`) the active one again, if another is.
fn activate_checked(app: &mut DesignApp, d: &Dialog) -> Result<(), String> {
    let Some(uid) = d.fields.get("uid").and_then(Value::as_u64) else { return Ok(()) };
    if app.session.active().map(|st| st.uid) != Some(uid) {
        let index = app.session.documents().iter().position(|st| st.uid == uid).ok_or("The document this dialog was opened for has closed")?;
        app.run("file.activate", json!({"index": index}))?;
    }
    Ok(())
}

/// The output check's answer: Update and Continue or Continue Anyway confirm the held output
/// dialog again, past this check; Cancel (the default button) shows it again as it was. The
/// output runs inside the automation roots of an agent that answers, else inside those the dialog
/// was confirmed in before. A held print continues as this answer was given: from the window in
/// the background, so a driver's save dialog doesn't freeze it; otherwise to its terminal receipt.
pub(super) fn confirm_output(app: &mut DesignApp, d: Dialog, print_mode: super::PrintConfirmation) -> Result<Value, String> {
    let Some(HeldOutput { dialog: held, asker }) = app.link_open.held_output.take() else { return Ok(Value::Null) };
    let chosen = d.s("action");
    if chosen != "update" && chosen != "continue" {
        app.ui.dialog = Some(held);
        return Ok(Value::Null);
    }
    let roots = designcraft_engine::file_access::current().or(asker);
    designcraft_engine::file_access::confine(roots.as_ref(), || output_held(app, &d, held, &chosen, print_mode))
}

/// Confirms the output dialog `held` past the check `d`, after its update when `chosen` asks for it.
fn output_held(app: &mut DesignApp, d: &Dialog, mut held: Dialog, chosen: &str, print_mode: super::PrintConfirmation) -> Result<Value, String> {
    // The output is of the document the check was about, made active again if another one is
    // (closed meanwhile: nothing is output).
    if let Err(e) = activate_checked(app, d) {
        app.status(e.clone());
        return Err(e);
    }
    if chosen == "update"
        && let Err(e) = update_before_output(app, names(d, "modified").len())
    {
        // Nothing is output with links that weren't updated: back to the output dialog.
        app.status(e.clone());
        app.ui.dialog = Some(held);
        return Err(e);
    }
    held.fields.insert(CHECKED.into(), json!(true));
    app.ui.dialog = Some(held);
    let result = super::confirm_with_print_mode(app, print_mode);
    // An output dialog its confirm kept open to be fixed is checked again at its next OK.
    if let Some(d) = app.ui.dialog.as_mut() {
        d.fields.remove(CHECKED);
    }
    result
}

/// Update and Continue's update: every changed link, unless that would read a linked text file
/// again over edits made in the layout (the Links panel's Update asks first). `Err` when it
/// didn't run, or updated fewer than the `listed` changed links.
fn update_before_output(app: &mut DesignApp, listed: usize) -> Result<(), String> {
    let edited = crate::panels::properties::edited_linked_stories(app, &json!({}));
    if !edited.is_empty() {
        return Err(tr(app, "{files} changed and were edited in the layout: update them from the Links panel, or continue anyway")
            .replace("{files}", &edited.join(", ")));
    }
    let r = crate::panels::properties::run_update_links(app, json!({}))?;
    let updated = r["updated"].as_u64().unwrap_or(0) as usize;
    if updated < listed {
        return Err(tr(app, "{n} of {m} changed links were updated; the Links panel shows the others")
            .replace("{n}", &updated.to_string())
            .replace("{m}", &listed.to_string()));
    }
    Ok(())
}
