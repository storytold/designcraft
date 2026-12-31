//! Preset files and documents: export one preset as a file, import a preset file or the entries a
//! document carries (with the name conflict rules), and keep presets of travelling kinds in the
//! active document.

use std::collections::HashMap;
use std::path::Path;

use craft_settings::presets::{MAX_FILE_BYTES, PresetFolderError};
use designcraft_doc::presets::{PresetEntry, same_name};
use serde::{Deserialize, Serialize};

use super::{
    PresetKind, Source, bad_name, builtin, checked_name, doc_entries, find, folder, folder_error, free_name_from, kind, load_live, not_found,
    not_in_document, noun, partly_done, same_settings, stored_name, user_exists, user_name,
};
use crate::cmd::bad;
use crate::{Result, Session};

const BUILTIN_EXPORT: &str = "built-in presets can't be exported";
const BUILTIN_EMBED: &str = "built-in presets are available everywhere";

/// What `preset.import` reads.
pub enum Incoming<'a> {
    /// A preset file: its file name, whose stem names the preset, and its bytes.
    File { name: &'a str, bytes: &'a [u8] },
    /// The entries of one kind a document carries.
    Entries(&'a [PresetEntry]),
}

/// What an import does with an incoming preset whose name is taken by one with other settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OnConflict {
    /// Imports it under the first free name `<name> 2`, `<name> 3`…
    #[default]
    Rename,
    /// Replaces the preset of that name.
    Replace,
    /// Leaves the preset of that name.
    Skip,
}

