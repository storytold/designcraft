//! Named presets: one store for every kind of preset (document presets, export jobs, and the
//! kinds later features register), built on craft-settings' `PresetFolder`.
//!
//! A kind is a settings type that implements [`PresetKind`]. Its presets come from three lists:
//! the built-ins ([`PresetKind::builtins`]), the user presets (a `PresetFolder` of the kind's id in
//! the place [`Session::set_preset_place`] set), and, for kinds that travel, the active document's
//! entries (`Document::presets`). Commands reach a kind by id through the object-safe [`KindOps`]
//! ([`kinds`], [`kind`]); Rust callers use the typed functions ([`get`], [`save`], [`names`],
//! [`saved`], [`default`], [`matches`]).

mod color_settings;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;
mod transfer;

use std::any::Any;
use std::collections::{BTreeMap, HashMap};
use std::marker::PhantomData;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use craft_host::{MemorySections, SectionStore};
#[cfg(not(target_arch = "wasm32"))]
use craft_settings::presets::PRESETS_DIR;
use craft_settings::presets::{MAX_FILE_BYTES, MAX_NAME_CHARS, PresetFolder, PresetFolderError};
use designcraft_color::cms::ColorSettings;
use designcraft_doc::Document;
use designcraft_doc::build::NewDocument;
use designcraft_doc::presets::{PresetEntry, same_name};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cmd::bad;
use crate::cmd::export_batch::ExportJob;
use crate::preflight_profile::PreflightProfile;
use crate::trapping::TrapSettings;
use crate::{Result, Session};

pub(crate) use transfer::replaceable;
pub use transfer::{EntryError, Imported, Incoming, OnConflict, Renamed};

/// Where user presets are kept.
pub enum Place {
    /// One file per preset in `<config>/presets/<kind>/`, under this config folder; `None` keeps
    /// nothing (every save fails). Desktop.
    #[cfg(not(target_arch = "wasm32"))]
    Folder(Option<PathBuf>),
    /// One entry per preset in the `presets` section of a settings store: the browser's store, or
    /// a `MemorySections` that keeps them for the run (CLI, tests, the default).
    Sections(Arc<dyn SectionStore>),
}

impl Default for Place {
    fn default() -> Self {
        Place::Sections(Arc::new(MemorySections::default()))
    }
}

/// A settings type kept as named presets.
///
/// The type MUST serialise as a map without fields named `format` or `version` (the preset file
/// envelope uses them), and SHOULD be `#[serde(default)]` so files written before a field was
/// added still read.
pub trait PresetKind: Clone + PartialEq + Default + Serialize + DeserializeOwned + Send + Sync + 'static {
    /// The kind id: the preset folder's name and the files' `format`. Ids kept for kinds that
    /// later packages register: `pdfExport`, `print`, `colorSettings`, `pageSize`, `motion` and
    /// `textImport.spreadsheet`.
    const ID: &'static str;
    /// English, plural: "Document Presets".
    const LABEL: &'static str;
    /// The most user presets of this kind.
    const MAX_USER: usize = 500;
    /// Presets of this kind may be kept in a document.
    const TRAVELS: bool = false;
    /// A document keeps at most one preset of this kind. One that already has more keeps them.
    const ONE_IN_DOCUMENT: bool = false;
    /// A user preset may take a built-in's name and shadow it.
    const BUILTIN_OVERRIDE: bool = false;
    /// The built-in presets, in the order lists show them.
    fn builtins() -> Vec<(String, Self)>;
    /// Normalises the settings in place, or says why they can't be a preset.
    fn check(&mut self) -> std::result::Result<(), String> {
        Ok(())
    }
    /// Called with the preset's name whenever settings are stored under a name, for a kind that
    /// keeps its name inside its settings too.
    fn set_name(&mut self, _name: &str) {}
    /// A preset as the preferences kept it before the store: its name and settings.
    fn from_legacy(_v: &Value) -> Option<(String, Self)> {
        None
    }
    /// A document's entry may take the name of built-in `name` and stands for it in that document,
    /// for a kind that travels. Unlike [`PresetKind::BUILTIN_OVERRIDE`], a user preset may not.
    fn document_override(_name: &str) -> bool {
        false
    }
    /// What to tell whoever stores a preset of this kind, when this version does nothing with it.
    fn no_effect() -> Option<&'static str> {
        None
    }
    /// Why `doc`'s entry `name` can't be deleted, when something in the document uses it.
    fn document_delete_refusal(_doc: &Document, _name: &str) -> Option<String> {
        None
    }
    /// `doc`'s entry `from` is now named `to`: what names it in the document follows.
    fn renamed_in_document(_doc: &mut Document, _from: &str, _to: &str) {}
    /// Called after preset `from` of list `source` was renamed to `to` or, with `None`, removed,
    /// whichever command did it: for what a session keeps by a preset's name.
    fn moved(_s: &mut Session, _source: Source, _from: &str, _to: Option<&str>) {}
    /// The lines a manager shows for the preset: English label, value.
    fn summary(&self) -> Vec<(&'static str, String)>;
}

/// Which list a preset is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    BuiltIn,
    User,
    Document,
}

/// A row of a kind's list.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    pub name: String,
    pub source: Source,
    /// A built-in shadowed by a user preset of the same name, or by the document's entry
    /// ([`PresetKind::document_override`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub overridden: bool,
    pub is_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<Value>,
}

