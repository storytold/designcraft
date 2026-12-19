//! Named presets: one store for every kind of preset (document presets, export jobs, and the
//! kinds later features register), built on craft-settings' `PresetFolder`.
//!
//! A kind is a settings type that implements [`PresetKind`]. Its presets come from three lists:
//! the built-ins ([`PresetKind::builtins`]), the user presets (a `PresetFolder` of the kind's id in
//! [`Session::preset_place`]), and, for kinds that travel, the active document's entries
//! (`Document::presets`). Commands reach a kind by id through the object-safe [`KindOps`]
//! ([`kinds`], [`kind`]); Rust callers use the typed functions ([`get`], [`save`], [`names`],
//! [`saved`], [`default`], [`matches`]).

use std::marker::PhantomData;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::Arc;

use craft_host::{MemorySections, SectionStore};
use craft_settings::presets::{MAX_FILE_BYTES, MAX_NAME_CHARS, PresetFolder, PresetFolderError};
use designcraft_doc::build::NewDocument;
use designcraft_doc::presets::{PresetEntry, same_name};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cmd::bad;
use crate::cmd::export_batch::ExportJob;
use crate::{EngineError, Result, Session};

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
pub trait PresetKind: Clone + PartialEq + Default + Serialize + DeserializeOwned + 'static {
    /// The kind id: the preset folder's name and the files' `format`.
    const ID: &'static str;
    /// English, plural: "Document Presets".
    const LABEL: &'static str;
    /// The most user presets of this kind.
    const MAX_USER: usize = 500;
    /// Presets of this kind may be kept in a document.
    const TRAVELS: bool = false;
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
    /// A built-in shadowed by a user preset of the same name.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub overridden: bool,
    pub is_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<Value>,
}

/// A kind's operations at the JSON level, for commands that name the kind by id. Errors are
/// `BadParams` of the command id `cmd`.
///
/// Track A2 adds here: export and import of preset files (the folder's `export`/`import` and
/// `to_bytes`/`from_bytes`), embedding user and built-in presets in the active document, and the
/// document-source edits as undo steps (the `preset.*` commands register them as undoable).
pub trait KindOps: Sync {
    fn id(&self) -> &'static str;
    fn label(&self) -> &'static str;
    fn travels(&self) -> bool;
    fn max_user(&self) -> usize;
    /// The manager's lines for `settings`; `None` when they are not settings of this kind.
    fn summary(&self, settings: &Value) -> Option<Vec<(&'static str, String)>>;
    /// Built-ins in their order, then the active document's entries (travelling kinds) in stored
    /// order, then user presets sorted ignoring case. Reads every user preset: callers cache by
    /// [`Session::presets_revision`].
    fn list(&self, s: &Session, with_settings: bool) -> Vec<Listed>;
    /// One preset with its settings. Without `source`: the document's entry, then the user preset,
    /// then the built-in.
    fn get(&self, s: &Session, cmd: &str, name: &str, source: Option<Source>) -> Result<Listed>;
    /// `settings` decoded as the kind and checked, as stored: for an import or an embed.
    fn normalise(&self, cmd: &str, settings: &Value) -> Result<Value>;
    /// Saves a user preset; `replace: false` refuses a name a user preset has. Returns the name.
    fn save(&self, s: &mut Session, cmd: &str, name: &str, settings: &Value, replace: bool) -> Result<String>;
    /// Copies a preset to a user preset named `new_name`, or `<name> copy`, `<name> copy 2`, …
    /// within the name limit. Returns the new name.
    fn duplicate(&self, s: &mut Session, cmd: &str, name: &str, source: Option<Source>, new_name: Option<&str>) -> Result<String>;
    /// Renames a user preset or a document entry; a default naming it follows. Returns the name.
    fn rename(&self, s: &mut Session, cmd: &str, name: &str, new_name: &str, source: Source) -> Result<String>;
    /// Deletes user presets or document entries: nothing when any name is missing or built-in.
    /// Returns the names deleted; a default naming one is cleared.
    fn delete(&self, s: &mut Session, cmd: &str, names: &[String], source: Source) -> Result<Vec<String>>;
    /// The kind's default preset, a built-in or a user preset; `None` clears it.
    fn set_default(&self, s: &mut Session, cmd: &str, name: Option<&str>) -> Result<()>;
}

/// The [`KindOps`] of a [`PresetKind`].
pub struct Kind<T>(PhantomData<fn() -> T>);

impl<T> Kind<T> {
    pub const NEW: Self = Kind(PhantomData);
}

static KINDS: &[&dyn KindOps] = &[&Kind::<NewDocument>::NEW, &Kind::<ExportJob>::NEW];

/// Every registered kind.
pub fn kinds() -> &'static [&'static dyn KindOps] {
    KINDS
}