/// What an import did, by preset name.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub kind: &'static str,
    pub added: Vec<String>,
    pub replaced: Vec<String>,
    pub renamed: Vec<Renamed>,
    pub skipped: Vec<String>,
    /// Presets that were there already with the same settings.
    pub unchanged: Vec<String>,
    pub errors: Vec<EntryError>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Renamed {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct EntryError {
    pub name: String,
    pub message: String,
}

fn cant_travel<T: PresetKind>() -> String {
    format!("{} can't be kept in a document", T::LABEL)
}

// ---------- export ----------

pub(super) fn export<T: PresetKind>(s: &Session, cmd: &str, name: &str, source: Source) -> Result<(String, Vec<u8>)> {
    let folder = folder::<T>(s);
    match source {
        Source::BuiltIn => Err(bad(cmd, BUILTIN_EXPORT)),
        Source::User => {
            if !user_exists(&folder, name) {
                let why = if builtin::<T>(name).is_some() { BUILTIN_EXPORT.to_owned() } else { not_found::<T>(name) };
                return Err(bad(cmd, why));
            }
            let stored = stored_name::<T>(s, name);
            let bytes = folder.export(&stored).map_err(|e| bad(cmd, folder_error::<T>(&stored, e)))?;
            Ok((stored, bytes))
        }
        Source::Document => {
            let (stored, _, value) = find::<T>(s, name, Some(Source::Document)).ok_or_else(|| bad(cmd, not_in_document::<T>(name)))?;
            let bytes = folder.to_bytes(&value).map_err(|e| bad(cmd, folder_error::<T>(&stored, e)))?;
            Ok((stored, bytes))
        }
    }
}

// ---------- import ----------

pub(super) fn import<T: PresetKind>(s: &mut Session, cmd: &str, incoming: Incoming<'_>, on_conflict: OnConflict, into: Source) -> Result<Imported> {
    match into {
        Source::BuiltIn => return Err(bad(cmd, "`into` is user or document")),
        Source::Document if !T::TRAVELS => return Err(bad(cmd, cant_travel::<T>())),
        Source::Document => {
            s.doc()?;
        }
        Source::User => {}
    }
    let mut report = Imported { kind: T::ID, ..Imported::default() };
    let entries = match incoming {
        Incoming::File { name, bytes } => vec![read_file::<T>(s, cmd, name, bytes)?],
        Incoming::Entries(list) => list
            .iter()
            .filter_map(|e| match entry::<T>(e) {
                Ok(x) => Some(x),
                Err(message) => {
                    report.errors.push(EntryError { name: e.name.clone(), message });
                    None
                }
            })
            .collect(),
    };
    match into {
        Source::Document => import_into_document::<T>(s, cmd, entries, on_conflict, report),
        _ => import_into_user::<T>(s, cmd, entries, on_conflict, report),
    }
}

/// A preset file as a name (the file name's stem) and checked settings.
fn read_file<T: PresetKind>(s: &Session, cmd: &str, file_name: &str, bytes: &[u8]) -> Result<(String, T)> {
    let mut value = folder::<T>(s).from_bytes(bytes).map_err(|e| bad(cmd, file_error::<T>(file_name, e)))?;
    value.check().map_err(|e| bad(cmd, format!("`{file_name}`: {e}")))?;
    let stem = Path::new(file_name).file_stem().and_then(|n| n.to_str()).unwrap_or_default();
    let name = checked_name(stem).map_err(|e| bad(cmd, format!("`{file_name}`: {e}")))?;
    Ok((name, value))
}

fn file_error<T: PresetKind>(file_name: &str, e: PresetFolderError) -> String {
    match e {
        PresetFolderError::ForeignFormat { found } => match kind(&found) {
            Some(k) => format!("`{file_name}` holds {}, not {}", k.label(), T::LABEL),
            None => format!("`{file_name}` is not a preset file of {}", T::LABEL),
        },
        PresetFolderError::TooLarge => format!("`{file_name}` is larger than a preset file may be ({} MB)", MAX_FILE_BYTES >> 20),
        PresetFolderError::Unreadable(why) => format!("`{file_name}` can't be read as {}: {why}", T::LABEL),
        e => folder_error::<T>(file_name, e),
    }
}

/// A document's entry as a name and checked settings, or why it can't be imported.
fn entry<T: PresetKind>(e: &PresetEntry) -> std::result::Result<(String, T), String> {
    let name = checked_name(&e.name)?;
    let mut value: T = serde_json::from_value(e.settings.clone()).map_err(|err| format!("bad settings: {err}"))?;
    value.check()?;
    Ok((name, value))
}

/// The writes an import makes, in order, by the conflict rules; `report` records each entry.
///
/// `current(name)` is the target's preset of that name: `None` when there is none, `Some(None)`
/// when it can't be read as the kind. `reserved(name)`: the target refuses the name (a built-in's,
/// one in square brackets). An entry meeting a reserved name or a preset that can't be read (it
/// may come from a newer DesignCraft) always takes another name. Two entries with one name: the
/// second meets the first as a conflict.
fn plan<T: PresetKind>(
    entries: Vec<(String, T)>,
    on_conflict: OnConflict,
    report: &mut Imported,
    current: &dyn Fn(&str) -> Option<Option<T>>,
    reserved: &dyn Fn(&str) -> bool,
) -> Vec<(String, T)> {
    let mut writes: Vec<(String, T)> = Vec::new();
    // `writes` by name ignoring case, as `same_name` compares them: an import may list many thousands of entries.
    let mut index: HashMap<String, usize> = HashMap::new();
    // Per name ignoring case, the number its next rename tries first: the names before it stay taken while planning.
    let mut next_free: HashMap<String, u32> = HashMap::new();
    let push = |writes: &mut Vec<(String, T)>, index: &mut HashMap<String, usize>, name: String, value: T| {
        index.insert(name.to_lowercase(), writes.len());
        writes.push((name, value));
    };
    for (name, value) in entries {
        let planned = index.get(&name.to_lowercase()).copied();
        let existing = match planned {
            _ if reserved(&name) => Some(None),
            Some(i) => writes.get(i).map(|(_, v)| Some(v.clone())),
            None => current(&name),
        };
        let Some(existing) = existing else {
            report.added.push(name.clone());
            push(&mut writes, &mut index, name, value);
            continue;
        };
        match (existing, on_conflict) {
            (Some(v), _) if same_settings(&v, &value, &name) => report.unchanged.push(name),
            (Some(_), OnConflict::Skip) => report.skipped.push(name),
            (Some(_), OnConflict::Replace) => {
                report.replaced.push(name.clone());
                // A replaced slot keeps its key: the new name differs from the old one in case at most.
                match planned.and_then(|i| writes.get_mut(i)) {
                    Some(slot) => *slot = (name, value),
                    None => push(&mut writes, &mut index, name, value),
                }
            }
            _ => {
                let taken = |n: &str| reserved(n) || index.contains_key(&n.to_lowercase()) || current(n).is_some();
                let key = name.to_lowercase();
                match free_name_from(&name, "", next_free.get(&key).copied().unwrap_or(0), taken) {
                    Some((to, n)) => {
                        next_free.insert(key, n + 1);
                        report.renamed.push(Renamed { from: name, to: to.clone() });
                        push(&mut writes, &mut index, to, value);
                    }
                    None => report.errors.push(EntryError { message: format!("no free name for `{name}`"), name }),
                }
            }
        }
    }
    writes
}

fn import_into_user<T: PresetKind>(
    s: &mut Session,
    cmd: &str,
    entries: Vec<(String, T)>,
    on_conflict: OnConflict,
    mut report: Imported,
) -> Result<Imported> {
    let folder = folder::<T>(s);
    // Read now, not from the cache: whether a preset may be replaced depends on the file as it is.
    let current = |n: &str| user_exists(&folder, n).then(|| load_live(&folder, n));
    let writes = plan::<T>(entries, on_conflict, &mut report, &current, &|n: &str| user_name::<T>(n).is_err());
    let added = report.added.len() + report.renamed.len();
    // Counted in the place now: another window may have saved presets since this session's cache was read.
    if added > 0 && folder.list().len() + added > T::MAX_USER {
        return Err(bad(cmd, format!("at most {} saved {} presets: the import would add {added}", T::MAX_USER, noun::<T>())));
    }
    let mut written = Vec::with_capacity(writes.len());
    let mut failed = None;
    for (name, mut value) in writes {
        value.set_name(&name);
        if let Err(e) = folder.save(&name, &value) {
            failed = Some(folder_error::<T>(&name, e));
            break;
        }
        written.push(name);
    }
    if !written.is_empty() {
        s.presets_changed();
    }
    match failed {
        Some(why) => Err(bad(cmd, partly_done(why, "imported", &written))),
        None => Ok(report),
    }
}

fn import_into_document<T: PresetKind>(
    s: &mut Session,
    cmd: &str,
    entries: Vec<(String, T)>,
    on_conflict: OnConflict,
    mut report: Imported,
) -> Result<Imported> {
    let list = doc_entries(s, T::ID).to_vec();
    // The first entry of each name ignoring case, as `same_name` compares them.
    let mut by_name: HashMap<String, &PresetEntry> = HashMap::new();
    for e in &list {
        by_name.entry(e.name.to_lowercase()).or_insert(e);
    }
    let current = |n: &str| by_name.get(&n.to_lowercase()).map(|e| super::decode::<T>(&e.settings));
    let writes = plan::<T>(entries, on_conflict, &mut report, &current, &|_: &str| false);
    if writes.is_empty() {
        return Ok(report);
    }
    let mut put = Vec::with_capacity(writes.len());
    for (name, mut value) in writes {
        value.set_name(&name);
        let settings = serde_json::to_value(&value).map_err(|e| bad(cmd, e.to_string()))?;
        put.push(PresetEntry { name, settings });
    }
    s.edit(|d, _| {
        for e in put {
            d.presets.put(T::ID, e);
        }
        Ok(())
    })?;
    s.presets_changed();
    Ok(report)
}

// ---------- embedding ----------

pub(super) fn embed<T: PresetKind>(s: &mut Session, cmd: &str, name: &str, source: Option<Source>) -> Result<String> {
    if !T::TRAVELS {
        return Err(bad(cmd, cant_travel::<T>()));
    }
    match source {
        Some(Source::BuiltIn) => return Err(bad(cmd, BUILTIN_EMBED)),
        Some(Source::Document) => return Err(bad(cmd, "`source` is user or builtIn")),
        Some(Source::User) | None => {}
    }
    let Some((found, _, mut value)) = find::<T>(s, name, Some(Source::User)) else {
        let why = if builtin::<T>(name).is_some() { BUILTIN_EMBED.to_owned() } else { not_found::<T>(name) };
        return Err(bad(cmd, why));
    };
    let stored = stored_name::<T>(s, &found);
    value.set_name(&stored);
    let settings = serde_json::to_value(&value).map_err(|e| bad(cmd, e.to_string()))?;
    let entry = PresetEntry { name: stored.clone(), settings };
    s.doc()?;
    // Embedding what the document already holds would add an undo step that changes nothing.
    if doc_entries(s, T::ID).contains(&entry) {
        return Ok(stored);
    }
    s.edit(|d, _| {
        d.presets.put(T::ID, entry);
        Ok(())
    })?;
    s.presets_changed();
    Ok(stored)
}

pub(super) fn unembed<T: PresetKind>(s: &mut Session, cmd: &str, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(bad(cmd, bad_name(name)));
    }
    s.doc()?;
    if !doc_entries(s, T::ID).iter().any(|e| same_name(&e.name, name)) {
        return Err(bad(cmd, not_in_document::<T>(name)));
    }
    s.edit(|d, _| {
        d.presets.remove(T::ID, name);
        Ok(())
    })?;
    s.presets_changed();
    Ok(())
}
