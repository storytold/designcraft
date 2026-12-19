//! Settings sections in the browser's local storage, as TOML text under `designcraft.section.<key>`: the named
//! presets (`designcraft_engine::presets::Place::Sections`) survive a reload, as the desktop app keeps them in files.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use craft_host::SectionStore;

/// The local storage key prefix of a section.
const PREFIX: &str = "designcraft.section.";
/// Added to a section's key for the text it held when that text no longer parsed.
const UNREADABLE: &str = ".unreadable";

/// Sections in local storage. The preset store reads the whole section for every preset it looks at, so each section
/// is kept parsed in memory beside the text it was parsed from; a read fetches the text again and parses it only when
/// it changed (another tab saved). It holds no `Storage` handle (not `Send`): each storage access looks storage up,
/// and without storage (a private window that refuses it) reads and writes stay in memory for this page.
#[derive(Default)]
pub(crate) struct LocalSections(Mutex<HashMap<String, Cached>>);

/// What a section reads as, and the local storage text that was current when it was set (`None`: no item, or no
/// storage). While storage still holds that text, reads return `table`: also a table this page couldn't write.
struct Cached {
    text: Option<String>,
    /// `None` for a missing section or text that doesn't parse.
    table: Option<toml::Table>,
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn item(key: &str) -> String {
    format!("{PREFIX}{key}")
}

/// Keeps a section's unreadable `text` under its backup key, unless a backup is already there, so a write doesn't
/// wipe every preset of every kind that a damaged section still holds. Returns whether a backup is there now.
fn keep_unreadable(storage: &web_sys::Storage, key: &str, text: &str) -> bool {
    let backup = format!("{}{UNREADABLE}", item(key));
    if matches!(storage.get_item(&backup), Ok(Some(_))) {
        return true;
    }
    log::warn!("the settings section `{key}` in local storage no longer reads; its text is kept under `{backup}`");
    storage.set_item(&backup, text).is_ok()
}

impl SectionStore for LocalSections {
    fn read(&self, key: &str) -> Option<toml::Table> {
        // `None`: no storage, so this page's copy is all there is.
        let text = storage().map(|storage| storage.get_item(&item(key)).ok().flatten());
        let mut sections = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cached) = sections.get(key)
            && text.as_ref().is_none_or(|text| *text == cached.text)
        {
            return cached.table.clone();
        }
        let text = text.flatten();
        let table = text.as_deref().and_then(|text| text.parse::<toml::Table>().ok());
        sections.insert(key.to_owned(), Cached { text, table: table.clone() });
        table
    }

    fn write(&self, key: &str, table: toml::Table) {
        let Ok(new_text) = toml::to_string(&table) else { return };
        let mut sections = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut text = sections.get(key).and_then(|cached| cached.text.clone());
        if let Some(storage) = storage() {
            let current = storage.get_item(&item(key)).ok().flatten();
            let unreadable = current.as_deref().filter(|old| old.parse::<toml::Table>().is_err());
            text = current.clone();
            if unreadable.is_some_and(|old| !keep_unreadable(&storage, key, old)) {
                // The next write tries again; until then this page reads its own copy.
                log::error!("could not back up the unreadable settings section `{key}` (storage full or refused); it is left as it is");
            } else if storage.set_item(&item(key), &new_text).is_ok() {
                text = Some(new_text);
            } else {
                log::warn!("could not keep the settings section `{key}` in local storage (full or refused)");
            }
        }
        // Kept in memory also when storage refused it, so the rest of the page sees the change.
        sections.insert(key.to_owned(), Cached { text, table: Some(table) });
    }
}
