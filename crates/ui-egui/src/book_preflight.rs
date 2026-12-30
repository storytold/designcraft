//! Preflight Book in the window: the options dialog, the check that goes on in the background with its progress and
//! Cancel, what the Book panel says of each document, and the way from a document with errors to its Preflight panel.
//!
//! The dialog's options hold for one run. What it includes is remembered for the session; nothing is written to the
//! Preflight Options.

use craft_theme::variant::Tone;
use craft_ui_panels::sections::GroupBox;
use craft_ui_widgets::choice::{Radio, RadioGroup};
use craft_ui_widgets::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui_widgets::display::Text;
use craft_ui_widgets::form::Field;
use craft_ui_widgets::layout_components::Stack;
use designcraft_doc::presets::same_name;
use designcraft_engine::preflight_profile::PreflightProfile;
use designcraft_engine::presets::{self, Source};
use egui::Ui;
use serde_json::{Map, Value, json};

use crate::DesignApp;
use crate::app::file_dialogs::Bound;
use crate::dialogs::Dialog;
use crate::dialogs::framework::Form;
use crate::effects_dialog::form::{check, choose, level};

/// The dialog's id.
pub const ID: &str = "preflightBook";

/// The dialog's form.
pub(crate) const FORM: Form = Form::new(form);

/// `book` or `selected`.
const SCOPE: &str = "scope";
/// The documents "Selected Documents Only" stands for.
const DOCUMENTS: &str = "documents";
/// The book the dialog was opened for ([`held_book`]).
const BOOK: &str = "book";
/// `one` (the profile named by [`PROFILE`]) or `own` (each document's).
const PROFILES: &str = "profiles";
const PROFILE: &str = "profile";
/// The options of `book.preflight` the Include group sets.
const LAYERS: &str = "layers";
const NON_PRINTING: &str = "includeNonPrinting";
const PASTEBOARD: &str = "pasteboard";
const INCLUDE: [&str; 3] = [LAYERS, NON_PRINTING, PASTEBOARD];
const REPORT: &str = "report";
/// `txt` or `pdf`.
const FORMAT: &str = "format";
/// Why the check could not start.
const STATUS: &str = "status";

/// What the window keeps of Preflight Book.
#[derive(Default)]
pub(crate) struct State {
    /// The Include group as last confirmed, when it was changed.
    include: Option<Map<String, Value>>,
    #[cfg(not(target_arch = "wasm32"))]
    job: Option<job::Job>,
    /// The run that ended last and what was said of it.
    #[cfg(not(target_arch = "wasm32"))]
    said: Option<(u64, String)>,
}

/// The open book's file and documents: indices given for it hold while this is the same.
pub(crate) fn held_book(app: &DesignApp) -> Value {
    app.session.book.as_ref().map_or(Value::Null, |b| json!({"path": b.path, "documents": b.documents}))
}

/// `app.preflightBook {documents?}`: the options, for the documents given or else those selected in the Book panel.
pub(crate) fn open(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let Some(book) = app.session.book.as_ref() else { return Err("no book open".into()) };
    if book.documents.is_empty() {
        return Err("the book has no documents".into());
    }
    let documents = match p.get("documents") {
        None => book.selection.clone(),
        Some(_) => designcraft_engine::cmd::book::targets(book, p, "app.preflightBook").map_err(|e| e.to_string())?,
    };
    let options = app.run("preflight.options", json!({}))?;
    let mut d = Dialog::new(ID, Value::Null);
    for key in INCLUDE {
        let kept = app.book_preflight.include.as_ref().and_then(|kept| kept.get(key));
        d.fields.insert(key.into(), kept.unwrap_or(&options[key]).clone());
    }
    let scope = if documents.is_empty() { "book" } else { "selected" };
    for (key, value) in [
        (SCOPE, json!(scope)),
        (DOCUMENTS, json!(documents)),
        (BOOK, held_book(app)),
        (PROFILES, json!("one")),
        (PROFILE, options["workingProfile"].clone()),
        (REPORT, json!(false)),
        (FORMAT, json!("txt")),
    ] {
        d.fields.insert(key.into(), value);
    }
    crate::dialogs::replace_dialog(app, d);
    Ok(Value::Null)
}