/// A kind's operations at the JSON level, for commands that name the kind by id. Errors are
/// `BadParams` of the command id `cmd`. Edits of document entries go through [`Session::edit`],
/// so the undoable `preset.*` commands record them as undo steps.
pub trait KindOps: Sync {
    fn id(&self) -> &'static str;
    fn label(&self) -> &'static str;
    fn travels(&self) -> bool;
    fn max_user(&self) -> usize;
    /// [`PresetKind::no_effect`].
    fn no_effect(&self) -> Option<&'static str>;
    /// The manager's lines for `settings`; `None` when they are not settings of this kind.
    fn summary(&self, settings: &Value) -> Option<Vec<(&'static str, String)>>;
    /// Built-ins in their order, then the active document's entries (travelling kinds) in stored
    /// order, then user presets sorted ignoring case. User presets are read from the place once
    /// per [`Session::presets_revision`] and shared by every reader.
    fn list(&self, s: &Session, with_settings: bool) -> Vec<Listed>;
    /// One preset with its settings. Without `source`: the document's entry, then the user preset,
    /// then the built-in.
    fn get(&self, s: &Session, cmd: &str, name: &str, source: Option<Source>) -> Result<Listed>;
    /// `settings` decoded as the kind and checked, as stored: for an import or an embed.
    fn normalise(&self, cmd: &str, settings: &Value) -> Result<Value>;
    /// Saves a user preset; `replace: false` refuses a name a user preset has. Returns the name.
    fn save(&self, s: &mut Session, cmd: &str, name: &str, settings: &Value, replace: bool) -> Result<String>;
    /// Saves an entry of the active document (kinds that travel); `replace: false` refuses a name an
    /// entry has. An entry that holds the same settings already stays as it is, without an edit.
    /// Returns the name.
    fn save_in_document(&self, s: &mut Session, cmd: &str, name: &str, settings: &Value, replace: bool) -> Result<String>;
    /// The name a copy of preset `name` takes unless the user names it: the first free one of
    /// `<name> copy`, `<name> copy 2`, … within the name limit.
    fn copy_name(&self, s: &Session, name: &str) -> Option<String>;
    /// Copies a preset to a user preset named `new_name`, or [`KindOps::copy_name`]. Returns the
    /// new name.
    fn duplicate(&self, s: &mut Session, cmd: &str, name: &str, source: Option<Source>, new_name: Option<&str>) -> Result<String>;
    /// Renames a user preset or a document entry; a default and old names naming it follow. Returns the name, and a
    /// warning naming what could not follow: the rename itself is done then.
    fn rename(&self, s: &mut Session, cmd: &str, name: &str, new_name: &str, source: Source) -> Result<(String, Option<String>)>;
    /// Deletes user presets or document entries: nothing when any name is missing or built-in.
    /// Returns the names deleted, and a warning when a default or old name naming one could not be cleared: the
    /// presets are deleted then. An error after some were deleted names them.
    fn delete(&self, s: &mut Session, cmd: &str, names: &[String], source: Source) -> Result<(Vec<String>, Option<String>)>;
    /// The kind's default preset, a built-in or a user preset; `None` clears it.
    fn set_default(&self, s: &mut Session, cmd: &str, name: Option<&str>) -> Result<()>;
    /// One preset as a preset file (`{"format": <kind id>, "version", …settings}`) and its name as
    /// stored: a user preset's file as it is, a document entry in the same format. Built-ins are
    /// refused.
    fn export(&self, s: &Session, cmd: &str, name: &str, source: Source) -> Result<(String, Vec<u8>)>;
    /// Imports a preset file or a document's entries into the user presets or the active
    /// document's entries (`into`), resolving names that are taken by `on_conflict`.
    fn import(&self, s: &mut Session, cmd: &str, incoming: Incoming<'_>, on_conflict: OnConflict, into: Source) -> Result<Imported>;
    /// The names of `incoming` that the active document has with other settings: what an import into
    /// it resolves by its conflict rule. Presets the import can't read are left out. Changes nothing.
    fn conflicts(&self, s: &mut Session, cmd: &str, incoming: Incoming<'_>) -> Result<Vec<String>>;
    /// Copies user preset `name` into the active document, replacing an entry of that name, unless
    /// this build can't read that one.
    /// Returns the name.
    fn embed(&self, s: &mut Session, cmd: &str, name: &str, source: Option<Source>) -> Result<String>;
    /// Removes the active document's entry `name`.
    fn unembed(&self, s: &mut Session, cmd: &str, name: &str) -> Result<()>;
}

/// The [`KindOps`] of a [`PresetKind`].
pub struct Kind<T>(PhantomData<fn() -> T>);

impl<T> Kind<T> {
    pub const NEW: Self = Kind(PhantomData);
}

#[cfg(not(any(test, feature = "testing")))]
static KINDS: &[&dyn KindOps] =
    &[&Kind::<NewDocument>::NEW, &Kind::<ExportJob>::NEW, &Kind::<ColorSettings>::NEW, &Kind::<TrapSettings>::NEW, &Kind::<PreflightProfile>::NEW];
#[cfg(any(test, feature = "testing"))]
static KINDS: &[&dyn KindOps] = &[
    &Kind::<NewDocument>::NEW,
    &Kind::<ExportJob>::NEW,
    &Kind::<ColorSettings>::NEW,
    &Kind::<TrapSettings>::NEW,
    &Kind::<PreflightProfile>::NEW,
    &Kind::<testing::Travelling>::NEW,
];

/// Every registered kind.
pub fn kinds() -> &'static [&'static dyn KindOps] {
    KINDS
}

/// The registered kind `id`.
pub fn kind(id: &str) -> Option<&'static dyn KindOps> {
    kinds().iter().copied().find(|k| k.id() == id)
}

/// The message for a kind id that no registered kind has.
pub fn unknown_kind(id: &str) -> String {
    let ids: Vec<&str> = kinds().iter().map(|k| k.id()).collect();
    format!("unknown preset kind `{id}` ({})", ids.join(", "))
}

impl Session {
    /// Keeps user presets in `place` from now on (the shells call it at start, before
    /// [`migrate_legacy`]).
    pub fn set_preset_place(&mut self, place: Place) {
        self.preset_defaults = load_defaults(&place);
        self.preset_place = place;
        self.presets_changed();
    }

    pub(crate) fn presets_changed(&mut self) {
        self.presets_revision = self.presets_revision.wrapping_add(1);
    }
}

// ---------- cache ----------

/// The user presets read from the place, per kind, for one presets revision: `PresetFolder::list`
/// reads every file, and lists are read every frame. The place changes only through
/// [`Session::set_preset_place`], which moves the revision on.
#[derive(Default)]
pub struct Cache(Mutex<CacheState>);

#[derive(Default)]
struct CacheState {
    revision: Option<u64>,
    /// Kind id to `Arc<Vec<Stored<T>>>` of that kind.
    kinds: HashMap<&'static str, Box<dyn Any + Send>>,
}

/// A readable user preset: its name as stored and its settings, checked when `usable` (a preset
/// that fails the kind's check keeps its settings as read and is never applied).
struct Stored<T> {
    name: String,
    value: T,
    usable: bool,
}

/// The readable user presets of `T`, sorted ignoring case, from the cache. The crate gives the
/// names only through `list`, which reads every entry, and a value only through `load`, which
/// finds its entry again; a refill happens once per presets revision.
fn stored<T: PresetKind>(s: &Session) -> Arc<Vec<Stored<T>>> {
    let mut state = s.preset_cache.0.lock().unwrap_or_else(PoisonError::into_inner);
    if state.revision != Some(s.presets_revision) {
        state.kinds.clear();
        state.revision = Some(s.presets_revision);
    }
    if let Some(hit) = state.kinds.get(T::ID).and_then(|b| b.downcast_ref::<Arc<Vec<Stored<T>>>>()) {
        return Arc::clone(hit);
    }
    let folder = folder::<T>(s);
    let list: Vec<Stored<T>> = folder
        .list()
        .into_iter()
        .filter_map(|name| {
            let read = folder.load(&name).ok()?;
            let mut value = read.clone();
            let usable = value.check().is_ok();
            Some(Stored { name, value: if usable { value } else { read }, usable })
        })
        .collect();
    let list = Arc::new(list);
    state.kinds.insert(T::ID, Box::new(Arc::clone(&list)));
    list
}

// ---------- migration marker ----------

/// The file beside the preset folders that says the legacy lists were migrated. Not `.json`, so no
/// preset folder lists it; kept with the presets, not in prefs.json, which an older build rewrites
/// without the keys it doesn't know.
#[cfg(not(target_arch = "wasm32"))]
const MIGRATED_FILE: &str = "legacy-migrated";
/// The settings section that says the same for presets kept in settings.
const MIGRATED_SECTION: &str = "presets_migrated";

fn migrated(place: &Place) -> bool {
    match place {
        #[cfg(not(target_arch = "wasm32"))]
        Place::Folder(dir) => dir.as_ref().is_some_and(|d| d.join(PRESETS_DIR).join(MIGRATED_FILE).is_file()),
        Place::Sections(store) => store.read(MIGRATED_SECTION).is_some(),
    }
}

fn mark_migrated(place: &Place) {
    match place {
        #[cfg(not(target_arch = "wasm32"))]
        Place::Folder(dir) => {
            let Some(dir) = dir else { return };
            let dir = dir.join(PRESETS_DIR);
            if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(MIGRATED_FILE), b"")) {
                log::warn!("presets: could not record that the old preset lists were moved: {e}");
            }
        }
        Place::Sections(store) => {
            // A `toml::Table` from JSON, so the engine needs no toml dependency of its own.
            if let Ok(table) = serde_json::from_value(serde_json::json!({"done": true})) {
                store.write(MIGRATED_SECTION, table);
            }
        }
    }
}

