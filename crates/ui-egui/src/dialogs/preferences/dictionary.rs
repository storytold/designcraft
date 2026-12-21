//! Preferences › Dictionary, and the two dialogs about word lists.
//!
//! The page lists the user dictionaries of one language, with buttons that act at once through the `dictionary.*`
//! commands (OK and Cancel don't apply to them), Compose Using and Merge User Dictionary into Document (applied on
//! OK), the installed dictionaries with Install… and Remove, and the document's own words. The draft holds what the
//! store reported (`dict.list`, `dict.installed`); every action reads it again.
//!
//! The dialogs: the word-list choice after a document opens whose exceptions differ from the user dictionaries', and
//! the notice about user dictionaries that can't be found.

use std::sync::atomic::{AtomicBool, Ordering};

use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, EditEvent, ItemSource, ReorderKeys, Selection};
use craft_theme::variant::Tone;
use craft_ui_widgets::buttons::Button;
use craft_ui_widgets::contract::{
    Bind, CollectionEvent, ColumnSpec, Entry, Props as _, ReorderMove, ReorderRule, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
    Sizing,
};
use craft_ui_widgets::display::{Shade, Text};
use craft_ui_widgets::form::Field;
use craft_ui_widgets::layout_components::Row;
use craft_ui_widgets::list::{List, ListRow};
use craft_ui_widgets::notices::{Notice, NoticeAction, NoticeLayout};
use craft_ui_widgets::pickers::Select;
use craft_ui_widgets::primitives::IconSpec;
use craft_ui_widgets::table::Table;
use egui::Ui;
use serde_json::{Value, json};

use super::super::framework::Form;
use super::super::{Bound, Dialog};
use super::{check, compose_using, edited, group, multiline};
use crate::DesignApp;

/// The draft's language key of the listed dictionaries (`*` for All Languages).
const LANGUAGE: &str = "dict.language";
/// The draft's `dictionary.list` result for [`LANGUAGE`].
const LIST: &str = "dict.list";
/// The draft's path of the selected user dictionary.
const SELECTED: &str = "dict.selected";
/// The draft's `dictionary.installed` result.
const INSTALLED: &str = "dict.installed";
/// The draft's language of the selected installed-dictionary row.
const INSTALLED_SELECTED: &str = "dict.installedSelected";
/// The draft's files chosen to install, waiting for the confirmation.
const PENDING_INSTALL: &str = "dict.install";
/// The draft's name of an installed file the pending install would replace, once the install was refused for it.
const REPLACING: &str = "dict.replace";
/// The draft's warnings of the last install.
const WARNINGS: &str = "dict.warnings";

/// The note under the list: its buttons don't wait for OK.
const SAVED_AT_ONCE: &str = "Changes to the list are saved at once.";
/// Why Remove is off on a language's implicit default dictionary.
const KEEPS_ONE: &str = "Each language keeps at least one user dictionary.";
/// What replaces the user-dictionary and install groups with no settings folder (the web build).
const NEEDS_DESKTOP: &str = "User dictionaries and installed dictionaries need the desktop app.";
/// The install confirmation.
const INSTALL_WARNING: &str = "Installing a dictionary changes line breaks and spelling marks in open and existing documents.";
/// The word-list question after a document opens.
pub(crate) const WORD_LIST_QUESTION: &str =
    "This document and your user dictionary hyphenate {} words differently. Which word list should compose this document?";

fn tr(lang: &str, s: &str) -> String {
    crate::i18n::tr(lang, s).to_owned()
}

/// Puts `text` in the page's status line and has the dialog announce it.
fn say(d: &mut Dialog, text: String) {
    d.fields.insert("status".into(), json!(text));
    d.announce_status = true;
}

// ---------------------------------------------------------------------------------------------------------------------
// What the store reports

/// The state of a user dictionary entry (`dictionary.list`'s `state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ok,
    Missing,
    Unreadable,
    ReadOnly,
    Locked,
}

impl State {
    fn of(state: &str) -> Self {
        match state {
            "missing" => State::Missing,
            "unreadable" => State::Unreadable,
            "readOnly" => State::ReadOnly,
            "locked" => State::Locked,
            _ => State::Ok,
        }
    }

    /// The mark, the word shown beside it and the word a screen reader reads after the name. `None` for `ok`.
    fn marks(self) -> Option<(IconSpec<'static>, &'static str, &'static str)> {
        match self {
            State::Ok => None,
            State::Missing => Some((IconSpec::glyph(&MarkGlyph("?")), "Missing", "missing")),
            State::Unreadable => Some((IconSpec::glyph(&MarkGlyph("!")), "Can't be read", "can't be read")),
            State::ReadOnly => Some((IconSpec::svg(crate::icons::id("lock")), "Read-only", "read-only")),
            State::Locked => Some((IconSpec::svg(crate::icons::id("lock")), "Locked", "locked")),
        }
    }
}

