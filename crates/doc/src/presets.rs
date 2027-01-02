//! Named presets kept in a document, by preset kind (`designcraft_engine::presets`), so a
//! document carries the presets it was made with to another machine. Only kinds that travel use
//! it; kinds with a document model of their own (stroke styles, mojikumi sets) keep that model.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One preset in a document: its name and its settings as the kind serialises them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PresetEntry {
    pub name: String,
    pub settings: Value,
}

/// A document's presets, keyed by kind id, each list in stored order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DocPresets(pub BTreeMap<String, Vec<PresetEntry>>);

/// What preset names are compared by: without spaces around them and ignoring case (Unicode
/// lowercase, as the user preset folders compare them). A damaged file can store a name with spaces.
pub fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Whether `a` and `b` name the same preset ([`name_key`]).
pub fn same_name(a: &str, b: &str) -> bool {
    name_key(a) == name_key(b)
}

impl DocPresets {
    pub fn is_empty(&self) -> bool {
        self.0.values().all(Vec::is_empty)
    }

    /// The entries of `kind`, in stored order.
    pub fn get(&self, kind: &str) -> &[PresetEntry] {
        self.0.get(kind).map(Vec::as_slice).unwrap_or_default()
    }

    /// Adds `entry` to `kind`, replacing an entry of the same name ([`same_name`]) in place (it
    /// takes the new spelling); a new name is appended.
    pub fn put(&mut self, kind: &str, entry: PresetEntry) {
        let list = self.0.entry(kind.to_owned()).or_default();
        match list.iter_mut().find(|e| same_name(&e.name, &entry.name)) {
            Some(slot) => *slot = entry,
            None => list.push(entry),
        }
    }

    /// Removes the entry of `kind` of the same name ([`same_name`]), and returns it. A kind
    /// left without entries is dropped.
    ///
    /// A damaged file can hold several entries of one name: all of them go, so that none takes the
    /// place of the first, which is the one returned.
    pub fn remove(&mut self, kind: &str, name: &str) -> Option<PresetEntry> {
        let list = self.0.get_mut(kind)?;
        let at = list.iter().position(|e| same_name(&e.name, name))?;
        let entry = list.remove(at);
        list.retain(|e| !same_name(&e.name, name));
        if list.is_empty() {
            self.0.remove(kind);
        }
        Some(entry)
    }

    /// Gives every entry of `kind` named `from` the name `to`, which no other entry may have.
    /// Returns whether there was one.
    pub fn rename(&mut self, kind: &str, from: &str, to: &str) -> bool {
        let mut renamed = false;
        for entry in self.0.get_mut(kind).into_iter().flatten().filter(|e| same_name(&e.name, from)) {
            to.clone_into(&mut entry.name);
            renamed = true;
        }
        renamed
    }
}
