//! The Print dialog's window: craft-print's `HostedPrint` with a list of sections, over the draft.
//!
//! The draft stays the one copy of the settings. Each pass fills the hosted dialog from it, shows
//! it, writes back what the user changed and runs what they asked for.

use craft_print::ui::{Destination, DriverControls, HostedPrint, PrintFinish, PrintLayout, PrintSection, Printer, State};
use craft_theme::variant::Tone;
use craft_ui::dialog::{DialogHost, HeldOk, StackDialog as _};
use craft_ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind, open_fields};
use craft_ui::runtime::env::Label;
use craft_ui_widgets::contract::{Politeness, Props as _, Show as _, Sizing, announce};
use craft_ui_widgets::display::Text;
use craft_ui_widgets::runtime::env::{Direction, WordsOverride, with_env};
use serde_json::{Value, json};

use super::preview::{self, Preview};
use super::{
    CARRIED, DOCUMENT, ID, PRINT_SECTIONS, PRINTER_CHOSEN, SAVE, SectionSpec, advanced, choose_printer, claim, edited, forget_printer, general,
    listed, same_document, say, separations, settings, setup, system_printer,
};
use crate::DesignApp;
use crate::dialogs::print_controls::{Printers, Spooler};
use crate::dialogs::{Dialog, marks_bleed};

/// The hosted dialog, while the draft is open.
#[derive(Default)]
pub(crate) struct Runtime {
    dialogs: DialogHost,
    preview: Preview,
    pub(in crate::dialogs) spooler: Spooler,
    /// The [`NOTICE`] said last.
    noticed: String,
}

impl Runtime {
    pub(crate) fn is_open(&self) -> bool {
        self.dialogs.is_open::<HostedPrint>()
    }

    /// Takes the hosted dialog down without an answer.
    fn close(&mut self, ctx: &egui::Context) {
        self.dialogs.cancel::<HostedPrint>(ctx);
        let _ = self.dialogs.take::<HostedPrint>();
        self.preview = Preview::default();
        self.noticed.clear();
    }
}

/// The draft's field for what the dialog has to say that is no refusal, in the interface language. An edit takes it away.
pub(super) const NOTICE: &str = "notice";

/// Draft fields that no row has under their own name: the hosted dialog gets the others. The printer options' rows have
/// one key each ([`advanced::row_key`]).
const OWN_FIELDS: [&str; 14] = [
    NOTICE,
    "driverOptions",
    "printers",
    "defaultPrinter",
    "printer",
    "section",
    "status",
    "statusSection",
    SAVE,
    CARRIED,
    DOCUMENT,
    PRINTER_CHOSEN,
    settings::OPENED,
    preview::SHEET,
];

/// `options`, as (id, i18n key), for a choice or radio row.
pub(super) fn choice(lang: &str, options: &[(&str, &str)], kind: fn(Vec<(String, Label)>, Option<String>) -> ParamKind) -> ParamKind {
    kind(options.iter().map(|(id, caption)| ((*id).to_owned(), crate::i18n::tr(lang, caption).to_owned().into())).collect(), None)
}

/// Shows the dialog over the open draft, or takes it down once the draft is gone.
pub(crate) fn show(app: &mut DesignApp, ctx: &egui::Context, enabled: bool) {
    let mut host = std::mem::take(&mut app.print_dialog);
    pass(app, ctx, enabled, &mut host);
    app.print_dialog = host;
}

/// The rows above the sections: the search for printers, a changed document, why the job is refused (`status`, unless the
/// dialog's own notice says it) and what else is to be known.
fn header_rows(app: &DesignApp, d: &crate::dialogs::Dialog, status: &str, in_notice: bool) -> Vec<Param> {
    let lang = app.ui.language.as_str();
    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let mut header = Vec::new();
    if d.print_printers.list.failed() {
        header.push(notice_row("printersFailed", tr(PRINTERS_FAILED)));
    } else if d.print_printers.list.loading() {
        header.push(Param::content_line("printersLoading", tr("Finding printers…")));
    } else if no_printers(d) {
        header.push(Param::content_line("noPrinters", tr("No printers found. The job goes to the system default queue.")));
    }
    if let Err(why) = same_document(app, d)
        && shown_error(lang, &why) != status
    {
        header.push(notice_row("documentChanged", tr(&why)));
    }
    if !status.is_empty() && !in_notice {
        header.push(notice_row("status", status.to_owned()));
    }
    let notice = d.s(NOTICE);
    if !notice.is_empty() {
        header.push(Param::content_line(NOTICE, notice));
    }
    header
}