/// One entry of the listed language's user dictionaries.
#[derive(Clone, Debug)]
struct Listed {
    language: String,
    path: String,
    name: String,
    is_default: bool,
    state: State,
    error: Option<String>,
    locked_since: Option<String>,
}

impl Listed {
    fn read(v: &Value, fallback_language: &str) -> Option<Self> {
        let path = v.get("path")?.as_str()?.to_owned();
        let name = v.get("name").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| file_stem(&path));
        Some(Listed {
            language: v.get("language").and_then(Value::as_str).unwrap_or(fallback_language).to_owned(),
            name,
            is_default: v.get("isDefault").and_then(Value::as_bool).unwrap_or(false),
            state: State::of(v.get("state").and_then(Value::as_str).unwrap_or("ok")),
            error: v.get("error").and_then(Value::as_str).map(str::to_owned),
            locked_since: v.get("lockedSince").and_then(Value::as_str).map(str::to_owned),
            path,
        })
    }
}

/// The file name of `path` without its extension.
fn file_stem(path: &str) -> String {
    std::path::Path::new(path).file_stem().map_or_else(|| path.to_owned(), |s| s.to_string_lossy().into_owned())
}

/// The file name of `path`.
fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_owned(), |s| s.to_string_lossy().into_owned())
}

/// Whether the store is there: a settings folder exists (not the web build, not `DESIGNCRAFT_NO_PREFS`).
pub(super) fn available(d: &Dialog) -> bool {
    d.fields.get(LIST).and_then(|l| l.get("available")).and_then(Value::as_bool).unwrap_or(false)
}

/// The listed entries, in list order.
fn entries(d: &Dialog) -> Vec<Listed> {
    let language = d.s(LANGUAGE);
    d.fields
        .get(LIST)
        .and_then(|l| l.get("dictionaries"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| Listed::read(v, &language))
        .collect()
}

/// What the store says about `language`'s user dictionaries; `available: false` when there is no store.
fn list_of(app: &mut DesignApp, language: &str) -> Value {
    app.session
        .execute("dictionary.list", &json!({ "language": language }))
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({"available": false, "dictionaries": []}))
}

/// Reads the store again into the draft: the listed language's dictionaries and the installed ones.
fn refresh(app: &mut DesignApp, d: &mut Dialog) {
    let language = d.s(LANGUAGE);
    let list = list_of(app, &language);
    d.fields.insert(LIST.into(), list);
    let installed = app.session.execute("dictionary.installed", &json!({})).unwrap_or(Value::Null);
    d.fields.insert(INSTALLED.into(), installed);
    // A selection the list no longer has goes.
    let selected = d.s(SELECTED);
    if !selected.is_empty() && !entries(d).iter().any(|e| e.path == selected) {
        d.fields.remove(SELECTED);
    }
}

/// The language key Preferences › Dictionary opens on: the language at the selection, else the document's default
/// language, else All Languages.
fn opening_language(app: &mut DesignApp) -> String {
    let at_selection = app
        .session
        .active()
        .is_some()
        .then(|| app.session.execute("type.selectionAttrs", &json!({})).ok())
        .flatten()
        .and_then(|a| a.get("chars").and_then(|c| c.get("language")).and_then(Value::as_str).map(str::to_owned));
    let name = at_selection.or_else(|| app.session.active().map(|st| st.doc.styles.resolve_para(&designcraft_doc::ParaFormat::default()).1.language));
    name.as_deref().and_then(designcraft_doc::language_tag).map_or_else(|| "*".to_owned(), str::to_lowercase)
}

/// The Dictionary page's part of the Preferences draft.
pub(crate) fn dictionary_fields(app: &mut DesignApp, f: &mut Value) {
    let language = opening_language(app);
    let list = list_of(app, &language);
    if list.get("available").and_then(Value::as_bool).unwrap_or(false) {
        let merge = list.get("mergeIntoDocument").and_then(Value::as_bool).unwrap_or(false);
        f["mergeIntoDocument"] = json!(merge);
        f["mergeIntoDocument.initial"] = json!(merge);
    }
    f[LANGUAGE] = json!(language);
    f[LIST] = list;
    f[INSTALLED] = app.session.execute("dictionary.installed", &json!({})).unwrap_or(Value::Null);
}

