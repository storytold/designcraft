//! The macOS menu bar: the menu model the in-window bar is drawn from ([`super::model`]), laid out the way a Mac app's
//! menus are by craft_menu's [`mac_layout`] and shown by craft_menu's native driver.
//!
//! craft_menu owns the layout, the clash rules (⌘H stays the system's Hide while nothing in DesignCraft holds it), the key
//! equivalents and the driver. A key equivalent comes back to egui as the key press it was, so DesignCraft's keymap runs
//! it as it runs every key. A click goes to the app's native action queue and runs like an in-window row
//! ([`super::activate_native`]). The menus show the model's state ([`super::item_state`]), set when a menu opens and when
//! the model is built again; a frame runs as a menu opens, so the open menu shows that state. With no menu open craft_menu
//! keeps the app's rows enabled (but what the gate forbids), so a key equivalent always reaches egui, whose keymap checks
//! the command's state.

use craft_keymap::{Key, Mods};
use craft_menu::mac::MacOptions;
use craft_menu::{Chord, Gate, ItemRole, Layout, LayoutOptions, MenuBar, MenuRole, ModalRules, NativeMenu, Node, mac_layout};
use craft_ui::contract::Revision;
use craft_ui::runtime::windows::WindowHost;

use super::DesignApp;
use super::model::{APP_NAME, apply_model_state, keymap_key, layout_label, refresh, refresh_model, source};

/// The commands the app menu lists just after About, in this order. The model has them in Help.
const AFTER_ABOUT: [&str; 2] = ["help.checkForUpdates", "help.discord"];

/// What still runs from the menus while a dialog is open: Quit, which runs as the window's close button does: with unsaved documents and a dialog open it keeps the dialog and
/// does nothing.
pub(crate) fn modal_rules() -> ModalRules {
    ModalRules::default().in_dialogs(["app.quit"])
}

/// The installed macOS menu bar and the model revision its state was last applied to.
pub struct MacMenu {
    native: NativeMenu,
    /// The model revision [`apply_model_state`] last left; a model built again since has another one and gets its
    /// state again.
    stated: Option<Revision>,
}

/// The model laid out as a Mac menu bar, in the interface language: About, Check for Updates, Join the ArtCraft Discord,
/// Settings, Language, Appearance, Services, Hide, Hide Others, Show All and Quit in the app menu, and Minimize, Zoom and
/// Bring All to Front in Window. A system item gives way to a chord DesignCraft's keymap holds. Empty before the model's
/// first build ([`super::refresh_model`]).
///
/// `clicks` has a command the user gave ⌘C, ⌘X or ⌘V run from its item ([`rebound_clipboard_keys_click`]).
pub(crate) fn laid_out(app: &DesignApp, clicks: bool) -> Layout {
    let lang = app.ui.language.as_str();
    let label = |english: &'static str| layout_label(lang, english);
    let keys = |chord: &Chord| app.keymap.holder(chord);
    let options = LayoutOptions::new(APP_NAME).label(&label).keys(&keys);
    let empty = MenuBar::new(Vec::new());
    let mut layout = mac_layout(source(app).map_or(&empty, |source| &**source), &options);
    after_about(&mut layout.bar);
    if clicks {
        for menu in &mut layout.bar.menus {
            rebound_clipboard_keys_click(&mut menu.children);
        }
    }
    layout
}

/// The clipboard chords, each with the command that has it unless the user gave it to another.
const CLIPBOARD_CHORDS: [(Chord, &str); 3] =
    [(Chord::new(Mods::CMD, Key::C), "edit.copy"), (Chord::new(Mods::CMD, Key::X), "edit.cut"), (Chord::new(Mods::CMD, Key::V), "edit.paste")];

/// Whether a command the user gave ⌘C, ⌘X or ⌘V runs from its menu item now: there is one, and no text takes the chord. A
/// text field, a dialog, an input method and the canvas text caret keep it as Copy, Cut or Paste.
fn rebound_clipboard_keys_run(app: &mut DesignApp, ctx: &egui::Context, typing: bool) -> bool {
    let caret = app.session.wants_text() && app.ui.screen_mode != crate::ScreenMode::Presentation;
    !typing
        && !caret
        && !super::keys::keys_taken(app, ctx)
        && CLIPBOARD_CHORDS.iter().any(|(chord, own)| app.keymap.holders(chord).iter().any(|command| command.id != *own))
}

/// Has ⌘C, ⌘X or ⌘V come back as a click of its item when the user gave the chord to another command: craft_menu hands the
/// chords themselves back to egui as Copy, Cut and Paste, which say nothing of the command that holds them.
fn rebound_clipboard_keys_click(nodes: &mut [Node]) {
    for node in nodes {
        match node {
            Node::Item(item) => {
                if CLIPBOARD_CHORDS.iter().any(|(chord, own)| item.shortcut == Some(*chord) && item.command.id != *own) {
                    item.layout_shortcut = true;
                }
            }
            Node::Submenu { children, .. } => rebound_clipboard_keys_click(children),
            _ => {}
        }
    }
}