/// Preflight: asks where the report goes, when there is to be one, then starts the check. Cancelling that question
/// starts nothing. A check that can't start keeps the dialog open with the reason.
pub(crate) fn confirm(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    if d.fields.get(BOOK) != Some(&held_book(app)) {
        let why = crate::i18n::tr(&app.ui.language, "The book changed while the dialog was open. Choose Preflight Book… again.").to_owned();
        app.status_error("Book", &why);
        return Err(why);
    }
    let include: Map<String, Value> = INCLUDE.into_iter().filter_map(|key| Some((key.to_owned(), d.fields.get(key)?.clone()))).collect();
    let mut params = Value::Object(include.clone());
    if d.s(SCOPE) == "selected" {
        params["documents"] = d.fields.get(DOCUMENTS).cloned().unwrap_or_default();
    }
    if d.s(PROFILES) == "own" {
        params["useEmbedded"] = json!(true);
    } else {
        params["profile"] = json!(d.s(PROFILE));
    }
    let options = app.run("preflight.options", json!({}))?;
    app.book_preflight.include = include.iter().any(|(key, value)| options[key.as_str()] != *value).then_some(include);
    if !d.b(REPORT) {
        return start(app, &params).inspect_err(|why| {
            let mut d = d.clone();
            d.fields.insert(STATUS.into(), json!(why));
            d.announce_status = true;
            app.ui.dialog = Some(d);
        });
    }
    let (held, format) = (held_book(app), d.s(FORMAT));
    let stem = app.session.book.as_ref().and_then(|b| std::path::Path::new(&b.path).file_stem()).map(|n| n.to_string_lossy().into_owned());
    let name = format!("{} preflight.{format}", stem.unwrap_or_else(|| "Book".into()));
    app.ask_save(&name, Bound::App, move |app, path| {
        let started = if held_book(app) == held {
            params["report"] = json!({"format": format, "path": path});
            start(app, &params)
        } else {
            Err(crate::i18n::tr(&app.ui.language, "The book changed while the file dialog was open. Choose {action} again.")
                .replace("{action}", crate::i18n::tr(&app.ui.language, "Preflight Book…")))
        };
        started.or_else(|e| {
            app.status_error("Book", e);
            Ok(Value::Null)
        })
    })
}

fn form(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    // The built-ins, then the user's: a profile kept in the active document is not every document's.
    let listed = presets::names::<PreflightProfile>(&app.session);
    let profiles: Vec<Entry<String>> =
        listed.into_iter().filter(|l| l.source != Source::Document).map(|l| Entry::new(l.name.clone(), l.name)).collect();
    let layers = [("all", "All Layers"), ("visible", "Visible Layers"), ("visibleAndPrintable", "Visible & Printable Layers")]
        .map(|(id, label)| Entry::new(id.to_owned(), tr(label)));
    let formats = [("txt".to_owned(), tr("Text")), ("pdf".to_owned(), "PDF".to_owned())];
    let any_selected = d.fields.get(DOCUMENTS).and_then(Value::as_array).is_some_and(|list| !list.is_empty());
    Stack::new().id_salt("preflight_book").fill_width().show(ui, |ui, _| {
        let documents = tr("Documents");
        GroupBox::new(documents.clone(), None).id_salt("preflight_book_documents").show(ui, |ui, _| {
            let options = [("book", tr("Entire Book"), true), ("selected", tr("Selected Documents Only"), any_selected)];
            radios(ui, d, SCOPE, &documents, &options);
        });
        let profile = tr("Profile");
        GroupBox::new(profile.clone(), None).id_salt("preflight_book_profile").show(ui, |ui, _| {
            let options = [("one", tr("Use Profile"), true), ("own", tr("Use Document's Embedded Profile"), true)];
            radios(ui, d, PROFILES, &profile, &options);
            // Picking a profile is choosing to use it.
            if select(ui, d, PROFILE, tr("Profile:"), &profiles) {
                d.fields.insert(PROFILES.into(), json!("one"));
            }
        });
        GroupBox::new(tr("Include"), None).id_salt("preflight_book_include").show(ui, |ui, _| {
            select(ui, d, LAYERS, tr("Layers:"), &layers);
            flag(ui, d, NON_PRINTING, &tr("Non-Printing Objects"));
            flag(ui, d, PASTEBOARD, &tr("Objects On Pasteboard"));
        });
        flag(ui, d, REPORT, &tr("Generate Report"));
        let label = tr("Report Format:");
        let (current, on) = (d.s(FORMAT), d.b(REPORT));
        let mut picked = None;
        Field::new(label.clone()).id_salt("preflight_book_format_field").show(ui, |ui, _| {
            picked = level(ui, "preflight_book_format", &label, &formats, &current, on).or(picked.take());
        });
        if let Some(format) = picked {
            d.fields.insert(FORMAT.into(), json!(format));
        }
        let status = d.s(STATUS);
        if !status.is_empty() {
            Text::new(status).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui);
        }
    });
    None
}