// ---------- default presets ----------

/// Each kind's default preset: kind id to preset name.
pub(crate) type Defaults = BTreeMap<String, String>;

/// Where a map of names beside the presets is kept: a JSON file beside the preset folders, or a settings section for
/// presets kept in settings. Kept with the presets, not in prefs.json, which is written only when the app quits.
struct NameMap {
    #[cfg(not(target_arch = "wasm32"))]
    file: &'static str,
    section: &'static str,
}

/// The default presets: kind id to preset name.
const DEFAULTS: NameMap = NameMap {
    #[cfg(not(target_arch = "wasm32"))]
    file: "defaults.json",
    section: "preset_defaults",
};

/// The names the legacy `file.*` commands gave presets whose old names a file name can't hold: `<kind id>/<old name>`
/// to the stored name. The old name then finds only the preset saved or migrated under it.
const LEGACY_NAMES: NameMap = NameMap {
    #[cfg(not(target_arch = "wasm32"))]
    file: "legacy-names.json",
    section: "preset_legacy_names",
};

/// The legacy entries a migration moved or left to a preset that already had their name, so a start that runs it
/// again leaves them alone: `<kind id>/<stored name>` to the old name. Keyed by the stored name, which tells apart
/// entries the old lists hold under one name; [`migrate_kind`] gives out names the same way on every start. Kept
/// once the migration is done, so a start after a failed marker write also leaves them alone.
const MOVED: NameMap = NameMap {
    #[cfg(not(target_arch = "wasm32"))]
    file: "legacy-moved.json",
    section: "preset_legacy_moved",
};

fn load_defaults(place: &Place) -> Defaults {
    load_map(place, &DEFAULTS).unwrap_or_else(|e| {
        log::warn!("presets: {e}");
        Defaults::new()
    })
}

/// The map as the place holds it: empty when it has none. An error when the file or settings section is there but
/// can't be read as a map of names, so a write never replaces what it couldn't read.
fn load_map(place: &Place, map: &NameMap) -> std::result::Result<Defaults, String> {
    match place {
        #[cfg(not(target_arch = "wasm32"))]
        Place::Folder(None) => Ok(Defaults::new()),
        #[cfg(not(target_arch = "wasm32"))]
        Place::Folder(Some(dir)) => {
            let path = dir.join(PRESETS_DIR).join(map.file);
            match std::fs::read(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Defaults::new()),
                Err(e) => Err(format!("could not read {}: {e}", path.display())),
                // Anything but a map of names (a newer build's file, say) is kept as it is.
                Ok(bytes) => serde_json::from_slice::<Defaults>(&bytes).map_err(|e| format!("could not read {}: {e}", path.display())),
            }
        }
        Place::Sections(store) => match store.read(map.section) {
            None => Ok(Defaults::new()),
            Some(table) => serde_json::to_value(table)
                .and_then(serde_json::from_value::<Defaults>)
                .map_err(|e| format!("could not read the {} settings: {e}", map.section)),
        },
    }
}

fn store_map(place: &Place, map: &NameMap, names: &Defaults) -> std::result::Result<(), String> {
    match place {
        #[cfg(not(target_arch = "wasm32"))]
        Place::Folder(dir) => {
            let Some(dir) = dir else { return Ok(()) };
            let dir = dir.join(PRESETS_DIR);
            let bytes = serde_json::to_vec_pretty(names).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(&dir)
                .and_then(|()| crate::atomic::write_atomic(&dir.join(map.file), &bytes))
                .map_err(|e| format!("could not keep {}: {e}", map.section))
        }
        Place::Sections(store) => {
            // A `toml::Table` from JSON, so the engine needs no toml dependency of its own.
            let table = serde_json::to_value(names).and_then(serde_json::from_value).map_err(|e| e.to_string())?;
            store.write(map.section, table);
            Ok(())
        }
    }
}

/// Whether the place keeps nothing, so the session's own copy of a map is all there is.
fn keeps_nothing(place: &Place) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if let Place::Folder(None) = place {
        return true;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = place;
    false
}

/// Sets kind `id`'s default preset to `name` (`None` clears it) when `when` accepts its current default, and keeps the
/// defaults in the place; when that write fails the default stays as it was. Works on the defaults as the place holds
/// them now, so what another window set stays and decides `when`. Returns whether it changed the default.
fn put_default(s: &mut Session, id: &str, name: Option<String>, when: impl FnOnce(Option<&String>) -> bool) -> std::result::Result<bool, String> {
    let loaded = if keeps_nothing(&s.preset_place) { Ok(s.preset_defaults.clone()) } else { load_map(&s.preset_place, &DEFAULTS) };
    let mut defaults = match loaded {
        Ok(defaults) => defaults,
        // What can't be read is never written over; the session's copy decides whether that is an error.
        Err(e) => return if when(s.preset_defaults.get(id)) { Err(e) } else { Ok(false) },
    };
    if !when(defaults.get(id)) {
        s.preset_defaults = defaults;
        return Ok(false);
    }
    match name {
        Some(name) => defaults.insert(id.to_owned(), name),
        None => defaults.remove(id),
    };
    store_map(&s.preset_place, &DEFAULTS, &defaults)?;
    s.preset_defaults = defaults;
    Ok(true)
}

/// Kind `T`'s entries of `map`, which keys them `<kind id>/<name>`, without the prefix.
fn kind_entries<T: PresetKind>(place: &Place, map: &NameMap) -> std::result::Result<Defaults, String> {
    let prefix = format!("{}/", T::ID);
    Ok(load_map(place, map)?.into_iter().filter_map(|(key, stored)| Some((key.strip_prefix(&prefix)?.to_owned(), stored))).collect())
}

/// The user preset the legacy `file.*` commands saved or migrated under the old name `old`, when it still exists. A
/// built-in's name never reaches a user preset this way: the commands refuse it.
fn legacy_alias<T: PresetKind>(s: &Session, old: &str) -> Option<String> {
    if !T::BUILTIN_OVERRIDE && builtin::<T>(old).is_some() {
        return None;
    }
    let aliases = kind_entries::<T>(&s.preset_place, &LEGACY_NAMES).ok()?;
    let stored = aliases.into_iter().find_map(|(o, stored)| same_name(&o, old.trim()).then_some(stored))?;
    user_exists(&folder::<T>(s), &stored).then_some(stored)
}

/// Changes kind `T`'s entries of `map` (as [`kind_entries`] gives them) with `edit` and keeps them in the place. Works
/// on the map as the place holds it now, so what another window wrote before this edit stays, and never writes over
/// one it can't read.
fn edit_kind_entries<T: PresetKind>(place: &Place, map: &NameMap, edit: impl FnOnce(&mut Defaults)) -> std::result::Result<(), String> {
    let prefix = format!("{}/", T::ID);
    let (ours, mut rest): (Defaults, Defaults) = load_map(place, map)?.into_iter().partition(|(key, _)| key.starts_with(&prefix));
    let mut ours: Defaults = ours.into_iter().map(|(key, stored)| (key[prefix.len()..].to_owned(), stored)).collect();
    let before = ours.clone();
    edit(&mut ours);
    if ours == before {
        return Ok(());
    }
    rest.extend(ours.into_iter().map(|(key, value)| (format!("{prefix}{key}"), value)));
    store_map(place, map, &rest)
}

