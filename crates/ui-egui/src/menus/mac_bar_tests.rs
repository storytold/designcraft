use super::*;
use craft_keymap::{Binding, Key, Mods, Overrides, Platform, Policy};
use craft_menu::{CommandRef, ItemKind, NativeMenu, Standard};
use std::cell::RefCell;
use std::rc::Rc;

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
    let bar = laid_out(&app, false).bar;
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

/// The Mac menu shows the app's state as a menu opens: a command that can't run is greyed, a toggle's check mark follows
/// the app, and Presentation greys Undo but not Zoom In.
#[test]
fn the_mac_menu_shows_the_app_state() {
    let mut app = mac_app();
    assert!(!super::super::menu_enabled(&app, "object.group"), "nothing selected: Group cannot run");
    app.ui.rulers = true;
    apply_native_state(&mut app);
    let bar = laid_out(&app, false).bar;
    assert!(item(&bar, "object.group").is_some_and(|it| !it.enabled), "Group is greyed");
    assert_eq!(item(&bar, "view.rulers").map(|it| it.kind), Some(ItemKind::Check(true)));
    app.ui.rulers = false;
    apply_native_state(&mut app);
    assert_eq!(item(&laid_out(&app, false).bar, "view.rulers").map(|it| it.kind), Some(ItemKind::Check(false)));

    app.run("file.new", serde_json::json!({})).unwrap();
    app.run("frame.create", serde_json::json!({"rect": [0, 0, 100, 100]})).unwrap();
    apply_native_state(&mut app);
    let enabled = |app: &DesignApp, id: &str| item(&laid_out(app, false).bar, id).map(|it| it.enabled);
    assert_eq!(enabled(&app, "edit.undo"), Some(true), "something to undo");
    assert_eq!(enabled(&app, "view.zoomIn"), Some(true));
    app.ui.screen_mode = crate::ScreenMode::Presentation;
    apply_native_state(&mut app);
    assert_eq!(enabled(&app, "edit.undo"), Some(false), "Presentation runs no Undo");
    assert_eq!(enabled(&app, "view.zoomIn"), Some(true), "Presentation zooms");
}

/// A native menu bar in place of AppKit's: it keeps the menus it shows and reports a key equivalent the way AppKit's
/// menu event handler does, through the driver's [`craft_menu::Dispatch::chosen`].
#[derive(Clone, Default)]
struct FakeBar {
    shown: Rc<RefCell<Option<MenuBar>>>,
    events: Rc<RefCell<Vec<craft_menu::Event>>>,
    dispatch: Rc<RefCell<Option<craft_menu::Dispatch>>>,
}

impl craft_menu::Backend for FakeBar {
    fn sync(&mut self, bar: &MenuBar) {
        *self.shown.borrow_mut() = Some(bar.clone());
    }
    fn drain(&mut self) -> Vec<craft_menu::Event> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
    fn attach(&mut self, dispatch: craft_menu::Dispatch) {
        *self.dispatch.borrow_mut() = Some(dispatch);
    }
    fn update_while_open(&self) -> bool {
        true
    }
}

impl FakeBar {
    /// Presses the shortcut of `id`'s item with no menu open. False when the menus show the item disabled or without a
    /// shortcut: AppKit then leaves the key to the window.
    fn press(&self, id: &str) -> bool {
        let shown = self.shown.borrow();
        let Some(it) = shown.as_ref().and_then(|bar| item(bar, id)).filter(|it| it.enabled) else { return false };
        let Some(chord) = it.shortcut else { return false };
        let Some(dispatch) = self.dispatch.borrow().clone() else { return false };
        let event = dispatch.chosen(&it.command, Some(&chord), it.layout_shortcut, true, chord.mods, it.alternate.as_ref());
        self.events.borrow_mut().push(event);
        true
    }
}

/// One frame of the desktop window with the Mac menu bar, in `main.rs`'s order: eframe's raw-input hook with the menu's
/// events, then in every pass the app's logic, the menu's clicks (first pass only), the app's ui and the menu's sync.
/// New Window's window has the keyboard while it is open.
fn mac_frame(app: &mut DesignApp, menu: &mut MacMenu, ctx: &egui::Context) {
    let focused = if app.second_window { crate::state::second_window_viewport() } else { egui::ViewportId::ROOT };
    mac_frame_with(app, menu, ctx, focused, Vec::new());
}

