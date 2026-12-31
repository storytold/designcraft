//! Named presets of every kind (`crate::presets`): list, save, rename, delete, export and import
//! them, and keep presets of travelling kinds in the active document.

use std::path::Path;

use craft_settings::presets::MAX_FILE_BYTES;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, cmd, has_doc, str_param};
use crate::presets::{self, Incoming, KindOps, OnConflict, Source};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "preset.kinds", "Preset Kinds", [], None, "{} → [{kind, label, travels, maxUser}]: the kinds of named presets", always, |_, _| {
            let kinds: Vec<Value> =
                presets::kinds().iter().map(|k| json!({"kind": k.id(), "label": k.label(), "travels": k.travels(), "maxUser": k.max_user()})).collect();
            Ok(Value::Array(kinds))
        }),
        cmd!(query "preset.list", "Presets", [], None,
        "{kind, settings?: bool} → [{name, source: builtIn|user|document, overridden?: bool, isDefault: bool, settings? (with `settings: true`)}]: the built-in presets, then the active document's, then the user's (sorted ignoring case)",
        always, |s, p| {
            let k = kind_param(p, "preset.list")?;
            let with_settings = p.get("settings").and_then(Value::as_bool).unwrap_or(false);
            to_json("preset.list", &k.list(s, with_settings))
        }),
        cmd!(query "preset.get", "Preset", [], None,
        "{kind, name, source?: builtIn|user|document} → {name, source, settings}; without `source`, the active document's preset of that name, then the user's, then the built-in",
        always, |s, p| {
            const CMD: &str = "preset.get";
            let k = kind_param(p, CMD)?;
            let found = k.get(s, CMD, name_param(p, CMD, "name")?, source_param(p, CMD, "source")?)?;
            Ok(json!({"name": found.name, "source": found.source, "settings": found.settings}))
        }),
        cmd!(
            "preset.save",
            "Save Preset",
            [],
            None,
            "{kind, name, settings, replace?: bool = true, into?: user|document = user} → {name, warning?}: saves a user preset, or one kept in the active document (kinds that travel; an undo step); `replace: false` refuses a name a preset there has. Built-in names are refused, except in a document whose kind lets it hold its own (`trap`: `[Default]`), and a preset in the document that this version can't read is not replaced. `warning` says when this version does nothing with presets of the kind",
            always,
            |s, p| {
                const CMD: &str = "preset.save";
                let k = kind_param(p, CMD)?;
                let settings = p.get("settings").ok_or_else(|| bad(CMD, "missing `settings`"))?;
                let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(true);
                let name = name_param(p, CMD, "name")?;
                let name = match into_param(p, CMD)? {
                    Source::Document => k.save_in_document(s, CMD, name, settings, replace)?,
                    _ => k.save(s, CMD, name, settings, replace)?,
                };
                Ok(stored(k, json!({"name": name})))
            }
        ),
        cmd!(noundo "preset.duplicate", "Duplicate Preset", [], None,
        "{kind, name, source?: builtIn|user|document, newName?} → {name, warning?}: copies a preset to a user preset named `newName`, or `<name> copy`, `<name> copy 2`…. `warning` says when this version does nothing with presets of the kind",
        always, |s, p| {
            const CMD: &str = "preset.duplicate";
            let k = kind_param(p, CMD)?;
            let name = k.duplicate(s, CMD, name_param(p, CMD, "name")?, source_param(p, CMD, "source")?, str_param(p, "newName"))?;
            Ok(stored(k, json!({"name": name})))
        }),
        cmd!(
            "preset.rename",
            "Rename Preset",
            [],
            None,
            "{kind, name, newName, source?: user|document = user} → {name, warning?}: renames a user preset or one kept in the active document (an undo step); a default and old names naming it follow; `warning` says what could not, after the rename is done",
            always,
            |s, p| {
                const CMD: &str = "preset.rename";
                let k = kind_param(p, CMD)?;
                let source = source_param(p, CMD, "source")?.unwrap_or(Source::User);
                let (name, warning) = k.rename(s, CMD, name_param(p, CMD, "name")?, name_param(p, CMD, "newName")?, source)?;
                Ok(with_warning(json!({"name": name}), warning))
            }
        ),
        cmd!(
            "preset.delete",
            "Delete Presets",
            [],
            None,
            "{kind, names: [string], source?: user|document = user} → {deleted, warning?}: deletes user presets or ones kept in the active document (an undo step); nothing is deleted when a name is missing or built-in; a default or old name naming one is cleared; `warning` says when one could not be, after the presets are deleted. An error after some were deleted names them",
            always,
            |s, p| {
                const CMD: &str = "preset.delete";
                let k = kind_param(p, CMD)?;
                let source = source_param(p, CMD, "source")?.unwrap_or(Source::User);
                let names = names_param(p, CMD)?;
                let (deleted, warning) = k.delete(s, CMD, &names, source)?;
                Ok(with_warning(json!({"deleted": deleted}), warning))
            }
        ),
        cmd!(noundo "preset.setDefault", "Set Default Preset", [], None,
        "{kind, name: string|null} → {}: the kind's default preset, a built-in or a user preset; null clears it. `file.new` without `preset` and New Document start from the document default; Export Layouts and Versions opens on the export default",
        always, |s, p| {
            const CMD: &str = "preset.setDefault";
            let k = kind_param(p, CMD)?;
            let name = match p.get("name") {
                Some(Value::Null) => None,
                Some(Value::String(n)) => Some(n.as_str()),
                _ => return Err(bad(CMD, "`name` is a preset name, or null to clear the default")),
            };
            k.set_default(s, CMD, name)?;
            Ok(json!({}))
        }),
        cmd!(query "preset.export", "Export Preset", [], None,
            "{kind, name, source?: user|document = user, path?} → {name, path} after writing the preset file to `path`, or {name, base64, fileName: \"<name>.json\"}. Built-in presets can't be exported",
            always, export),
        cmd!(
            "preset.import",
            "Import Presets",
            [],
            None,
            "{kind?, path?|base64?, name? (the file name; its stem names the preset), onConflict?: rename|replace|skip = rename, into?: user|document = user} → {kind, added, replaced, renamed: [{from, to}], skipped, unchanged, errors: [{name, message}], warning?}: a preset file (`kind` defaults to the file's), or the presets of `kind` a DesignCraft document keeps. A name a built-in has is always renamed. A preset that this version can't read is never replaced: the incoming one takes another name, or is left out with `skip`. A preset with the same name and settings is left (`unchanged`). Importing into the document is an undo step. `warning` says when this version does nothing with presets of the kind",
            always,
            import
        ),
        cmd!(
            "preset.embed",
            "Embed Preset",
            [],
            None,
            "{kind, name, source?: user|builtIn} → {name, warning?}: keeps a copy of a user preset in the active document, replacing one of that name unless this version can't read it (kinds that travel only). `warning` says when this version does nothing with presets of the kind",
            has_doc,
            |s, p| {
                const CMD: &str = "preset.embed";
                let k = kind_param(p, CMD)?;
                let name = k.embed(s, CMD, name_param(p, CMD, "name")?, source_param(p, CMD, "source")?)?;
                Ok(stored(k, json!({"name": name})))
            }
        ),
        cmd!(
            "preset.unembed",
            "Remove Embedded Preset",
            [],
            None,
            "{kind, name} → {}: removes a preset kept in the active document",
            has_doc,
            |s, p| {
                const CMD: &str = "preset.unembed";
                let k = kind_param(p, CMD)?;
                k.unembed(s, CMD, name_param(p, CMD, "name")?)?;
                Ok(json!({}))
            }
        ),
    ]
}