fn pass(app: &mut DesignApp, ctx: &egui::Context, enabled: bool, host: &mut Runtime) {
    let Some(mut d) = app.ui.dialog.clone().filter(|d| d.id == ID) else { return host.close(ctx) };
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    settle(&lang, &mut d, ctx, &host.spooler);
    if let Some(said) = separations::settle(app, &mut d) {
        announce(ctx, said, Politeness::Polite);
    }
    let status = shown_error(&lang, &d.s("status"));
    if std::mem::take(&mut d.announce_status) && !status.is_empty() {
        announce(ctx, status.clone(), Politeness::Polite);
    }
    let notice = d.s(NOTICE);
    if notice != host.noticed {
        if !notice.is_empty() {
            announce(ctx, notice.clone(), Politeness::Polite);
        }
        host.noticed.clone_from(&notice);
    }

    let specs: Vec<&'static SectionSpec> = PRINT_SECTIONS.iter().filter(|spec| (spec.shown)(app, &d)).collect();
    let Some(current) = specs.iter().find(|spec| spec.id == d.s("section")).or(specs.first()).copied() else { return };
    d.fields.insert("section".into(), json!(current.id));
    let mut fields = fields_of(&d);
    let mut sections = Vec::with_capacity(specs.len());
    for spec in &specs {
        let mut rows = (spec.rows)(app, &d);
        for row in &mut rows {
            show_value(row, &mut d, &mut fields);
        }
        // A field the draft lacks reads as its row's default before the pass, so the default is no edit.
        open_fields(&rows, &mut fields);
        sections.push(PrintSection::new(tr(spec.label), rows));
    }
    // What a row shows is what prints: a default the draft lacks goes into it. A printer option's stays the queue's.
    for (key, value) in fields.iter().filter(|(key, _)| advanced::keyword_of(key).is_none()) {
        if d.fields.get(key).is_none_or(Value::is_null) {
            d.fields.insert(key.to_owned(), serde_json::to_value(value).unwrap_or_default());
        }
    }

    if !host.is_open() {
        let mut hosted =
            HostedPrint::new(State::default(), DialogFields::default(), Vec::new()).layout(PrintLayout::Sections).title(tr("Print")).held_ok();
        // The first pass would ask for the printers, which the draft's own lookup does.
        let _ = hosted.take_refresh();
        host.dialogs.open_in(ctx, hosted);
        host.preview = Preview::default();
    }
    let Some(hosted) = host.dialogs.get_mut::<HostedPrint>() else { return };
    // A refusal of Print or Done already stands under the rows.
    let in_notice = matches!(hosted.held_state(), Some(HeldOk::Refused(reason)) if reason.as_str() == status);
    let header = header_rows(app, &d, &status, in_notice);
    // The header is set only while building, so the dialog is taken out and put back.
    let idle = HostedPrint::new(State::default(), DialogFields::default(), Vec::new());
    *hosted = std::mem::replace(hosted, idle).header(header);
    hosted.set_sections(sections);
    // Its Setup… button; `Properties` would name it after another button.
    hosted.set_driver(if craft_print::HAS_DRIVER_SETTINGS_DIALOG { DriverControls::Page } else { DriverControls::None });
    let state = hosted.state_mut();
    state.printers = printers(&d, &lang);
    state.settings.destination = Destination::Printer(d.s("printer"));
    fields.clone_into(hosted.fields_mut());
    let _ = hosted.set_json_field(ctx, "section", json!(tr(current.label)));
    host.preview.show_in(app, ctx, &mut d, hosted);

    let words = crate::framework_host::words(&lang);
    let direction = if crate::i18n::is_rtl(&lang) { Direction::Rtl } else { Direction::Ltr };
    // The area only gives the dialog a parent: it mounts its own modal layer.
    egui::Area::new(egui::Id::unique("designcraft_print_host")).order(egui::Order::Foreground).show(ctx, |ui| {
        if !enabled {
            ui.disable();
        }
        with_env(
            ui,
            |env| {
                env.direction = Some(direction);
                env.words = Some(WordsOverride::Replace(words));
            },
            |ui| host.dialogs.run(ui),
        );
    });
    if host.dialogs.take::<HostedPrint>().is_some() {
        host.preview = Preview::default();
        app.ui.dialog = Some(d);
        return crate::dialogs::cancel(app);
    }

    let Some(hosted) = host.dialogs.get_mut::<HostedPrint>() else { return };
    host.preview.take_from(ctx, &mut d, hosted);
    let now = hosted.fields().clone();
    if fields.bool("spreads") != Some(true)
        && now.bool("spreads") == Some(true)
        && fields.text("sequence").is_some_and(|s| !s.is_empty() && s != "all")
    {
        announce(ctx, tr("Sequence reset to All Pages for spreads"), Politeness::Polite);
    }
    let before = d.clone();
    if write_back(&mut d, &fields, &now) {
        for said in specs.iter().filter_map(|spec| (spec.announcement)(&lang, &before, &d)) {
            announce(ctx, said, Politeness::Polite);
        }
        edited(&mut d);
    }
    // Read from the settings: craft-print's sections layout doesn't report the pick (`take_printer_chosen`).
    let picked = match &hosted.state().settings.destination {
        Destination::Printer(name) if *name != d.s("printer") => Some(name.clone()),
        _ => None,
    };
    if let Some(name) = picked {
        choose_printer(&mut d, &name);
    }
    if hosted.take_refresh() {
        edited(&mut d);
        d.print_printers.refresh();
        #[cfg(unix)]
        d.print_queue.again();
        ctx.request_repaint();
    }
    #[cfg(windows)]
    if hosted.take_setup() {
        d.print_driver.requested = true;
    }
    let action = hosted.requests_mut().take_action();
    if action.as_deref() == Some(PRINT_NOW) {
        // The answer is held for `take_ok`, as the button's is.
        let _ = hosted.confirm(ctx);
    } else if let Some(id) = action {
        // Before the action, which may have something of its own to say.
        edited(&mut d);
        (current.action)(app, &mut d, &id);
        // The action opened another dialog, which holds this draft.
        if app.ui.dialog.as_ref().is_some_and(|open| open.id != ID) {
            return host.close(ctx);
        }
        ctx.request_repaint();
    }
    if let Some(said) = general::range_announcement(app, &before, &d) {
        announce(ctx, said, Politeness::Polite);
    }
    let shown = hosted.json_fields().and_then(|fields| fields["section"].as_str().map(str::to_owned));
    if let Some(picked) = specs.iter().find(|spec| Some(tr(spec.label)) == shown).filter(|spec| spec.id != current.id) {
        d.fields.insert("section".into(), json!(picked.id));
        app.ui.print_section = picked.id.to_owned();
        ctx.request_repaint();
    }
    let answer = hosted.take_ok();
    // Done keeps the settings with the document.
    if answer.as_ref().is_some_and(|answer| answer.finish == PrintFinish::Done) {
        d.fields.insert(SAVE.into(), json!(true));
    }
    app.ui.dialog = Some(d);
    if answer.is_some() {
        let result = crate::dialogs::confirm(app);
        match (result, app.ui.dialog.as_ref().is_some_and(|d| d.id == ID)) {
            (Err(why), true) => hosted.answer_ok(Err(shown_error(&lang, &why).into())),
            // Finished, or another dialog asks something first; the draft it holds opens a new one.
            _ => host.close(ctx),
        }
        ctx.request_repaint();
    }
}

