//! The preset manager (dialog `presets`): every kind of named preset in one dialog, on the framework's
//! `PresetManager`. The pattern lists, renames and deletes; the app adds New…, Edit…, Duplicate, Import…, Export…
//! and, for presets that can travel in a document, Embed in Document and Remove from Document. Every change runs a
//! `preset.*` command.
//!
//! Also the UI-only commands `app.managePresets`, `app.importPresets` and `app.exportPresets`.

use std::sync::atomic::{AtomicU64, Ordering};

use craft_behavior::{Selection, SelectionChange};
use craft_ui::contract::Bind;
use craft_ui::patterns::presets::{PresetEvent, PresetFns, PresetFooterEvent, PresetManager, PresetRow, PresetSource};
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::{Env, Label};
use craft_ui_widgets::contract::Entry;
use designcraft_doc::build::NewDocument;
use designcraft_doc::presets::same_name;
use designcraft_engine::cmd::export_batch::ExportJob;
use designcraft_engine::preflight_profile::PreflightProfile;
use designcraft_engine::presets::{self, KindOps, Listed, PresetKind as _, Source, unknown_kind};
use serde_json::{Map, Value, json};

use crate::DesignApp;
use crate::app::file_dialogs::Bound;
use crate::dialogs::Dialog;
use crate::panels::preflight;

pub const ID: &str = "presets";

/// Dialog fields: the kind shown, the selected row of each kind, the Export Layouts dialog to go back to, the last
/// result, and which opening of the dialog this is.
const KIND: &str = "kind";
const SELECTED: &str = "selected";
const RETURN_TO: &str = "returnTo";
const STATUS: &str = "status";
const OPENING: &str = "_opening";
/// User presets waiting for the delete confirmation: `{kind, names}`. Deleting them can't be undone.
const PENDING_DELETE: &str = "_pendingDelete";

/// A preflight profile step waiting for its confirmation: `{replace: name, held: name}` or `{remove: name}`. A document
/// keeps one profile.
const PENDING_PROFILE: &str = "_pendingProfile";

/// Counts the openings: each one gets fresh list state (selection, scroll) under its own id.
static OPENINGS: AtomicU64 = AtomicU64::new(0);

/// [`designcraft_engine::trapping::UNAVAILABLE`] as a sentence.
const NO_TRAPPING: &str = "Trapping isn't built into this version yet: trap presets change no output.";

/// How a dialog changes a preset of a kind in its own dialog: `new` with nothing chosen, `edit` on the named user
/// preset so its Save Preset replaces it, `copy` on the settings of a built-in's or a document's preset with a free
/// name, so the copy exists only once the user saves it. A kind without one shows no New… or Edit….
struct Editor {
    new: fn(&mut DesignApp),
    edit: fn(&mut DesignApp, &str),
    copy: fn(&mut DesignApp, &Value, &str),
}

const EDITORS: &[(&str, Editor)] = &[
    ("document", Editor { new: new_document_preset, edit: edit_document_preset, copy: copy_document_preset }),
    ("trap", Editor { new: new_trap_preset, edit: edit_trap_preset, copy: copy_trap_preset }),
    ("exportJob", Editor { new: new_export_preset, edit: edit_export_preset, copy: copy_export_preset }),
    (
        crate::preflight_profile_dialog::KIND,
        Editor {
            new: crate::preflight_profile_dialog::new_from_manager,
            edit: crate::preflight_profile_dialog::edit_from_manager,
            copy: crate::preflight_profile_dialog::copy_from_manager,
        },
    ),
];

fn editor(kind: &str) -> Option<&'static Editor> {
    EDITORS.iter().find(|(id, _)| *id == kind).map(|(_, editor)| editor)
}

fn new_document_preset(app: &mut DesignApp) {
    crate::new_document::open_for_preset(app, None);
}

fn edit_document_preset(app: &mut DesignApp, name: &str) {
    crate::new_document::open_for_preset(app, Some(name));
}

fn copy_document_preset(app: &mut DesignApp, settings: &Value, name: &str) {
    match serde_json::from_value::<NewDocument>(settings.clone()) {
        Ok(nd) => crate::new_document::open_copy_for_preset(app, &nd, name),
        Err(e) => report(app, e.to_string()),
    }
}

/// Export presets are set up on the open document's layouts.
fn no_document_for_export(app: &mut DesignApp) -> bool {
    let missing = app.session.active().is_none();
    if missing {
        say(app, "Open a document to set up an export preset.");
    }
    missing
}

fn new_export_preset(app: &mut DesignApp) {
    if !no_document_for_export(app) {
        crate::export_batch_dialog::open(app, None, None);
    }
}

fn edit_export_preset(app: &mut DesignApp, name: &str) {
    if !no_document_for_export(app) {
        crate::export_batch_dialog::open(app, None, Some(name));
    }
}

fn copy_export_preset(app: &mut DesignApp, settings: &Value, name: &str) {
    if no_document_for_export(app) {
        return;
    }
    match serde_json::from_value::<ExportJob>(settings.clone()) {
        Ok(job) => crate::export_batch_dialog::open_copy(app, job, name),
        Err(e) => report(app, e.to_string()),
    }
}

fn new_trap_preset(app: &mut DesignApp) {
    let taken = |n: &str| presets::kind("trap").is_some_and(|kind| kind.list(&app.session, false).iter().any(|l| same_name(&l.name, n)));
    let name = (1..).map(|n: u32| format!("Trap Preset {n}")).find(|n| !taken(n)).unwrap_or_default();
    crate::dialogs::trap_forms::open_user(app, None, &name, None);
}

fn edit_trap_preset(app: &mut DesignApp, name: &str) {
    crate::dialogs::trap_forms::open_user(app, Some(name), name, None);
}

fn copy_trap_preset(app: &mut DesignApp, settings: &Value, name: &str) {
    crate::dialogs::trap_forms::open_user(app, None, name, Some(settings.clone()));
}

fn tr<'a>(app: &DesignApp, s: &'a str) -> &'a str {
    crate::i18n::tr(&app.ui.language, s)
}

/// The kind the dialog shows: its `kind` field, else the first registered kind.
fn kind_of(d: &Dialog) -> Option<&'static dyn KindOps> {
    presets::kind(&d.s(KIND)).or_else(|| presets::kinds().first().copied())
}

