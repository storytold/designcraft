//! What the interface does with a preflight besides listing it: the alert before output
//! (`preflightCheckOutput`), the row limit's dialog (`preflightRowLimit`) and Save Report.
//!
//! The alert is asked by the confirm of the Export PDF, Print, Print Booklet and Package dialogs, which are held
//! as `linkCheckOutput` holds them ([`crate::app::link_open::LinkOpen::held_output`]). The Book panel's Export PDF
//! asks it about the book's latest preflight.

use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::Text;
use craft_ui_widgets::layout_components::Stack;
use craft_ui_widgets::text::NumberField;
use designcraft_engine::cmd::preflight::{DEFAULT_ROW_LIMIT, ROW_LIMITS, counts, resolved};
use designcraft_engine::preflight_profile::{RULES, Severity};
use egui::Ui;
use serde_json::{Value, json};

use crate::DesignApp;
use crate::app::file_dialogs::Bound;
use crate::app::link_open::HeldOutput;
use crate::book_preflight::held_book;
use crate::dialogs::framework::{AUTO_ANSWER, Form};
use crate::dialogs::{Dialog, link_forms};
use crate::effects_dialog::form::check;

/// The alert's dialog id.
pub(crate) const ALERT: &str = "preflightCheckOutput";
pub(crate) const ALERT_FORM: Form = Form::new(alert).width(440.0).extra(&[("Continue", CONTINUE)]).fixed_size();
/// Set by the alert's Continue button.
const CONTINUE: &str = "continue";
/// The row limit's dialog id.
pub(crate) const ROW_LIMIT: &str = "preflightRowLimit";
pub(crate) const ROW_LIMIT_FORM: Form = Form::new(row_limit).width(340.0).fixed_size();

/// Set on an output dialog confirmed from the alert, so its confirm goes on to the output.
const CHECKED: &str = "preflightChecked";
/// The book the alert is about ([`held_book`]); a document's alert has none.
const BOOK: &str = "book";

/// The checks before output, from the confirm of the output dialog `d`: its links, then its
/// preflight. `Err` is the confirm's answer while one of them asks; `Ok` gives `d` back.
pub(crate) fn hold_links_and_preflight(app: &mut DesignApp, d: Dialog) -> Result<Dialog, Result<Value, String>> {
    let d = link_forms::hold_output(app, d)?;
    hold(app, d)
}

/// The preflight before output: with Check Before Export, Print And Package on and the document
/// checked while it is edited, errors hold `d` and are asked about first. Warnings don't. While
/// the document as it is now is still being checked, `d` is held too: the alert says so and goes
/// on by itself when no error is found. A rule that is an error and isn't checked live holds `d` as
/// well, unless File › Preflight… checked the document as it is.
///
/// A pass through the check holds for this attempt only: `d` comes back without its mark.
pub(crate) fn hold(app: &mut DesignApp, mut d: Dialog) -> Result<Dialog, Result<Value, String>> {
    if d.fields.remove(CHECKED).is_some_and(|checked| checked == true) {
        return Ok(d);
    }
    if !app.session.prefs.preflight.check_before_output || !crate::preflight_worker::live(app) {
        return Ok(d);
    }
    let Some(uid) = app.session.active().map(|st| st.uid) else { return Ok(d) };
    let used = resolved(&app.session);
    let full = crate::panels::preflight::checked_now(app);
    let unchecked: Vec<&str> = match full {
        Some(_) => Vec::new(),
        None => {
            let missed = |d: &&designcraft_engine::preflight_profile::RuleDef| {
                !d.live && used.profile.on(d.rule) && used.profile.severity(d.rule) == Severity::Error
            };
            RULES.iter().filter(missed).map(|d| d.label).collect()
        }
    };
    let errors = full.or_else(|| crate::preflight_worker::current(app)).map(|issues| counts(&issues).0);
    if errors == Some(0) && unchecked.is_empty() {
        return Ok(d);
    }
    app.link_open.held_output = Some(HeldOutput { dialog: d, asker: designcraft_engine::file_access::current() });
    // No count: the check has yet to end.
    app.ui.dialog = Some(Dialog::new(ALERT, json!({"uid": uid, "errors": errors, "profile": used.name, "unchecked": unchecked})));
    Err(Ok(Value::Null))
}