/// Makes the draft consistent before it is shown: what the control channel may have set, and what
/// the spooler has answered since the last pass.
fn settle(lang: &str, d: &mut Dialog, ctx: &egui::Context, spooler: &Spooler) {
    general::settle(d);
    marks_bleed::settle(d);
    setup::settle(d);
    if d.b("spreads") && d.s("sequence") != "all" {
        d.fields.insert("sequence".into(), json!("all"));
    }
    if let Some((found, refreshed)) = d.print_printers.poll(ctx, spooler) {
        if found.is_none() {
            announce(ctx, crate::i18n::tr(lang, PRINTERS_FAILED).to_owned(), Politeness::Polite);
        }
        printers_arrived(lang, d, found, refreshed);
    }
    #[cfg(unix)]
    {
        let printer = d.s("printer");
        for failed in d.print_queue.poll(ctx, &printer, spooler) {
            announce(ctx, crate::i18n::tr(lang, failed).to_owned(), Politeness::Polite);
        }
        if let Some(paper) = setup::settle_media(d) {
            say(d, crate::i18n::tr(lang, "The printer doesn't offer the paper {name}, so it uses its default paper").replace("{name}", &paper));
        }
        let paper = setup::paper_choice(d);
        d.print_queue.poll_margins(ctx, &paper, spooler);
    }
    #[cfg(windows)]
    {
        let printer = d.s("printer");
        d.print_driver.poll_papers(ctx, &printer, spooler);
    }
}