/// The dialog's title: the kind's label ("Document Presets").
pub(crate) fn title(d: &Dialog) -> &'static str {
    kind_of(d).map_or("Presets", |kind| kind.label())
}

/// Opens the manager on `kind`. `select` names the preset the opener had chosen; `return_to` is the Export Layouts
/// dialog that Done goes back to.
pub(crate) fn open(app: &mut DesignApp, kind: &str, select: Option<&str>, return_to: Option<Dialog>) -> Result<Value, String> {
    let Some(kind) = presets::kind(kind) else { return Err(unknown_kind(kind)) };
    let mut fields = Map::new();
    fields.insert(KIND.into(), json!(kind.id()));
    if let Some(back) = return_to {
        fields.insert(RETURN_TO.into(), Value::Object(back.fields));
    }
    fields.insert(OPENING.into(), json!(OPENINGS.fetch_add(1, Ordering::Relaxed)));
    let mut dialog = Dialog::new(ID, Value::Object(fields));
    // The requested preset is selected: the document's entry first, as lookups prefer it, then the user's, then
    // the built-in.
    if let Some(select) = select.map(str::trim).filter(|s| !s.is_empty()) {
        let rank = |source: Source| match source {
            Source::Document => 0,
            Source::User => 1,
            Source::BuiltIn => 2,
        };
        let listed = kind.list(&app.session, false);
        if let Some(found) = listed.iter().filter(|l| same_name(&l.name, select)).min_by_key(|l| rank(l.source)) {
            set_selected(&mut dialog, kind.id(), Some(key_of(found)));
        }
    }
    app.ui.dialog = Some(dialog);
    Ok(Value::Null)
}

/// The fields of the open manager, for [`reopen`].
pub(crate) fn open_fields(app: &DesignApp) -> Option<Map<String, Value>> {
    app.ui.dialog.as_ref().filter(|d| d.id == ID).map(|d| d.fields.clone())
}

/// Opens the manager again on `kind` once the editor it opened closed. `manager` holds the fields it had: its selection
/// stays, unless the editor `saved` a user preset, which is selected then, and Done still goes back where it would have.
pub(crate) fn reopen(app: &mut DesignApp, manager: &Map<String, Value>, kind: &str, saved: Option<&str>) {
    let mut dialog = Dialog::new(ID, Value::Object(manager.clone()));
    dialog.fields.remove(STATUS);
    dialog.fields.insert(KIND.into(), json!(kind));
    dialog.fields.insert(OPENING.into(), json!(OPENINGS.fetch_add(1, Ordering::Relaxed)));
    let listed = presets::kind(kind).map(|kind| kind.list(&app.session, false)).unwrap_or_default();
    let saved = saved.and_then(|name| listed.iter().find(|l| l.source == Source::User && same_name(&l.name, name)).map(key_of));
    let kept = selected_key(&dialog, kind).filter(|key| listed.iter().any(|l| key_of(l) == *key));
    set_selected(&mut dialog, kind, saved.or(kept));
    app.ui.dialog = Some(dialog);
}

/// Done, Escape or the close button: the manager closes, and Export Layouts opens again when it came from there.
pub(crate) fn closed(app: &mut DesignApp, d: &Dialog) {
    if let Some(Value::Object(back)) = d.fields.get(RETURN_TO) {
        app.ui.dialog = Some(Dialog::new(crate::export_batch_dialog::ID, Value::Object(back.clone())));
    }
}

/// Says what a step did: in the status line, and once through the polite live region while the manager is open.
fn report(app: &mut DesignApp, message: String) {
    if let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == ID) {
        d.fields.insert(STATUS.into(), json!(message));
        d.announce_status = true;
    }
    app.status(message);
}

/// [`report`] of the English `text`, translated.
fn say(app: &mut DesignApp, text: &str) {
    let message = tr(app, text).to_owned();
    report(app, message);
}

/// The key of a row: its source and name, so a name that is both a built-in's and a document's names two rows.
fn key_of(listed: &Listed) -> String {
    format!("{}:{}", source_word(listed.source), listed.name)
}

fn source_word(source: Source) -> &'static str {
    match source {
        Source::BuiltIn => "builtIn",
        Source::User => "user",
        Source::Document => "document",
    }
}

fn parse_key(key: &str) -> Option<(Source, &str)> {
    let (source, name) = key.split_once(':')?;
    let source = match source {
        "builtIn" => Source::BuiltIn,
        "user" => Source::User,
        "document" => Source::Document,
        _ => return None,
    };
    Some((source, name))
}

/// Built-in presets are neither renamed nor deleted.
fn changeable(key: &str) -> bool {
    parse_key(key).is_some_and(|(source, _)| source != Source::BuiltIn)
}

fn rows_of(rows: &&Vec<PresetRow<String>>, _: &Env) -> Vec<PresetRow<String>> {
    rows.to_vec()
}

/// The manager's rows of one kind and what they were built from, so a pass rebuilds them only when that changed.
#[derive(Default)]
pub(crate) struct RowCache {
    key: Option<RowsKey>,
    rows: Vec<PresetRow<String>>,
}

#[derive(PartialEq)]
struct RowsKey {
    kind: &'static str,
    presets: u64,
    /// The active document's uid, identity and revision: its entries are rows, and undo changes them without a
    /// presets change.
    document: Option<(u64, u64, u64)>,
    language: String,
}

/// The rows of `kind`: the name, its summary as the detail line and tooltip, and the words that set it apart
/// ("built-in", "in document", "default") as a muted tag and in the accessible name.
fn rows(app: &DesignApp, kind: &'static dyn KindOps) -> Vec<PresetRow<String>> {
    let lang = app.ui.language.as_str();
    kind.list(&app.session, true)
        .iter()
        .map(|listed| {
            let mut words: Vec<&str> = Vec::new();
            match listed.source {
                Source::BuiltIn => words.push(crate::i18n::tr(lang, "built-in")),
                Source::Document => words.push(crate::i18n::tr(lang, "in document")),
                Source::User => {}
            }
            if listed.is_default {
                words.push(crate::i18n::tr(lang, "default"));
            }
            let lines: Vec<(String, String)> = listed
                .settings
                .as_ref()
                .and_then(|settings| kind.summary(settings))
                .unwrap_or_default()
                .into_iter()
                .map(|(label, value)| (crate::i18n::tr(lang, label).to_owned(), value))
                .collect();
            let caption = lines.iter().map(|(_, value)| value.as_str()).collect::<Vec<_>>().join(", ");
            let mut spoken = listed.name.clone();
            for word in &words {
                spoken.push_str(", ");
                spoken.push_str(word);
            }
            if !caption.is_empty() {
                spoken.push_str(", ");
                spoken.push_str(&caption);
            }
            let key = key_of(listed);
            let mut row = PresetRow::item(key.clone(), listed.name.clone(), 0).accessible_name(spoken).automation_key(key);
            if !caption.is_empty() {
                row = row.caption(caption);
                row = row.tooltip(lines.iter().map(|(label, value)| format!("{label}: {value}")).collect::<Vec<_>>().join("\n"));
            }
            if !words.is_empty() {
                row = row.tag(words.join(", "));
            }
            row
        })
        .collect()
}