/// Records that the old name `old` finds the stored name `stored`.
fn record_alias(aliases: &mut Defaults, old: &str, stored: &str) {
    aliases.retain(|o, _| !same_name(o, old.trim()));
    aliases.insert(old.trim().to_owned(), stored.to_owned());
}

// ---------- names and messages ----------

/// `name` trimmed when it can be a preset name.
pub fn checked_name(name: &str) -> std::result::Result<String, String> {
    craft_settings::presets::checked_name(name).map_err(|_| bad_name(name))
}

fn bad_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        "missing `name`".into()
    } else {
        format!(
            "`{name}` can't be a preset name: use at most {MAX_NAME_CHARS} characters, no control characters or < > : \" / \\ | ? *, no dot at the start or end, and not a device name such as CON"
        )
    }
}

/// `name` checked as the name of a user preset: also not a built-in's name (unless the kind lets
/// user presets shadow built-ins) and not in square brackets, which built-ins such as `[Default]`
/// use. A kind that lets user presets shadow built-ins also takes its own built-in's bracketed
/// name, so print's `[Default]` can be edited.
fn user_name<T: PresetKind>(name: &str) -> std::result::Result<String, String> {
    let name = checked_name(name)?;
    let shadows = T::BUILTIN_OVERRIDE && builtin::<T>(&name).is_some();
    if name.starts_with('[') && name.ends_with(']') && !shadows {
        return Err(format!("`{name}`: names in square brackets are kept for built-in presets"));
    }
    if !T::BUILTIN_OVERRIDE && builtin::<T>(&name).is_some() {
        return Err(format!("`{name}` is a built-in preset"));
    }
    Ok(name)
}

/// `name` checked as the name of a document's entry: the rules for user presets ([`user_name`]),
/// and a built-in's name when the document may hold its own settings for it. Such a name comes
/// back as the built-in spells it.
pub(crate) fn document_name<T: PresetKind>(name: &str) -> std::result::Result<String, String> {
    match builtin::<T>(name) {
        Some((name, _)) if T::document_override(&name) => Ok(name),
        _ => user_name::<T>(name),
    }
}

/// "document preset" for "Document Presets": one of the kind in messages.
fn noun<T: PresetKind>() -> String {
    let label = T::LABEL.to_lowercase();
    label.strip_suffix('s').map(str::to_owned).unwrap_or(label)
}

fn not_found<T: PresetKind>(name: &str) -> String {
    format!("no {} `{}`", noun::<T>(), name.trim())
}

fn not_in_document<T: PresetKind>(name: &str) -> String {
    format!("the document has no {} `{}`", noun::<T>(), name.trim())
}

fn folder_error<T: PresetKind>(name: &str, e: PresetFolderError) -> String {
    match e {
        PresetFolderError::BadName => bad_name(name),
        PresetFolderError::NotFound => format!("no saved {} `{}`", noun::<T>(), name.trim()),
        PresetFolderError::TooLarge => format!("`{}` is larger than a preset may be ({} MB)", name.trim(), MAX_FILE_BYTES >> 20),
        e => format!("`{}`: {e}", name.trim()),
    }
}

/// `message` of a step that failed partway, naming the presets it had already `done` ("deleted").
fn partly_done(message: String, done_word: &str, done: &[String]) -> String {
    if done.is_empty() { message } else { format!("{message} ({done_word} before it failed: {})", done.join(", ")) }
}

// ---------- the three lists ----------

fn folder<T: PresetKind>(s: &Session) -> PresetFolder<T> {
    match &s.preset_place {
        #[cfg(not(target_arch = "wasm32"))]
        Place::Folder(dir) => PresetFolder::new(dir.as_deref(), T::ID),
        Place::Sections(store) => PresetFolder::in_settings(Arc::clone(store), T::ID),
    }
}

fn builtin<T: PresetKind>(name: &str) -> Option<(String, T)> {
    let name = name.trim();
    T::builtins().into_iter().find(|(n, _)| same_name(n, name))
}

/// A user preset of that name exists, readable or not: any answer but "not found" (an I/O error
/// included) counts, so a file that can't be opened is never written over.
fn user_exists<T: PresetKind>(folder: &PresetFolder<T>, name: &str) -> bool {
    !matches!(folder.export(name), Err(PresetFolderError::NotFound | PresetFolderError::BadName))
}

/// The stored spelling of user preset `name`.
fn stored_name<T: PresetKind>(s: &Session, name: &str) -> String {
    let name = name.trim();
    stored::<T>(s).iter().find(|e| same_name(&e.name, name)).map(|e| e.name.clone()).unwrap_or_else(|| name.to_owned())
}

/// User preset `name`, checked.
fn load_user<T: PresetKind>(s: &Session, name: &str) -> Option<T> {
    let name = name.trim();
    stored::<T>(s).iter().find(|e| e.usable && same_name(&e.name, name)).map(|e| e.value.clone())
}

/// User preset `name` read from the place now, not from the cache, and checked: `None` when it can't be read or fails
/// the check. Such a preset may come from a newer DesignCraft and is never replaced.
fn load_live<T: PresetKind>(folder: &PresetFolder<T>, name: &str) -> Option<T> {
    let mut v = folder.load(name).ok()?;
    v.check().ok()?;
    Some(v)
}

/// `settings` as the kind, checked; `None` when they can't be read or fail the check.
pub(crate) fn decode<T: PresetKind>(settings: &Value) -> Option<T> {
    let mut v: T = serde_json::from_value(settings.clone()).ok()?;
    v.check().ok()?;
    Some(v)
}

/// The active document's entries of kind `id`.
fn doc_entries<'a>(s: &'a Session, id: &str) -> &'a [PresetEntry] {
    s.active().map(|st| st.doc.presets.get(id)).unwrap_or_default()
}

/// Preset `name` of a list (`source`), or of the first list that has it: `entries` (a document's),
/// the user preset (`user` finds it), the built-in. User presets keep the spelling asked for.
fn find_in<T: PresetKind>(
    entries: &[PresetEntry],
    user: impl FnOnce(&str) -> Option<T>,
    name: &str,
    source: Option<Source>,
) -> Option<(String, Source, T)> {
    let name = name.trim();
    let wanted = |src: Source| source.is_none_or(|x| x == src);
    if T::TRAVELS && wanted(Source::Document) {
        let entry = entries.iter().find(|e| same_name(&e.name, name));
        if let Some((e, v)) = entry.and_then(|e| decode::<T>(&e.settings).map(|v| (e, v))) {
            return Some((e.name.clone(), Source::Document, v));
        }
    }
    if wanted(Source::User)
        && let Some(v) = user(name)
    {
        return Some((name.to_owned(), Source::User, v));
    }
    if wanted(Source::BuiltIn) {
        return builtin::<T>(name).map(|(n, v)| (n, Source::BuiltIn, v));
    }
    None
}