/// The registered kind `id`.
pub fn kind(id: &str) -> Option<&'static dyn KindOps> {
    kinds().iter().copied().find(|k| k.id() == id)
}

impl Session {
    /// Keeps user presets in `place` from now on (the shells call it at start, before
    /// [`migrate_legacy`]).
    pub fn set_preset_place(&mut self, place: Place) {
        self.preset_place = place;
        self.presets_changed();
    }

    pub(crate) fn presets_changed(&mut self) {
        self.presets_revision = self.presets_revision.wrapping_add(1);
    }
}

// ---------- names ----------

/// `name` trimmed when it can be a preset name. craft-settings keeps its name check private, so
/// the name is checked by a save into a throwaway in-memory folder.
pub fn checked_name(name: &str) -> std::result::Result<String, String> {
    let probe = PresetFolder::<Value>::in_settings(Arc::new(MemorySections::default()), "name");
    match probe.save(name, &Value::Object(Default::default())) {
        Ok(()) => Ok(name.trim().to_owned()),
        Err(_) => Err(bad_name(name)),
    }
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
/// use.
fn user_name<T: PresetKind>(name: &str) -> std::result::Result<String, String> {
    let name = checked_name(name)?;
    if name.starts_with('[') && name.ends_with(']') {
        return Err(format!("`{name}`: names in square brackets are kept for built-in presets"));
    }
    if !T::BUILTIN_OVERRIDE && builtin::<T>(&name).is_some() {
        return Err(format!("`{name}` is a built-in preset"));
    }
    Ok(name)
}

/// "document" for "Document Presets": the kind in messages.
fn noun<T: PresetKind>() -> String {
    T::LABEL.trim_end_matches(" Presets").to_lowercase()
}

fn not_found<T: PresetKind>(name: &str) -> String {
    format!("no {} preset `{}`", noun::<T>(), name.trim())
}

fn folder_error<T: PresetKind>(name: &str, e: PresetFolderError) -> String {
    match e {
        PresetFolderError::BadName => bad_name(name),
        PresetFolderError::NotFound => format!("no saved {} preset `{}`", noun::<T>(), name.trim()),
        PresetFolderError::TooLarge => format!("`{}` is larger than a preset may be ({} MB)", name.trim(), MAX_FILE_BYTES >> 20),
        e => format!("`{}`: {e}", name.trim()),
    }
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

/// A user preset of that name exists, readable or not.
fn user_exists<T: PresetKind>(folder: &PresetFolder<T>, name: &str) -> bool {
    matches!(folder.export(name), Ok(_) | Err(PresetFolderError::TooLarge))
}

/// The stored spelling of user preset `name`.
fn stored_name<T: PresetKind>(folder: &PresetFolder<T>, name: &str) -> String {
    folder.list().into_iter().find(|n| same_name(n, name.trim())).unwrap_or_else(|| name.trim().to_owned())
}

fn load_user<T: PresetKind>(folder: &PresetFolder<T>, name: &str) -> Option<T> {
    let mut v = folder.load(name).ok()?;
    v.check().ok()?;
    Some(v)
}

fn decode<T: PresetKind>(settings: &Value) -> Option<T> {
    let mut v: T = serde_json::from_value(settings.clone()).ok()?;
    v.check().ok()?;
    Some(v)
}

/// The active document's entries of kind `id`.
fn doc_entries<'a>(s: &'a Session, id: &str) -> &'a [PresetEntry] {
    s.active().map(|st| st.doc.presets.get(id)).unwrap_or_default()
}