/// A select over field `key`; whether an entry was picked.
fn select(ui: &mut Ui, d: &mut Dialog, key: &str, label: String, entries: &[Entry<String>]) -> bool {
    let current = d.s(key);
    let mut picked = None;
    Field::new(label.clone()).id_salt(("preflight_book_field", key.to_owned())).show(ui, |ui, _| {
        picked = choose(ui, ("preflight_book_select", key.to_owned()), &label, current.clone(), entries).or(picked.take());
    });
    let Some(picked) = picked else { return false };
    d.fields.insert(key.into(), json!(picked));
    true
}

fn flag(ui: &mut Ui, d: &mut Dialog, key: &str, label: &str) {
    if let Some(on) = check(ui, ("preflight_book_flag", key.to_owned()), label, d.b(key)) {
        d.fields.insert(key.into(), json!(on));
    }
}

/// One radio button per (value, caption, enabled) of `options`, in a group named `group`.
fn radios(ui: &mut Ui, d: &mut Dialog, key: &str, group: &str, options: &[(&str, String, bool)]) {
    let before = d.s(key);
    let shown =
        RadioGroup::new(group.to_owned(), Bind::given(before.clone())).id_salt(("preflight_book_radios", key.to_owned())).show(ui, |ui, _| {
            Stack::new().id_salt("preflight_book_radio_column").show(ui, |ui, _| {
                for (value, caption, enabled) in options {
                    Radio::new((*value).to_owned())
                        .label(caption.clone())
                        .id_salt(("preflight_book_radio", (*value).to_owned()))
                        .enabled(*enabled)
                        .show(ui);
                }
            });
        });
    if let Some(next) = shown.output.events.landed().filter(|next| **next != before).cloned() {
        d.fields.insert(key.into(), json!(next));
    }
}

/// The message `one` for one, else `many`, which has `{n}` for the number.
fn counted(lang: &str, n: u64, one: &str, many: &str) -> String {
    if n == 1 { crate::i18n::tr(lang, one).to_owned() } else { crate::i18n::tr(lang, many).replace("{n}", &n.to_string()) }
}

/// What the Book panel says of a document's preflight.
pub(crate) struct Mark {
    sign: &'static str,
    words: String,
    /// Why the status is not known, or how the profile differs.
    pub(crate) why: Option<String>,
}

impl Mark {
    /// The text the row shows; a screen reader gets [`Mark::spoken`].
    pub(crate) fn shown(&self) -> String {
        format!("{} {}", self.sign, self.words)
    }

    pub(crate) fn spoken(&self) -> &str {
        &self.words
    }
}