/// `why`, a refusal or a failure, as the dialog shows it; empty without one.
fn shown_error(lang: &str, why: &str) -> String {
    if why.is_empty() { String::new() } else { format!("{} {}", crate::i18n::tr(lang, "Error:"), crate::i18n::tr(lang, why)) }
}

/// The action of a row that takes Enter for itself: Print, as its button does where it is enabled.
pub(super) const PRINT_NOW: &str = "printNow";

/// What the dialog says when the printers could not be read, an i18n key.
const PRINTERS_FAILED: &str = "The printers could not be read. Refresh asks again.";

/// Whether the spooler has answered that there are no printers.
fn no_printers(d: &Dialog) -> bool {
    d.fields.get("printers").and_then(Value::as_array).is_some_and(Vec::is_empty)
}

/// The printers of the menu. The draft's own printer is always one of them: a queue that isn't
/// listed, or none, for the system's default queue. Print is enabled for every one.
fn printers(d: &Dialog, lang: &str) -> Vec<Printer> {
    let default = d.fields.get("defaultPrinter").and_then(Value::as_str);
    let names = d.fields.get("printers").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let mut printers: Vec<Printer> = names.map(|name| Printer::new(name).is_default(default == Some(name))).collect();
    let current = d.s("printer");
    if !listed(d, &current) {
        let shown = if current.is_empty() { crate::i18n::tr(lang, "System default").to_owned() } else { current.clone() };
        printers.push(Printer::new(current).label(shown));
    }
    printers
}

/// Takes the spooler's answer about the printers: the list, or none when it could not say, which leaves the draft's printers
/// as they are. A printer picked for the job stays when the list lacks it, unless Refresh asked: then it gives way to the
/// default one, and the dialog says so.
pub(super) fn printers_arrived(lang: &str, d: &mut Dialog, found: Option<Printers>, refreshed: bool) {
    let Some(found) = found else { return };
    d.fields.insert("defaultPrinter".into(), json!(found.default));
    d.fields.insert("printers".into(), json!(found.names));
    let current = d.s("printer");
    if listed(d, &current) {
        return;
    }
    if refreshed && !current.is_empty() {
        forget_printer(d);
        say(d, crate::i18n::tr(lang, "The printer {name} is no longer available").replace("{name}", &current));
    } else if d.b(PRINTER_CHOSEN) {
        return;
    }
    let next = system_printer(d);
    d.fields.insert("printer".into(), json!(next));
}

