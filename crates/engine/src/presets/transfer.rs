//! Preset files and documents: export one preset as a file, import a preset file or the entries a
//! document carries (with the name conflict rules), and keep presets of travelling kinds in the
//! active document.

use std::path::Path;

use craft_settings::presets::{MAX_FILE_BYTES, PresetFolderError};
use designcraft_doc::presets::{PresetEntry, same_name};
use serde::{Deserialize, Serialize};

use super::{
    PresetKind, Source, bad_name, builtin, checked_name, doc_entries, find, folder, folder_error, free_name, kind, not_found, noun, stored,
    stored_name, user_exists,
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

fn not_in_document<T: PresetKind>(name: &str) -> String {
    format!("the document has no {} preset `{}`", noun::<T>(), name.trim())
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
            .filter_map(|e| match entry::<T>(e, into) {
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
fn entry<T: PresetKind>(e: &PresetEntry, into: Source) -> std::result::Result<(String, T), String> {
    let name = checked_name(&e.name)?;
    if into == Source::User && name.starts_with('[') && name.ends_with(']') {
        return Err(format!("`{name}`: names in square brackets are kept for built-in presets"));
    }
    let mut value: T = serde_json::from_value(e.settings.clone()).map_err(|err| format!("bad settings: {err}"))?;
    value.check()?;
    Ok((name, value))
}

/// Whether `a` and `b` are the same settings under `name`.
fn same_settings<T: PresetKind>(a: &T, b: &T, name: &str) -> bool {
    let (mut a, mut b) = (a.clone(), b.clone());
    a.set_name(name);
    b.set_name(name);
    a == b
}

/// The writes an import makes, in order, by the conflict rules; `report` records each entry.
///
/// `current(name)` is the target's preset of that name: `None` when there is none, `Some(None)`
/// when it can't be read as the kind. `avoid_builtins`: an incoming built-in's name is always
/// renamed. Two entries with one name: the second meets the first as a conflict.
fn plan<T: PresetKind>(
    entries: Vec<(String, T)>,
    on_conflict: OnConflict,
    report: &mut Imported,
    current: &dyn Fn(&str) -> Option<Option<T>>,
    avoid_builtins: bool,
) -> Vec<(String, T)> {
    let mut writes: Vec<(String, T)> = Vec::new();
    let taken = |n: &str, writes: &[(String, T)]| {
        (avoid_builtins && builtin::<T>(n).is_some()) || writes.iter().any(|(w, _)| same_name(w, n)) || current(n).is_some()
    };
    for (name, value) in entries {
        let planned = writes.iter().position(|(n, _)| same_name(n, &name));
        let existing = if avoid_builtins && builtin::<T>(&name).is_some() {
            Some(None)
        } else {
            match planned {
                Some(i) => writes.get(i).map(|(_, v)| Some(v.clone())),
                None => current(&name),
            }
        };
        let Some(existing) = existing else {
            report.added.push(name.clone());
            writes.push((name, value));
            continue;
        };
        if existing.as_ref().is_some_and(|v| same_settings(v, &value, &name)) {
            report.unchanged.push(name);
            continue;
        }
        let builtin_name = avoid_builtins && builtin::<T>(&name).is_some();
        match (on_conflict, builtin_name) {
            (OnConflict::Skip, false) => report.skipped.push(name),
            (OnConflict::Replace, false) => {
                report.replaced.push(name.clone());
                match planned.and_then(|i| writes.get_mut(i)) {
                    Some(slot) => *slot = (name, value),
                    None => writes.push((name, value)),
                }
            }
            _ => match free_name(&name, "", |n| taken(n, &writes)) {
                Some(to) => {
                    report.renamed.push(Renamed { from: name, to: to.clone() });
                    writes.push((to, value));
                }
                None => report.errors.push(EntryError { message: format!("no free name for `{name}`"), name }),
            },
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
    let existing = stored::<T>(s);
    let current = |n: &str| match existing.iter().find(|e| same_name(&e.name, n)) {
        Some(e) => Some(e.usable.then(|| e.value.clone())),
        None => user_exists(&folder, n).then_some(None),
    };
    let writes = plan::<T>(entries, on_conflict, &mut report, &current, !T::BUILTIN_OVERRIDE);
    let added = report.added.len() + report.renamed.len();
    if added > 0 && existing.len() + added > T::MAX_USER {
        return Err(bad(cmd, format!("at most {} saved {} presets: the import would add {added}", T::MAX_USER, noun::<T>())));
    }
    let mut failed = None;
    for (name, mut value) in writes.iter().cloned() {
        value.set_name(&name);
        if let Err(e) = folder.save(&name, &value) {
            failed = Some(bad(cmd, folder_error::<T>(&name, e)));
            break;
        }
    }
    if !writes.is_empty() {
        s.presets_changed();
    }
    match failed {
        Some(e) => Err(e),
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
    let current = |n: &str| list.iter().find(|e| same_name(&e.name, n)).map(|e| super::decode::<T>(&e.settings));
    let writes = plan::<T>(entries, on_conflict, &mut report, &current, false);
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
