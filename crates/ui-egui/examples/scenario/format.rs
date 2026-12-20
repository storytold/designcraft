//! Scenario files: one TOML file per acceptance id, plus `_setups.toml` and `_setups.*.toml` with
//! the named setups of their folder. The format is described in `scenarios/README.md`.

use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct Scenario {
    pub id: String,
    pub title: String,
    pub features: Vec<String>,
    pub observed_by: Vec<String>,
    pub setup: Option<String>,
    pub steps: Vec<Value>,
    pub not_scriptable: Option<String>,
    pub differs_live: Option<String>,
    pub differs_later: Option<String>,
    pub file: PathBuf,
    /// Top-level keys the format doesn't know (a misspelt `[[steps]]` would otherwise load as no steps).
    pub unknown_keys: Vec<String>,
}

impl Scenario {
    /// The package part of the id: `TBL-P05` of `TBL-P05-S01`.
    pub fn package(&self) -> String {
        match self.id.rsplit_once('-') {
            Some((pkg, s)) if s.starts_with('S') => pkg.to_string(),
            _ => self.id.clone(),
        }
    }
}

/// Named setups: each a list of steps.
pub type Setups = BTreeMap<String, Vec<Value>>;

/// Whether `f` is a setups file: `_setups.toml` or `_setups.<anything>.toml`. These are never
/// parsed as scenarios.
fn is_setups(f: &Path) -> bool {
    f.file_name().and_then(|n| n.to_str()).is_some_and(|n| n == "_setups.toml" || (n.starts_with("_setups.") && n.ends_with(".toml")))
}

/// The setups files of folder `dir`, sorted.
fn setups_in(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|f| f.is_file() && is_setups(f))
        .collect();
    out.sort();
    Ok(out)
}

/// The scenarios in `paths` (files, or folders whose `*.toml` files are read), sorted by id, and
/// the setups of every folder involved (`_setups.toml` and `_setups.*.toml`, merged; a setup name
/// defined twice is an error).
pub fn load(paths: &[PathBuf]) -> Result<(Vec<Scenario>, Setups), String> {
    let mut files = Vec::new();
    let mut setup_files = Vec::new();
    for p in paths {
        if p.is_dir() {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(p)
                .map_err(|e| format!("{}: {e}", p.display()))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|f| f.extension().is_some_and(|x| x == "toml") && !is_setups(f))
                .collect();
            entries.sort();
            files.extend(entries);
            setup_files.extend(setups_in(p)?);
        } else if is_setups(p) {
            setup_files.push(p.clone());
        } else {
            let dir = p.parent().map(|d| if d.as_os_str().is_empty() { Path::new(".") } else { d }).unwrap_or(Path::new("."));
            setup_files.extend(setups_in(dir)?);
            files.push(p.clone());
        }
    }
    setup_files.sort();
    setup_files.dedup();
    files.dedup();
    let mut setups = Setups::new();
    let mut origin: BTreeMap<String, PathBuf> = BTreeMap::new();
    for f in &setup_files {
        let v = read_toml(f)?;
        let Value::Object(map) = v else { return Err(format!("{}: not a table", f.display())) };
        for (name, steps) in map {
            let Value::Array(steps) = steps else {
                return Err(format!("{}: setup `{name}` must be a list of steps ([[{name}]])", f.display()));
            };
            if let Some(first) = origin.get(&name) {
                return Err(format!("setup `{name}` is defined in both {} and {}", first.display(), f.display()));
            }
            origin.insert(name.clone(), f.clone());
            setups.insert(name, steps);
        }
    }
    let mut scenarios = files.iter().map(|f| parse(f)).collect::<Result<Vec<_>, _>>()?;
    scenarios.sort_by(|a, b| a.id.cmp(&b.id));
    Ok((scenarios, setups))
}

fn read_toml(f: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
    let v: toml::Value = toml::from_str(&text).map_err(|e| format!("{}: {e}", f.display()))?;
    serde_json::to_value(v).map_err(|e| format!("{}: {e}", f.display()))
}

fn parse(f: &Path) -> Result<Scenario, String> {
    let v = read_toml(f)?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let list = |k: &str| match v.get(k) {
        Some(Value::String(one)) => vec![one.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => vec![],
    };
    let id = s("id").ok_or_else(|| format!("{}: missing `id`", f.display()))?;
    let steps = match v.get("step") {
        Some(Value::Array(a)) => a.clone(),
        None => vec![],
        Some(_) => return Err(format!("{}: `step` must be a list of tables ([[step]])", f.display())),
    };
    const KNOWN: [&str; 10] = ["id", "title", "features", "observed_by", "setup", "step", "not_scriptable", "differs_live", "differs_later", "note"];
    let unknown_keys = v.as_object().into_iter().flatten().map(|(k, _)| k.clone()).filter(|k| !KNOWN.contains(&k.as_str())).collect();
    Ok(Scenario {
        title: s("title").unwrap_or_default(),
        features: list("features"),
        observed_by: list("observed_by"),
        setup: s("setup"),
        steps,
        not_scriptable: s("not_scriptable"),
        differs_live: s("differs_live"),
        differs_later: s("differs_later"),
        file: f.to_path_buf(),
        unknown_keys,
        id,
    })
}