/// The host's buttons, in order, before the pattern's Done.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    New,
    Edit,
    Duplicate,
    Import,
    Export,
    Embed,
    Unembed,
}

fn actions(app: &DesignApp, kind: &'static dyn KindOps, selected: Option<(Source, &str)>) -> Vec<Action> {
    let mut actions = Vec::new();
    if editor(kind.id()).is_some() {
        actions.extend([Action::New, Action::Edit]);
    }
    actions.extend([Action::Duplicate, Action::Import, Action::Export]);
    if kind.travels() && app.session.active().is_some() {
        actions.push(if selected.is_some_and(|(source, _)| source == Source::Document) { Action::Unembed } else { Action::Embed });
    }
    actions
}

fn action_label(action: Action, selected: Option<(Source, &str)>) -> &'static str {
    match action {
        Action::New => "New…",
        // A built-in or a document's preset is edited as a copy: the copy is a user preset.
        Action::Edit if selected.is_some_and(|(source, _)| source != Source::User) => "Edit a Copy…",
        Action::Edit => "Edit…",
        Action::Duplicate => "Duplicate",
        Action::Import => "Import…",
        Action::Export => "Export…",
        Action::Embed => "Embed in Document",
        Action::Unembed => "Remove from Document",
    }
}

/// The selected row of the kind shown, as the list last reported it.
fn selected_key(d: &Dialog, kind: &str) -> Option<String> {
    d.fields.get(SELECTED)?.get(kind)?.as_str().map(str::to_owned)
}

fn set_selected(d: &mut Dialog, kind: &str, key: Option<String>) {
    let entry = d.fields.entry(SELECTED).or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    if let Some(map) = entry.as_object_mut() {
        match key {
            Some(key) => map.insert(kind.to_owned(), json!(key)),
            None => map.remove(kind),
        };
    }
}

/// What the user asked for in a pass, run once the dialog is written back.
type Steps = Vec<Box<dyn FnOnce(&mut DesignApp)>>;