/// [`find_in`] with the active document's entries and the session's user presets.
fn find<T: PresetKind>(s: &Session, name: &str, source: Option<Source>) -> Option<(String, Source, T)> {
    find_in(doc_entries(s, T::ID), |name| load_user::<T>(s, name), name, source)
}

// ---------- typed API ----------

/// Preset `name`: the active document's entry (travelling kinds), then the user preset, then the
/// built-in; names match ignoring case.
pub fn get<T: PresetKind>(s: &Session, name: &str) -> Option<T> {
    find::<T>(s, name, None).map(|(_, _, v)| v)
}

/// [`get`] with the preset's stored name and the list it is in.
pub fn locate<T: PresetKind>(s: &Session, name: &str) -> Option<(String, Source, T)> {
    locate_for(s, doc_entries(s, T::ID), name)
}

/// [`locate`] for a document that keeps `entries`, active or not.
pub fn locate_for<T: PresetKind>(s: &Session, entries: &[PresetEntry], name: &str) -> Option<(String, Source, T)> {
    let (name, source, value) = find_in::<T>(entries, |name| load_user::<T>(s, name), name, None)?;
    let name = if source == Source::User { stored_name::<T>(s, &name) } else { name };
    Some((name, source, value))
}

/// [`locate_for`] without a session: `saved` are the user presets as [`saved`] gave them.
pub fn locate_among<T: PresetKind>(saved: &[(String, T)], entries: &[PresetEntry], name: &str) -> Option<(String, Source, T)> {
    let user = |name: &str| saved.iter().find(|(stored, _)| same_name(stored, name));
    let (name, source, value) = find_in::<T>(entries, |name| user(name).map(|(_, v)| v.clone()), name, None)?;
    let name = if source == Source::User { user(&name).map_or(name, |(stored, _)| stored.clone()) } else { name };
    Some((name, source, value))
}

/// Saves `value` as user preset `name`, checked, replacing a user preset of that name (ignoring
/// case) unless `replace` is false. A user preset of that name that can't be read or fails the
/// kind's check is never replaced: it may come from a newer DesignCraft. Returns the name as
/// stored. The error is a message for the caller to prefix with its command id.
pub fn save<T: PresetKind>(s: &mut Session, name: &str, mut value: T, replace: bool) -> std::result::Result<String, String> {
    let name = user_name::<T>(name)?;
    value.check()?;
    value.set_name(&name);
    let folder = folder::<T>(s);
    let exists = user_exists(&folder, &name);
    if exists && load_live(&folder, &name).is_none() {
        return Err(format!("a preset named `{name}` exists but can't be read; it may come from a newer DesignCraft"));
    }
    if exists && !replace {
        return Err(format!("a preset named `{name}` exists"));
    }
    if !exists && folder.list().len() >= T::MAX_USER {
        return Err(format!("at most {} saved {}", T::MAX_USER, T::LABEL.to_lowercase()));
    }
    folder.save(&name, &value).map_err(|e| folder_error::<T>(&name, e))?;
    s.presets_changed();
    Ok(name)
}

/// The kind's list without settings (as [`KindOps::list`]).
pub fn names<T: PresetKind>(s: &Session) -> Vec<Listed> {
    Kind::<T>::NEW.list(s, false)
}

/// The readable user presets, sorted ignoring case. Read from the place once per
/// [`Session::presets_revision`] and shared by every reader.
pub fn saved<T: PresetKind>(s: &Session) -> Vec<(String, T)> {
    stored::<T>(s).iter().filter(|e| e.usable).map(|e| (e.name.clone(), e.value.clone())).collect()
}

/// The kind's default preset (`preset.setDefault`), when it still exists.
pub fn default<T: PresetKind>(s: &Session) -> Option<(String, T)> {
    let name = s.preset_defaults.get(T::ID)?;
    find::<T>(s, name, Some(Source::User)).or_else(|| find::<T>(s, name, Some(Source::BuiltIn))).map(|(n, _, v)| (n, v))
}

/// Whether `value` is what preset `name` holds: false once it is edited (a "modified" mark).
pub fn matches<T: PresetKind>(s: &Session, name: &str, value: &T) -> bool {
    let mut value = value.clone();
    value.check().is_ok() && get::<T>(s, name).is_some_and(|stored| same_settings(&stored, &value, name))
}

/// Whether `a` and `b` are the same settings once both carry the name `name`.
fn same_settings<T: PresetKind>(a: &T, b: &T, name: &str) -> bool {
    let (mut a, mut b) = (a.clone(), b.clone());
    a.set_name(name);
    b.set_name(name);
    a == b
}

// ---------- operations ----------

/// The first name `taken` doesn't hold of `<name> <word>`, `<name> <word> 2`, `<name> <word> 3`…
/// (without a word: `<name> 2`, `<name> 3`…), the base cut at a character boundary so the whole
/// stays within the name limit.
pub(crate) fn free_name(name: &str, word: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    free_name_from(name, word, 0, taken).map(|(free, _)| free)
}

/// [`free_name`] trying only the numbers from `from` on, with the number of the name it gives.
fn free_name_from(name: &str, word: &str, from: u32, taken: impl Fn(&str) -> bool) -> Option<(String, u32)> {
    let first = if word.is_empty() { 2 } else { 1 };
    (first.max(from)..=10_000u32)
        .map(|n| {
            let suffix = match (word.is_empty(), n) {
                (false, 1) => format!(" {word}"),
                (false, _) => format!(" {word} {n}"),
                (true, _) => format!(" {n}"),
            };
            let base: String = name.trim().chars().take(MAX_NAME_CHARS.saturating_sub(suffix.chars().count())).collect();
            (format!("{}{suffix}", base.trim_end()), n)
        })
        .find(|(candidate, _)| !taken(candidate))
}

