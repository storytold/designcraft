use super::*;
use craft_keymap::{Binding, Key, Mods, Overrides, Platform, Policy};
use craft_menu::{ItemKind, Standard};

/// An app whose keymap is the Mac's, with its menu model built.
fn mac_app() -> DesignApp {
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.keymap = crate::keys::keymap_for(Platform::Mac, Overrides::new());
    refresh_model(&mut app, &egui::Context::default());
    app
}

/// What a node is, for comparing a menu's order: an item's command id, a submenu's English label, `-` for a separator.
fn names(nodes: &[Node]) -> Vec<String> {
    nodes
        .iter()
        .map(|n| match n {
            Node::Item(it) => it.command.id.clone(),
            Node::Submenu { label, english, .. } => english.clone().unwrap_or_else(|| label.clone()),
            Node::Separator => "-".into(),
            Node::Standard { kind, .. } => format!("standard:{}", kind.english()),
            Node::Heading(label) => format!("heading:{label}"),
            _ => "?".into(),
        })
        .collect()
}

fn item<'a>(bar: &'a MenuBar, id: &str) -> Option<&'a craft_menu::Item> {
    bar.items().into_iter().find(|it| it.command.id == id)
}

/// The Mac layout of the menu model: the app menu has About, then Check for Updates and the Discord row, Settings,
/// Language and Appearance, the system rows, and DesignCraft's own Quit last; Help no longer lists the moved rows; Window
/// has the system's Minimize and no Minimize of DesignCraft's; ⌘H is Hide, as Frame Edges is ⌃⌘H.
#[test]
fn the_mac_layout_puts_the_app_rows_in_the_app_menu() {
    let app = mac_app();
    let bar = laid_out(&app).bar;
    let app_menu = bar.menus.iter().find(|m| m.role == MenuRole::App).expect("an app menu");
    let order = names(&app_menu.children);
    let at = |name: &str| order.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name} in {order:?}"));
    assert_eq!(&order[..3], ["help.about", "help.checkForUpdates", "help.discord"], "{order:?}");
    assert!(at("help.discord") < at("app.preferences"), "{order:?}");
    assert_eq!(at("Language"), at("app.preferences") + 1, "{order:?}");
    assert_eq!(at("Appearance"), at("Language") + 1, "{order:?}");
    assert_eq!(order.last().map(String::as_str), Some("app.quit"), "DesignCraft's own Quit");
    let languages = app_menu.children.iter().find_map(|n| match n {
        Node::Submenu { role: Some(ItemRole::Language), children, .. } => Some(children),
        _ => None,
    });
    assert!(languages.is_some_and(|rows| rows.len() > 1 && rows.iter().any(|n| matches!(n, Node::Item(it) if it.kind == ItemKind::Radio(true)))));

    let help = bar.menus.iter().find(|m| m.role == MenuRole::Help).expect("Help");
    let help_rows = names(&help.children);
    assert!(!help_rows.iter().any(|n| AFTER_ABOUT.contains(&n.as_str()) || n == "help.about"), "{help_rows:?}");
    assert_ne!(help_rows.first().map(String::as_str), Some("-"), "no separator left first: {help_rows:?}");
    // Settings, Quit and the Appearance rows are only in the app menu.
    fn ids(nodes: &[Node], out: &mut Vec<String>) {
        for n in nodes {
            match n {
                Node::Item(it) => out.push(it.command.id.clone()),
                Node::Submenu { children, .. } => ids(children, out),
                _ => {}
            }
        }
    }
    for menu in bar.menus.iter().filter(|m| m.role != MenuRole::App) {
        let mut found = Vec::new();
        ids(&menu.children, &mut found);
        assert!(
            !found.iter().any(|id| ["app.preferences", "app.quit", "window.theme", "app.language"].contains(&id.as_str())),
            "{}: {found:?}",
            menu.title
        );
    }

    let window = bar.menus.iter().find(|m| m.role == MenuRole::Window).expect("Window");
    assert!(window.children.iter().any(|n| matches!(n, Node::Standard { kind: Standard::Minimize, .. })));
    assert!(item(&bar, "window.minimize").is_none(), "no Minimize of DesignCraft's own");

    let hide = app_menu.children.iter().find_map(|n| match n {
        Node::Item(it) if it.role == Some(ItemRole::Hide) => Some(it),
        _ => None,
    });
    assert_eq!(hide.and_then(|it| it.shortcut), Some(Chord::new(Mods::CMD, Key::H)), "⌘H hides the app");
    let ctrl_cmd = Mods { ctrl: true, ..Mods::CMD };
    assert_eq!(item(&bar, "view.frameEdges").and_then(|it| it.shortcut), Some(Chord::new(ctrl_cmd, Key::H)));
}