/// Preset `name` of a list (`source`), or of the first list that has it: the document's entry,
/// the user preset, the built-in. User presets keep the spelling asked for.
fn find<T: PresetKind>(s: &Session, name: &str, source: Option<Source>) -> Option<(String, Source, T)> {
    let name = name.trim();
    let wanted = |src: Source| source.is_none_or(|x| x == src);
    if T::TRAVELS && wanted(Source::Document) {
        let entry = doc_entries(s, T::ID).iter().find(|e| same_name(&e.name, name));
        if let Some((e, v)) = entry.and_then(|e| decode::<T>(&e.settings).map(|v| (e, v))) {
            return Some((e.name.clone(), Source::Document, v));
        }
    }
    if wanted(Source::User)
        && let Some(v) = load_user(&folder::<T>(s), name)
    {
        return Some((name.to_owned(), Source::User, v));
    }
    if wanted(Source::BuiltIn) {
        return builtin::<T>(name).map(|(n, v)| (n, Source::BuiltIn, v));
    }
    None
}

// ---------- typed API ----------

/// Preset `name`: the active document's entry (travelling kinds), then the user preset, then the
/// built-in; names match ignoring case.
pub fn get<T: PresetKind>(s: &Session, name: &str) -> Option<T> {
    find::<T>(s, name, None).map(|(_, _, v)| v)
}

/// Saves `value` as user preset `name`, checked, replacing a user preset of that name (ignoring
/// case) unless `replace` is false. Returns the name as stored. The error is a message for the
/// caller to prefix with its command id.
pub fn save<T: PresetKind>(s: &mut Session, name: &str, mut value: T, replace: bool) -> std::result::Result<String, String> {
    let name = user_name::<T>(name)?;
    value.check()?;
    value.set_name(&name);
    let folder = folder::<T>(s);
    let exists = user_exists(&folder, &name);
    if exists && !replace {
        return Err(format!("a preset named `{name}` exists"));
    }
    if !exists && folder.list().len() >= T::MAX_USER {
        return Err(format!("at most {} saved {} presets", T::MAX_USER, noun::<T>()));
    }
    folder.save(&name, &value).map_err(|e| folder_error::<T>(&name, e))?;
    s.presets_changed();
    Ok(name)
}

/// The kind's list without settings (as [`KindOps::list`]).
pub fn names<T: PresetKind>(s: &Session) -> Vec<Listed> {
    list::<T>(s, false)
}

/// The readable user presets, sorted ignoring case. Reads every one: callers cache by
/// [`Session::presets_revision`].
pub fn saved<T: PresetKind>(s: &Session) -> Vec<(String, T)> {
    let folder = folder::<T>(s);
    folder.list().into_iter().filter_map(|name| load_user(&folder, &name).map(|v| (name, v))).collect()
}

/// The kind's default preset (`preset.setDefault`), when it still exists.
pub fn default<T: PresetKind>(s: &Session) -> Option<(String, T)> {
    let name = s.prefs.preset_defaults.get(T::ID)?;
    find::<T>(s, name, Some(Source::User)).or_else(|| find::<T>(s, name, Some(Source::BuiltIn))).map(|(n, _, v)| (n, v))
}

/// Whether `value` is what preset `name` holds: false once it is edited (a "modified" mark).
pub fn matches<T: PresetKind>(s: &Session, name: &str, value: &T) -> bool {
    let Some(mut stored) = get::<T>(s, name) else { return false };
    let mut value = value.clone();
    if value.check().is_err() {
        return false;
    }
    stored.set_name(name);
    value.set_name(name);
    stored == value
}