fn kind_param(p: &Value, cmd: &str) -> Result<&'static dyn KindOps> {
    let id = str_param(p, "kind").ok_or_else(|| bad(cmd, "missing `kind`"))?;
    presets::kind(id).ok_or_else(|| bad(cmd, presets::unknown_kind(id)))
}

pub(super) fn name_param<'a>(p: &'a Value, cmd: &str, key: &str) -> Result<&'a str> {
    str_param(p, key).ok_or_else(|| bad(cmd, format!("missing `{key}`")))
}

fn source_param(p: &Value, cmd: &str, key: &str) -> Result<Option<Source>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Source::deserialize(v).map(Some).map_err(|_| bad(cmd, format!("`{key}` is builtIn, user or document"))),
    }
}

/// `into`: the user presets (the default) or the active document's.
fn into_param(p: &Value, cmd: &str) -> Result<Source> {
    match source_param(p, cmd, "into")? {
        None => Ok(Source::User),
        Some(Source::BuiltIn) => Err(bad(cmd, "`into` is user or document")),
        Some(into) => Ok(into),
    }
}

pub(super) fn names_param(p: &Value, cmd: &str) -> Result<Vec<String>> {
    let names: Vec<String> = p
        .get("names")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().map(|v| v.as_str().map(str::to_owned)).collect())
        .ok_or_else(|| bad(cmd, "`names` is a list of preset names"))?;
    if names.is_empty() {
        return Err(bad(cmd, "`names` is empty"));
    }
    Ok(names)
}

pub(super) fn to_json(cmd: &str, v: &impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| bad(cmd, e.to_string()))
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "preset.export";
    let k = kind_param(p, CMD)?;
    let source = source_param(p, CMD, "source")?.unwrap_or(Source::User);
    let (name, bytes) = k.export(s, CMD, name_param(p, CMD, "name")?, source)?;
    match str_param(p, "path") {
        Some(path) => {
            crate::io::write_file(path, &bytes).map_err(|e| bad(CMD, e))?;
            Ok(json!({"name": name, "path": path}))
        }
        None => Ok(json!({"name": name, "base64": crate::cmd::base64_encode(&bytes), "fileName": format!("{name}.json")})),
    }
}

