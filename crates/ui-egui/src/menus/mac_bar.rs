//! The macOS menu bar: the menu model the in-window bar is drawn from ([`super::model`]), laid out the way a Mac app's
//! menus are by craft_menu's [`mac_layout`] and shown by craft_menu's native driver.
//!
//! craft_menu owns the layout, the clash rules (⌘H stays the system's Hide while nothing in DesignCraft holds it), the key
//! equivalents and the driver. A key equivalent comes back to egui as the key press it was, so DesignCraft's keymap runs
//! it as it runs every key. A click goes to the app's native action queue and runs like an in-window row
//! ([`super::activate_native`]). The menus show the model's state, set when a menu opens and when the model is built
//! again.

use craft_menu::mac::MacOptions;
use craft_menu::{Chord, CommandRef, Gate, ItemRole, ItemState, Layout, LayoutOptions, MenuBar, MenuRole, ModalRules, NativeMenu, Node, mac_layout};
use craft_ui::contract::Revision;
use craft_ui::runtime::windows::WindowHost;

use super::DesignApp;
use super::model::{APP_NAME, apply_model_state, keymap_key, layout_label, refresh_model, source};

/// The commands the app menu lists just after About, in this order. The model has them in Help.
const AFTER_ABOUT: [&str; 2] = ["help.checkForUpdates", "help.discord"];

/// The editing commands a focused text field answers for: their items stay enabled while one has the keys, whatever the
/// document allows. Clicked then, each comes back as the field's own key press (craft_menu's text-editing gate).
const TEXT_FIELD_COMMANDS: [&str; 6] = ["edit.selectAll", "edit.copy", "edit.cut", "edit.paste", "edit.undo", "edit.redo"];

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
pub(crate) fn laid_out(app: &DesignApp) -> Layout {
    let lang = app.ui.language.as_str();
    let label = |english: &'static str| layout_label(lang, english);
    let keys = |chord: &Chord| app.keymap.holder(chord);
    let options = LayoutOptions::new(APP_NAME).label(&label).keys(&keys);
    let empty = MenuBar::new(Vec::new());
    let mut layout = mac_layout(source(app).map_or(&empty, |source| &**source), &options);
    after_about(&mut layout.bar);
    layout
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

/// The state of a Mac menu item: the in-window row's ([`super::item_state`]), with the editing items a text field
/// answers for enabled while one has the keys (`typing`).
pub(super) fn native_item_state(app: &DesignApp, typing: bool, command: &CommandRef) -> ItemState {
    let state = super::item_state(app, command);
    if typing && command.params.is_null() && TEXT_FIELD_COMMANDS.contains(&command.id.as_str()) { state.enabled(true) } else { state }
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
        let typing = typing(ctx);
        apply_model_state(app, |app, command| native_item_state(app, typing, command));
        let stated = source(app).map(|source| source.revision());
        let layout = laid_out(app);
        // After the craft-libs repin: `.update_while_open(true)`, so the frame a menu opens on runs while it is open
        // and the state it applies shows in that menu.
        let options = MacOptions::default();
        let mut native = craft_menu::mac::install_with(ctx, &layout.bar, options)?;
        native.set_modal_rules(modal_rules());
        // A click arrives between frames: note it, so the host keeps its order with synthetic input, and wake egui. The
        // click itself comes back from `take_clicks`.
        let notify = app.native_action_notifier(ctx.clone());
        native.on_command(Box::new(move |_| {
            notify();
            false
        }));
        app.native_menu = true;
        Some(MacMenu { native, stated })
    }

    /// Before the frame's pass: reads the menu's events (key equivalents become egui key presses inside the driver) and
    /// queues the clicks the gate allows as native actions, which run once synthetic input has settled.
    pub fn poll(&mut self, app: &mut DesignApp, ctx: &egui::Context) {
        self.native.poll(ctx);
        let mut clicks = self.native.take_clicks(ctx).into_iter();
        app.poll_native_actions(ctx, || clicks.next().map(|command| (command.id, command.params)));
    }

    /// After the frame's pass: sets what may run from the menus (nothing of the app's but Quit while a dialog, About or Quick
    /// Apply is open or a shortcut is being recorded; a text field's own keys while it has them), gives the model its
    /// state when a menu opened or the model was built again, and brings the menus up to date when the model, the
    /// shortcuts or the language changed.
    pub fn sync(&mut self, app: &mut DesignApp, ctx: &egui::Context) {
        let typing = typing(ctx);
        let gate = Gate::default().modal(crate::panel_docking::modal_open(app)).recording_shortcut(app.shortcut_recording()).text_editing(typing);
        self.native.set_gate(gate);
        refresh_model(app, ctx);
        let opened = self.native.take_opened();
        if opened || source(app).map(|source| source.revision()) != self.stated {
            apply_model_state(app, |app, command| native_item_state(app, typing, command));
            self.stated = source(app).map(|source| source.revision());
        }
        let key = (self.stated, keymap_key(app), app.ui.language.clone());
        for c in self.native.sync_with(&key, || laid_out(app)) {
            log::info!("menu: {} is {} on macOS and {} in DesignCraft; {}", c.shortcut.portable(), c.system, c.command.id, c.resolution);
        }
    }
}

#[cfg(test)]
#[path = "mac_bar_tests.rs"]
mod tests;
