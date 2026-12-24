//! Preferences kept in the browser's local storage, as the desktop app keeps `prefs.json` and
//! `ui.json`: the Preferences dialog's settings (Save documents as among them) and the interface
//! preferences (language, scale, workspaces) survive a reload.

use designcraft_engine::Prefs;
use designcraft_ui_egui::{ReadPreferences, UiState};

/// The local storage key.
pub(crate) const KEY: &str = "designcraft.prefs";

/// The preferences stored under [`KEY`]; `None` when there are none or they can't be read, and
/// the defaults apply. Fields a stored copy lacks (from an older version) take their defaults.
pub(crate) fn decode(stored: Option<&str>) -> Option<Prefs> {
    let mut prefs: Prefs = serde_json::from_str(stored?).ok()?;
    prefs.sanitize();
    Some(prefs)
}

/// The local storage key of the interface preferences (`UiState`, the `ui.json` shape).
pub(crate) const UI_KEY: &str = "designcraft.ui";

/// The interface preferences stored under [`UI_KEY`], read as the desktop app reads `ui.json`;
/// `None` when there are none or they can't be read, and the defaults apply.
pub(crate) fn decode_ui(stored: Option<&str>) -> Option<ReadPreferences> {
    UiState::read_preferences(stored?.as_bytes()).ok()
}

#[cfg(test)]
mod tests {
    use super::{KEY, UI_KEY, decode, decode_ui};
    use designcraft_engine::{Prefs, SaveFormat};

    #[test]
    fn stored_preferences_come_back_and_bad_ones_leave_the_defaults() {
        assert!(!KEY.is_empty());
        assert!(decode(None).is_none(), "nothing stored: defaults");
        assert!(decode(Some("not json")).is_none(), "unreadable: defaults");
        let old = decode(Some(r#"{"linkTextFiles": true}"#)).unwrap();
        assert!(old.link_text_files);
        assert_eq!(old.save_format, SaveFormat::Designcraft, "a field an older copy lacks takes its default");
        let prefs = Prefs { save_format: SaveFormat::Idml, ..Prefs::default() };
        let json = serde_json::to_string(&prefs).unwrap();
        assert_eq!(decode(Some(&json)).unwrap().save_format, SaveFormat::Idml);
    }

    #[test]
    fn stored_interface_preferences_come_back_and_bad_ones_give_defaults() {
        assert_ne!(KEY, UI_KEY, "the two kinds of preferences are stored apart");
        let mut ui = designcraft_ui_egui::UiState::default();
        ui.language = "de".into();
        let json = serde_json::to_string(&ui).unwrap();
        assert_eq!(decode_ui(Some(&json)).unwrap().ui.language, "de");
        assert!(decode_ui(None).is_none(), "nothing stored: defaults");
        assert!(decode_ui(Some("not json")).is_none(), "unreadable: defaults");
    }
}
