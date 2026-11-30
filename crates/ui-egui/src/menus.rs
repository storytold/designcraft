//! The menu bar tree (InDesign order), UI-only commands, keyboard shortcuts and Quick Apply.

use serde_json::{Value, json};

use crate::{DesignApp, ScreenMode};

mod bar;
mod context;
mod export;
mod invoke;
mod keys;
mod quick_apply;
pub(crate) mod run;
mod state;
mod tables;
mod tree;
mod ui_commands;

/// A label as a framework menu row takes it: `&` doubled, since a single one marks the row's mnemonic.
pub(crate) use bar::row_label;
pub use bar::{menu_bar, menu_button};
#[cfg(test)]
use bar::{menu_bar_submenu, menu_column};
#[cfg(test)]
use context::{CONTEXT_CANVAS, CONTEXT_GRAPHIC_FRAME, CONTEXT_OBJECT, CONTEXT_OBJECT_TAIL, CONTEXT_TEXT, CONTEXT_TEXT_FRAME, context_parse};
pub use context::{ContextMenu, ContextPlace, context_menu};
pub(crate) use export::{export_epub, export_pdf};
pub use invoke::{activate, activate_native, close_document};
#[cfg(not(target_arch = "wasm32"))]
pub use keys::paste_chord_command;
pub use keys::{forwarded_shortcuts, shortcuts, window_escape};
#[cfg(not(target_arch = "wasm32"))]
pub use quick_apply::quick_apply_catalog;
pub use quick_apply::{QuickItem, command_search, palette, quick_apply_items};
#[cfg(test)]
use quick_apply::{picked_run, quick_commands, style_command};
pub use run::run_ui;
pub(crate) use run::{LossyAnswer, LossySave, answer_idml_loss, save_then};
pub use state::{
    checked, default_shortcut, enabled, menu_enabled, native_key_equivalent, native_menu_enabled, shortcut_label, shortcut_of, shortcut_text,
    tool_shortcut_label,
};
pub use tables::{CLASSIC_GROUPS, MENUS, TYPOGRAPHY_GROUPS, WORKSPACE_OPEN_PANELS, WORKSPACES, workspace_open_panel};
pub use tree::{
    AppMenuItem, MAC_APP_MENU, OPEN_RECENT, all_menu_items, has_shown_item, menu_key, menu_tree, native_label, native_menu_tree, recent_items,
    recent_label,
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

    #[test]
    fn swedish_interface_is_selectable_and_translates_every_menu_label() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        run_ui(&mut app, "app.language", &json!({"lang": "sv"})).unwrap().unwrap();
        assert_eq!(app.ui.language, "sv");
        assert_eq!(checked(&app, "app.language", &json!({"lang": "sv"})), Some(true));
        assert_eq!(crate::i18n::tr("sv", "File"), "Arkiv");
        // Every menu title, item and submenu has a Swedish entry.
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
                    Item::Cmd { label, id, .. } if id != "app.language" => labels.push(label.clone()),
                    _ => {}
                }
            }
            // Swedish shares many words with English ("Layout", "Cyan"), so look for a catalog entry.
            let size = |l: &str| l.strip_suffix(" pt").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            untranslated.extend(labels.into_iter().filter(|l| l.chars().any(char::is_alphabetic) && !size(l) && !crate::i18n::swedish_has(l)));
        }
        assert!(untranslated.is_empty(), "untranslated Swedish menu labels: {untranslated:?}");
    }
}

#[cfg(test)]
mod spanish_tests {
    use super::*;

    #[test]
    fn spanish_interface_is_selectable_and_translates_every_menu_label() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        run_ui(&mut app, "app.language", &json!({"lang": "es"})).unwrap().unwrap();
        assert_eq!(app.ui.language, "es");
        assert_eq!(checked(&app, "app.language", &json!({"lang": "es"})), Some(true));
        assert_eq!(crate::i18n::tr("es", "File"), "Archivo");
        // Every menu title, item and submenu has a Spanish entry, in the catalog or in the shared
        // table's Spanish column (Spanish uses both, as French does).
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
                    Item::Cmd { label, id, .. } if id != "app.language" => labels.push(label.clone()),
                    _ => {}
                }
            }
            // Spanish shares words with English ("Layout", "Color"), so look for a catalog entry.
            let size = |l: &str| l.strip_suffix(" pt").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            untranslated.extend(labels.into_iter().filter(|l| l.chars().any(char::is_alphabetic) && !size(l) && !crate::i18n::spanish_has(l)));
        }
        assert!(untranslated.is_empty(), "untranslated Spanish menu labels: {untranslated:?}");
    }

    #[test]
    fn two_commands_in_the_same_menu_never_read_the_same_in_spanish() {
        // The Type menu offers `Hair Space` and `Thin Space`, which insert U+200A and U+2009, and the
        // Symbols menu offers the trademark and the registered trademark. Two options in the same list
        // reading the same leaves the user unable to say which character a command will insert.
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        run_ui(&mut app, "app.language", &json!({"lang": "es"})).unwrap().unwrap();
        let norm = |l: &str| l.trim().to_lowercase();
        let mut clashes = Vec::new();
        let tree = menu_tree();
        let mut menus: Vec<Vec<String>> = vec![tree.iter().map(|(t, _)| t.to_string()).collect()];
        let top: Vec<&Item> = tree.iter().flat_map(|(_, e)| e.iter()).collect();
        let mut stack: Vec<Vec<&Item>> = vec![top];
        while let Some(entries) = stack.pop() {
            let mut labels = Vec::new();
            for entry in entries {
                match entry {
                    Item::Sub(label, children) => {
                        labels.push(label.clone());
                        stack.push(children.iter().collect());
                    }
                    Item::Cmd { label, .. } => labels.push(label.clone()),
                    _ => {}
                }
            }
            menus.push(labels);
        }
        for labels in menus {
            let mut seen: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            for label in labels {
                let spanish = crate::i18n::tr("es", &label).to_string();
                if !spanish.chars().any(char::is_alphabetic) {
                    continue;
                }
                match seen.get(&norm(&spanish)) {
                    Some(other) if norm(other) != norm(&label) => {
                        clashes.push((spanish.clone(), other.clone(), label.clone()));
                    }
                    Some(_) => {}
                    None => {
                        seen.insert(norm(&spanish), label.clone());
                    }
                }
            }
        }
        assert!(clashes.is_empty(), "two commands in one Spanish menu read the same: {clashes:?}");
    }
}