/// A DesignCraft document, packaged or JSON, by its content. The check reads the first MiB only.
fn is_native(bytes: &[u8]) -> bool {
    matches!(craft_file_formats::detect("", bytes), Some(craft_file_formats::Format::DesignCraft | craft_file_formats::Format::DesignCraftJson))
}

/// A file name with a DesignCraft document's extension.
fn native_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(craft_file_formats::from_extension(e), Some(craft_file_formats::Format::DesignCraft)))
}

/// The file an import reads: its name (for the preset's name and messages), its bytes, and whether it is a
/// document (by its extension or its content). A document is read whole, within the document size limit, since a JSON
/// document may name the fields the content check looks for past its first MiB; other files within the preset file
/// limit.
pub(super) fn import_source(p: &Value, cmd: &str) -> Result<(String, Vec<u8>, bool)> {
    let named = str_param(p, "name").map(str::to_owned);
    match (str_param(p, "path"), str_param(p, "base64")) {
        (Some(_), Some(_)) => Err(bad(cmd, "give `path` or `base64`, not both")),
        (None, Some(b)) => {
            let name = named.unwrap_or_default();
            let bytes = crate::cmd::base64_decode(b);
            let document = native_name(&name) || is_native(&bytes);
            Ok((name, bytes, document))
        }
        (Some(path), None) => {
            let whole = || crate::io::read_file(path).map_err(|e| bad(cmd, e));
            let (bytes, document) = if native_name(path) {
                (whole()?, true)
            } else {
                let head = crate::io::read_capped(path, MAX_FILE_BYTES).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
                let document = is_native(&head);
                if document && head.len() as u64 > MAX_FILE_BYTES { (whole()?, true) } else { (head, document) }
            };
            let file_name = Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);
            Ok((named.unwrap_or_else(|| file_name.to_owned()), bytes, document))
        }
        (None, None) => Err(bad(cmd, "give `path` or `base64`")),
    }
}

/// Refuses a preset file over the size limit, and one without the file name that names its preset.
pub(super) fn check_preset_file(cmd: &str, file_name: &str, bytes: &[u8]) -> Result<()> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(bad(cmd, format!("`{file_name}` is larger than a preset file may be ({} MB)", MAX_FILE_BYTES >> 20)));
    }
    if file_name.trim().is_empty() {
        return Err(bad(cmd, "give `name`, the file name: its stem names the preset"));
    }
    Ok(())
}

pub(super) fn on_conflict_param(p: &Value, cmd: &str) -> Result<OnConflict> {
    match p.get("onConflict") {
        None | Some(Value::Null) => Ok(OnConflict::default()),
        Some(v) => OnConflict::deserialize(v).map_err(|_| bad(cmd, "`onConflict` is rename, replace or skip")),
    }
}

/// The kind a preset file names in its `format`.
fn file_kind(cmd: &str, file_name: &str, bytes: &[u8]) -> Result<&'static dyn KindOps> {
    #[derive(Deserialize)]
    struct Envelope {
        format: String,
    }
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|e| bad(cmd, format!("`{file_name}` is not a preset file: {e}")))?;
    presets::kind(&envelope.format).ok_or_else(|| bad(cmd, format!("`{file_name}`: {}", presets::unknown_kind(&envelope.format))))
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "preset.import";
    let on_conflict = on_conflict_param(p, CMD)?;
    let into = into_param(p, CMD)?;
    let (file_name, bytes, document) = import_source(p, CMD)?;
    let given = match str_param(p, "kind") {
        Some(id) => Some(presets::kind(id).ok_or_else(|| bad(CMD, presets::unknown_kind(id)))?),
        None => None,
    };
    if document {
        let k = given.ok_or_else(|| bad(CMD, "give `kind`: a document can keep presets of several kinds"))?;
        let doc = crate::cmd::from_bytes(&bytes).map_err(|e| bad(CMD, format!("`{file_name}`: {e}")))?;
        let entries = doc.presets.get(k.id());
        if entries.is_empty() {
            return Err(bad(CMD, format!("`{file_name}` keeps no {}", k.label())));
        }
        return Ok(stored(k, to_json(CMD, &k.import(s, CMD, Incoming::Entries(entries), on_conflict, into)?)?));
    }
    check_preset_file(CMD, &file_name, &bytes)?;
    let k = match given {
        Some(k) => k,
        None => file_kind(CMD, &file_name, &bytes)?,
    };
    Ok(stored(k, to_json(CMD, &k.import(s, CMD, Incoming::File { name: &file_name, bytes: &bytes }, on_conflict, into)?)?))
}

/// The result of a command that stored presets of `kind`, with the kind's warning when this build
/// does nothing with them.
fn stored(kind: &dyn KindOps, result: Value) -> Value {
    with_warning(result, kind.no_effect().map(str::to_owned))
}

/// `result` with `warning`, when there is one, under the key `warning`.
pub(crate) fn with_warning(mut result: Value, warning: Option<String>) -> Value {
    if let (Some(w), Some(map)) = (warning, result.as_object_mut()) {
        map.insert("warning".into(), Value::String(w));
    }
    result
}