impl<T: PresetKind> KindOps for Kind<T> {
    fn id(&self) -> &'static str {
        T::ID
    }

    fn label(&self) -> &'static str {
        T::LABEL
    }

    fn travels(&self) -> bool {
        T::TRAVELS
    }

    fn max_user(&self) -> usize {
        T::MAX_USER
    }

    fn no_effect(&self) -> Option<&'static str> {
        T::no_effect()
    }

    fn summary(&self, settings: &Value) -> Option<Vec<(&'static str, String)>> {
        decode::<T>(settings).map(|v| v.summary())
    }

    fn list(&self, s: &Session, with_settings: bool) -> Vec<Listed> {
        let stored = stored::<T>(s);
        // A preset that fails the kind's check is hidden, as an unreadable file is.
        let user: Vec<&Stored<T>> = stored.iter().filter(|u| u.usable).collect();
        let default = s.preset_defaults.get(T::ID);
        let is_default = |n: &str| default.is_some_and(|d| same_name(d, n));
        let encode = |v: &T| if with_settings { serde_json::to_value(v).ok() } else { None };
        let mut out = Vec::new();
        for (name, v) in T::builtins() {
            let by_user = user.iter().any(|u| same_name(&u.name, &name));
            let by_document = T::TRAVELS
                && T::document_override(&name)
                && doc_entries(s, T::ID).iter().any(|e| same_name(&e.name, &name) && decode::<T>(&e.settings).is_some());
            out.push(Listed {
                is_default: !by_user && is_default(&name),
                overridden: by_user || by_document,
                settings: encode(&v),
                source: Source::BuiltIn,
                name,
            });
        }
        if T::TRAVELS {
            out.extend(doc_entries(s, T::ID).iter().map(|e| Listed {
                name: e.name.clone(),
                source: Source::Document,
                overridden: false,
                is_default: false,
                settings: with_settings.then(|| e.settings.clone()),
            }));
        }
        for u in user {
            out.push(Listed {
                is_default: is_default(&u.name),
                name: u.name.clone(),
                source: Source::User,
                overridden: false,
                settings: encode(&u.value),
            });
        }
        out
    }

    fn get(&self, s: &Session, cmd: &str, name: &str, source: Option<Source>) -> Result<Listed> {
        let (name, source, v) = find::<T>(s, name, source).ok_or_else(|| bad(cmd, not_found::<T>(name)))?;
        let name = if source == Source::User { stored_name::<T>(s, &name) } else { name };
        let settings = serde_json::to_value(&v).map_err(|e| bad(cmd, e.to_string()))?;
        let is_default = source != Source::Document && s.preset_defaults.get(T::ID).is_some_and(|d| same_name(d, &name));
        Ok(Listed { name, source, overridden: false, is_default, settings: Some(settings) })
    }

    fn normalise(&self, cmd: &str, settings: &Value) -> Result<Value> {
        let mut v: T = serde_json::from_value(settings.clone()).map_err(|e| bad(cmd, format!("bad `settings`: {e}")))?;
        v.check().map_err(|e| bad(cmd, e))?;
        serde_json::to_value(&v).map_err(|e| bad(cmd, e.to_string()))
    }

    fn save(&self, s: &mut Session, cmd: &str, name: &str, settings: &Value, replace: bool) -> Result<String> {
        let v: T = serde_json::from_value(settings.clone()).map_err(|e| bad(cmd, format!("bad `settings`: {e}")))?;
        save::<T>(s, name, v, replace).map_err(|e| bad(cmd, e))
    }

    fn save_in_document(&self, s: &mut Session, cmd: &str, name: &str, settings: &Value, replace: bool) -> Result<String> {
        let v: T = serde_json::from_value(settings.clone()).map_err(|e| bad(cmd, format!("bad `settings`: {e}")))?;
        transfer::save_in_document::<T>(s, cmd, name, v, replace)
    }

    fn copy_name(&self, s: &Session, name: &str) -> Option<String> {
        let folder = folder::<T>(s);
        free_name(name, "copy", |n| builtin::<T>(n).is_some() || user_exists(&folder, n))
    }

    fn duplicate(&self, s: &mut Session, cmd: &str, name: &str, source: Option<Source>, new_name: Option<&str>) -> Result<String> {
        let (from, from_source, value) = find::<T>(s, name, source).ok_or_else(|| bad(cmd, not_found::<T>(name)))?;
        let from = if from_source == Source::User { stored_name::<T>(s, &from) } else { from };
        // `save` refuses a name a user preset has; a built-in's name is refused here too for kinds
        // whose user presets may shadow built-ins.
        let to = match new_name {
            Some(n) if builtin::<T>(n).is_some() => return Err(bad(cmd, format!("`{}` is a built-in preset", n.trim()))),
            Some(n) => n.to_owned(),
            None => self.copy_name(s, &from).ok_or_else(|| bad(cmd, format!("no free name for a copy of `{from}`")))?,
        };
        save::<T>(s, &to, value, false).map_err(|e| bad(cmd, e))
    }

    fn rename(&self, s: &mut Session, cmd: &str, name: &str, new_name: &str, source: Source) -> Result<(String, Option<String>)> {
        let renamed = match source {
            Source::BuiltIn => return Err(bad(cmd, "built-in presets can't be renamed")),
            Source::User => rename_user::<T>(s, cmd, name, new_name)?,
            Source::Document => (rename_in_document::<T>(s, cmd, name, new_name)?, None),
        };
        s.presets_changed();
        T::moved(s, source, name.trim(), Some(&renamed.0));
        Ok(renamed)
    }

    fn delete(&self, s: &mut Session, cmd: &str, names: &[String], source: Source) -> Result<(Vec<String>, Option<String>)> {
        let mut unique: Vec<String> = Vec::new();
        for n in names {
            let n = n.trim();
            if !unique.iter().any(|u| same_name(u, n)) {
                unique.push(n.to_owned());
            }
        }
        match source {
            Source::BuiltIn => Err(bad(cmd, "built-in presets can't be deleted")),
            Source::User => {
                let done = delete_user::<T>(s, cmd, &unique)?;
                done.0.iter().for_each(|n| T::moved(s, source, n, None));
                Ok(done)
            }
            Source::Document => {
                let deleted = s.edit(|d, _| {
                    if let Some(n) = unique.iter().find(|n| !d.presets.get(T::ID).iter().any(|e| same_name(&e.name, n))) {
                        return Err(bad(cmd, not_in_document::<T>(n)));
                    }
                    if let Some(why) = unique.iter().find_map(|n| T::document_delete_refusal(d, n)) {
                        return Err(bad(cmd, why));
                    }
                    Ok(unique.iter().filter_map(|n| d.presets.remove(T::ID, n).map(|e| e.name)).collect::<Vec<_>>())
                })?;
                s.presets_changed();
                deleted.iter().for_each(|n| T::moved(s, source, n, None));
                Ok((deleted, None))
            }
        }
    }

    fn set_default(&self, s: &mut Session, cmd: &str, name: Option<&str>) -> Result<()> {
        let stored = match name {
            None => None,
            Some(name) if load_user::<T>(s, name).is_some() => Some(stored_name::<T>(s, name)),
            Some(name) => Some(builtin::<T>(name).map(|(n, _)| n).ok_or_else(|| bad(cmd, not_found::<T>(name)))?),
        };
        put_default(s, T::ID, stored, |_| true).map_err(|e| bad(cmd, e))?;
        s.presets_changed();
        Ok(())
    }

    fn export(&self, s: &Session, cmd: &str, name: &str, source: Source) -> Result<(String, Vec<u8>)> {
        transfer::export::<T>(s, cmd, name, source)
    }

    fn import(&self, s: &mut Session, cmd: &str, incoming: Incoming<'_>, on_conflict: OnConflict, into: Source) -> Result<Imported> {
        transfer::import::<T>(s, cmd, incoming, on_conflict, into)
    }

    fn conflicts(&self, s: &mut Session, cmd: &str, incoming: Incoming<'_>) -> Result<Vec<String>> {
        transfer::conflicts::<T>(s, cmd, incoming)
    }

    fn embed(&self, s: &mut Session, cmd: &str, name: &str, source: Option<Source>) -> Result<String> {
        transfer::embed::<T>(s, cmd, name, source)
    }

    fn unembed(&self, s: &mut Session, cmd: &str, name: &str) -> Result<()> {
        transfer::unembed::<T>(s, cmd, name)?;
        T::moved(s, Source::Document, name.trim(), None);
        Ok(())
    }
}