// ---------- operations ----------

fn list<T: PresetKind>(s: &Session, with_settings: bool) -> Vec<Listed> {
    let folder = folder::<T>(s);
    let user = folder.list();
    let default = s.prefs.preset_defaults.get(T::ID);
    let is_default = |n: &str| default.is_some_and(|d| same_name(d, n));
    let encode = |v: &T| if with_settings { serde_json::to_value(v).ok() } else { None };
    let mut out = Vec::new();
    for (name, v) in T::builtins() {
        let overridden = user.iter().any(|u| same_name(u, &name));
        out.push(Listed { is_default: !overridden && is_default(&name), overridden, settings: encode(&v), source: Source::BuiltIn, name });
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
    for name in user {
        let settings = if with_settings { folder.load(&name).ok().and_then(|v| serde_json::to_value(&v).ok()) } else { None };
        out.push(Listed { is_default: is_default(&name), name, source: Source::User, overridden: false, settings });
    }
    out
}

/// `<name> copy`, then `<name> copy 2`, `<name> copy 3`…: the first name `taken` refuses, the base
/// cut at a character boundary so the whole stays within the name limit.
fn copy_name(name: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    (1..=10_000u32)
        .map(|n| {
            let suffix = if n == 1 { " copy".to_owned() } else { format!(" copy {n}") };
            let base: String = name.trim().chars().take(MAX_NAME_CHARS.saturating_sub(suffix.chars().count())).collect();
            format!("{}{suffix}", base.trim_end())
        })
        .find(|candidate| !taken(candidate))
}

fn duplicate<T: PresetKind>(s: &mut Session, cmd: &str, name: &str, source: Option<Source>, new_name: Option<&str>) -> Result<String> {
    let (from, from_source, value) = find::<T>(s, name, source).ok_or_else(|| bad(cmd, not_found::<T>(name)))?;
    let folder = folder::<T>(s);
    let from = if from_source == Source::User { stored_name(&folder, &from) } else { from };
    let taken = |n: &str| builtin::<T>(n).is_some() || user_exists(&folder, n);
    let to = match new_name {
        Some(n) => {
            let n = user_name::<T>(n).map_err(|e| bad(cmd, e))?;
            if taken(&n) {
                return Err(bad(cmd, format!("a preset named `{n}` exists")));
            }
            n
        }
        None => copy_name(&from, taken).ok_or_else(|| bad(cmd, format!("no free name for a copy of `{from}`")))?,
    };
    save::<T>(s, &to, value, false).map_err(|e| bad(cmd, e))
}

fn rename<T: PresetKind>(s: &mut Session, cmd: &str, name: &str, new_name: &str, source: Source) -> Result<String> {
    let to = match source {
        Source::BuiltIn => return Err(bad(cmd, "built-in presets can't be renamed")),
        Source::User => rename_user::<T>(s, cmd, name, new_name)?,
        Source::Document => rename_in_document::<T>(s, cmd, name, new_name)?,
    };
    s.presets_changed();
    Ok(to)
}

fn rename_user<T: PresetKind>(s: &mut Session, cmd: &str, name: &str, new_name: &str) -> Result<String> {
    let folder = folder::<T>(s);
    if !user_exists(&folder, name) {
        let why = if builtin::<T>(name).is_some() { "built-in presets can't be renamed".to_owned() } else { not_found::<T>(name) };
        return Err(bad(cmd, why));
    }
    let to = user_name::<T>(new_name).map_err(|e| bad(cmd, e))?;
    if !same_name(name.trim(), &to) && user_exists(&folder, &to) {
        return Err(bad(cmd, format!("a preset named `{to}` exists")));
    }
    let from = stored_name(&folder, name);
    folder.rename(&from, &to).map_err(|e| bad(cmd, folder_error::<T>(&to, e)))?;
    if let Ok(mut v) = folder.load(&to) {
        let before = v.clone();
        v.set_name(&to);
        if v != before {
            folder.save(&to, &v).map_err(|e| bad(cmd, folder_error::<T>(&to, e)))?;
        }
    }
    if let Some(d) = s.prefs.preset_defaults.get_mut(T::ID)
        && same_name(d, &from)
    {
        *d = to.clone();
    }
    Ok(to)
}

fn rename_in_document<T: PresetKind>(s: &mut Session, cmd: &str, name: &str, new_name: &str) -> Result<String> {
    let to = checked_name(new_name).map_err(|e| bad(cmd, e))?;
    let name = name.trim();
    s.edit(|d, _| {
        let list = d.presets.0.get_mut(T::ID).ok_or_else(|| bad(cmd, not_found::<T>(name)))?;
        if list.iter().any(|e| !same_name(&e.name, name) && same_name(&e.name, &to)) {
            return Err(bad(cmd, format!("the document has a preset named `{to}`")));
        }
        let entry = list.iter_mut().find(|e| same_name(&e.name, name)).ok_or_else(|| bad(cmd, not_found::<T>(name)))?;
        entry.name = to.clone();
        if let Some(mut v) = decode::<T>(&entry.settings) {
            v.set_name(&to);
            entry.settings = serde_json::to_value(&v).map_err(|e| bad(cmd, e.to_string()))?;
        }
        Ok(to.clone())
    })
}

fn delete<T: PresetKind>(s: &mut Session, cmd: &str, names: &[String], source: Source) -> Result<Vec<String>> {
    let mut unique: Vec<String> = Vec::new();
    for n in names {
        let n = n.trim();
        if !unique.iter().any(|u| same_name(u, n)) {
            unique.push(n.to_owned());
        }
    }
    match source {
        Source::BuiltIn => Err(bad(cmd, "built-in presets can't be deleted")),
        Source::User => delete_user::<T>(s, cmd, &unique),
        Source::Document => {
            let deleted = s.edit(|d, _| {
                if let Some(n) = unique.iter().find(|n| !d.presets.get(T::ID).iter().any(|e| same_name(&e.name, n))) {
                    return Err(bad(cmd, format!("the document has no {} preset `{n}`", noun::<T>())));
                }
                Ok(unique.iter().filter_map(|n| d.presets.remove(T::ID, n).map(|e| e.name)).collect::<Vec<_>>())
            })?;
            s.presets_changed();
            Ok(deleted)
        }
    }
}

/// Deletes user presets `names` (no two alike), after checking every one exists.
fn delete_user<T: PresetKind>(s: &mut Session, cmd: &str, names: &[String]) -> Result<Vec<String>> {
    let folder = folder::<T>(s);
    if let Some(n) = names.iter().find(|n| !user_exists(&folder, n)) {
        let why = if builtin::<T>(n).is_some() { format!("`{n}` is a built-in preset and can't be deleted") } else { not_found::<T>(n) };
        return Err(bad(cmd, why));
    }
    let mut deleted = Vec::with_capacity(names.len());
    let mut failed: Option<EngineError> = None;
    for n in names {
        match folder.delete(n) {
            Ok(()) => deleted.push(n.clone()),
            Err(e) => {
                failed = Some(bad(cmd, folder_error::<T>(n, e)));
                break;
            }
        }
    }
    clear_default::<T>(s, &deleted);
    if !deleted.is_empty() {
        s.presets_changed();
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(deleted),
    }
}

fn clear_default<T: PresetKind>(s: &mut Session, deleted: &[String]) {
    if s.prefs.preset_defaults.get(T::ID).is_some_and(|d| deleted.iter().any(|n| same_name(n, d))) {
        s.prefs.preset_defaults.remove(T::ID);
    }
}

fn set_default<T: PresetKind>(s: &mut Session, cmd: &str, name: Option<&str>) -> Result<()> {
    match name {
        None => {
            s.prefs.preset_defaults.remove(T::ID);
        }
        Some(name) => {
            let folder = folder::<T>(s);
            let stored = if load_user(&folder, name).is_some() {
                stored_name(&folder, name)
            } else {
                builtin::<T>(name).map(|(n, _)| n).ok_or_else(|| bad(cmd, not_found::<T>(name)))?
            };
            s.prefs.preset_defaults.insert(T::ID.to_owned(), stored);
        }
    }
    s.presets_changed();
    Ok(())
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

    fn summary(&self, settings: &Value) -> Option<Vec<(&'static str, String)>> {
        decode::<T>(settings).map(|v| v.summary())
    }

    fn list(&self, s: &Session, with_settings: bool) -> Vec<Listed> {
        list::<T>(s, with_settings)
    }

    fn get(&self, s: &Session, cmd: &str, name: &str, source: Option<Source>) -> Result<Listed> {
        let (name, source, v) = find::<T>(s, name, source).ok_or_else(|| bad(cmd, not_found::<T>(name)))?;
        let name = if source == Source::User { stored_name(&folder::<T>(s), &name) } else { name };
        let settings = serde_json::to_value(&v).map_err(|e| bad(cmd, e.to_string()))?;
        let is_default = source != Source::Document && s.prefs.preset_defaults.get(T::ID).is_some_and(|d| same_name(d, &name));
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

    fn duplicate(&self, s: &mut Session, cmd: &str, name: &str, source: Option<Source>, new_name: Option<&str>) -> Result<String> {
        duplicate::<T>(s, cmd, name, source, new_name)
    }

    fn rename(&self, s: &mut Session, cmd: &str, name: &str, new_name: &str, source: Source) -> Result<String> {
        rename::<T>(s, cmd, name, new_name, source)
    }

    fn delete(&self, s: &mut Session, cmd: &str, names: &[String], source: Source) -> Result<Vec<String>> {
        delete::<T>(s, cmd, names, source)
    }

    fn set_default(&self, s: &mut Session, cmd: &str, name: Option<&str>) -> Result<()> {
        set_default::<T>(s, cmd, name)
    }
}

// ---------- migration ----------

/// Copies the preset lists older builds kept in the preferences (`Prefs::document_presets`,
/// `Prefs::export_presets`) into the store, once: a name a user preset already has is skipped, and
/// the lists themselves stay as they are so an older build still reads them. A failed write leaves
/// the migration to the next start.
pub fn migrate_legacy(s: &mut Session) {
    if s.prefs.presets_migrated {
        return;
    }
    let documents: Vec<Value> = s.prefs.document_presets.iter().filter_map(|p| serde_json::to_value(p).ok()).collect();
    let jobs: Vec<Value> = s.prefs.export_presets.iter().filter_map(|p| serde_json::to_value(p).ok()).collect();
    let documents_done = migrate_kind::<NewDocument>(s, &documents);
    let jobs_done = migrate_kind::<ExportJob>(s, &jobs);
    s.prefs.presets_migrated = documents_done && jobs_done;
    s.presets_changed();
}

/// Whether every entry is in the folder or can never be (its name or settings are refused).
fn migrate_kind<T: PresetKind>(s: &Session, legacy: &[Value]) -> bool {
    let folder = folder::<T>(s);
    let mut done = true;
    for v in legacy {
        let Some((name, mut value)) = T::from_legacy(v) else { continue };
        // Older builds allowed characters a file name can't hold.
        let name: String = name.chars().filter(|c| !c.is_control()).map(|c| if "<>:\"/\\|?*".contains(c) { '-' } else { c }).collect();
        let Ok(name) = user_name::<T>(name.trim().trim_matches('.')) else { continue };
        if user_exists(&folder, &name) || value.check().is_err() {
            continue;
        }
        value.set_name(&name);
        if let Err(e) = folder.save(&name, &value) {
            log::warn!("presets: `{name}` ({}) could not be moved into the preset store: {e}", T::ID);
            done = false;
        }
    }
    done
}