/// [`mac_frame`] with the keyboard in the window `focused` and `events` in the main window's input.
fn mac_frame_with(app: &mut DesignApp, menu: &mut MacMenu, ctx: &egui::Context, focused: egui::ViewportId, events: Vec<egui::Event>) {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
    let mut input = egui::RawInput { screen_rect: Some(screen), viewports: windows(app, focused), events, ..Default::default() };
    app.raw_input_hook(ctx, &mut input);
    menu.before_input(ctx);
    let mut out = ctx.run_ui(input, |ui| {
        let ctx = ui.ctx().clone();
        app.logic(&ctx);
        if ctx.current_pass_index() == 0 {
            menu.run_clicks(app, &ctx);
        }
        app.ui(ui);
        menu.sync(app, &ctx);
    });
    out.textures_delta.clear();
}

/// With no menu open, a menu shortcut runs its command: AppKit takes the key as the item's key equivalent, and the
/// driver hands it back to egui as the key press DesignCraft's keymap runs.
#[test]
fn a_key_equivalent_runs_its_command_with_no_menu_open() {
    let ctx = crate::test_window::context();
    let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({})).unwrap();
    let bar = FakeBar::default();
    let mut menu = MacMenu::with_native(&mut app, &ctx, NativeMenu::new(Box::new(bar.clone())), None);
    for _ in 0..3 {
        mac_frame(&mut app, &mut menu, &ctx);
    }
    let items = |app: &DesignApp| app.session.active().map_or(0, |d| d.doc.spreads.iter().flat_map(|sp| &sp.items).count());
    app.run("frame.create", serde_json::json!({"rect": [36, 36, 200, 200]})).unwrap();
    mac_frame(&mut app, &mut menu, &ctx);
    assert_eq!(items(&app), 1);
    assert!(bar.press("edit.undo"), "Undo is enabled with no menu open");
    mac_frame(&mut app, &mut menu, &ctx);
    mac_frame(&mut app, &mut menu, &ctx);
    assert_eq!(items(&app), 0, "the Undo shortcut undid the new frame");

    let edges = app.ui.frame_edges;
    assert!(bar.press("view.frameEdges"));
    mac_frame(&mut app, &mut menu, &ctx);
    mac_frame(&mut app, &mut menu, &ctx);
    assert_ne!(app.ui.frame_edges, edges, "the Frame Edges shortcut toggled them");
}

/// The windows as eframe reports them, with the keyboard in `focused`.
fn windows(app: &DesignApp, focused: egui::ViewportId) -> egui::ViewportIdMap<egui::ViewportInfo> {
    let mut open = vec![egui::ViewportId::ROOT];
    if app.second_window {
        open.push(crate::state::second_window_viewport());
    }
    open.into_iter().map(|id| (id, egui::ViewportInfo { focused: Some(id == focused), ..Default::default() })).collect()
}

/// An app with a new document and the Mac menu bar, a few frames in.
fn with_bar(ctx: &egui::Context) -> (DesignApp, FakeBar, MacMenu) {
    let mut app = mac_app();
    app.run("file.new", serde_json::json!({})).unwrap();
    let bar = FakeBar::default();
    let mut menu = MacMenu::with_native(&mut app, ctx, NativeMenu::new(Box::new(bar.clone())), None);
    for _ in 0..3 {
        mac_frame(&mut app, &mut menu, ctx);
    }
    (app, bar, menu)
}

/// A context whose child windows are windows of their own.
fn context_with_windows() -> egui::Context {
    let ctx = crate::test_window::context();
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
        let this = viewport.ids.this;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 600.0));
        let mut raw = egui::RawInput { viewport_id: this, screen_rect: Some(screen), max_texture_side: Some(8192), ..Default::default() };
        raw.viewports = ctx.input(|i| i.raw.viewports.clone());
        let mut cb = viewport.viewport_ui_cb;
        let mut out = ctx.run_ui(raw, |ui| cb(ui));
        out.textures_delta.clear();
    });
    ctx
}