/// Draws the manager and runs what the user did in it.
pub(crate) fn show(app: &mut DesignApp, ctx: &egui::Context, enabled: bool) {
    let Some(mut d) = app.ui.dialog.clone().filter(|d| d.id == ID) else { return };
    let Some(kind) = kind_of(&d) else {
        app.ui.dialog = None;
        app.status(tr(app, "No kinds of preset are registered."));
        return;
    };
    if d.announce_status {
        d.announce_status = false;
        announce(ctx, d.s(STATUS), Politeness::Polite);
    }
    let lang = app.ui.language.clone();
    let tr = |s: &str| crate::i18n::tr(&lang, s).to_owned();
    let selected = selected_key(&d, kind.id());
    let chosen = selected.as_deref().and_then(parse_key);
    let actions = actions(app, kind, chosen);
    let labels: Vec<(Label, Option<Label>)> = actions.iter().map(|action| (Label::from(tr(action_label(*action, chosen))), None)).collect();
    let kinds: Vec<Entry<String>> = presets::kinds().iter().map(|k| Entry::new(k.id().to_owned(), tr(k.label()))).collect();
    let key = RowsKey {
        kind: kind.id(),
        presets: app.session.presets_revision,
        document: app.session.active().map(|st| (st.uid, st.identity_epoch, st.revision)),
        language: lang.clone(),
    };
    if app.preset_rows.key.as_ref() != Some(&key) {
        app.preset_rows = RowCache { rows: rows(app, kind), key: Some(key) };
    }
    let mut picked_kind = kind.id().to_owned();
    // The list shows the selection kept per kind in the dialog; its changes come back as `PresetEvent::Selection`.
    let shown = selected.clone().map(Selection::single).unwrap_or_default();
    let opening = d.fields.get(OPENING).and_then(Value::as_u64).unwrap_or(0);
    let out = {
        let rows = &app.preset_rows.rows;
        let source = PresetSource::new(rows, PresetFns::new(rows_of).can_rename(|_, key| changeable(key)).can_delete(|_, key| changeable(key)));
        // The area only gives the dialog a parent: the pattern mounts its own modal layer. Its id names the opening,
        // so each opening starts with a fresh list.
        let area = egui::Area::new(egui::Id::unique("designcraft_presets_host").with(opening)).order(egui::Order::Foreground);
        area.show(ctx, |ui| {
            if !enabled {
                ui.disable();
            }
            PresetManager::new(tr(kind.label()), &kinds, Bind::bound(&mut picked_kind), &source)
                .selection(Bind::given(shown))
                .actions(labels)
                .empty(tr("No presets of this kind yet."))
                .show(ui)
        })
        .inner
    };
    let mut kind = kind;
    if let Some(next) = out.taken.kind.as_deref().and_then(presets::kind).filter(|next| next.id() != kind.id()) {
        kind = next;
        d.fields.insert(KIND.into(), json!(kind.id()));
    }
    let mut steps: Steps = Vec::new();
    let asking = pending_delete(&d, kind.id()).is_some();
    for event in out.taken.events {
        match event {
            PresetEvent::Selection(SelectionChange::Set(keys)) => set_selected(&mut d, kind.id(), keys.last().cloned()),
            PresetEvent::Selection(SelectionChange::Toggle(key)) => {
                let now = (selected_key(&d, kind.id()).as_ref() != Some(&key)).then_some(key);
                set_selected(&mut d, kind.id(), now);
            }
            PresetEvent::Selection(SelectionChange::Clear) => set_selected(&mut d, kind.id(), None),
            PresetEvent::Select { key, .. } => set_selected(&mut d, kind.id(), Some(key)),
            PresetEvent::Activate { key, .. } => {
                set_selected(&mut d, kind.id(), Some(key.clone()));
                steps.push(Box::new(move |app: &mut DesignApp| run_action(app, kind, Action::Edit, Some(key))));
            }
            PresetEvent::Rename { key, text, .. } => steps.push(Box::new(move |app: &mut DesignApp| rename(app, kind, &key, &text))),
            PresetEvent::Delete(key) => ask_delete(&mut d, kind, key, &mut steps),
            PresetEvent::Footer(PresetFooterEvent::New) => steps.push(Box::new(move |app: &mut DesignApp| run_action(app, kind, Action::New, None))),
            PresetEvent::Footer(PresetFooterEvent::Delete) => match selected_key(&d, kind.id()) {
                Some(key) => ask_delete(&mut d, kind, key, &mut steps),
                None => steps.push(Box::new(|app: &mut DesignApp| say(app, "Choose a preset to delete."))),
            },
            PresetEvent::Footer(PresetFooterEvent::NewGroup) => {
                steps.push(Box::new(|app: &mut DesignApp| say(app, "Presets aren't kept in groups.")))
            }
            _ => {}
        }
    }
    for action in out.taken.actions.into_iter().filter_map(|at| actions.get(at).copied()) {
        steps.push(Box::new(move |app: &mut DesignApp| run_action(app, kind, action, None)));
    }
    let close = out.closed.is_some();
    // The control that asked for the delete (the list or the footer's Delete) gets the focus back on Cancel, in the
    // pass after the confirmation closed, so its closing doesn't take it again.
    use craft_ui_widgets::runtime::focus::{self, FocusTarget};
    let asked_from = egui::Id::unique("designcraft_presets_delete_from").with(opening);
    let give_back = egui::Id::unique("designcraft_presets_delete_give_back").with(opening);
    if let Some(from) = ctx.data(|data| data.get_temp::<egui::Id>(give_back))
        && focus::request(ctx, FocusTarget::Id(from))
    {
        ctx.data_mut(|data| data.remove::<egui::Id>(give_back));
    }
    if !asking && pending_delete(&d, kind.id()).is_some() {
        let focused = ctx.memory(|m| m.focused());
        ctx.data_mut(|data| data.insert_temp(asked_from, focused));
    }
    if let Some(names) = pending_delete(&d, kind.id()) {
        match confirm_delete(ctx, &lang, opening, &names) {
            Some(true) => {
                d.fields.remove(PENDING_DELETE);
                steps.push(Box::new(move |app: &mut DesignApp| delete(app, kind, Source::User, &names)));
            }
            Some(false) => {
                d.fields.remove(PENDING_DELETE);
                if let Some(Some(from)) = ctx.data_mut(|data| data.remove_temp::<Option<egui::Id>>(asked_from)) {
                    ctx.data_mut(|data| data.insert_temp(give_back, from));
                    ctx.request_repaint();
                }
            }
            None => {}
        }
    } else {
        // Asked for under another kind, which the user has left.
        d.fields.remove(PENDING_DELETE);
    }
    if let Some(pending) = d.fields.get(PENDING_PROFILE).cloned()
        && let Some(yes) = confirm_profile(ctx, &lang, opening, &pending)
    {
        d.fields.remove(PENDING_PROFILE);
        if yes {
            steps.push(Box::new(move |app: &mut DesignApp| confirmed_profile_step(app, &pending)));
        }
    }
    app.ui.dialog = Some(d);
    for step in steps {
        // An editor hook replaces the manager: what follows it has nothing left to act on.
        if app.ui.dialog.as_ref().is_none_or(|d| d.id != ID) {
            break;
        }
        step(app);
    }
    if close && let Some(d) = app.ui.dialog.take_if(|d| d.id == ID) {
        closed(app, &d);
    }
}

/// Runs `action` on the row `key`, or on the selected row.
fn run_action(app: &mut DesignApp, kind: &'static dyn KindOps, action: Action, key: Option<String>) {
    let key = key.or_else(|| app.ui.dialog.as_ref().and_then(|d| selected_key(d, kind.id())));
    let chosen = key.as_deref().and_then(parse_key).map(|(source, name)| (source, name.to_owned()));
    let id = kind.id();
    match (action, chosen) {
        (Action::New, _) => match editor(id) {
            Some(editor) => (editor.new)(app),
            None => say(app, "These presets have no editor."),
        },
        (Action::Import, _) => {
            if let Err(e) = app.run("app.importPresets", json!({"kind": id})) {
                report(app, e);
            }
        }
        (_, None) => say(app, "Choose a preset first."),
        (Action::Edit, Some((source, name))) => {
            let Some(editor) = editor(id) else {
                say(app, "These presets have no editor.");
                return;
            };
            if source == Source::User {
                (editor.edit)(app, &name);
                return;
            }
            let settings = match app.run("preset.get", json!({"kind": id, "name": name, "source": source_word(source)})) {
                Ok(r) => r["settings"].clone(),
                Err(e) => {
                    report(app, e);
                    return;
                }
            };
            match kind.copy_name(&app.session, &name) {
                Some(copy) => (editor.copy)(app, &settings, &copy),
                None => {
                    let message = tr(app, "No free name for a copy of {name}.").replace("{name}", &name);
                    report(app, message);
                }
            }
        }
        (Action::Duplicate, Some((source, name))) => {
            match app.run("preset.duplicate", json!({"kind": id, "name": name, "source": source_word(source)})) {
                Ok(r) => {
                    let copy = r["name"].as_str().unwrap_or_default();
                    let message = tr(app, "Duplicated {name} as {copy}.").replace("{name}", &name).replace("{copy}", copy);
                    let message = with_warning(&app.ui.language, message, &r);
                    report(app, message);
                }
                Err(e) => report(app, e),
            }
        }
        (Action::Export, Some((Source::BuiltIn, _))) => say(app, "Built-in presets can't be exported: every copy of DesignCraft has them."),
        (Action::Export, Some((source, name))) => {
            if let Err(e) = app.run("app.exportPresets", json!({"kind": id, "name": name, "source": source_word(source)})) {
                report(app, e);
            }
        }
        (Action::Embed, Some((Source::User, name))) if id == PreflightProfile::ID => match preflight::replaced_by(app, &name) {
            Some(held) => ask_profile_step(app, json!({"replace": name, "held": held})),
            None => run_profile_step(app, &json!({"replace": name})),
        },
        // Another entry than the embedded profile, which an older file can carry, is removed as any preset is.
        (Action::Unembed, Some((_, name))) if id == PreflightProfile::ID && preflight::replaced_by(app, &name).is_none() => {
            ask_profile_step(app, json!({"remove": name}));
        }
        (Action::Embed, Some((source, name))) => match app.run("preset.embed", json!({"kind": id, "name": name, "source": source_word(source)})) {
            Ok(r) => {
                let message = tr(app, "{name} is kept in the document.").replace("{name}", &name);
                let message = with_warning(&app.ui.language, message, &r);
                report(app, message);
            }
            Err(e) => report(app, e),
        },
        (Action::Unembed, Some((_, name))) if asks_replacement(app, kind, &name) => {}
        (Action::Unembed, Some((_, name))) => match app.run("preset.unembed", json!({"kind": id, "name": name})) {
            Ok(_) => {
                if let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == ID) {
                    set_selected(d, id, None);
                }
                let message = tr(app, "{name} was removed from the document.").replace("{name}", &name);
                report(app, message);
            }
            Err(e) => report(app, e),
        },
    }
}

