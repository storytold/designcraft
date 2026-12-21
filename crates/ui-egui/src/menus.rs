//! The menu bar tree (InDesign order), UI-only commands, keyboard shortcuts and Quick Apply.

use serde_json::{Value, json};

use crate::{DesignApp, ScreenMode};

mod bar;
mod context;
mod export;
mod invoke;
mod keys;
mod model;
mod quick_apply;
pub(crate) mod run;
pub(crate) mod spelling;
mod state;
mod tables;
mod tree;
mod ui_commands;
pub(crate) mod window_fields;

#[cfg(test)]
use bar::menu_bar_submenu;
/// A label as a framework menu row takes it: `&` doubled, since a single one marks the row's mnemonic.
pub(crate) use bar::row_label;
pub use bar::{menu_bar, menu_button};
#[cfg(test)]
use context::{CONTEXT_CANVAS, CONTEXT_FITTING, CONTEXT_OBJECT, CONTEXT_OBJECT_TAIL, CONTEXT_TEXT, CONTEXT_TEXT_FRAME, context_parse};
pub use context::{ContextMenu, ContextPlace, context_menu};
pub(crate) use export::{export_epub, export_images, export_pdf, image_labels, print_booklet};
pub use invoke::{activate, activate_native, close_document};
#[cfg(not(target_arch = "wasm32"))]
pub use keys::paste_chord_command;
pub use keys::{forwarded_shortcuts, shortcuts, window_escape};
pub(crate) use model::{MenuModel, edit_menu_commands, with_menu_commands};
pub use model::{SHOW_ALL_MENU_ITEMS, is_menu_command, item_state, model, refresh_model, run_menu_command};
#[cfg(test)]
use quick_apply::palette_entries;
#[cfg(not(target_arch = "wasm32"))]
pub use quick_apply::quick_apply_catalog;
pub use quick_apply::{QuickItem, QuickType, command_search, palette, quick_apply_items, shown_types};
#[cfg(test)]
use quick_apply::{picked_run, quick_commands, style_command};
pub use run::run_ui;
pub(crate) use run::{LossyAnswer, LossySave, answer_idml_loss, save_then};
pub use spelling::SpellingContext;
pub(crate) use spelling::prepare_context as prepare_spelling_context;
pub use state::{
    checked, default_shortcut, enabled, menu_enabled, native_key_equivalent, native_menu_enabled, shortcut_label, shortcut_of, shortcut_text,
    tool_shortcut_label,
};
pub use tables::{CLASSIC_GROUPS, MENUS, TYPOGRAPHY_GROUPS, WORKSPACES, workspace_groups};
pub use tree::{
    APPEARANCE, AppMenuItem, MAC_APP_MENU, OPEN_RECENT, all_menu_items, appearance_items, has_shown_item, menu_key, menu_tree, native_label,
    native_menu_tree, recent_items, recent_label,
};
pub use ui_commands::{CJK_ONLY, UI_COMMANDS, shown, ui_label};

/// A menu entry, shared by the in-window menu bar and the native macOS menu.
#[derive(Clone, Debug)]
pub enum Item {
    Sep,
    Sub(String, Vec<Item>),
    Cmd { label: String, id: String, params: Value, shortcut: Option<&'static str> },
}

fn cmd_item(id: &str, params: Value) -> Item {
    let (label, shortcut) = match ui_label(id) {
        Some((l, sc)) => (l.to_string(), sc),
        None => match designcraft_engine::find_command(id) {
            Some(c) => (c.label.to_string(), c.shortcut),
            None => (id.to_string(), None),
        },
    };
    Item::Cmd { label, id: id.to_string(), params, shortcut }
}

#[cfg(test)]
mod save_format_tests;
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod swedish_tests {
    use super::*;

    fn assert_interface_translates_every_menu_label(lang: &str, expected_file: &str, has_entry: fn(&str) -> bool) {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        run_ui(&mut app, "app.language", &json!({"lang": lang})).unwrap().unwrap();
        assert_eq!(app.ui.language, lang);
        assert_eq!(checked(&app, "app.language", &json!({"lang": lang})), Some(true));
        assert_eq!(crate::i18n::tr(lang, "File"), expected_file);
        // Every menu title, item and submenu has a catalog entry.
        let mut untranslated = Vec::new();
        for (title, entries) in menu_tree() {
            let mut labels = vec![title.to_string()];
            let mut stack: Vec<&Item> = entries.iter().collect();
            while let Some(entry) = stack.pop() {
                match entry {
                    Item::Sub(label, children) => {
                        labels.push(label.clone());
                        stack.extend(children.iter());
                    }
                    // Language and theme names are proper names, not interface text.
                    Item::Cmd { label, id, .. } if id != "app.language" && id != "window.theme" => labels.push(label.clone()),
                    _ => {}
                }
            }
            // Languages like Swedish share many words with English ("Layout", "Cyan"), so look for a catalog entry.
            let size = |l: &str| l.strip_suffix(" pt").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            untranslated.extend(labels.into_iter().filter(|l| l.chars().any(char::is_alphabetic) && !size(l) && !has_entry(l)));
        }
        assert!(untranslated.is_empty(), "untranslated {lang} menu labels: {untranslated:?}");
    }

    #[test]
    fn swedish_interface_is_selectable_and_translates_every_menu_label() {
        assert_interface_translates_every_menu_label("sv", "Arkiv", crate::i18n::swedish_has);
    }

    #[test]
    fn hebrew_interface_is_selectable_and_translates_every_menu_label() {
        assert_interface_translates_every_menu_label("he", "קובץ", crate::i18n::hebrew_has);
    }
}