/// The mark of a document whose `book.list` entry is `document`.
pub(crate) fn mark(lang: &str, document: &Value) -> Mark {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let preflight = &document["preflight"];
    let count = |key: &str| preflight[key].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(usize::MAX));
    let counted = |noun: &str| crate::i18n::count_label(lang, noun, count(noun));
    let (sign, mut words) = match preflight["status"].as_str() {
        None => ("?", tr("Not checked")),
        Some("clean") => {
            let words = if count("warnings") == 0 { tr("No errors") } else { format!("{}, {}", tr("No errors"), counted("warnings")) };
            ("✓", words)
        }
        Some("errors") => ("×", counted("errors")),
        Some(_) => ("?", tr("Not known")),
    };
    let mut why =
        if preflight["stale"] == true { Some(tr("It changed since it was checked.")) } else { preflight["error"].as_str().map(str::to_owned) };
    if preflight["profileDiffers"] == true {
        words = format!("{words} {}", tr("(profile differs)"));
        why = Some(profile_note(lang, &preflight["profile"], &preflight["opensWith"]));
    }
    Mark { sign, words, why }
}

/// How the profile a document was checked with differs from the one it opens with.
fn profile_note(lang: &str, used: &Value, now: &Value) -> String {
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let name = |v: &Value| v["name"].as_str().unwrap_or_default().to_owned();
    let (a, b) = (name(used), name(now));
    if !same_name(&a, &b) {
        return tr("Checked with {a}; opens with {b}. Errors may differ.").replace("{a}", &a).replace("{b}", &b);
    }
    if used["source"] == now["source"] {
        return tr("The profile {name} changed since the check. Errors may differ.").replace("{name}", &a);
    }
    let sourced = |v: &Value| if v["source"] == "document" { tr("{name} (embedded)").replace("{name}", &name(v)) } else { name(v) };
    tr("Checked with {a}; opens with {b}. Errors may differ.").replace("{a}", &sourced(used)).replace("{b}", &sourced(now))
}

/// Opens the book's `documents` (indices) and shows the Preflight panel when the last one opened had errors in the
/// book's latest preflight.
pub(crate) fn open_documents(app: &mut DesignApp, documents: &[usize]) {
    let listed = app.session.execute("book.list", &json!({})).unwrap_or_default();
    let mut errors = false;
    for &index in documents {
        match app.run("book.openDocument", json!({"index": index})) {
            Ok(_) => errors = listed["documents"][index]["preflight"]["status"] == "errors",
            Err(e) => app.status_error("Book", e),
        }
    }
    if errors && let Err(e) = app.run("window.panel.activate", json!({"panel": "preflight"})) {
        app.status_error("Preflight", e);
    }
}

/// `app.openBookMemberWithErrors {index}`: what a double-click on the document in the Book panel does.
pub(crate) fn open_member(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let index = p.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
    let index = index.ok_or("app.openBookMemberWithErrors: `index` required")?;
    if app.session.book.as_ref().is_none_or(|b| index >= b.documents.len()) {
        return Err(format!("app.openBookMemberWithErrors: no document {index}"));
    }
    open_documents(app, &[index]);
    Ok(Value::Null)
}

/// What the Book panel shows of the check: the line under its buttons, and whether one is going on.
pub(crate) struct Progress {
    pub(crate) line: Option<String>,
    pub(crate) running: bool,
    /// Cancel was pressed; the check ends after the document it is on.
    pub(crate) stopping: bool,
}