/// How many frames the document has.
fn frames(app: &DesignApp) -> usize {
    app.session.active().map_or(0, |d| d.doc.spreads.iter().flat_map(|sp| &sp.items).count())
}

/// Adds a frame to the document and selects it.
fn select_new_frame(app: &mut DesignApp) {
    let frame = app.run("frame.create", serde_json::json!({"rect": [36, 36, 200, 200]})).unwrap();
    app.run("selection.set", serde_json::json!({"ids": [frame["id"]]})).unwrap();
}

/// The zoom of each pane's view.
fn zooms(app: &mut DesignApp) -> [f64; 2] {
    let pane = app.pane;
    let zooms = [0, 1].map(|k| {
        app.switch_pane(k);
        app.view().map_or(0.0, |v| v.zoom)
    });
    app.switch_pane(pane);
    zooms
}

/// The rule for a menu key with New Window open: whichever window has the keyboard (the main one, New Window's or a floating
/// panel's), it acts once, on the current pane, which it leaves current. The current pane is the one clicked last or whose
/// window got the keyboard last, so with the keyboard in New Window's window it is that window's.
#[test]
fn a_menu_key_acts_once_on_the_current_pane_whichever_window_has_the_keyboard() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Keyboard {
        Main,
        Second,
        FloatingPanel,
    }
    use egui::{Event, Key as EguiKey, Modifiers};
    let ctx = context_with_windows();
    let (mut app, bar, mut menu) = with_bar(&ctx);
    app.second_window = true;
    for _ in 0..3 {
        mac_frame(&mut app, &mut menu, &ctx);
    }
    let ctrl_cmd = Modifiers { ctrl: true, ..Modifiers::MAC_CMD };
    let press = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    for (keyboard, pane) in
        [(Keyboard::Main, 0), (Keyboard::Main, 1), (Keyboard::Second, 1), (Keyboard::FloatingPanel, 0), (Keyboard::FloatingPanel, 1)]
    {
        let case = format!("keyboard in {keyboard:?}, pane {pane} current");
        let focused = if keyboard == Keyboard::Second { crate::state::second_window_viewport() } else { egui::ViewportId::ROOT };
        let settle = |app: &mut DesignApp, menu: &mut MacMenu| {
            for _ in 0..3 {
                mac_frame_with(app, menu, &ctx, focused, Vec::new());
            }
        };
        let run = |app: &mut DesignApp, menu: &mut MacMenu, id: &str, event: Event, modifiers: Modifiers| {
            if keyboard == Keyboard::FloatingPanel {
                // The dock forwards the panel's keys in the main window's pass, which draws pane 0.
                app.switch_pane(0);
                crate::menus::forwarded_shortcuts(app, &ctx, vec![event], modifiers);
                assert_eq!(app.pane, 0, "{case}: {id} leaves the pane being drawn");
                app.switch_pane(app.focus_pane);
            } else {
                assert!(bar.press(id), "{case}: {id}");
            }
            settle(app, menu);
            assert_eq!(app.focus_pane, pane, "{case}: {id} leaves the pane current");
        };
        settle(&mut app, &mut menu);
        app.focus_pane = pane;
        app.switch_pane(pane);

        let before = zooms(&mut app);
        run(&mut app, &mut menu, "view.zoomIn", press(EguiKey::Equals, Modifiers::MAC_CMD), Modifiers::MAC_CMD);
        let after = zooms(&mut app);
        let (current, other) = (usize::from(pane), usize::from(1 - pane));
        assert!(after[current] > before[current], "{case}: the current pane zooms: {before:?} {after:?}");
        assert_eq!(after[other], before[other], "{case}: the other pane stays");

        let edges = app.ui.frame_edges;
        run(&mut app, &mut menu, "view.frameEdges", press(EguiKey::H, ctrl_cmd), ctrl_cmd);
        assert_ne!(app.ui.frame_edges, edges, "{case}: Frame Edges toggles once");

        select_new_frame(&mut app);
        settle(&mut app, &mut menu);
        let before = frames(&app);
        run(&mut app, &mut menu, "edit.cut", Event::Cut, Modifiers::MAC_CMD);
        assert_eq!(frames(&app), before - 1, "{case}: ⌘X cuts the selected frame");

        let story =
            app.run("frame.create", serde_json::json!({"rect": [36, 36, 300, 300], "content": "text", "text": "abcd"})).unwrap()["story"].clone();
        app.run("text.select", serde_json::json!({"story": story, "anchor": 0, "focus": 2})).unwrap();
        settle(&mut app, &mut menu);
        run(&mut app, &mut menu, "edit.cut", Event::Cut, Modifiers::MAC_CMD);
        let id = designcraft_doc::StoryId(story.as_u64().unwrap());
        assert_eq!(app.session.active().unwrap().doc.story(id).unwrap().text, "cd", "{case}: ⌘X cuts the selected text");
        app.run("edit.deselectAll", serde_json::json!({})).unwrap();
    }
}