/// Renames user preset `name`; once the file has moved, what fails after it comes back as the warning.
fn rename_user<T: PresetKind>(s: &mut Session, cmd: &str, name: &str, new_name: &str) -> Result<(String, Option<String>)> {
    let folder = folder::<T>(s);
    if !user_exists(&folder, name) {
        let why = if builtin::<T>(name).is_some() { "built-in presets can't be renamed".to_owned() } else { not_found::<T>(name) };
        return Err(bad(cmd, why));
    }
    let to = user_name::<T>(new_name).map_err(|e| bad(cmd, e))?;
    if !same_name(name.trim(), &to) && user_exists(&folder, &to) {
        return Err(bad(cmd, format!("a preset named `{to}` exists")));
    }
    let from = stored_name::<T>(s, name);
    // craft-settings moves the file before it checks it, so a hidden preset is refused here and stays in place.
    if load_live(&folder, &from).is_none() {
        return Err(bad(cmd, format!("the preset `{from}` can't be read; it may come from a newer DesignCraft")));
    }
    let renamed = folder.rename(&from, &to);
    // craft-settings moves the file before it rewrites it, so a failed rename may have moved it.
    s.presets_changed();
    renamed.map_err(|e| bad(cmd, folder_error::<T>(&to, e)))?;
    let default_failed = put_default(s, T::ID, Some(to.clone()), |d| d.is_some_and(|d| same_name(d, &from))).err();
    let mut failures: Vec<String> = default_failed.map(|e| format!("the default {} still names `{from}`: {e}", noun::<T>())).into_iter().collect();
    let moved = edit_kind_entries::<T>(&s.preset_place, &LEGACY_NAMES, |aliases| {
        aliases.values_mut().filter(|stored| same_name(stored, &from)).for_each(|stored| stored.clone_from(&to));
    });
    if let Err(e) = moved {
        failures.push(format!("old names that found `{from}` don't find `{to}`: {e}"));
    }
    if let Ok(mut v) = folder.load(&to) {
        let before = v.clone();
        v.set_name(&to);
        if v != before
            && let Err(e) = folder.save(&to, &v)
        {
            failures.push(folder_error::<T>(&to, e));
        }
    }
    let warning = (!failures.is_empty()).then(|| format!("renamed `{from}` to `{to}`, but {}", failures.join("; ")));
    Ok((to, warning))
}

fn rename_in_document<T: PresetKind>(s: &mut Session, cmd: &str, name: &str, new_name: &str) -> Result<String> {
    let name = name.trim();
    if let Some((own, _)) = builtin::<T>(name).filter(|(own, _)| T::document_override(own)) {
        return Err(bad(cmd, format!("the name of {own} can't change")));
    }
    let to = user_name::<T>(new_name).map_err(|e| bad(cmd, e))?;
    s.edit(|d, _| {
        let list = d.presets.0.get_mut(T::ID).ok_or_else(|| bad(cmd, not_found::<T>(name)))?;
        if list.iter().any(|e| !same_name(&e.name, name) && same_name(&e.name, &to)) {
            return Err(bad(cmd, format!("the document has a preset named `{to}`")));
        }
        let from = list.iter().find(|e| same_name(&e.name, name)).map(|e| e.name.clone()).ok_or_else(|| bad(cmd, not_found::<T>(name)))?;
        for entry in list.iter_mut().filter(|e| same_name(&e.name, name)) {
            if let Some(mut v) = decode::<T>(&entry.settings) {
                v.set_name(&to);
                entry.settings = serde_json::to_value(&v).map_err(|e| bad(cmd, e.to_string()))?;
            }
        }
        d.presets.rename(T::ID, &from, &to);
        T::renamed_in_document(d, &from, &to);
        Ok(to.clone())
    })
}

/// Deletes user presets `names` (no two alike), after checking every one exists. When all are deleted, a default or old
/// name that could not be cleared comes back as the warning.
fn delete_user<T: PresetKind>(s: &mut Session, cmd: &str, names: &[String]) -> Result<(Vec<String>, Option<String>)> {
    let folder = folder::<T>(s);
    if let Some(n) = names.iter().find(|n| !user_exists(&folder, n)) {
        let why = if builtin::<T>(n).is_some() { format!("`{n}` is a built-in preset and can't be deleted") } else { not_found::<T>(n) };
        return Err(bad(cmd, why));
    }
    let mut deleted = Vec::with_capacity(names.len());
    let mut failed = None;
    for n in names {
        if let Err(e) = folder.delete(n) {
            failed = Some(folder_error::<T>(n, e));
            break;
        }
        deleted.push(n.clone());
    }
    let default_failed = put_default(s, T::ID, None, |d| d.is_some_and(|d| deleted.iter().any(|n| same_name(n, d))))
        .err()
        .map(|e| format!("the default {} still names a deleted one: {e}", noun::<T>()));
    let aliases_failed =
        edit_kind_entries::<T>(&s.preset_place, &LEGACY_NAMES, |aliases| aliases.retain(|_, stored| !deleted.iter().any(|n| same_name(n, stored))))
            .err()
            .map(|e| format!("old names of the deleted presets may find a preset saved later under their names: {e}"));
    let default_failed = match (default_failed, aliases_failed) {
        (Some(a), Some(b)) => Some(format!("{a}; {b}")),
        (a, b) => a.or(b),
    };
    if !deleted.is_empty() {
        s.presets_changed();
    }
    match (failed, default_failed) {
        (Some(why), default_failed) => {
            let why = partly_done(why, "deleted", &deleted);
            Err(bad(cmd, default_failed.map_or_else(|| why.clone(), |d| format!("{why}; {d}"))))
        }
        (None, d) => {
            let warning = d.map(|d| format!("deleted {}, but {d}", deleted.join(", ")));
            Ok((deleted, warning))
        }
    }
}

// ---------- migration ----------

/// Copies the preset lists older builds kept in the preferences (`Prefs::document_presets`,
/// `Prefs::export_presets`) into the store, once: a name a user preset already has is skipped, and
/// the lists themselves stay as they are so an older build still reads them. The store records
/// each entry it moved and that the whole was done, so a preset deleted since stays deleted. A
/// failed write, or a record of moved entries that can't be read, leaves the entries not yet moved
/// to the next start.
pub fn migrate_legacy(s: &mut Session) {
    if migrated(&s.preset_place) {
        return;
    }
    let documents: Vec<Value> = s.prefs.document_presets.iter().filter_map(|p| serde_json::to_value(p).ok()).collect();
    let jobs: Vec<Value> = s.prefs.export_presets.iter().filter_map(|p| serde_json::to_value(p).ok()).collect();
    let documents_done = migrate_kind::<NewDocument>(s, &documents);
    let jobs_done = migrate_kind::<ExportJob>(s, &jobs);
    if documents_done && jobs_done {
        mark_migrated(&s.preset_place);
    }
    s.presets_changed();
}