/// Moves the [`AFTER_ABOUT`] items from the other menus to just after About in the app menu.
fn after_about(bar: &mut MenuBar) {
    let mut moved = Vec::new();
    for id in AFTER_ABOUT {
        for menu in bar.menus.iter_mut().filter(|m| m.role != MenuRole::App) {
            if let Some(at) = menu.children.iter().position(|n| matches!(n, Node::Item(it) if it.command.id == id)) {
                moved.push(menu.children.remove(at));
                // A separator the move left first, last or doubled goes.
                craft_menu::tidy(&mut menu.children);
                break;
            }
        }
    }
    let Some(app_menu) = bar.menus.iter_mut().find(|m| m.role == MenuRole::App) else { return };
    let at = app_menu.children.iter().position(|n| matches!(n, Node::Item(it) if it.role == Some(ItemRole::About))).map_or(0, |i| i + 1);
    app_menu.children.splice(at..at, moved);
}

/// Gives the model the state the Mac menu shows ([`super::item_state`]).
pub(super) fn apply_native_state(app: &mut DesignApp) {
    apply_model_state(app, super::item_state);
}

/// Whether a text field has the keys, in the window that has them.
pub(super) fn typing(ctx: &egui::Context) -> bool {
    WindowHost::of(ctx).typing()
}

impl MacMenu {
    /// Installs the macOS menu bar, once, from eframe's creator closure; `None` on every other platform, and when AppKit
    /// refused the menus (the in-window bar stays then). The app's in-window bar is hidden while it is installed.
    pub fn install(app: &mut DesignApp, ctx: &egui::Context) -> Option<MacMenu> {
        refresh_model(app, ctx);
        apply_native_state(app);
        let stated = source(app).map(|source| source.revision());
        let layout = laid_out(app, false);
        // The frame a menu opens on runs while it is open, and the state it applies shows in that menu.
        let options = MacOptions::default().update_while_open(true);
        let native = craft_menu::mac::install_with(ctx, &layout.bar, options)?;
        Some(MacMenu::with_native(app, ctx, native, stated))
    }

    /// The menu bar shown by `native`, with the model's state applied at `stated`.
    fn with_native(app: &mut DesignApp, ctx: &egui::Context, mut native: NativeMenu, stated: Option<Revision>) -> MacMenu {
        native.set_modal_rules(modal_rules());
        // A click arrives between frames: note it, so the host keeps its order with synthetic input, and wake egui. The
        // click itself comes back from `take_clicks`.
        let notify = app.native_action_notifier(ctx.clone());
        native.on_command(Box::new(move |_| {
            notify();
            false
        }));
        app.native_menu = true;
        MacMenu { native, stated }
    }

    /// From eframe's `raw_input_hook`, before the frame's input is taken: reads the menu's events. A key equivalent goes
    /// into that input as the key press it was. DesignCraft's keymap reads keys in a frame's first pass only, so a key
    /// equivalent read once a pass runs would reach a repeated pass and run nothing. A click waits for [`MacMenu::run_clicks`].
    pub fn before_input(&mut self, ctx: &egui::Context) {
        self.native.poll(ctx);
    }

    /// In the frame's first pass: queues the clicks the gate allows as native actions, which run once synthetic input has
    /// settled.
    pub fn run_clicks(&mut self, app: &mut DesignApp, ctx: &egui::Context) {
        let mut clicks = self.native.take_clicks(ctx).into_iter();
        app.poll_native_actions(ctx, || clicks.next().map(|command| (command.id, command.params)));
    }

    /// After the frame's pass: sets what may run from the menus (nothing of the app's but Quit while a dialog, About or Quick
    /// Apply is open or a shortcut is being recorded; a text field's own keys while it has them, or while an input method
    /// composes at the canvas caret, where ⌘S and ⌘Q still run and ⌘Z is the input method's), gives the model its
    /// state when a menu opened or the model was built again, and brings the menus up to date when the model, the
    /// shortcuts or the language changed.
    pub fn sync(&mut self, app: &mut DesignApp, ctx: &egui::Context) {
        let typing = typing(ctx) || app.session.tool_composing();
        let gate = Gate::default().modal(crate::panel_docking::modal_open(app)).recording_shortcut(app.shortcut_recording()).text_editing(typing);
        self.native.set_gate(gate);
        let opened = self.native.take_opened();
        // Open Recent's missing files aren't looked up again: only the in-window rows say that a file is gone.
        refresh(app, ctx, false);
        if opened || source(app).map(|source| source.revision()) != self.stated {
            apply_native_state(app);
            self.stated = source(app).map(|source| source.revision());
        }
        let clicks = rebound_clipboard_keys_run(app, ctx, typing);
        let key = (self.stated, keymap_key(app), app.ui.language.clone(), clicks);
        for c in self.native.sync_with(&key, || laid_out(app, clicks)) {
            log::info!("menu: {} is {} on macOS and {} in DesignCraft; {}", c.shortcut.portable(), c.system, c.command.id, c.resolution);
        }
    }
}

#[cfg(test)]
#[path = "mac_bar_tests.rs"]
mod tests;