/// ⌘X acts in New Window's window as it opens, with no click in it: getting the keyboard makes its pane current.
#[test]
fn cmd_x_cuts_the_selection_in_a_new_window_before_any_click() {
    let ctx = context_with_windows();
    let (mut app, bar, mut menu) = with_bar(&ctx);
    select_new_frame(&mut app);
    app.second_window = true;
    mac_frame(&mut app, &mut menu, &ctx);
    assert_eq!(app.focus_pane, 1, "the new window's pane is current");
    assert!(bar.press("edit.cut"));
    for _ in 0..3 {
        mac_frame(&mut app, &mut menu, &ctx);
    }
    assert_eq!(frames(&app), 0);
}

/// A click in the main window makes its pane current, also when New Window's window still reports the keyboard in that
/// frame.
#[test]
fn the_second_window_takes_the_pane_only_as_it_gets_the_keyboard() {
    let ctx = context_with_windows();
    let (mut app, _bar, mut menu) = with_bar(&ctx);
    app.second_window = true;
    mac_frame(&mut app, &mut menu, &ctx);
    assert_eq!(app.focus_pane, 1);
    app.focus_pane = 0;
    mac_frame(&mut app, &mut menu, &ctx);
    assert_eq!(app.focus_pane, 0);
    mac_frame_with(&mut app, &mut menu, &ctx, egui::ViewportId::ROOT, Vec::new());
    mac_frame(&mut app, &mut menu, &ctx);
    assert_eq!(app.focus_pane, 1, "the keyboard came back to it");
}

/// A menu shortcut runs its command while New Window's window has the keyboard: the key goes to that window.
#[test]
fn a_key_equivalent_runs_its_command_in_the_second_window() {
    let ctx = context_with_windows();
    let (mut app, bar, mut menu) = with_bar(&ctx);
    app.second_window = true;
    for _ in 0..3 {
        mac_frame(&mut app, &mut menu, &ctx);
    }
    let edges = app.ui.frame_edges;
    assert!(bar.press("view.frameEdges"));
    mac_frame(&mut app, &mut menu, &ctx);
    assert_ne!(app.ui.frame_edges, edges, "the shortcut ran once");
    mac_frame(&mut app, &mut menu, &ctx);
    assert_ne!(app.ui.frame_edges, edges, "and only once");
}

/// A command the user gives ⌘C runs from the menu bar in place of Copy.
#[test]
fn a_command_bound_to_cmd_c_runs_from_its_key_equivalent() {
    let ctx = crate::test_window::context();
    let (mut app, bar, mut menu) = with_bar(&ctx);
    app.keymap.set_bindings(&CommandRef::new("view.frameEdges"), vec![Binding::parse("Cmd+C").unwrap()], Policy::Steal).unwrap();
    mac_frame(&mut app, &mut menu, &ctx);
    let edges = app.ui.frame_edges;
    assert!(bar.press("view.frameEdges"), "the menu shows the new shortcut");
    mac_frame(&mut app, &mut menu, &ctx);
    mac_frame(&mut app, &mut menu, &ctx);
    assert_ne!(app.ui.frame_edges, edges, "⌘C ran the command it is bound to");
}