/// The Language choices: All Languages, then the Character panel's languages, one per language key, with `held`
/// added when the list doesn't have it.
fn language_choices(lang: &str, held: &str) -> Vec<(String, String)> {
    let mut out = vec![("*".to_owned(), tr(lang, "All Languages"))];
    for name in crate::panels::properties::LANGUAGES {
        let Some(tag) = designcraft_doc::language_tag(name) else { continue };
        let key = tag.to_lowercase();
        if !out.iter().any(|(k, _)| *k == key) {
            out.push((key, tr(lang, name)));
        }
    }
    if !out.iter().any(|(k, _)| k == held) {
        out.push((held.to_owned(), held.to_owned()));
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// The page

/// Preferences › Dictionary, top to bottom: Language, User Dictionaries, Hyphenation Exceptions, Installed
/// Dictionaries, Words in This Document. With no store the user-dictionary and install groups give way to one line.
pub(super) fn page(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    if available(d) {
        language(app, ui, d, lang);
        group(ui, &tr(lang, "User Dictionaries"), |ui| user_dictionaries(app, ui, d, lang));
    } else {
        Text::new(tr(lang, NEEDS_DESKTOP)).shade(Shade::Muted).show(ui);
    }
    group(ui, &tr(lang, "Hyphenation Exceptions"), |ui| {
        compose_using(ui, d, lang);
        if d.fields.contains_key("mergeIntoDocument") {
            check(ui, d, "mergeIntoDocument", &tr(lang, "Merge User Dictionary into Document"));
        }
    });
    if available(d) {
        group(ui, &tr(lang, "Installed Dictionaries"), |ui| installed(app, ui, d, lang));
    }
    if d.fields.contains_key("userWords") {
        group(ui, &tr(lang, "Words in This Document"), |ui| {
            Text::new(tr(lang, "Words, one per line:")).show(ui);
            multiline(ui, d, "userWords", &tr(lang, "Words, one per line:"), 8);
        });
    }
}

/// The Language select: picking another lists its dictionaries.
fn language(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let held = d.s(LANGUAGE);
    let choices = language_choices(lang, &held);
    let entries: Vec<Entry<String>> = choices.iter().map(|(key, caption)| Entry::new(key.clone(), caption.clone())).collect();
    let label = tr(lang, "Language:");
    Field::new(label.clone()).id_salt("preferences_dictionary_language_field").show(ui, |ui, _| {
        let out = Select::new(label.clone(), Bind::given(held.clone()), &entries).id_salt("preferences_dictionary_language").show(ui);
        if let Some(key) = edited(out.events, held.clone()) {
            d.fields.insert(LANGUAGE.into(), json!(key));
            d.fields.remove(SELECTED);
            refresh(app, d);
        }
    });
}

/// The entries in list order, keyed by path.
struct Rows(Vec<Listed>);

impl DisplayOrder<String> for Rows {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn key(&self, at: usize) -> String {
        self.0.get(at).map(|e| e.path.clone()).unwrap_or_default()
    }
    fn index_of(&self, key: &String) -> Option<usize> {
        self.0.iter().position(|e| e.path == *key)
    }
    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.0.get(at).map(|e| std::borrow::Cow::Borrowed(e.name.as_str()))
    }
}
impl ItemSource<String> for Rows {}

/// A list row: the name (and "(default)"), the path below it, the state as a mark and a word, and a lock's or a read
/// error's text under them. A screen reader reads "<name>, <state>" with the path as the description.
fn row_of(entry: &Listed, lang: &str) -> ListRow<'static> {
    let shown = if entry.is_default { format!("{} {}", entry.name, tr(lang, "(default)")) } else { entry.name.clone() };
    let mut spoken = vec![entry.name.clone()];
    if entry.is_default {
        spoken.push(tr(lang, "default"));
    }
    let mut row = ListRow::new(shown).detail(entry.path.clone()).description(entry.path.clone());
    if let Some((mark, word, read)) = entry.state.marks() {
        row = row.trailing_icon(mark, tr(lang, word)).trailing(tr(lang, word));
        spoken.push(tr(lang, read));
    }
    let note = match entry.state {
        State::Locked => Some(
            tr(lang, "Locked by another DesignCraft session since {}. If none is running, delete {}.lock.")
                .replacen("{}", entry.locked_since.as_deref().unwrap_or("?"), 1)
                .replacen("{}", &entry.path, 1),
        ),
        State::Unreadable | State::Missing | State::ReadOnly => entry.error.clone(),
        State::Ok => None,
    };
    if let Some(note) = note {
        row = row.lines(note).line_limit(3);
    }
    row.accessible_name(spoken.join(", "))
}

/// The value a gesture ended with: a one-step change or a commit.
fn settled<T>(edit: EditEvent<T>) -> Option<T> {
    match edit {
        EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } => Some(after),
        _ => None,
    }
}

/// What a press of one of the list's buttons asks for.
enum ListAction {
    New,
    Add,
    Remove,
    Relink,
    Move(isize),
}