/// Whether every entry is in the folder, recorded in [`MOVED`], or can never be (its settings are refused). Each entry
/// gets a name the rules allow ([`legacy_name`]); names are given out the same way on every start, so a migration that
/// runs again finds what it wrote, and leaves alone what an earlier start recorded, also when its preset is gone. When
/// the record can't be written, the presets this start wrote are deleted again.
fn migrate_kind<T: PresetKind>(s: &Session, legacy: &[Value]) -> bool {
    let folder = folder::<T>(s);
    // Without the record a start can't tell a preset moved and deleted since from one never moved, so nothing moves.
    let moved = match kind_entries::<T>(&s.preset_place, &MOVED) {
        Ok(moved) => moved,
        Err(e) => {
            log::warn!("presets: the old {} presets stay in the old list for now: {e}", T::ID);
            return false;
        }
    };
    let mut done = true;
    let mut taken: Vec<String> = Vec::new();
    let mut aliases = Vec::new();
    // This start's record entries (stored name, old name) and the presets it wrote.
    let mut record = Vec::new();
    let mut written = Vec::new();
    for v in legacy {
        let Some((old, mut value)) = T::from_legacy(v) else { continue };
        let Some(name) = legacy_name::<T>(&old, &taken) else {
            log::warn!("presets: `{old}` ({}) has no usable name and stays in the old list only", T::ID);
            continue;
        };
        taken.push(name.clone());
        if value.check().is_err() {
            continue;
        }
        value.set_name(&name);
        let earlier = moved.get(&name) == Some(&old);
        // The old name finds the preset only when it holds this entry: written now, or by an earlier start.
        let holds_it = if user_exists(&folder, &name) {
            load_live(&folder, &name).is_some_and(|v| same_settings(&v, &value, &name))
        } else if earlier {
            false
        } else if let Err(e) = folder.save(&name, &value) {
            log::warn!("presets: `{name}` ({}) could not be moved into the preset store: {e}", T::ID);
            done = false;
            continue;
        } else {
            written.push(name.clone());
            true
        };
        // Recorded once the preset holds the entry or another preset keeps the name.
        if !earlier {
            record.push((name.clone(), old.clone()));
        }
        if name != old.trim() {
            log::info!("presets: `{old}` ({}) moves into the preset store as `{name}`", T::ID);
            // A built-in's name finds the built-in, so it gets no record.
            if holds_it && (T::BUILTIN_OVERRIDE || builtin::<T>(&old).is_none()) {
                aliases.push((old.clone(), name.clone()));
            }
        }
    }
    let kept = edit_kind_entries::<T>(&s.preset_place, &MOVED, |entries| {
        for (name, old) in record {
            entries.insert(name, old);
        }
    });
    if let Err(e) = kept {
        // A preset written but not recorded would come back on the next start after the user deleted it, so this
        // start keeps none of the presets it wrote; the next start writes them again.
        log::warn!("presets: the moved {} presets could not be recorded, so they stay in the old list for now: {e}", T::ID);
        done = false;
        let removed: Vec<String> = written
            .into_iter()
            .filter(|name| folder.delete(name).inspect_err(|e| log::warn!("presets: `{name}` ({}) could not be taken back: {e}", T::ID)).is_ok())
            .collect();
        aliases.retain(|(_, name)| !removed.contains(name));
    }
    let recorded = edit_kind_entries::<T>(&s.preset_place, &LEGACY_NAMES, |records| {
        for (old, name) in &aliases {
            record_alias(records, old, name);
        }
    });
    if let Err(e) = recorded {
        log::warn!("presets: the old names of moved {} presets could not be kept: {e}", T::ID);
        done = false;
    }
    done
}

/// A user preset name for the legacy name `old` that `taken` doesn't hold: [`legacy_spelling`], numbered
/// (`<name> 2`, …) when it is still refused or taken. `None` when nothing is left of it.
fn legacy_name<T: PresetKind>(old: &str, taken: &[String]) -> Option<String> {
    let base = legacy_spelling(old)?;
    let refused = |n: &str| user_name::<T>(n).is_err() || taken.iter().any(|t| same_name(t, n));
    if !refused(&base) {
        return Some(base);
    }
    free_name(&base, "", refused)
}

/// The spelling the store gives a name older builds allowed: [`legacy_mapped`], cut to the name limit. `None` when
/// nothing is left of it.
fn legacy_spelling(old: &str) -> Option<String> {
    let cut: String = legacy_mapped(old).chars().take(MAX_NAME_CHARS).collect();
    let cut = cut.trim_end();
    (!cut.is_empty()).then(|| cut.to_owned())
}

/// `old` with the characters a file name can't hold as `-`, without square brackets around it, and with `-` for the
/// first dot when the part before it is a device name (`NUL.old`): that part is checked on its own, so no suffix
/// makes such a name legal.
fn legacy_mapped(old: &str) -> String {
    let mapped: String = old.chars().filter(|c| !c.is_control()).map(|c| if "<>:\"/\\|?*".contains(c) { '-' } else { c }).collect();
    let mut base = mapped.trim().trim_matches('.').trim();
    if let Some(inner) = base.strip_prefix('[').and_then(|b| b.strip_suffix(']')) {
        base = inner.trim().trim_matches('.').trim();
    }
    // With the characters mapped and the dots trimmed, a stem within the length limit is refused only as a device
    // name.
    match base.split_once('.') {
        Some((stem, _)) if stem.chars().count() <= MAX_NAME_CHARS && checked_name(stem).is_err() => base.replacen('.', "-", 1),
        _ => base.to_owned(),
    }
}

/// Saves `value` for the legacy `file.*` commands under `name`, replacing a preset of that name, and returns the name
/// kept. A name they always allowed that a file name can't hold (`Q4: Report`, `[Draft]`) is kept as
/// [`legacy_mapped`] spells it, numbered when another preset has that spelling, and the old name finds it from then
/// on. A name past the limit is not cut: the save refuses it.
pub fn save_legacy<T: PresetKind>(s: &mut Session, name: &str, value: T) -> std::result::Result<String, String> {
    let name = name.trim();
    if user_name::<T>(name).is_ok() || !T::BUILTIN_OVERRIDE && builtin::<T>(name).is_some() {
        return save(s, name, value, true);
    }
    let target = match legacy_alias::<T>(s, name) {
        Some(stored) => stored,
        None => {
            let mapped = legacy_mapped(name);
            let mapped = if mapped.is_empty() { name.to_owned() } else { mapped };
            user_name::<T>(&mapped)?;
            let folder = folder::<T>(s);
            // A name another old name records is kept for it, also while its preset is missing.
            let aliases = kind_entries::<T>(&s.preset_place, &LEGACY_NAMES)?;
            let recorded = |n: &str| aliases.iter().any(|(o, stored)| !same_name(o, name) && same_name(stored, n));
            let taken = |n: &str| user_name::<T>(n).is_err() || user_exists(&folder, n) || recorded(n);
            if taken(&mapped) { free_name(&mapped, "", taken).ok_or_else(|| format!("no free name for `{name}`"))? } else { mapped }
        }
    };
    let kept = save(s, &target, value, true)?;
    edit_kind_entries::<T>(&s.preset_place, &LEGACY_NAMES, |aliases| record_alias(aliases, name, &kept))
        .map_err(|e| format!("saved as `{kept}`, but `{name}` won't find it: {e}"))?;
    Ok(kept)
}

/// Preset `name` for the legacy `file.*` commands: by `name` (as [`get`]), else the preset they saved or migrated
/// under that old name.
pub fn get_legacy<T: PresetKind>(s: &Session, name: &str) -> Option<T> {
    get::<T>(s, name).or_else(|| legacy_alias::<T>(s, name).and_then(|stored| get::<T>(s, &stored)))
}

/// Deletes user preset `name` for the legacy `file.*` commands: by `name`, else the preset they saved or migrated
/// under that old name. Returns the warning of [`KindOps::delete`]; errors are `BadParams` of `cmd`.
pub fn delete_legacy<T: PresetKind>(s: &mut Session, cmd: &str, name: &str) -> Result<Option<String>> {
    let folder = folder::<T>(s);
    let target = match legacy_alias::<T>(s, name) {
        Some(stored) if !user_exists(&folder, name) => stored,
        _ => name.to_owned(),
    };
    Kind::<T>::NEW.delete(s, cmd, &[target], Source::User).map(|(_, warning)| warning)
}