fn rename(app: &mut DesignApp, kind: &'static dyn KindOps, key: &str, text: &str) {
    let Some((source, name)) = parse_key(key) else { return };
    let new_name = text.trim();
    if new_name.is_empty() || new_name == name {
        return;
    }
    let params = json!({"kind": kind.id(), "name": name, "newName": new_name, "source": source_word(source)});
    match app.run("preset.rename", params) {
        Ok(r) => {
            let renamed = r["name"].as_str().unwrap_or(new_name);
            // The list keeps no row under the old key.
            if let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == ID) {
                set_selected(d, kind.id(), None);
            }
            let message = tr(app, "Renamed {name} to {newName}.").replace("{name}", name).replace("{newName}", renamed);
            let message = with_warning(&app.ui.language, message, &r);
            report(app, message);
        }
        Err(e) => {
            forget_missing(app, kind);
            report(app, e);
        }
    }
}

/// `message`, then the command's `warning`, when there is one: what failed after the change was made, or that this
/// version does nothing with presets of the kind.
fn with_warning(lang: &str, message: String, result: &Value) -> String {
    match result["warning"].as_str() {
        Some(designcraft_engine::trapping::UNAVAILABLE) => format!("{message} {}", crate::i18n::tr(lang, NO_TRAPPING)),
        Some(warning) => format!("{message} {warning}"),
        None => message,
    }
}

/// Clears the selection of `kind` when the preset it names is gone: a failed rename or delete may have moved or
/// deleted it before the error.
fn forget_missing(app: &mut DesignApp, kind: &'static dyn KindOps) {
    let Some(selected) = app.ui.dialog.as_ref().filter(|d| d.id == ID).and_then(|d| selected_key(d, kind.id())) else { return };
    if kind.list(&app.session, false).iter().any(|listed| key_of(listed) == selected) {
        return;
    }
    if let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == ID) {
        set_selected(d, kind.id(), None);
    }
}

/// Before the document's preset `name` goes: a trap preset that pages use needs a replacement, which its own dialog
/// asks for. Whether that dialog opened, in place of the manager.
fn asks_replacement(app: &mut DesignApp, kind: &'static dyn KindOps, name: &str) -> bool {
    kind.id() == "trap"
        && !designcraft_engine::trapping::is_builtin(name)
        && crate::dialogs::trap_forms::in_use(app, name)
        && crate::dialogs::trap_forms::open_delete(app, &[name.to_owned()]).is_ok()
}

/// The pattern's Delete on the row `key`: a document's preset goes at once (its delete can be undone), a user preset
/// waits for the confirmation, a built-in is refused.
fn ask_delete(d: &mut Dialog, kind: &'static dyn KindOps, key: String, steps: &mut Steps) {
    match parse_key(&key) {
        Some((Source::User, name)) => {
            let mut names = pending_delete(d, kind.id()).unwrap_or_default();
            if !names.iter().any(|held| held == name) {
                names.push(name.to_owned());
            }
            d.fields.insert(PENDING_DELETE.into(), json!({"kind": kind.id(), "names": names}));
        }
        Some((Source::BuiltIn, _)) => steps.push(Box::new(|app: &mut DesignApp| say(app, "Built-in presets can't be deleted."))),
        Some((Source::Document, name)) => {
            let names = vec![name.to_owned()];
            steps.push(Box::new(move |app: &mut DesignApp| {
                if !names.iter().any(|name| asks_replacement(app, kind, name)) {
                    delete(app, kind, Source::Document, &names);
                }
            }));
        }
        None => {}
    }
}

/// The user presets of `kind` waiting for the delete confirmation.
fn pending_delete(d: &Dialog, kind: &str) -> Option<Vec<String>> {
    let pending = d.fields.get(PENDING_DELETE).filter(|p| p["kind"].as_str() == Some(kind))?;
    let names: Vec<String> = pending["names"].as_array()?.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
    (!names.is_empty()).then_some(names)
}

/// Asks before user presets are deleted, over the manager: `Some(true)` for Delete, `Some(false)` for Cancel, Enter or
/// Escape, `None` while it stays open. Cancel is the default button, so it takes the focus when the question opens and
/// no key press deletes what can't be undone.
fn confirm_delete(ctx: &egui::Context, lang: &str, opening: u64, names: &[String]) -> Option<bool> {
    use craft_ui_panels::dialog::Dialog as FrameworkDialog;
    use craft_ui_panels::sections::{DialogRole, FooterButton};
    use craft_ui_widgets::contract::{Show as _, ShowContainer as _};
    use craft_ui_widgets::display::Text;

    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let question = match names {
        [name] => tr("Delete {name}? This can't be undone. Export it first to keep a copy.").replace("{name}", name),
        _ => tr("Delete {n} presets? This can't be undone. Export them first to keep a copy.").replace("{n}", &names.len().to_string()),
    };
    let shown = egui::Area::new(egui::Id::unique("designcraft_presets_delete").with(opening)).order(egui::Order::Foreground).show(ctx, |ui| {
        // The question is shown only while it asks: bound open, so a closed earlier question of this opening doesn't
        // keep a later one shut.
        FrameworkDialog::new(tr("Delete Presets"))
            .opened(Bind::given(true))
            .buttons([FooterButton::new(tr("Delete"), DialogRole::Destructive), FooterButton::new(tr("Cancel"), DialogRole::Accept)])
            .show(ui, |ui, _| {
                Text::new(question.clone()).show(ui);
            })
            .output
    });
    let out = shown.inner;
    match (out.picked, out.closed) {
        (Some(0), _) => Some(true),
        (Some(_), _) | (None, Some(_)) => Some(false),
        (None, None) => None,
    }
}