/// The User Dictionaries list, its buttons and the note that they act at once.
fn user_dictionaries(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let rows = Rows(entries(d));
    let held = d.s(SELECTED);
    let mut selection = if rows.0.iter().any(|e| e.path == held) { Selection::single(held) } else { Selection::default() };
    let out = List::<String>::new(tr(lang, "User Dictionaries"))
        .id_salt(("preferences_user_dictionaries", d.s(LANGUAGE)))
        .select(SelectMode::Single)
        .arrows_select(true)
        .header(false)
        .natural_height(true)
        .sizing(Sizing::FillWidth)
        // Alt+Up and Alt+Down move the selected row; a drag moves it too.
        .reorder(ReorderRule::new().keys(ReorderKeys::AltArrows))
        .selection(Bind::bound(&mut selection))
        .show_items(ui, &rows, &mut |key, _| rows.0.iter().find(|e| e.path == *key).map_or_else(|| ListRow::new(key.clone()), |e| row_of(e, lang)));
    let moves: Vec<ReorderMove<String>> = out
        .events
        .into_iter()
        .filter_map(|event| match event {
            CollectionEvent::Reorder(edit) => settled(edit),
            _ => None,
        })
        .collect();
    match selection.items.first() {
        Some(path) => d.fields.insert(SELECTED.into(), json!(path)),
        None => d.fields.remove(SELECTED),
    };
    for mv in moves {
        if let Some(entry) = rows.0.iter().find(|e| e.path == mv.key) {
            move_entry(app, d, lang, entry, mv.to);
        }
    }

    let selected = rows.0.iter().find(|e| e.path == d.s(SELECTED)).cloned();
    let at = selected.as_ref().and_then(|s| rows.0.iter().position(|e| e.path == s.path));
    let mut action = None;
    Row::new().id_salt("preferences_dictionary_buttons").show(ui, |ui, _| {
        if Button::new(tr(lang, "New…")).id_salt("preferences_dictionary_new").show(ui).clicked() {
            action = Some(ListAction::New);
        }
        if Button::new(tr(lang, "Add…")).id_salt("preferences_dictionary_add").show(ui).clicked() {
            action = Some(ListAction::Add);
        }
        let removable = selected.as_ref().is_some_and(|s| !s.is_default);
        let mut remove = Button::new(tr(lang, "Remove")).id_salt("preferences_dictionary_remove").enabled(removable);
        if selected.as_ref().is_some_and(|s| s.is_default) {
            remove = remove.tooltip(tr(lang, KEEPS_ONE));
        }
        if remove.show(ui).clicked() {
            action = Some(ListAction::Remove);
        }
        let relinkable = selected.as_ref().is_some_and(|s| matches!(s.state, State::Missing | State::Unreadable));
        if Button::new(tr(lang, "Relink…")).id_salt("preferences_dictionary_relink").enabled(relinkable).show(ui).clicked() {
            action = Some(ListAction::Relink);
        }
        let up = at.is_some_and(|at| at > 0);
        if Button::new(tr(lang, "Move Up")).id_salt("preferences_dictionary_up").enabled(up).show(ui).clicked() {
            action = Some(ListAction::Move(-1));
        }
        let down = at.is_some_and(|at| at + 1 < rows.0.len());
        if Button::new(tr(lang, "Move Down")).id_salt("preferences_dictionary_down").enabled(down).show(ui).clicked() {
            action = Some(ListAction::Move(1));
        }
    });
    Text::new(tr(lang, SAVED_AT_ONCE)).shade(Shade::Muted).show(ui);

    let language = selected.as_ref().map_or_else(|| d.s(LANGUAGE), |s| s.language.clone());
    match action {
        None => {}
        Some(ListAction::New) => {
            let then = move |app: &mut DesignApp, path: String| {
                let name = file_stem(&path);
                after_pick(app, "dictionary.new", json!({"language": language, "path": path}), Some(path), |lang| {
                    tr(lang, "{} added to the list").replace("{}", &name)
                })
            };
            if let Err(e) = app.ask_save(&format!("{}.txt", tr(lang, "User Dictionary")), Bound::App, then) {
                say(d, e);
            }
        }
        Some(ListAction::Add) => {
            let then = move |app: &mut DesignApp, path: String| {
                let name = file_stem(&path);
                after_pick(app, "dictionary.add", json!({"language": language, "path": path}), Some(path), |lang| {
                    tr(lang, "{} added to the list").replace("{}", &name)
                })
            };
            if let Err(e) = app.ask_open("dictionary", Bound::App, then) {
                say(d, e);
            }
        }
        Some(ListAction::Relink) => {
            let Some(entry) = selected else { return };
            let then = move |app: &mut DesignApp, to: String| {
                let params = json!({"language": entry.language, "path": entry.path, "to": to});
                after_pick(app, "dictionary.relink", params, Some(to), |lang| tr(lang, "{} relinked").replace("{}", &entry.name))
            };
            if let Err(e) = app.ask_open("dictionary", Bound::App, then) {
                say(d, e);
            }
        }
        Some(ListAction::Remove) => {
            let Some(entry) = selected else { return };
            match app.run("dictionary.remove", json!({"language": entry.language, "path": entry.path})) {
                Ok(_) => {
                    // The selection goes to the row that took the removed one's place.
                    let next = at.and_then(|at| rows.0.get(at + 1).or_else(|| at.checked_sub(1).and_then(|i| rows.0.get(i))));
                    match next {
                        Some(next) => d.fields.insert(SELECTED.into(), json!(next.path)),
                        None => d.fields.remove(SELECTED),
                    };
                    refresh(app, d);
                    say(d, tr(lang, "{} removed from the list").replace("{}", &entry.name));
                }
                Err(e) => say(d, e),
            }
        }
        Some(ListAction::Move(by)) => {
            if let (Some(entry), Some(at)) = (selected, at) {
                let to = at.saturating_add_signed(by);
                move_entry(app, d, lang, &entry, to);
            }
        }
    }
}

