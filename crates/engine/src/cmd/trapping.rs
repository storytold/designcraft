//! The trap presets of the active document (`crate::trapping`): list, save, duplicate, delete and
//! load them, each as one undo step.
//!
//! They are entries of preset kind `trap`, so `preset.*` with `kind: "trap"` reaches them too. These
//! commands add what a trap preset needs beyond that: `[Default]` is edited in place, a new preset
//! starts from another one, and a deleted preset's pages get a replacement.

pub(super) mod assign;

use designcraft_doc::Document;
use designcraft_doc::presets::{PresetEntry, same_name};
use serde_json::{Map, Value, json};

use super::presets::{check_preset_file, import_source, name_param, names_param, on_conflict_param, to_json};
use super::{CommandSpec, always, bad, cmd, has_doc, str_param};
use crate::presets::{self, Incoming, PresetKind as _, Source, decode, document_name, free_name};
use crate::trapping::{self, DEFAULT, NO_TRAP, TrapSettings};
use crate::{Result, Session};

const SAVE: &str = "trap.presetSave";
const DUPLICATE: &str = "trap.presetDuplicate";
const DELETE: &str = "trap.presetDelete";
const LOAD: &str = "trap.presetLoad";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "trap.status", "Trapping Status", [], None,
        "{} → {engine: none|builtIn (what traps separated output: `none` means trap presets are saved but change no output), presets: how many the active document has of its own, unreadable?: how many more it holds that this version can't read}",
        always, |s, _| {
            let presets = s.active().map_or(0, |st| trapping::rows(&st.doc).iter().filter(|r| !r.built_in).count());
            let unreadable = s.active().map_or(0, |st| trapping::unreadable(&st.doc));
            let mut status = json!({"engine": if trapping::AVAILABLE { "builtIn" } else { "none" }, "presets": presets});
            if unreadable > 0 {
                status["unreadable"] = json!(unreadable);
            }
            Ok(status)
        }),
        cmd!(query "trap.presets", "Trap Presets", [], None,
        "{} → [{name, source: builtIn|document, overridden?: true (the document has its own settings for `[Default]`), unreadable?: true (it has some that this version can't read, so `settings` are the built-in ones; trap.presetReset removes them), used: how many pages it is assigned to, summary: [text], settings}]: `[Default]`, `[No Trap Preset]`, then the document's trap presets",
        has_doc, |s, _| {
            let doc = &s.doc()?.doc;
            let usage = trapping::Usage::of(doc);
            Ok(Value::Array(trapping::rows(doc).iter().map(|r| row(&usage, r)).collect()))
        }),
        cmd!(query "trap.presetUnused", "Unused Trap Presets", [], None,
        "{} → [names]: the document's trap presets that no page uses; the built-ins are left out",
        has_doc, |s, _| Ok(json!(trapping::unused(&s.doc()?.doc)))),
        cmd!(
            "trap.presetSave",
            "Save Trap Preset",
            [],
            None,
            "{name, settings?: {widthDefault?, widthBlack? (pt, 0–100; 0: no such trap), joinStyle?: miter|round|bevel, endStyle?: miter|overlap, placement?: center|choke|spread|neutralDensity, objectsToImages?, imagesToImages?, imagesInternally?, oneBitImages?: bool, step?, blackColor? (%, 1–100), blackDensity? (0.001–10), slidingTrap?, colorReduction? (%, 0–100)}, newName?, basedOn?: preset name (default `[Default]`, or its built-in settings when this version can't read the document's own), replace?: bool = true} → {name, warnings?}: changes the given settings of a trap preset of the document, and its name with `newName`; pages assigned to it follow. A name the document doesn't have makes a preset with the settings of `basedOn`. `[Default]` takes settings of its own in this document but keeps its name; `[No Trap Preset]` can't be changed. `replace: false` refuses a name that exists",
            has_doc,
            save
        ),
        cmd!(
            "trap.presetDuplicate",
            "Duplicate Trap Preset",
            [],
            None,
            "{name, newName?} → {name, warnings?}: copies a trap preset in the document, named `<name> copy`, `<name> copy 2`… unless `newName` is given; a copy of a built-in is named `Trap Preset 1`, `Trap Preset 2`…",
            has_doc,
            duplicate
        ),
        cmd!(
            "trap.presetDelete",
            "Delete Trap Presets",
            [],
            None,
            "{names: [string], replacement?: preset name} → {deleted, reassigned: how many pages}: deletes trap presets of the document; pages assigned to them get `replacement`, which a preset in use needs. Nothing is deleted when a name is missing or built-in",
            has_doc,
            delete
        ),
        cmd!(
            "trap.presetLoad",
            "Load Trap Presets",
            [],
            None,
            "{path?|base64?, name? (the file name; a preset file's stem names its preset), onConflict?: rename|replace|skip = rename, dryRun?: bool} → {kind, added, replaced, renamed: [{from, to}], skipped, unchanged, errors: [{name, message}], warnings?}: adds the trap presets a DesignCraft document keeps, or the one in a preset file (.json), to the active document. The built-ins aren't loaded: a document's own `[Default]` is skipped, and a warning says so. IDML trap presets aren't read. A preset of the document that this version can't read is never replaced: the incoming one takes another name, or is left out with `skip`. `dryRun: true` loads nothing and returns {conflicts: [names]}, the names the active document has with other settings",
            has_doc,
            load
        ),
        cmd!(
            "trap.presetReset",
            "Reset Default Trap Preset",
            [],
            None,
            "{} → {}: `[Default]` has its built-in settings again in the active document",
            has_doc,
            |s, _| {
                if trapping::entry(&s.doc()?.doc, DEFAULT).is_some() {
                    s.edit(|d, _| Ok(d.presets.remove(TrapSettings::ID, DEFAULT)))?;
                    s.presets_changed();
                }
                Ok(json!({}))
            }
        ),
    ]
}