fn ask_profile_step(app: &mut DesignApp, mut step: Value) {
    step[ASKED_OF] = active_document(app);
    if let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == ID) {
        d.fields.insert(PENDING_PROFILE.into(), step);
    }
}

/// The document a [`PENDING_PROFILE`] step was asked about.
const ASKED_OF: &str = "document";

fn active_document(app: &DesignApp) -> Value {
    json!(app.session.active().map(|st| (st.uid, st.identity_epoch)))
}

/// Yes in the question about `step`: runs it on the document the question was about, or on none.
fn confirmed_profile_step(app: &mut DesignApp, step: &Value) {
    if step[ASKED_OF] == active_document(app) {
        run_profile_step(app, step);
    } else {
        say(app, "The document this question was about is no longer active.");
    }
}

/// Embeds or removes the preflight profile a [`PENDING_PROFILE`] step names, and says so in the manager.
fn run_profile_step(app: &mut DesignApp, step: &Value) {
    let done = match step["replace"].as_str() {
        Some(name) => preflight::embed_profile(app, name),
        None => preflight::unembed_profile(app),
    };
    if done.is_ok()
        && let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == ID)
    {
        set_selected(d, PreflightProfile::ID, None);
    }
    let message = app.ui.status.clone();
    report(app, message);
}

/// Asks before the profile the document keeps is replaced or removed, over the manager: `Some(true)` to go on,
/// `Some(false)` for Cancel or Escape, `None` while it stays open. Both can be undone, so Enter goes on.
fn confirm_profile(ctx: &egui::Context, lang: &str, opening: u64, step: &Value) -> Option<bool> {
    use craft_ui_panels::dialog::Dialog as FrameworkDialog;
    use craft_ui_panels::sections::{DialogRole, FooterButton};
    use craft_ui_widgets::contract::{Show as _, ShowContainer as _};
    use craft_ui_widgets::display::Text;

    let tr = |s: &str| crate::i18n::tr(lang, s).to_owned();
    let text = |key: &str| step[key].as_str().unwrap_or_default();
    let (title, question, accept) = if step["replace"].is_string() {
        ("Embed Preflight Profile", preflight::replace_question(lang, text("held"), text("replace")), "Replace")
    } else {
        ("Remove Embedded Preflight Profile", preflight::remove_question(lang, text("remove")), "Remove")
    };
    let shown = egui::Area::new(egui::Id::unique("designcraft_presets_profile").with(opening)).order(egui::Order::Foreground).show(ctx, |ui| {
        FrameworkDialog::new(tr(title))
            .opened(Bind::given(true))
            .buttons([FooterButton::new(tr(accept), DialogRole::Accept), FooterButton::new(tr("Cancel"), DialogRole::Cancel)])
            .show(ui, |ui, _| {
                Text::new(question.clone()).show(ui);
            })
            .output
    });
    match (shown.inner.picked, shown.inner.closed) {
        (Some(0), _) => Some(true),
        (Some(_), _) | (None, Some(_)) => Some(false),
        (None, None) => None,
    }
}

/// Deletes the presets `names` of `kind` in `source`: user presets the user confirmed, or a document's preset.
fn delete(app: &mut DesignApp, kind: &'static dyn KindOps, source: Source, names: &[String]) {
    match app.run("preset.delete", json!({"kind": kind.id(), "names": names, "source": source_word(source)})) {
        Ok(r) => {
            if let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == ID) {
                set_selected(d, kind.id(), None);
            }
            let message = match (names, source) {
                ([name], Source::Document) => tr(app, "Deleted {name} from the document.").replace("{name}", name),
                ([name], _) => tr(app, "Deleted {name}.").replace("{name}", name),
                _ => tr(app, "Deleted {n} presets.").replace("{n}", &names.len().to_string()),
            };
            let message = with_warning(&app.ui.language, message, &r);
            report(app, message);
        }
        Err(e) => {
            forget_missing(app, kind);
            report(app, e);
        }
    }
}

/// `app.managePresets`, `app.importPresets` and `app.exportPresets`; `None` for any other command.
pub(crate) fn command(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    let kind = p.get("kind").and_then(Value::as_str);
    Some(match id {
        "app.managePresets" => {
            let first = presets::kinds().first().map(|k| k.id());
            match kind.or(first) {
                Some(kind) => open(app, kind, p.get("select").and_then(Value::as_str), None),
                None => Err(unknown_kind("")),
            }
        }
        "app.importPresets" => match kind {
            Some(kind) => import(app, kind, p.get("path").and_then(Value::as_str)),
            None => Err("`kind` is required".into()),
        },
        "app.exportPresets" => match (kind, p.get("name").and_then(Value::as_str)) {
            (Some(kind), Some(name)) => export(app, kind, name, p.get("source").and_then(Value::as_str), p.get("path").and_then(Value::as_str)),
            _ => Err("`kind` and `name` are required".into()),
        },
        _ => return None,
    })
}

/// Import…: the file chosen (or `path`) goes to `preset.import`. In a browser the file arrives later through the
/// inbox, with the purpose `presets:<kind>` ([`import_delivered`]).
fn import(app: &mut DesignApp, kind: &str, path: Option<&str>) -> Result<Value, String> {
    let Some(kind) = presets::kind(kind) else { return Err(unknown_kind(kind)) };
    let id = kind.id();
    if let Some(path) = path {
        return import_with(app, json!({"kind": id, "path": path}));
    }
    let request = app.import_request(&format!("presets:{id}"));
    if let Some(open) = app.services.open_async.as_mut() {
        open(request);
        return Ok(Value::Null);
    }
    app.ask_open("presets", Bound::App, move |app, path| import_with(app, json!({"kind": id, "path": path})))
}

/// A preset file a browser delivered for Import….
pub(crate) fn import_delivered(app: &mut DesignApp, kind: &str, name: &str, bytes: &[u8]) {
    let params = json!({"kind": kind, "base64": designcraft_engine::cmd::base64_encode(bytes), "name": name});
    // `import_with` has already said why when it fails.
    let _ = import_with(app, params);
}