/// With ⌘X given to another command, the canvas text caret still cuts with it.
#[test]
fn a_rebound_cmd_x_still_cuts_at_the_canvas_caret() {
    let ctx = crate::test_window::context();
    let (mut app, bar, mut menu) = with_bar(&ctx);
    app.keymap.set_bindings(&CommandRef::new("view.frameEdges"), vec![Binding::parse("Cmd+X").unwrap()], Policy::Steal).unwrap();
    let story = app.run("frame.create", serde_json::json!({"rect": [36, 36, 300, 300], "content": "text", "text": "abcd"})).unwrap()["story"].clone();
    app.run("text.select", serde_json::json!({"story": story, "anchor": 0, "focus": 2})).unwrap();
    mac_frame(&mut app, &mut menu, &ctx);
    let edges = app.ui.frame_edges;
    assert!(bar.press("view.frameEdges"));
    mac_frame(&mut app, &mut menu, &ctx);
    mac_frame(&mut app, &mut menu, &ctx);
    let id = designcraft_doc::StoryId(story.as_u64().unwrap());
    assert_eq!(app.session.active().unwrap().doc.story(id).unwrap().text, "cd");
    assert_eq!(app.ui.frame_edges, edges, "the command that holds ⌘X stayed out of the text");
}

/// A command given a clipboard chord runs from its menu item only while nothing takes text.
#[test]
fn a_rebound_clipboard_chord_is_left_to_whatever_takes_text() {
    let ctx = egui::Context::default();
    let mut app = mac_app();
    app.run("file.new", serde_json::json!({})).unwrap();
    assert!(!rebound_clipboard_keys_run(&mut app, &ctx, false), "Copy, Cut and Paste have their own chords");
    app.keymap.set_bindings(&CommandRef::new("view.frameEdges"), vec![Binding::parse("Cmd+V").unwrap()], Policy::Steal).unwrap();
    assert!(rebound_clipboard_keys_run(&mut app, &ctx, false));
    assert!(!rebound_clipboard_keys_run(&mut app, &ctx, true), "a text field has the keys");
    app.run("app.preferences", serde_json::json!({})).unwrap();
    assert!(app.ui.dialog.is_some());
    assert!(!rebound_clipboard_keys_run(&mut app, &ctx, false), "a dialog is open");
    app.ui.dialog = None;
    let story = app.run("frame.create", serde_json::json!({"rect": [36, 36, 300, 300], "content": "text"})).unwrap()["story"].clone();
    app.run("text.select", serde_json::json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    assert!(!rebound_clipboard_keys_run(&mut app, &ctx, false), "the canvas has a text caret");
    app.ui.screen_mode = crate::ScreenMode::Presentation;
    assert!(rebound_clipboard_keys_run(&mut app, &ctx, false), "Presentation types nothing");
}

/// While an input method composes at the canvas caret a menu shortcut still runs, but Undo's is the input method's.
#[test]
fn key_equivalents_run_while_an_input_method_composes() {
    let ctx = crate::test_window::context();
    let (mut app, bar, mut menu) = with_bar(&ctx);
    let story = app.run("frame.create", serde_json::json!({"rect": [36, 36, 300, 300], "content": "text"})).unwrap()["story"].clone();
    app.run("text.select", serde_json::json!({"story": story, "anchor": 0, "focus": 0})).unwrap();
    mac_frame(&mut app, &mut menu, &ctx);
    let marked = egui::ImeEvent::Preedit { text: "か".into(), active_range_chars: None };
    mac_frame_with(&mut app, &mut menu, &ctx, egui::ViewportId::ROOT, vec![egui::Event::Ime(marked)]);
    assert!(app.session.tool_composing(), "composing");
    let edges = app.ui.frame_edges;
    assert!(bar.press("edit.undo"));
    mac_frame(&mut app, &mut menu, &ctx);
    mac_frame(&mut app, &mut menu, &ctx);
    assert!(app.session.tool_composing(), "Undo is the input method's: the text is still being composed");
    assert!(bar.press("view.frameEdges"));
    mac_frame(&mut app, &mut menu, &ctx);
    mac_frame(&mut app, &mut menu, &ctx);
    assert_ne!(app.ui.frame_edges, edges, "Frame Edges ran");
}