fn row(usage: &trapping::Usage, r: &trapping::Row) -> Value {
    let summary: Vec<String> = r.settings.summary().into_iter().map(|(label, value)| format!("{label}: {value}")).collect();
    let mut v = json!({
        "name": r.name,
        "source": if r.built_in { Source::BuiltIn } else { Source::Document },
        "used": usage.pages(&r.name),
        "summary": summary,
        "settings": r.settings,
    });
    if r.overridden {
        v["overridden"] = json!(true);
    }
    if r.unreadable {
        v["unreadable"] = json!(true);
    }
    v
}

/// `result` with the warning that nothing traps yet, while that is so.
fn saved(mut result: Value) -> Value {
    if !trapping::AVAILABLE {
        warn(&mut result, trapping::UNAVAILABLE.to_owned());
    }
    result
}

fn warn(result: &mut Value, warning: String) {
    if let Some(map) = result.as_object_mut()
        && let Some(list) = map.entry("warnings").or_insert_with(|| json!([])).as_array_mut()
    {
        list.push(json!(warning));
    }
}

/// `name` as the name of a new preset of `doc`, or of its preset `from` renamed: free, and not a
/// built-in's.
fn own_name(doc: &Document, cmd: &str, name: &str, from: Option<&str>) -> Result<String> {
    let name = document_name::<TrapSettings>(name).map_err(|e| bad(cmd, e))?;
    if trapping::is_builtin(&name) {
        return Err(bad(cmd, format!("`{name}` is a built-in preset")));
    }
    match trapping::entry(doc, &name) {
        Some(e) if from.is_none_or(|from| !same_name(&e.name, from)) => Err(bad(cmd, format!("the document has a preset named `{}`", e.name))),
        _ => Ok(name),
    }
}

/// Preset `name` of `doc` with its settings, for a command that reads them: its name as stored, or
/// as a built-in spells it. An entry this build can't read is refused, the document's own
/// `[Default]` too: it is never replaced, and nothing is made from it. What a file stores under
/// `[No Trap Preset]` never counts.
fn stored(doc: &Document, cmd: &str, name: &str) -> Result<(String, TrapSettings)> {
    let builtin = trapping::builtin_name(name);
    let entry = trapping::entry(doc, name).filter(|_| builtin != Some(NO_TRAP));
    match (entry, builtin) {
        (Some(e), _) => decode(&e.settings)
            .map(|settings| (builtin.unwrap_or(&e.name).to_owned(), settings))
            .ok_or_else(|| bad(cmd, format!("the document's preset `{}` can't be read; it may come from a newer DesignCraft", e.name))),
        (None, Some(builtin)) => Ok((builtin.to_owned(), TrapSettings::default())),
        (None, None) => Err(bad(cmd, format!("the document has no trap preset `{}`", name.trim()))),
    }
}

/// The name of preset `name` of `doc`, for a command that gives the preset to pages. A built-in
/// needs its name only, whatever the document stores under it; a preset of the document must be
/// one this build can read ([`stored`]).
fn assignable(doc: &Document, cmd: &str, name: &str) -> Result<String> {
    match trapping::builtin_name(name) {
        Some(builtin) => Ok(builtin.to_owned()),
        None => stored(doc, cmd, name).map(|(name, _)| name),
    }
}