/// Moves `entry` to position `to` of its language's list and says where it went.
fn move_entry(app: &mut DesignApp, d: &mut Dialog, lang: &str, entry: &Listed, to: usize) {
    match app.run("dictionary.move", json!({"language": entry.language, "path": entry.path, "index": to})) {
        Ok(_) => {
            refresh(app, d);
            d.fields.insert(SELECTED.into(), json!(entry.path));
            // The store clamps the index: the position is where the entry is now.
            let position = entries(d).iter().position(|e| e.path == entry.path).unwrap_or(to) + 1;
            say(d, tr(lang, "{} moved to position {}").replacen("{}", &entry.name, 1).replacen("{}", &position.to_string(), 1));
        }
        Err(e) => say(d, e),
    }
}

/// Runs `command` once a file dialog answered, then reads the store again into the open Preferences and says what
/// happened there (`said`), selecting `select`. A refusal shows on the page.
fn after_pick(app: &mut DesignApp, command: &str, params: Value, select: Option<String>, said: impl FnOnce(&str) -> String) -> Result<Value, String> {
    let ran = app.run(command, params);
    let Some(mut d) = app.ui.dialog.take_if(|d| d.id == "preferences") else { return ran.map(|_| Value::Null) };
    let lang = app.ui.language.clone();
    match ran {
        Ok(_) => {
            if let Some(path) = select {
                d.fields.insert(SELECTED.into(), json!(path));
            }
            refresh(app, &mut d);
            say(&mut d, said(&lang));
        }
        Err(e) => say(&mut d, e),
    }
    app.ui.dialog = Some(d);
    Ok(Value::Null)
}

// ---------------------------------------------------------------------------------------------------------------------
// Installed dictionaries

/// One language's installed dictionaries (`dictionary.installed`).
#[derive(Clone, Debug, Default)]
struct Installed {
    language: String,
    spelling_file: Option<String>,
    spelling_source: Option<String>,
    spelling_error: Option<String>,
    hyphenation_file: Option<String>,
    hyphenation_source: Option<String>,
    hyphenation_error: Option<String>,
}

impl Installed {
    fn read(language: &str, v: &Value) -> Self {
        let part = |k: &str, f: &str| v.get(k).and_then(|p| p.get(f)).and_then(Value::as_str).map(str::to_owned);
        Installed {
            language: language.to_owned(),
            spelling_file: part("spelling", "file"),
            spelling_source: part("spelling", "source"),
            spelling_error: part("spelling", "error"),
            hyphenation_file: part("hyphenation", "file"),
            hyphenation_source: part("hyphenation", "source"),
            hyphenation_error: part("hyphenation", "error"),
        }
    }

    /// The files of this row that the dictionaries folder holds: the ones Remove takes out.
    fn folder_files(&self) -> Vec<String> {
        [(&self.spelling_file, &self.spelling_source), (&self.hyphenation_file, &self.hyphenation_source)]
            .into_iter()
            .filter(|(_, source)| source.as_deref() == Some("folder"))
            .filter_map(|(file, _)| file.clone())
            .collect()
    }
}

/// The rows of `dictionary.installed`, which lists languages as an array of rows with a `language`, as an object keyed
/// by language, or under `languages`.
fn installed_rows(d: &Dialog) -> Vec<Installed> {
    let Some(v) = d.fields.get(INSTALLED) else { return Vec::new() };
    let v = v.get("languages").unwrap_or(v);
    match v {
        Value::Array(rows) => rows.iter().filter_map(|r| Some(Installed::read(r.get("language").or_else(|| r.get("tag"))?.as_str()?, r))).collect(),
        Value::Object(map) => map.iter().filter(|(_, r)| r.is_object()).map(|(language, r)| Installed::read(language, r)).collect(),
        _ => Vec::new(),
    }
}

