use super::*;
use crate::menus::run_ui;
use craft_ui::runtime::commands::{FirePhase, FireSource, Fired};
use serde_json::json;

fn app() -> DesignApp {
    DesignApp::new(designcraft_engine::Session::new(), crate::Services::default())
}

/// The menu model for the app's current state.
fn model<'a>(app: &'a mut DesignApp, ctx: &egui::Context) -> &'a Tracked<MenuBar> {
    refresh_model(app, ctx);
    source(app).expect("the model is built")
}

/// The ids of the items of the model's menu titled `title` (English), submenus included, in order.
fn item_ids(bar: &MenuBar, title: &str) -> Vec<String> {
    fn walk(nodes: &[Node], out: &mut Vec<String>) {
        for node in nodes {
            match node {
                Node::Item(item) => out.push(item.command.id.clone()),
                Node::Submenu { children, .. } => walk(children, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    if let Some(menu) = bar.menus.iter().find(|m| m.english.as_deref() == Some(title)) {
        walk(&menu.children, &mut out);
    }
    out
}

/// A menu row's fire reaches the command once: View › Rulers flips once (twice would leave it as it was), and the same
/// command fired by a key is left to the app's keymap.
#[test]
fn a_menu_row_fire_runs_its_command_once() {
    let mut app = app();
    app.run("file.newSample", json!({})).unwrap();
    let rulers = app.ui.rulers;
    let fire = |source| Fired::new(CommandRef::new("view.rulers"), source, FirePhase::Press, 0.0);
    app.run_fired(vec![fire(FireSource::Menu)]);
    assert_ne!(app.ui.rulers, rulers, "the menu row's fire ran View › Rulers once");
    app.run_fired(vec![fire(FireSource::Key)]);
    assert_ne!(app.ui.rulers, rulers, "a key's fire is the keymap's to run");
}

/// Edit › Menus hides Cut: the model leaves it out and ends Edit with Show All Menu Items, whose fired row brings Cut back
/// and drops itself.
#[test]
fn a_hidden_row_is_left_out_until_show_all_menu_items() {
    let mut app = app();
    let ctx = egui::Context::default();
    run_ui(&mut app, "window.hideMenuItem", &json!({"item": menu_key("Edit", "Cut")})).unwrap().unwrap();
    let edit = item_ids(model(&mut app, &ctx), "Edit");
    assert!(!edit.iter().any(|id| id == "edit.cut") && edit.iter().any(|id| id == "edit.copy"), "{edit:?}");
    assert_eq!(edit.last().map(String::as_str), Some(SHOW_ALL_MENU_ITEMS), "Show All Menu Items ends Edit: {edit:?}");
    assert!(!item_ids(model(&mut app, &ctx), "File").iter().any(|id| id == SHOW_ALL_MENU_ITEMS), "File hides nothing");
    app.run_fired(vec![Fired::new(CommandRef::new(SHOW_ALL_MENU_ITEMS), FireSource::Menu, FirePhase::Press, 0.0)]);
    let edit = item_ids(model(&mut app, &ctx), "Edit");
    assert!(edit.iter().any(|id| id == "edit.cut"), "Cut is back: {edit:?}");
    assert!(!edit.iter().any(|id| id == SHOW_ALL_MENU_ITEMS), "{edit:?}");
}

/// The model is kept while nothing it reads changes, and built again in the new language when the language changes.
#[test]
fn the_model_is_rebuilt_on_a_language_change_only() {
    let mut app = app();
    let ctx = egui::Context::default();
    let revision = model(&mut app, &ctx).revision();
    let _ = model(&mut app, &ctx);
    assert_eq!(app.menu_model.as_ref().map(|m| m.builds), Some(1), "an unchanged frame keeps the model");
    assert_eq!(model(&mut app, &ctx).revision(), revision);
    run_ui(&mut app, "app.language", &json!({"lang": "de"})).unwrap().unwrap();
    let bar = model(&mut app, &ctx);
    assert_ne!(bar.revision(), revision);
    let file = bar.menus.iter().find(|m| m.english.as_deref() == Some("File")).map(|m| m.title.clone());
    assert_eq!(file.as_deref(), Some(crate::i18n::tr("de", "File")));
    assert_ne!(file.as_deref(), Some("File"), "German has its own File");
    assert_eq!(app.menu_model.as_ref().map(|m| m.builds), Some(2));
}

/// A row's state: a toggle's check follows the app, and a command that can't run is greyed.
#[test]
fn item_state_follows_the_app() {
    let mut app = app();
    app.ui.rulers = true;
    assert_eq!(item_state(&app, &CommandRef::new("view.rulers")).checked, Some(true));
    app.ui.rulers = false;
    assert_eq!(item_state(&app, &CommandRef::new("view.rulers")).checked, Some(false));
    assert!(!item_state(&app, &CommandRef::new("app.insertEmSpace")).enabled, "no insertion point");
    assert!(item_state(&app, &CommandRef::new("app.preferences")).enabled);
    assert_eq!(item_state(&app, &CommandRef::new("app.preferences")).checked, None, "not a toggle");
}

/// In Presentation the menus grey what keys and the menu bar don't run there (Undo) and leave the viewing commands, Save
/// and Quit.
#[test]
fn presentation_greys_the_rows_it_does_not_run() {
    let mut app = app();
    app.run("file.new", json!({})).unwrap();
    app.run("frame.create", json!({"rect": [0, 0, 100, 100]})).unwrap();
    let enabled = |app: &DesignApp, id: &str| item_state(app, &CommandRef::new(id)).enabled;
    assert!(enabled(&app, "edit.undo"), "something to undo");
    app.ui.screen_mode = crate::ScreenMode::Presentation;
    assert!(!enabled(&app, "edit.undo"));
    for id in ["view.zoomIn", "app.save", "app.quit"] {
        assert!(enabled(&app, id), "{id} runs in Presentation");
    }
}

/// Every row whose state can ever be checked is a check or radio row in the model from the start: a state that turns a
/// plain row into a check row changes the native menu's structure, which waits until the menu closes. The model is
/// built with no document; the rows are asked with a selected text frame.
#[test]
fn rows_that_can_be_checked_are_check_rows_from_the_start() {
    let mut app = app();
    app.session.prefs.cjk_features = Some(true);
    refresh_model(&mut app, &egui::Context::default());
    let rows: Vec<craft_menu::Item> = source(&app).expect("the model is built").items().into_iter().cloned().collect();
    app.run("file.new", json!({})).unwrap();
    let frame = app.run("frame.create", json!({"rect": [0, 0, 100, 100], "content": "text", "text": "a"})).unwrap();
    app.run("selection.set", json!({"ids": [frame["id"].as_u64().unwrap()]})).unwrap();
    let plain: Vec<String> = rows
        .iter()
        .filter(|row| row.kind == craft_menu::ItemKind::Plain && item_state(&app, &row.command).checked.is_some())
        .map(|row| row.command.key_text().into_owned())
        .collect();
    assert!(plain.is_empty(), "plain rows that a state checks: {plain:?}");
}

/// Every command in the model (the Language rows only the Mac layout shows included) is one a fired menu row runs: a
/// command `is_menu_command` doesn't know has its fire dropped.
#[test]
fn every_command_in_the_model_is_a_menu_command() {
    let mut app = app();
    refresh_model(&mut app, &egui::Context::default());
    let source = source(&app).expect("the model is built");
    let missing: Vec<_> = source.items().into_iter().map(|it| it.command.id.clone()).filter(|id| !is_menu_command(id)).collect();
    assert!(missing.is_empty(), "model commands a menu fire would drop: {missing:?}");
}

/// A Language row of the Mac app menu fires `app.language {lang}`, which changes the interface language.
#[test]
fn a_language_row_fire_changes_the_language() {
    let mut app = app();
    assert_ne!(app.ui.language, "de");
    let command = CommandRef::with_params("app.language", json!({"lang": "de"}));
    app.run_fired(vec![Fired::new(command, FireSource::Menu, FirePhase::Press, 0.0)]);
    assert_eq!(app.ui.language, "de");
}

/// Open Recent says "Not found" under a file deleted since the menus were built, as soon as a menu is open. With none
/// open the files aren't looked up again.
#[test]
fn an_open_menu_shows_a_recent_file_deleted_since() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gone.designcraft");
    std::fs::write(&path, b"x").unwrap();
    let mut app = app();
    app.session.prefs.recent_files = vec![path.to_string_lossy().into_owned()];
    let detail = |app: &DesignApp| {
        let source = source(app).expect("the model is built");
        source.items().into_iter().find(|it| it.command.id == "app.openRecent").expect("the recent file").detail.clone()
    };
    refresh(&mut app, &egui::Context::default(), false);
    assert_eq!(detail(&app), None);
    std::fs::remove_file(&path).unwrap();
    // A context of its own each time: the last look-up, which a context keeps for a few seconds, is forgotten.
    refresh(&mut app, &egui::Context::default(), false);
    assert_eq!(detail(&app), None, "no menu is open, so the file isn't looked up");
    refresh(&mut app, &egui::Context::default(), true);
    assert!(detail(&app).is_some(), "the open menu says the file is gone");
    refresh(&mut app, &egui::Context::default(), false);
    assert!(detail(&app).is_some(), "closing the menu leaves the answer");
}

/// Quit can't be hidden: it stays the app's own row, with its shortcut, and Edit › Menus doesn't list it.
#[test]
fn quit_is_never_hidden() {
    let mut app = app();
    let ctx = egui::Context::default();
    // Every row of the menus' first level, as a workspace saved earlier may have them.
    app.ui.hidden_menu_items.extend(shared_menu_tree().iter().flat_map(|(title, items)| {
        items.iter().filter_map(move |it| match it {
            Item::Cmd { label, .. } => Some(menu_key(title, label)),
            _ => None,
        })
    }));
    let quit = model(&mut app, &ctx).items().into_iter().find(|it| it.command.id == QUIT).cloned().expect("Quit is in the menus");
    assert!(quit.shortcut.is_some());
    let listed = crate::menus::all_menu_items();
    assert!(!listed.iter().any(|(_, label)| *label == quit.english.clone().unwrap_or_default()), "{listed:?}");
}