fn import_with(app: &mut DesignApp, params: Value) -> Result<Value, String> {
    match app.run("preset.import", params) {
        Ok(r) => {
            let message = with_warning(&app.ui.language, import_summary(&app.ui.language, &r), &r);
            report(app, message);
            Ok(r)
        }
        Err(e) => {
            report(app, e.clone());
            Err(e)
        }
    }
}

/// "Imported 3 presets. 1 renamed: Newsletter 2.", then each error in full.
pub(crate) fn import_summary(lang: &str, r: &Value) -> String {
    let tr = |s: &'static str| crate::i18n::tr(lang, s);
    let names = |key: &str| -> Vec<String> {
        r[key].as_array().map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default()
    };
    let (added, replaced, skipped, unchanged) = (names("added"), names("replaced"), names("skipped"), names("unchanged"));
    let renamed: Vec<String> =
        r["renamed"].as_array().map(|list| list.iter().filter_map(|v| v["to"].as_str().map(str::to_owned)).collect()).unwrap_or_default();
    let count = added.len() + replaced.len() + renamed.len();
    let mut parts =
        vec![if count == 1 { tr("Imported 1 preset.").to_owned() } else { tr("Imported {n} presets.").replace("{n}", &count.to_string()) }];
    if !renamed.is_empty() {
        parts.push(tr("{n} renamed: {names}.").replace("{n}", &renamed.len().to_string()).replace("{names}", &renamed.join(", ")));
    }
    for (list, words) in [(&replaced, "{n} replaced."), (&skipped, "{n} skipped."), (&unchanged, "{n} already there.")] {
        if !list.is_empty() {
            parts.push(tr(words).replace("{n}", &list.len().to_string()));
        }
    }
    for error in r["errors"].as_array().into_iter().flatten() {
        parts.push(format!("{}: {}", error["name"].as_str().unwrap_or_default(), error["message"].as_str().unwrap_or_default()));
    }
    parts.join(" ")
}

/// Export…: the preset `name` as `<name>.json`, where the user chooses (or at `path`); a browser downloads it.
fn export(app: &mut DesignApp, kind: &str, name: &str, source: Option<&str>, path: Option<&str>) -> Result<Value, String> {
    let Some(kind) = presets::kind(kind) else { return Err(unknown_kind(kind)) };
    let mut params = json!({"kind": kind.id(), "name": name});
    if let Some(source) = source {
        params["source"] = json!(source);
    }
    if let Some(path) = path {
        params["path"] = json!(path);
    }
    if path.is_some() || app.services.download.is_some() {
        return export_with(app, params);
    }
    // A document's preset is read from the active document when the save runs: tie it to the document it was
    // asked in, so switching documents meanwhile can't export another document's preset.
    let bound = if source == Some("document") { Bound::Document } else { Bound::App };
    app.ask_save(&format!("{name}.json"), bound, move |app, path| {
        let mut params = params;
        params["path"] = json!(path);
        export_with(app, params)
    })
}