/// `base` with the fields `given` names changed, checked.
fn merged(cmd: &str, base: &TrapSettings, given: &Map<String, Value>) -> Result<TrapSettings> {
    let mut fields = match serde_json::to_value(base) {
        Ok(Value::Object(fields)) => fields,
        Ok(_) => Map::new(),
        Err(e) => return Err(bad(cmd, e.to_string())),
    };
    for (key, value) in given {
        match fields.get_mut(key) {
            Some(field) => *field = value.clone(),
            None => return Err(bad(cmd, format!("trap presets have no setting `{key}`"))),
        }
    }
    let mut settings: TrapSettings = serde_json::from_value(Value::Object(fields)).map_err(|e| bad(cmd, format!("bad `settings`: {e}")))?;
    settings.check().map_err(|e| bad(cmd, e))?;
    Ok(settings)
}

/// Puts `settings` into the document as preset `name`, in place of the preset `from` when it had
/// another name; one undo step named `label`.
fn put(s: &mut Session, cmd: &str, from: Option<&str>, name: &str, settings: &TrapSettings, label: &'static str) -> Result<()> {
    let settings = serde_json::to_value(settings).map_err(|e| bad(cmd, e.to_string()))?;
    s.edit(|d, _| {
        if let Some(from) = from.filter(|from| *from != name) {
            d.presets.rename(TrapSettings::ID, from, name);
            trapping::rename_assigned(d, from, name);
        }
        d.presets.put(TrapSettings::ID, PresetEntry { name: name.to_owned(), settings });
        Ok(())
    })?;
    s.step_label = Some(label);
    s.presets_changed();
    Ok(())
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let name = name_param(p, SAVE, "name")?.trim();
    let none = Map::new();
    let given = match p.get("settings") {
        None | Some(Value::Null) => &none,
        Some(Value::Object(given)) => given,
        Some(_) => return Err(bad(SAVE, "`settings` is an object of settings")),
    };
    let new_name = str_param(p, "newName");
    let based_on = str_param(p, "basedOn");
    let replace = super::bool_or(p, "replace", true);
    let doc = &s.doc()?.doc;
    let exists = trapping::is_builtin(name) || trapping::entry(doc, name).is_some();
    if !exists {
        if new_name.is_some() {
            return Err(bad(SAVE, format!("the document has no trap preset `{name}` to rename")));
        }
        let name = own_name(doc, SAVE, name, None)?;
        let base = match based_on {
            Some(name) => stored(doc, SAVE, name)?.1,
            // The built-in settings when the document's own can't be read.
            None => trapping::settings(doc, DEFAULT).unwrap_or_default(),
        };
        let settings = merged(SAVE, &base, given)?;
        put(s, SAVE, None, &name, &settings, "Create Trap Preset")?;
        return Ok(saved(json!({"name": name})));
    }
    if !replace {
        // Says why: a built-in's name, or one the document has.
        own_name(doc, SAVE, name, None)?;
    }
    if same_name(name, NO_TRAP) {
        return Err(bad(SAVE, format!("\"{NO_TRAP}\" can't be changed")));
    }
    if based_on.is_some() {
        return Err(bad(SAVE, format!("`basedOn` is for a new preset, and `{name}` exists")));
    }
    let (from, before) = stored(doc, SAVE, name)?;
    let to = match new_name {
        None => from.clone(),
        Some(n) if same_name(&from, DEFAULT) => {
            if !same_name(n.trim(), DEFAULT) {
                return Err(bad(SAVE, format!("the name of {DEFAULT} can't change")));
            }
            from.clone()
        }
        Some(n) => own_name(doc, SAVE, n, Some(&from))?,
    };
    let settings = merged(SAVE, &before, given)?;
    if settings != before || to != from {
        put(s, SAVE, Some(&from), &to, &settings, "Edit Trap Preset")?;
    }
    Ok(saved(json!({"name": to})))
}

