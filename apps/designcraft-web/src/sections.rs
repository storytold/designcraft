//! Settings sections in the browser's local storage, as TOML text under `designcraft.section.<key>`: the named
//! presets (`designcraft_engine::presets::Place::Sections`) survive a reload, as the desktop app keeps them in files.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use craft_host::SectionStore;

/// The local storage key prefix of a section.
const PREFIX: &str = "designcraft.section.";
/// Added to a section's key for the text it held when that text no longer parsed.
const UNREADABLE: &str = ".unreadable";

/// Sections in local storage. Each section is read from storage once per page load and kept parsed in memory, since
/// the preset store reads the whole section for every preset it looks at. It holds no `Storage` handle (not `Send`):
/// each storage access looks storage up, and without storage (a private window that refuses it) a read finds nothing
/// and a write is kept for this page only.
#[derive(Default)]
pub(crate) struct LocalSections(Mutex<HashMap<String, Section>>);

/// A section as local storage held it at its first use, then as last written.
enum Section {
    Table(toml::Table),
    /// Text that doesn't parse: reads as absent, and is kept under the backup key before a write replaces it.
    Unreadable(String),
    Missing,
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn item(key: &str) -> String {
    format!("{PREFIX}{key}")
}

fn load(key: &str) -> Section {
    match storage().and_then(|storage| storage.get_item(&item(key)).ok().flatten()) {
        None => Section::Missing,
        Some(text) => match text.parse::<toml::Table>() {
            Ok(table) => Section::Table(table),
            Err(_) => Section::Unreadable(text),
        },
    }
}

/// Keeps a section's unreadable `text` under its backup key, unless a backup is already there, so a write doesn't
/// wipe every preset of every kind that a damaged section still holds.
fn keep_unreadable(storage: &web_sys::Storage, key: &str, text: &str) {
    let backup = format!("{}{UNREADABLE}", item(key));
    if matches!(storage.get_item(&backup), Ok(Some(_))) {
        return;
    }
    log::warn!("the settings section `{key}` in local storage no longer reads; its text is kept under `{backup}`");
    if storage.set_item(&backup, text).is_err() {
        log::warn!("could not keep the unreadable settings section `{key}` under `{backup}` (storage full or refused)");
    }
}

impl SectionStore for LocalSections {
    fn read(&self, key: &str) -> Option<toml::Table> {
        let mut sections = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match sections.entry(key.to_owned()).or_insert_with(|| load(key)) {
            Section::Table(table) => Some(table.clone()),
            Section::Unreadable(_) | Section::Missing => None,
        }
    }

    fn write(&self, key: &str, table: toml::Table) {
        let Ok(text) = toml::to_string(&table) else { return };
        let mut sections = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let old = sections.remove(key).unwrap_or_else(|| load(key));
        if let Some(storage) = storage() {
            if let Section::Unreadable(old) = &old {
                keep_unreadable(&storage, key, old);
            }
            if storage.set_item(&item(key), &text).is_err() {
                log::warn!("could not keep the settings section `{key}` in local storage (full or refused)");
            }
        }
        // Kept in memory also when storage refused it, so the rest of the page sees the change.
        sections.insert(key.to_owned(), Section::Table(table));
    }
}