/// Runs `preset.export` and says where the file went: the `path` in `params`, else a download.
fn export_with(app: &mut DesignApp, params: Value) -> Result<Value, String> {
    let name = params["name"].as_str().unwrap_or_default().to_owned();
    let path = params["path"].as_str().map(str::to_owned);
    let done = app.run("preset.export", params).and_then(|r| {
        let file = match path {
            Some(path) => std::path::Path::new(&path).file_name().map_or(path.clone(), |f| f.to_string_lossy().into_owned()),
            None => {
                let file = r["fileName"].as_str().unwrap_or_default().to_owned();
                let bytes = designcraft_engine::cmd::base64_decode(r["base64"].as_str().unwrap_or_default());
                let download = app.services.download.as_mut().ok_or("no download service")?;
                download(&file, &bytes).map_err(|e| format!("could not download {file}: {e}"))?;
                file
            }
        };
        Ok((r, file))
    });
    match done {
        Ok((r, file)) => {
            let message = tr(app, "Exported {name} to {file}.").replace("{name}", &name).replace("{file}", &file);
            report(app, message);
            Ok(r)
        }
        Err(e) => {
            report(app, e.clone());
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::dialogs::table_layout_kit as kit;
    use egui::accesskit::Role;
    use egui::{Key, Modifiers};
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use serde_json::json;

    type Harness = egui_kittest::Harness<'static, crate::DesignApp>;

    /// The manager on the document kind with `select` chosen, and a user preset `A`.
    fn manager(select: &str) -> Harness {
        let mut app = kit::app(1, false);
        app.run("file.savePreset", json!({"name": "A", "width": 400, "height": 600})).unwrap();
        app.run("app.managePresets", json!({"kind": "document", "select": select})).unwrap();
        kit::harness_sized(app, egui::vec2(1440.0, 900.0))
    }

    /// The list row whose name starts with `name` then its source.
    fn row<'a>(h: &'a Harness, name: &str) -> egui_kittest::Node<'a> {
        let lead = format!("{name}, ");
        h.query_all_by(move |n| n.role() == Role::TreeItem && n.label().is_some_and(|l| l.starts_with(&lead))).next().expect("a row of that name")
    }

    /// The browser's keys: the arrows move the focus, Space selects the focused row.
    #[test]
    fn arrow_down_moves_the_focus_and_space_selects_the_row() {
        let mut h = manager("Letter");
        row(&h, "Letter").focus();
        kit::steps(&mut h, 2);
        kit::key(&mut h, Key::ArrowDown, Modifiers::NONE);
        kit::steps(&mut h, 2);
        assert!(row(&h, "Legal").is_focused(), "Legal has the focus");
        kit::key(&mut h, Key::Space, Modifiers::NONE);
        kit::steps(&mut h, 2);
        assert_eq!(row(&h, "Legal").accesskit_node().is_selected(), Some(true), "Legal is selected");
        assert_eq!(super::selected_key(kit::draft(&h), "document").as_deref(), Some("builtIn:Legal"));
    }

    #[test]
    fn cancel_in_the_delete_confirmation_gives_the_focus_back_to_the_row() {
        let mut h = manager("A");
        row(&h, "A").focus();
        kit::steps(&mut h, 2);
        kit::key(&mut h, Key::Delete, Modifiers::NONE);
        kit::steps(&mut h, 2);
        assert!(kit::shows(&h, "Delete Presets"), "the confirmation is open");
        kit::click(&mut h, &[Role::Button], "Cancel", 0);
        kit::steps(&mut h, 3);
        assert!(row(&h, "A").is_focused(), "the row has the focus again");
    }

    #[test]
    fn the_delete_confirmation_opens_on_cancel_and_escape_cancels_it() {
        let mut h = manager("A");
        row(&h, "A").focus();
        kit::steps(&mut h, 2);
        kit::key(&mut h, Key::Delete, Modifiers::NONE);
        kit::steps(&mut h, 3);
        let cancel = h.query_all_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Cancel")).last().expect("the Cancel button");
        assert!(cancel.is_focused(), "Cancel has the focus");
        kit::key(&mut h, Key::Escape, Modifiers::NONE);
        kit::steps(&mut h, 3);
        assert!(!kit::shows(&h, "Delete Presets"), "the confirmation is closed");
        assert!(row(&h, "A").is_focused(), "the row has the focus again");
    }

    /// A rename or delete whose default could not follow is reported as done, with the warning, and the manager keeps
    /// no selection of the old name.
    #[test]
    fn a_change_whose_default_could_not_follow_is_reported_done_and_drops_the_old_selection() {
        use designcraft_engine::presets::{self, Place, Source};
        let dir = tempfile::tempdir().unwrap();
        let mut app = kit::app(1, false);
        app.session.set_preset_place(Place::Folder(Some(dir.path().to_owned())));
        app.run("file.savePreset", json!({"name": "One", "width": 400, "height": 600})).unwrap();
        app.run("file.saveExportPreset", json!({"name": "Client", "job": {"versions": [{"name": "Web", "format": "png"}]}})).unwrap();
        app.run("preset.setDefault", json!({"kind": "document", "name": "One"})).unwrap();
        app.run("preset.setDefault", json!({"kind": "exportJob", "name": "Client"})).unwrap();
        // The defaults file can't be read or replaced.
        let defaults = dir.path().join("presets").join("defaults.json");
        std::fs::remove_file(&defaults).unwrap();
        std::fs::create_dir(&defaults).unwrap();
        let (kind, jobs) = (presets::kind("document").unwrap(), presets::kind("exportJob").unwrap());
        let status = |app: &crate::DesignApp| app.ui.dialog.as_ref().and_then(|d| d.fields.get(super::STATUS)?.as_str().map(str::to_owned));

        app.run("app.managePresets", json!({"kind": "document", "select": "One"})).unwrap();
        super::rename(&mut app, kind, "user:One", "Uno");
        let said = status(&app).unwrap_or_default();
        assert!(said.contains("Uno") && said.contains("default"), "{said}");
        let selected = app.ui.dialog.as_ref().and_then(|d| super::selected_key(d, "document"));
        assert_ne!(selected.as_deref(), Some("user:One"));

        super::delete(&mut app, jobs, Source::User, &["Client".to_owned()]);
        let said = status(&app).unwrap_or_default();
        assert!(said.contains("Deleted") && said.contains("default"), "{said}");
    }

    /// The trap preset editor goes back to the user preset it was opened on, by OK and by Cancel, also when the document
    /// has one of the same name.
    #[test]
    fn the_trap_editor_goes_back_to_the_user_preset() {
        let mut app = kit::app(1, false);
        app.run("trap.presetSave", json!({"name": "Coated", "settings": {"step": 20}})).unwrap();
        app.run("preset.save", json!({"kind": "trap", "name": "Coated", "settings": {"step": 30}})).unwrap();
        app.run("app.managePresets", json!({"kind": "trap", "select": "Coated"})).unwrap();
        let selected = |app: &crate::DesignApp| super::selected_key(app.ui.dialog.as_ref().filter(|d| d.id == super::ID)?, "trap");
        assert_eq!(selected(&app).as_deref(), Some("document:Coated"));
        for ok in [true, false] {
            super::edit_trap_preset(&mut app, "Coated");
            assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some(crate::dialogs::trap_forms::OPTIONS_ID));
            if ok {
                crate::dialogs::confirm(&mut app).unwrap();
            } else {
                crate::dialogs::cancel(&mut app);
            }
            assert_eq!(selected(&app).as_deref(), Some("user:Coated"), "ok: {ok}");
        }
    }

    /// Yes to a question about a document's profile does nothing once another document is active.
    #[test]
    fn a_profile_step_runs_only_on_the_document_it_was_asked_for() {
        use designcraft_engine::cmd::preflight::embedded;
        let mut app = kit::app(1, false);
        app.run("preset.save", json!({"kind": "preflight", "name": "Proof", "settings": {}})).unwrap();
        app.run("file.new", json!({})).unwrap();
        for index in [1, 0] {
            app.run("file.activate", json!({"index": index})).unwrap();
            app.run("preflight.embed", json!({"name": "Proof"})).unwrap();
        }
        app.run("app.managePresets", json!({"kind": "preflight"})).unwrap();
        super::ask_profile_step(&mut app, json!({"remove": "Proof"}));
        let step = app.ui.dialog.as_ref().unwrap().fields[super::PENDING_PROFILE].clone();
        let kept = |app: &crate::DesignApp| app.session.documents().iter().map(|st| embedded(&st.doc).is_some()).collect::<Vec<_>>();
        for (active, left) in [(1, [true, true]), (0, [false, true])] {
            app.run("file.activate", json!({"index": active})).unwrap();
            super::confirmed_profile_step(&mut app, &step);
            assert_eq!(kept(&app), left, "document {active} is active");
        }
    }

    /// Backspace asks as Delete does, also after a cancelled question.
    #[test]
    fn backspace_opens_the_delete_confirmation_after_a_cancelled_one() {
        let mut h = manager("A");
        row(&h, "A").focus();
        kit::steps(&mut h, 2);
        kit::key(&mut h, Key::Delete, Modifiers::NONE);
        kit::steps(&mut h, 3);
        kit::key(&mut h, Key::Escape, Modifiers::NONE);
        kit::steps(&mut h, 3);
        assert!(row(&h, "A").is_focused(), "the row has the focus again");
        kit::key(&mut h, Key::Backspace, Modifiers::NONE);
        kit::steps(&mut h, 3);
        assert!(kit::shows(&h, "Delete Presets"), "Backspace opens the confirmation");
    }
}