/// The preflight before a book is exported by `book.exportPdf` with parameters `p`: with Check Before Export, Print And
/// Package on, errors that Preflight Book found in what is exported hold `d`. Nothing is checked here: documents that
/// were not checked, or changed since, don't hold it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn hold_book(app: &mut DesignApp, mut d: Dialog, p: &Value) -> Result<Dialog, Result<Value, String>> {
    let checked = d.fields.remove(CHECKED).is_some_and(|checked| checked == true);
    if checked || !app.session.prefs.preflight.check_before_output {
        return Ok(d);
    }
    // What the export refuses, it says itself.
    let (errors, profile) = designcraft_engine::cmd::book::preflight::known_export_errors(&mut app.session, p).unwrap_or_default();
    if errors == 0 {
        return Ok(d);
    }
    app.link_open.held_output = Some(HeldOutput { dialog: d, asker: designcraft_engine::file_access::current() });
    app.ui.dialog = Some(Dialog::new(ALERT, json!({BOOK: held_book(app), "errors": errors, "profile": profile})));
    Err(Ok(Value::Null))
}

fn alert(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let unchecked: Vec<String> =
        d.fields.get("unchecked").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    let unknown = d.fields.get("errors").is_none_or(Value::is_null);
    // Only the check of the document the alert is about counts: another one can be in front.
    let checking = crate::preflight_worker::live(app) && app.session.active().map(|st| st.uid) == d.fields.get("uid").and_then(Value::as_u64);
    if unknown && checking {
        // Asks the worker for the document as it is now, and takes what it has found.
        let _ = crate::preflight_worker::issues(app, ui.ctx());
        if let Some(issues) = crate::preflight_worker::current(app) {
            let errors = counts(&issues).0;
            // A click or key in this frame may be Cancel, which goes first.
            let answered =
                ui.input(|i| i.pointer.any_down() || i.pointer.any_released() || i.events.iter().any(|e| matches!(e, egui::Event::Key { .. })));
            if errors > 0 || !unchecked.is_empty() {
                d.fields.insert("errors".into(), json!(errors));
                d.fields.insert("profile".into(), json!(resolved(&app.session).name));
            } else if answered {
                ui.ctx().request_repaint();
            } else {
                // The dialog's buttons and Escape, which this form doesn't see, go first too.
                d.fields.insert(AUTO_ANSWER.into(), json!(CONTINUE));
            }
        }
    }
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    let text = match d.fields.get("errors").and_then(Value::as_u64) {
        None if !checking => tr("The document isn't being checked now. Continue outputs it unchecked."),
        None if !unchecked.is_empty() => tr("Preflight is still checking the document."),
        None => tr("Preflight is still checking the document. The output starts by itself if there are no errors."),
        Some(0) => tr("Preflight found no errors in {profile}."),
        Some(1) => tr("Preflight found 1 error in {profile}."),
        Some(n) => tr("Preflight found {n} errors in {profile}.").replace("{n}", &n.to_string()),
    };
    let text = text.replace("{profile}", &d.s("profile"));
    Stack::new().id_salt("preflight_check_output").fill_width().show(ui, |ui, _| {
        let shown = Text::new(text.clone()).sizing(Sizing::FillWidth).show(ui);
        // The result is said when it comes.
        ui.ctx().accesskit_node_builder(shown.id, |b| b.set_live(egui::accesskit::Live::Polite));
        if !unchecked.is_empty() {
            let rules: Vec<String> = unchecked.iter().map(|rule| tr(rule)).collect();
            let text = tr("Not checked while you edit: {rules}. Use File › Preflight… to check the document.").replace("{rules}", &rules.join(", "));
            Text::new(text).sizing(Sizing::FillWidth).show(ui);
        }
    });
    None
}

/// The alert's answer: Continue confirms the held output dialog again, past this check; Show
/// Preflight, the default button, shows the Preflight panel, or the Book panel for a book, instead of
/// the output. Cancel and Escape show the output dialog again (`DesignApp::poll_link_open`). The
/// output is of the document or the book the alert was about, or there is none. It runs inside the same automation roots
/// as one held for its links ([`link_forms::confirm_output`]).
pub(crate) fn confirm_alert(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let Some(HeldOutput { dialog: held, asker }) = app.link_open.held_output.take() else { return Ok(Value::Null) };
    let roots = designcraft_engine::file_access::current().or(asker);
    designcraft_engine::file_access::confine(roots.as_ref(), || answered(app, d, held))
}