/// Frame Edges is ⌃⌘H on the Mac and Ctrl+H on Windows and Linux, in the keymap and in what the menus and the Keyboard
/// Shortcuts dialog show; a chord the user gave it stays.
#[test]
fn frame_edges_is_ctrl_cmd_h_on_the_mac_and_ctrl_h_elsewhere() {
    let frame_edges = CommandRef::new("view.frameEdges");
    let ctrl_cmd_h = Chord::new(Mods { ctrl: true, ..Mods::CMD }, Key::H);
    let cmd_h = Chord::new(Mods::CMD, Key::H);
    let mac = crate::keys::keymap_for(Platform::Mac, Overrides::new());
    assert_eq!(mac.holder(&ctrl_cmd_h), Some(frame_edges.clone()));
    assert_eq!(mac.holder(&cmd_h), None, "⌘H stays the system's Hide");
    assert_eq!(crate::keys::shortcut_display(&mac, &frame_edges).as_deref(), Some("⌃⌘H"));
    for platform in [Platform::Linux, Platform::Windows] {
        let keymap = crate::keys::keymap_for(platform, Overrides::new());
        assert_eq!(keymap.holder(&cmd_h), Some(frame_edges.clone()), "{platform:?}");
        assert_eq!(crate::keys::shortcut_display(&keymap, &frame_edges).as_deref(), Some("Ctrl+H"), "{platform:?}");
    }
    let mut mac = mac;
    let own = Binding::parse("Cmd+Shift+H").unwrap();
    mac.set_bindings(&frame_edges, vec![own.clone()], Policy::Steal).unwrap();
    let rebound = crate::keys::keymap_for(Platform::Mac, mac.overrides().clone());
    assert_eq!(rebound.bindings(&frame_edges), vec![own], "the user's chord stays");
}

/// A dialog greys the app's menu commands but not Quit.
#[test]
fn quit_runs_while_a_dialog_is_open() {
    let gate = Gate::default().modal(true);
    let rules = modal_rules();
    assert!(gate.allows_under(&rules, &CommandRef::new("app.quit")));
    assert!(!gate.allows_under(&rules, &CommandRef::new("file.save")));
}

/// A dialog alone has the keys only when nothing else (a text field, shortcut recording) does; ⌘Q then still quits.
#[test]
fn quit_key_passes_a_dialog_only_when_the_dialog_alone_has_the_keys() {
    use super::super::keys::{dialog_alone_has_keys, take_quit_press};
    assert!(dialog_alone_has_keys(true, false, false, false));
    assert!(!dialog_alone_has_keys(false, false, false, false));
    assert!(!dialog_alone_has_keys(true, true, false, false));
    assert!(!dialog_alone_has_keys(true, false, true, false));
    assert!(!dialog_alone_has_keys(true, false, false, true));
    let app = mac_app();
    let press = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let mut events = vec![press(egui::Key::Q, egui::Modifiers::NONE), press(egui::Key::Q, egui::Modifiers::MAC_CMD)];
    assert!(take_quit_press(&app, &mut events));
    assert_eq!(events.len(), 1, "only the Quit press is taken");
    assert!(!take_quit_press(&app, &mut events));
}

/// The Mac menu shows every row enabled, whatever the app's state: AppKit drops the key equivalent of a disabled item,
/// and the native menu keeps a greyed state until its next opening. A toggle's check mark still follows the app.
#[test]
fn the_mac_menu_keeps_rows_enabled_and_checks_follow_the_app() {
    let mut app = mac_app();
    assert!(!super::super::menu_enabled(&app, "object.group"), "nothing selected: Group cannot run");
    app.ui.rulers = true;
    apply_native_state(&mut app);
    let bar = laid_out(&app).bar;
    assert!(item(&bar, "object.group").is_some_and(|it| it.enabled), "Group stays enabled");
    assert_eq!(item(&bar, "view.rulers").map(|it| it.kind.clone()), Some(ItemKind::Check(true)));
    app.ui.rulers = false;
    apply_native_state(&mut app);
    assert_eq!(item(&laid_out(&app).bar, "view.rulers").map(|it| it.kind.clone()), Some(ItemKind::Check(false)));
}