/// The caption of a language key: its name in the Character panel's list, else the key.
fn language_caption(lang: &str, key: &str) -> String {
    let key = key.to_lowercase();
    crate::panels::properties::LANGUAGES
        .iter()
        .find(|name| designcraft_doc::language_tag(name).is_some_and(|tag| tag.to_lowercase() == key))
        .map_or(key.clone(), |name| tr(lang, name))
}

struct Languages(Vec<Installed>);

impl DisplayOrder<String> for Languages {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn key(&self, at: usize) -> String {
        self.0.get(at).map(|r| r.language.clone()).unwrap_or_default()
    }
    fn index_of(&self, key: &String) -> Option<usize> {
        self.0.iter().position(|r| r.language == *key)
    }
    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        self.0.get(at).map(|r| std::borrow::Cow::Borrowed(r.language.as_str()))
    }
}
impl ItemSource<String> for Languages {}

const LANGUAGE_COLUMN: ColumnKey = ColumnKey::new("language");
const SPELLING_COLUMN: ColumnKey = ColumnKey::new("spelling");
const HYPHENATION_COLUMN: ColumnKey = ColumnKey::new("hyphenation");
const STATE_COLUMN: ColumnKey = ColumnKey::new("state");

/// The Installed Dictionaries table, Install… and Remove, the install confirmation and the last install's warnings.
fn installed(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let rows = Languages(installed_rows(d));
    let columns = vec![
        ColumnSpec::new(LANGUAGE_COLUMN, tr(lang, "Language"), ColumnWidth::Content),
        ColumnSpec::new(SPELLING_COLUMN, tr(lang, "Spelling"), ColumnWidth::Content),
        ColumnSpec::new(HYPHENATION_COLUMN, tr(lang, "Hyphenation"), ColumnWidth::Content),
        ColumnSpec::new(STATE_COLUMN, tr(lang, "State"), ColumnWidth::fill(1.0)),
    ];
    let held = d.s(INSTALLED_SELECTED);
    let mut selection = if rows.0.iter().any(|r| r.language == held) { Selection::single(held) } else { Selection::default() };
    let _ = Table::<String>::new(tr(lang, "Installed Dictionaries"), columns)
        .id_salt("preferences_installed_dictionaries")
        .select(SelectMode::Single)
        .arrows_select(true)
        .natural_height(true)
        .sizing(Sizing::FillWidth)
        .selection(Bind::bound(&mut selection))
        .show_items(ui, &rows, &mut |key, icx| {
            let Some(r) = rows.0.iter().find(|r| r.language == *key) else { return ListRow::new(key.clone()) };
            let spelling = r.spelling_file.as_deref().map_or_else(|| tr(lang, "Not installed"), file_name);
            let hyphenation = match (&r.hyphenation_file, r.hyphenation_source.as_deref()) {
                (Some(file), _) => file_name(file),
                (None, Some("bundled")) => tr(lang, "Bundled"),
                (None, _) => tr(lang, "None"),
            };
            let state = [&r.spelling_error, &r.hyphenation_error].into_iter().flatten().cloned().collect::<Vec<_>>().join("; ");
            ListRow::new(language_caption(lang, &r.language))
                .cells(icx.cells())
                .cell(SPELLING_COLUMN, spelling)
                .cell(HYPHENATION_COLUMN, hyphenation)
                .cell(STATE_COLUMN, state)
        });
    match selection.items.first() {
        Some(language) => d.fields.insert(INSTALLED_SELECTED.into(), json!(language)),
        None => d.fields.remove(INSTALLED_SELECTED),
    };
    let removable: Vec<String> = rows.0.iter().find(|r| r.language == d.s(INSTALLED_SELECTED)).map(Installed::folder_files).unwrap_or_default();
    let (mut install, mut remove) = (false, false);
    Row::new().id_salt("preferences_installed_buttons").show(ui, |ui, _| {
        install = Button::new(tr(lang, "Install…")).id_salt("preferences_dictionary_install").show(ui).clicked();
        remove = Button::new(tr(lang, "Remove")).id_salt("preferences_dictionary_uninstall").enabled(!removable.is_empty()).show(ui).clicked();
    });
    if install {
        let picked = |app: &mut DesignApp, paths: Vec<String>| {
            if let Some(d) = app.ui.dialog.as_mut().filter(|d| d.id == "preferences") {
                d.fields.insert(PENDING_INSTALL.into(), json!(paths));
                d.fields.remove(REPLACING);
                d.fields.remove(WARNINGS);
            }
            Ok(Value::Null)
        };
        if let Err(e) = app.ask_open_many("dictionaryInstall", Bound::App, None, picked) {
            say(d, e);
        }
    }
    if remove {
        uninstall(app, d, lang, &removable);
    }
    confirm_install(app, ui, d, lang);
    let warnings: Vec<String> =
        d.fields.get(WARNINGS).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    if !warnings.is_empty() {
        let out = Notice::new(Tone::Warn, warnings.join("\n")).layout(NoticeLayout::Inline).action(NoticeAction::new(tr(lang, "Dismiss"))).show(ui);
        if out.action.is_some() {
            d.fields.remove(WARNINGS);
        }
    }
}