#[cfg(target_arch = "wasm32")]
fn start(_: &mut DesignApp, _: &Value) -> Result<Value, String> {
    Err("books need a file system".into())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn progress(_: &DesignApp) -> Progress {
    Progress { line: None, running: false, stopping: false }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn cancel(_: &mut DesignApp) {}

#[cfg(not(target_arch = "wasm32"))]
use job::start;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use job::{cancel, poll, progress};

#[cfg(not(target_arch = "wasm32"))]
mod job {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use std::sync::mpsc::{Receiver, TryRecvError};

    use designcraft_engine::cmd::book::preflight::{BookRun, Checked, begin, finish, latest, running, store};
    use serde_json::{Value, json};

    use super::{Progress, counted};
    use crate::DesignApp;

    /// What the check says as it goes.
    pub(super) enum Message {
        /// It is on this document: its place, from 1, and name.
        Checking(usize, String),
        Checked(Box<Checked>),
        /// It ended, with the report's file or why there is none, when one was asked for.
        Done(Option<Result<Value, String>>),
    }

    /// The phases of a check. It goes on to `WRITING` or is `ABANDONED`, never both, so what is said of its report is
    /// what happened to it.
    const CHECKING: u8 = 0;
    const WRITING: u8 = 1;
    const ABANDONED: u8 = 2;

    #[derive(Default)]
    struct Stop {
        /// End after the document it is on.
        now: AtomicBool,
        phase: AtomicU8,
    }

    /// A check going on in the background. Dropping it abandons the check.
    pub(super) struct Job {
        run: u64,
        total: usize,
        /// It writes a report when it ends.
        report: bool,
        messages: Receiver<Message>,
        stop: Arc<Stop>,
        /// The document it is on.
        at: Option<(usize, String)>,
    }

    impl Job {
        /// Ends the check after the document it is on, without a report. False when it is past that: its report is
        /// written or being written.
        fn abandon(&self) -> bool {
            self.stop.now.store(true, Ordering::Release);
            let was = self.stop.phase.compare_exchange(CHECKING, ABANDONED, Ordering::AcqRel, Ordering::Acquire);
            matches!(was, Ok(_) | Err(ABANDONED))
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            self.abandon();
        }
    }

    /// Checks what `run` has left, until `stop`, then writes the report. `say` returns false when nobody listens.
    fn work(mut run: BookRun, stop: &Stop, say: &mut dyn FnMut(Message) -> bool) {
        while !stop.now.load(Ordering::Acquire) {
            let Some((at, name)) = run.upcoming().map(|(at, name)| (at + 1, name.to_owned())) else { break };
            if !say(Message::Checking(at, name)) {
                return;
            }
            let Some(checked) = run.check_next() else { break };
            if !say(Message::Checked(Box::new(checked))) {
                return;
            }
        }
        if stop.phase.compare_exchange(CHECKING, WRITING, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return;
        }
        let report = catch_unwind(AssertUnwindSafe(|| run.write_report()));
        let report = report
            .unwrap_or_else(|panic| Some(Err(designcraft_engine::EngineError::Other(designcraft_engine::guard::panic_message(panic.as_ref())))));
        say(Message::Done(report.map(|r| r.map_err(|e| e.to_string()))));
    }

    /// Starts `book.preflight` with `params` in the background. Tests and `DESIGNCRAFT_SYNC_RENDER` check here and now.
    pub(super) fn start(app: &mut DesignApp, params: &Value) -> Result<Value, String> {
        let run = begin(&mut app.session, params).map_err(|e| e.to_string())?;
        let (id, total) = (run.id(), run.len());
        let (tx, messages) = std::sync::mpsc::channel();
        let stop = Arc::new(Stop::default());
        app.book_preflight.said = None;
        let report = params.get("report").is_some();
        app.book_preflight.job = Some(Job { run: id, total, report, messages, stop: Arc::clone(&stop), at: None });
        // The command that does the same without the window.
        app.session.journal.push(("book.preflight".to_owned(), params.clone()));
        if !crate::preflight_worker::background() {
            work(run, &stop, &mut |message| tx.send(message).is_ok());
            drop(tx);
            take_messages(app);
            return Ok(Value::Null);
        }
        let ctx = app.egui_ctx.clone();
        let spawned = std::thread::Builder::new().name("designcraft-book-preflight".into()).spawn(move || {
            work(run, &stop, &mut |message| {
                let heard = tx.send(message).is_ok();
                if let Some(ctx) = &ctx {
                    ctx.request_repaint();
                }
                heard
            });
        });
        if let Err(e) = spawned {
            app.book_preflight.job = None;
            finish(&mut app.session, id);
            return Err(e.to_string());
        }
        Ok(Value::Null)
    }

    /// Cancel: the check ends after the document it is on and keeps what it found.
    pub(crate) fn cancel(app: &mut DesignApp) {
        if let Some(job) = &app.book_preflight.job {
            job.stop.now.store(true, Ordering::Release);
        }
    }

    /// Takes what the check found since the last frame.
    pub(crate) fn poll(app: &mut DesignApp) {
        let Some(job) = &app.book_preflight.job else { return };
        // Once the report is being written, the check ends by itself and says so.
        if running(&app.session, job.run) || (job.report && !job.abandon()) {
            take_messages(app);
            return;
        }
        // Nothing waits for it any more. A run with a report is never replaced, so its book is gone.
        let why = if job.report {
            Some("The book was closed during its preflight, so the report was not written.")
        } else {
            latest(&app.session).filter(|run| *run != job.run).map(|_| "Another preflight of the book took the place of the one that was running.")
        };
        app.book_preflight.job = None;
        if let Some(why) = why {
            let why = crate::i18n::tr(&app.ui.language, why).to_owned();
            app.status_announced(why);
        }
    }

    fn take_messages(app: &mut DesignApp) {
        while let Some(job) = app.book_preflight.job.as_mut() {
            let (run, report) = (job.run, job.report);
            match job.messages.try_recv() {
                Ok(Message::Checking(at, name)) => job.at = Some((at, name)),
                Ok(Message::Checked(checked)) => {
                    store(&mut app.session, run, *checked);
                }
                Ok(Message::Done(report)) => {
                    app.book_preflight.job = None;
                    ended(app, run, report);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    app.book_preflight.job = None;
                    ended(app, run, report.then(|| Err("the preflight ended early".to_owned())));
                }
            }
        }
    }

    /// Says how the run ended, in the status line, the Book panel and the live region.
    fn ended(app: &mut DesignApp, run: u64, report: Option<Result<Value, String>>) {
        // Without its book there is only the report to speak of.
        let mut message = String::new();
        if running(&app.session, run) {
            finish(&mut app.session, run);
            let result = app.session.execute("book.preflightResult", &json!({})).unwrap_or_default();
            message = summary(&app.ui.language, &result);
        }
        let said = match &report {
            Some(Ok(file)) => Some(("Report saved: {path}", "{path}", file["path"].as_str().unwrap_or_default())),
            Some(Err(e)) => Some(("The report was not saved: {error}", "{error}", e.as_str())),
            None => None,
        };
        if let Some((text, key, value)) = said {
            message = format!("{message} {}", crate::i18n::tr(&app.ui.language, text).replace(key, value)).trim_start().to_owned();
        }
        if message.is_empty() {
            return;
        }
        app.book_preflight.said = Some((run, message.clone()));
        app.status_announced(message);
    }

    /// `result`, the answer of `book.preflightResult`, in a sentence or two.
    fn summary(lang: &str, result: &Value) -> String {
        let count = |key: &str| result[key].as_u64().unwrap_or(0);
        let (checked, unknown) = (count("checked"), count("unknown"));
        let (text, total) = if result["stopped"] == true {
            ("Preflight stopped: {n} of the {total} documents checked have errors.", checked)
        } else {
            ("Preflight finished: {n} of {total} documents have errors.", checked + unknown)
        };
        let errors = count("documentsWithErrors").to_string();
        let mut out = crate::i18n::tr(lang, text).replace("{n}", &errors).replace("{total}", &total.to_string());
        if unknown > 0 {
            out = format!("{out} {}", counted(lang, unknown, "1 document was not checked.", "{n} documents were not checked."));
        }
        out
    }

    pub(crate) fn progress(app: &DesignApp) -> Progress {
        let state = &app.book_preflight;
        if let Some(job) = state.job.as_ref().filter(|job| running(&app.session, job.run)) {
            let line = job.at.as_ref().map(|(at, name)| {
                crate::i18n::tr(&app.ui.language, "Preflighting {n} of {total}: {file}")
                    .replace("{n}", &at.to_string())
                    .replace("{total}", &job.total.to_string())
                    .replace("{file}", name)
            });
            return Progress { line, running: true, stopping: job.stop.now.load(Ordering::Acquire) };
        }
        // What was said goes with its results.
        let current = latest(&app.session);
        let line = state.said.as_ref().filter(|(run, _)| Some(*run) == current).map(|(_, text)| text.clone());
        Progress { line, running: false, stopping: false }
    }
}