fn answered(app: &mut DesignApp, d: &Dialog, mut held: Dialog) -> Result<Value, String> {
    // The output is of the document the check was about.
    link_forms::activate_checked(app, d).inspect_err(|e| app.status(e.clone()))?;
    let book = d.fields.get(BOOK);
    if !d.b(CONTINUE) && d.s("action") != CONTINUE {
        // A book's rows say what was found. `window.panel` would close a panel that is open as a flyout.
        let panel = if book.is_some() { "book" } else { "preflight" };
        return app.run("window.panel.activate", json!({"panel": panel}));
    }
    if book.is_some_and(|book| book["path"] != held_book(app)["path"]) {
        let why = crate::i18n::tr(&app.ui.language, "Another book is open now. Choose Export PDF… again.").to_owned();
        app.status_error("Book", &why);
        return Err(why);
    }
    // The links were asked about before the preflight. When the book has changed under the alert, the errors are
    // counted again.
    let marks = [CHECKED, link_forms::CHECKED];
    let asked = book.is_none_or(|book| *book == held_book(app));
    held.fields.extend(marks.map(|mark| (mark.to_owned(), json!(asked))));
    app.ui.dialog = Some(held);
    let result = crate::dialogs::confirm(app);
    // An output dialog its confirm kept open to be fixed is checked again at its next OK.
    if let Some(d) = app.ui.dialog.as_mut() {
        for mark in marks {
            d.fields.remove(mark);
        }
    }
    result
}

/// Limit Number Of Rows Per Error…
pub(crate) fn open_row_limit(app: &mut DesignApp) -> Result<Value, String> {
    let limit = app.session.prefs.preflight.row_limit;
    let d = Dialog::new(ROW_LIMIT, json!({"limited": limit.is_some(), "limit": limit.unwrap_or(DEFAULT_ROW_LIMIT)}));
    crate::dialogs::replace_dialog(app, d);
    Ok(Value::Null)
}

fn row_limit(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_owned();
    let (label, rows) = (tr("Limit rows per error"), tr("Rows per error"));
    Stack::new().id_salt("preflight_row_limit").fill_width().show(ui, |ui, _| {
        let limited = d.b("limited");
        if let Some(on) = check(ui, "preflight_row_limit_on", &label, limited) {
            d.fields.insert("limited".into(), json!(on));
        }
        let now = d.fields.get("limit").and_then(Value::as_f64);
        let out = NumberField::new(rows.clone(), Bind::given(now))
            .id_salt("preflight_row_limit_rows")
            .range(f64::from(*ROW_LIMITS.start())..=f64::from(*ROW_LIMITS.end()))
            .step(1.0)
            .snap_typed(true)
            .fixed_decimals(0)
            .commit_decimals(0)
            .enabled(limited)
            .show(ui);
        if let Some(Some(n)) = out.edit.events.landed().filter(|n| n.is_some_and(f64::is_finite)) {
            d.fields.insert("limit".into(), json!(n.round()));
        }
    });
    None
}

pub(crate) fn confirm_row_limit(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let limit = d.fields.get("limit").and_then(Value::as_f64).unwrap_or(f64::from(DEFAULT_ROW_LIMIT));
    // The cast saturates; the clamp then puts it in the range.
    let limit = (limit.round() as u32).clamp(*ROW_LIMITS.start(), *ROW_LIMITS.end());
    app.run("preflight.options", json!({"rowLimit": d.b("limited").then_some(limit)}))
}

/// Save Report…: asks for a file, whose extension chooses text or PDF, and writes the report of
/// the pages the panel lists. In a browser, which has no file dialog, `format` chooses.
pub(crate) fn save_report(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let title = app.session.active().ok_or("no document")?.doc.title.clone();
    let format = p.get("format").and_then(Value::as_str).unwrap_or("txt").to_owned();
    if let Some(path) = p.get("path").and_then(Value::as_str) {
        return write_report(app, path);
    }
    let name = format!("{title} preflight.{format}");
    app.ask_save_as(&name, &[("Text", "txt"), ("PDF", "pdf")], Bound::Document, |app, path| write_report(app, &path))
}

fn write_report(app: &mut DesignApp, path: &str) -> Result<Value, String> {
    let pdf = std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    let mut params = json!({"format": if pdf { "pdf" } else { "txt" }});
    if let Some(pages) = crate::panels::preflight::page_range(app) {
        params["pages"] = json!(pages);
        params["pageNumbering"] = crate::dialogs::page_numbering_param(app);
    }
    let report = app.run("preflight.report", params)?;
    let bytes = designcraft_engine::cmd::base64_decode(report["base64"].as_str().unwrap_or_default());
    let write = app.services.write.as_mut().ok_or("no writer")?;
    write(path, &bytes)?;
    let said = crate::i18n::tr(&app.ui.language, "Preflight report saved: {path}").replace("{path}", path);
    app.status_announced(said);
    Ok(json!({"path": path, "bytes": bytes.len()}))
}