/// The confirmation of a pending install, then the question about replacing an installed file.
fn confirm_install(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog, lang: &str) {
    let paths: Vec<String> =
        d.fields.get(PENDING_INSTALL).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    if paths.is_empty() {
        return;
    }
    let replacing = d.s(REPLACING);
    let (text, act) = if replacing.is_empty() {
        (tr(lang, INSTALL_WARNING), tr(lang, "Install"))
    } else {
        (tr(lang, "Replace the installed {}?").replace("{}", &replacing), tr(lang, "Replace"))
    };
    let out = Notice::new(Tone::Warn, text)
        .layout(NoticeLayout::Inline)
        .action(NoticeAction::new(act))
        .action(NoticeAction::new(tr(lang, "Cancel")))
        .show(ui);
    match out.action {
        Some(0) => install(app, d, lang, &paths, !replacing.is_empty()),
        Some(_) => {
            d.fields.remove(PENDING_INSTALL);
            d.fields.remove(REPLACING);
        }
        None => {}
    }
}

/// The file name in an "<name> is already installed" refusal.
fn already_installed(error: &str) -> Option<String> {
    let before = error.strip_suffix('.').unwrap_or(error).strip_suffix(" is already installed")?;
    let name = before.rsplit(": ").next().unwrap_or(before).trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn install(app: &mut DesignApp, d: &mut Dialog, lang: &str, paths: &[String], replace: bool) {
    match app.run("dictionary.install", json!({"paths": paths, "replace": replace})) {
        Ok(result) => {
            d.fields.remove(PENDING_INSTALL);
            d.fields.remove(REPLACING);
            let count = result.get("installed").and_then(Value::as_array).map_or(0, Vec::len);
            let warnings: Vec<Value> = result.get("warnings").and_then(Value::as_array).cloned().unwrap_or_default();
            d.fields.insert(WARNINGS.into(), Value::Array(warnings));
            refresh(app, d);
            let said = if count == 1 { tr(lang, "1 file installed") } else { tr(lang, "{} files installed").replace("{}", &count.to_string()) };
            say(d, said);
        }
        Err(e) => match already_installed(&e).filter(|_| !replace) {
            Some(name) => {
                d.fields.insert(REPLACING.into(), json!(name));
            }
            None => {
                d.fields.remove(PENDING_INSTALL);
                d.fields.remove(REPLACING);
                say(d, e);
            }
        },
    }
}

/// Remove on an installed-dictionary row: each of its files the dictionaries folder holds.
fn uninstall(app: &mut DesignApp, d: &mut Dialog, lang: &str, files: &[String]) {
    let mut removed = 0usize;
    let mut refused = None;
    for file in files {
        match app.run("dictionary.uninstall", json!({ "file": file })) {
            Ok(_) => removed += 1,
            Err(e) => refused = Some(e),
        }
    }
    refresh(app, d);
    match refused {
        Some(e) => say(d, e),
        None if removed == 1 => say(d, tr(lang, "1 file removed")),
        None => say(d, tr(lang, "{} files removed").replace("{}", &removed.to_string())),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The word-list choice and the missing-dictionary notice

/// The word-list choice after a document opens: Keep Both (Document First) is the accept button, so Enter and
/// Escape both keep the document's choice; the two others set Compose Using. `doc` names the document.
pub(crate) const WORD_LIST_CHOICE: Form = Form::new(word_list_choice)
    .width(440.0)
    .extra(&[("Document Word List", "useDocument"), ("User Dictionary Word List", "useDictionary")])
    .fixed_size();

fn word_list_choice(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let count = d.fields.get("conflicts").and_then(Value::as_u64).unwrap_or(0);
    Text::new(tr(&app.ui.language, WORD_LIST_QUESTION).replace("{}", &count.to_string())).show(ui);
    None
}

/// The notice about user dictionaries that can't be found, with Open Dictionary Preferences as its accept button.
pub(crate) const MISSING_DICTIONARIES: Form = Form::new(missing_dictionaries).width(440.0).fixed_size();

fn missing_dictionaries(app: &mut DesignApp, ui: &mut Ui, d: &mut Dialog) -> Option<bool> {
    let lang = app.ui.language.clone();
    let count = d.fields.get("count").and_then(Value::as_u64).unwrap_or(0);
    let text = if count == 1 {
        tr(&lang, "1 user dictionary can't be found. Its words aren't used.")
    } else {
        tr(&lang, "{} user dictionaries can't be found. Their words aren't used.").replace("{}", &count.to_string())
    };
    Notice::new(Tone::Warn, text).layout(NoticeLayout::Inline).show(ui);
    None
}

/// A state mark drawn as one character ("?" missing, "!" can't be read), always beside its word.
#[derive(craft_ui::contract::MemoProps)]
struct MarkGlyph(&'static str);

impl craft_ui_widgets::primitives::Glyph for MarkGlyph {
    fn paint(&self, painter: &egui::Painter, _tokens: &craft_ui_widgets::style::UiTokens, rect: egui::Rect, color: egui::Color32, _mirrored: bool) {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, self.0, egui::FontId::proportional(rect.height().max(10.0)), color);
    }
}

/// Whether this session showed the missing-dictionary notice: it shows once per session.
static MISSING_NOTICE_SHOWN: AtomicBool = AtomicBool::new(false);

/// Shows the missing-dictionary notice when user dictionaries can't be found, once per session. `dictionary.list`
/// checks every registered file again (a file deleted while the app runs counts from then on). Waits while another
/// dialog is open, so a later check shows it.
pub(crate) fn notice_missing_dictionaries(app: &mut DesignApp) {
    if MISSING_NOTICE_SHOWN.load(Ordering::Relaxed) || app.ui.dialog.is_some() {
        return;
    }
    let list = app.session.execute("dictionary.list", &json!({})).unwrap_or(Value::Null);
    let missing = list
        .get("dictionaries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|e| e.get("state").and_then(Value::as_str) == Some("missing"))
        .count();
    if missing == 0 {
        return;
    }
    MISSING_NOTICE_SHOWN.store(true, Ordering::Relaxed);
    app.ui.dialog = Some(Dialog::new("missingDictionaries", json!({ "count": missing })));
}

/// Whether a window of this app had the focus at the last frame.
static WINDOW_FOCUSED: AtomicBool = AtomicBool::new(false);

/// A window coming to the front (and the first focus at start) checks the user dictionaries again: the
/// missing-dictionary notice when it hasn't shown yet, else `dictionary.list` alone, which picks up files another
/// session saved or deleted.
pub(crate) fn note_window_focus(app: &mut DesignApp, focused: bool) {
    let was = WINDOW_FOCUSED.swap(focused, Ordering::Relaxed);
    if !focused || was {
        return;
    }
    if MISSING_NOTICE_SHOWN.load(Ordering::Relaxed) {
        let _ = app.session.execute("dictionary.list", &json!({}));
    } else {
        notice_missing_dictionaries(app);
    }
}

/// After a document opens in the window: asks which word list composes it when its exceptions and the user
/// dictionaries' hyphenate words differently (`file.open`'s `wordListConflicts`). Another dialog that opened with the
/// document (import warnings) keeps the window, and the status line says where to choose.
pub(crate) fn offer_word_list_choice(app: &mut DesignApp, opened: &Value) {
    let conflicts = opened.get("wordListConflicts").and_then(Value::as_u64).unwrap_or(0);
    if conflicts == 0 {
        return;
    }
    let Some(doc) = app.session.active().map(|st| st.uid) else { return };
    if app.ui.dialog.is_some() {
        let lang = app.ui.language.clone();
        app.status(
            tr(&lang, "This document and your user dictionary hyphenate {} words differently: choose the word list in Preferences › Dictionary.")
                .replace("{}", &conflicts.to_string()),
        );
        return;
    }
    app.ui.dialog = Some(Dialog::new("wordListChoice", json!({ "conflicts": conflicts, "doc": doc })));
}

/// OK on the word-list choice: the button picked sets Compose Using of the document it was asked about, as one undo
/// step; Keep Both (Document First) changes nothing.
pub(crate) fn confirm_word_list_choice(app: &mut DesignApp, d: &Dialog) -> Result<Value, String> {
    let using = if d.b("useDocument") {
        "document"
    } else if d.b("useDictionary") {
        "userDictionary"
    } else {
        return Ok(Value::Null);
    };
    if app.session.active().map(|st| st.uid) != d.fields.get("doc").and_then(Value::as_u64) {
        return Err(tr(&app.ui.language, "The document the word list was chosen for isn't active."));
    }
    app.run("document.preferences", json!({ "composeUsing": using }))
}
