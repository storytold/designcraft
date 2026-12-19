//! Settings sections in the browser's local storage, as TOML text under `designcraft.section.<key>`: the named
//! presets (`designcraft_engine::presets::Place::Sections`) survive a reload, as the desktop app keeps them in files.

use craft_host::SectionStore;

/// The local storage key prefix of a section.
const PREFIX: &str = "designcraft.section.";

/// Sections in local storage. It holds no `Storage` handle (not `Send`): each read and write looks storage up, and
/// without storage (a private window that refuses it) a read finds nothing and a write is dropped.
pub(crate) struct LocalSections;

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

impl SectionStore for LocalSections {
    fn read(&self, key: &str) -> Option<toml::Table> {
        let text = storage()?.get_item(&format!("{PREFIX}{key}")).ok().flatten()?;
        // A section that no longer parses reads as absent; the next write replaces it.
        text.parse::<toml::Table>().ok()
    }

    fn write(&self, key: &str, table: toml::Table) {
        let Ok(text) = toml::to_string(&table) else { return };
        let Some(storage) = storage() else { return };
        if storage.set_item(&format!("{PREFIX}{key}"), &text).is_err() {
            log::warn!("could not keep the settings section `{key}` in local storage (full or refused)");
        }
    }
}