/// Makes the row show the value that prints, or the one the job is refused for. A number stands as text in a row of text
/// or choices, and a value a menu or a radio group doesn't list gets an entry of its own. Text that is a number counts as
/// one in a row of numbers, also in the draft, where the command wants a number; what such a row can't hold shows as text.
/// An empty value, and `false` in a menu without a choice for none, is the row's default, in the draft too.
fn show_value(row: &mut Param, d: &mut Dialog, fields: &mut DialogFields) {
    let Some(value) = fields.get(&row.key).cloned() else { return };
    let key = row.key.as_str();
    let text = text_of(&value);
    let range = match &row.kind {
        ParamKind::Int { min, max, .. } => Some((true, min.map(|n| n as f64), max.map(|n| n as f64))),
        ParamKind::Number { min, max, .. } => Some((false, *min, *max)),
        _ => None,
    };
    if let Some((whole, min, max)) = range {
        let number = text.trim().parse::<f64>().ok().filter(|n| n.is_finite());
        let fits = |n: &f64| (!whole || n.fract() == 0.0) && min.is_none_or(|min| *n >= min) && max.is_none_or(|max| *n <= max);
        match number.filter(fits) {
            Some(n) => {
                let shown = if n.fract() == 0.0 && n.abs() < 1.0e15 { FieldValue::Int(n as i64) } else { FieldValue::Number(n) };
                // Showing a number changes nothing, however it is written.
                if d.fields.get(key).and_then(Value::as_f64) != Some(n) {
                    d.fields.insert(key.to_owned(), serde_json::to_value(&shown).unwrap_or_default());
                }
                fields.set(key, shown);
            }
            None if text.trim().is_empty() => {
                d.fields.remove(key);
                fields.remove(key);
            }
            None => {
                fields.set(key, text);
                row.kind = ParamKind::text("");
            }
        }
        return;
    }
    match &mut row.kind {
        ParamKind::Text { .. } => fields.set(key, text),
        ParamKind::Choice { options, .. } | ParamKind::Radio { options, .. } => {
            let text = if value == FieldValue::Bool(false) { String::new() } else { text };
            let known = options.iter().any(|(id, _)| *id == text);
            if text.is_empty() && !known {
                d.fields.remove(key);
                fields.remove(key);
                return;
            }
            if !known {
                options.push((text.clone(), Label::from(text.clone())));
            }
            fields.set(key, text);
        }
        _ => {}
    }
}

/// A value as the text of a row.
fn text_of(value: &FieldValue) -> String {
    match serde_json::to_value(value).unwrap_or_default() {
        Value::String(text) => text,
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A line above the sections: what the dialog has to say that isn't a refusal under the rows.
fn notice_row(key: &str, text: String) -> Param {
    Param::custom(key, "", move |ui, _, _| Text::new(text.clone()).tone(Tone::Bad).sizing(Sizing::FillWidth).show(ui)).full_width()
}

/// The draft's settings as the rows hold them.
fn fields_of(d: &Dialog) -> DialogFields {
    let mut fields = DialogFields::default();
    for (key, value) in advanced::chosen(d) {
        fields.set(key, value);
    }
    for (key, value) in &d.fields {
        if value.is_null() || key.starts_with('_') || OWN_FIELDS.contains(&key.as_str()) {
            continue;
        }
        fields.set(key.as_str(), field_value(value));
    }
    marks_bleed::shown(d, &mut fields);
    fields
}

fn field_value(value: &Value) -> FieldValue {
    match value {
        Value::Bool(on) => FieldValue::Bool(*on),
        Value::Number(n) => n.as_i64().map_or_else(|| FieldValue::Number(n.as_f64().unwrap_or_default()), FieldValue::Int),
        Value::String(text) => FieldValue::Text(text.clone()),
        other => FieldValue::Json(other.clone()),
    }
}

/// Puts the rows' edits of this pass, from `before` to `now`, into the draft. Returns whether there
/// were any.
fn write_back(d: &mut Dialog, before: &DialogFields, now: &DialogFields) -> bool {
    let mut edited = false;
    for (key, value) in now.iter().filter(|(key, value)| before.get(key) != Some(*value)) {
        let value = serde_json::to_value(value).unwrap_or_default();
        match advanced::keyword_of(key) {
            Some(keyword) => advanced::set_option(d, keyword, &value),
            None => {
                claim(d, key);
                d.fields.insert(key.to_owned(), value);
            }
        }
        edited = true;
    }
    for (key, _) in before.iter().filter(|(key, _)| !now.contains(key)) {
        d.fields.remove(key);
        edited = true;
    }
    edited
}