fn duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = &s.doc()?.doc;
    let (from, settings) = stored(doc, DUPLICATE, name_param(p, DUPLICATE, "name")?)?;
    let name = match str_param(p, "newName") {
        Some(n) => own_name(doc, DUPLICATE, n, None)?,
        None if trapping::is_builtin(&from) => trapping::new_name(doc),
        None => free_name(&from, "copy", |n| trapping::entry(doc, n).is_some())
            .ok_or_else(|| bad(DUPLICATE, format!("no free name for a copy of `{from}`")))?,
    };
    put(s, DUPLICATE, None, &name, &settings, "Duplicate Trap Preset")?;
    Ok(saved(json!({"name": name})))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = &s.doc()?.doc;
    let mut names: Vec<String> = Vec::new();
    for name in names_param(p, DELETE)? {
        if let Some(builtin) = trapping::builtin_name(&name) {
            return Err(bad(DELETE, format!("\"{builtin}\" is built in")));
        }
        // The stored spelling; an entry this build can't read can be deleted too.
        let entry = trapping::entry(doc, &name).ok_or_else(|| bad(DELETE, format!("the document has no trap preset `{}`", name.trim())))?;
        if !names.contains(&entry.name) {
            names.push(entry.name.clone());
        }
    }
    let replacement = match str_param(p, "replacement") {
        None => None,
        Some(r) => {
            let r = assignable(doc, DELETE, r)?;
            if names.contains(&r) {
                return Err(bad(DELETE, format!("the replacement `{r}` is one of the presets to delete")));
            }
            Some(r)
        }
    };
    if replacement.is_none()
        && let Some((name, pages)) = names.iter().map(|n| (n, trapping::assigned_pages(doc, n))).find(|(_, pages)| !pages.is_empty())
    {
        return Err(bad(DELETE, format!("{}; give a `replacement`", trapping::in_use(name, &pages))));
    }
    let reassigned = s.edit(|d, _| {
        let mut reassigned = 0;
        for name in &names {
            if let Some(to) = &replacement {
                reassigned += trapping::rename_assigned(d, name, to);
            }
            d.presets.remove(TrapSettings::ID, name);
        }
        Ok(reassigned)
    })?;
    s.presets_changed();
    Ok(json!({"deleted": names, "reassigned": reassigned}))
}

const IDML: &str = "IDML trap presets aren't read";

fn idml_name(name: &str) -> bool {
    std::path::Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("idml"))
}

fn load(s: &mut Session, p: &Value) -> Result<Value> {
    // Before the file is read: the answer is the same whatever is in it.
    if ["path", "name"].into_iter().filter_map(|key| str_param(p, key)).any(idml_name) {
        return Err(bad(LOAD, IDML));
    }
    let on_conflict = on_conflict_param(p, LOAD)?;
    let dry_run = super::bool_or(p, "dryRun", false);
    let (file_name, bytes, document) = import_source(p, LOAD)?;
    if designcraft_idml::is_idml(&bytes) {
        return Err(bad(LOAD, IDML));
    }
    let kind = presets::kind(TrapSettings::ID).ok_or_else(|| bad(LOAD, presets::unknown_kind(TrapSettings::ID)))?;
    let mut left_out: Vec<String> = Vec::new();
    let report = if document {
        let source = super::from_bytes(&bytes).map_err(|e| bad(LOAD, format!("`{file_name}`: {e}")))?;
        let (builtins, own): (Vec<PresetEntry>, Vec<PresetEntry>) =
            source.presets.get(TrapSettings::ID).iter().cloned().partition(|e| trapping::is_builtin(&e.name));
        if builtins.is_empty() && own.is_empty() {
            return Err(bad(LOAD, "No trap presets in that file"));
        }
        if dry_run {
            return Ok(json!({"conflicts": kind.conflicts(s, LOAD, Incoming::Entries(&own))?}));
        }
        left_out.extend(builtins.into_iter().map(|e| e.name));
        kind.import(s, LOAD, Incoming::Entries(&own), on_conflict, Source::Document)?
    } else {
        check_preset_file(LOAD, &file_name, &bytes)?;
        let stem = std::path::Path::new(&file_name).file_stem().and_then(|n| n.to_str()).unwrap_or_default();
        if dry_run {
            let own = !trapping::is_builtin(stem);
            let conflicts = if own { kind.conflicts(s, LOAD, Incoming::File { name: &file_name, bytes: &bytes })? } else { Vec::new() };
            return Ok(json!({"conflicts": conflicts}));
        }
        if trapping::is_builtin(stem) {
            left_out.push(stem.trim().to_owned());
            kind.import(s, LOAD, Incoming::Entries(&[]), on_conflict, Source::Document)?
        } else {
            kind.import(s, LOAD, Incoming::File { name: &file_name, bytes: &bytes }, on_conflict, Source::Document)?
        }
    };
    let mut result = saved(to_json(LOAD, &report)?);
    for name in left_out {
        if let Some(skipped) = result["skipped"].as_array_mut() {
            skipped.push(json!(name));
        }
        warn(&mut result, format!("{name} is not loaded"));
    }
    Ok(result)
}
