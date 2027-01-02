//! Who has the keyboard after something moved it out of the text that is edited.
//!
//! The rule: what moved the keyboard last decides ([`Mover`]). After the mouse in a docked panel (a click, a right-click, a
//! menu, a drop-down, a dialog opened from it) and after a command that opened a docked panel's flyout, the text has the
//! keyboard again as soon as no menu, list or dialog is open. After a key, an action of assistive technology on a control or
//! a press in a floating panel, which is a window of its own, the panel keeps it while one of its controls has it. A text or
//! number field always keeps it, and so does a list that renames a row or takes typed letters. Whatever moved it, the canvas
//! takes it when nothing has it, as after Escape closes a flyout, or a dialog opened from a row's Shift+F10 menu.
//!
//! Each mover is recorded where it acts, never read from where the focus went: the window's input before its pass
//! ([`note_input`]), and the command that opens the flyout or hands the keyboard over ([`PanelFocus::command_opened_flyout`],
//! [`PanelFocus::command_gave_keyboard`]).
//!
//! The canvas takes the focus back at the end of a pass ([`gives_back`]). A menu takes a frame or two to close, and a flyout
//! to open, and a key of those frames waits for the focus to come back ([`hold_keys`]). The keys that leave the text on purpose
//! ([`leaves_text`]) wait as well, so that they start from the text and nothing takes the focus after them. What waited comes
//! back a frame's events at a time, as it came: a shortcut acts on the letters before it. Synthetic keys and the commands of a
//! native menu bar, which don't come with the window's input, take a place behind all that waits ([`Held`]), and what the window
//! hears later waits behind them, so they run however fast keys come. Auto-Collapse
//! Iconic Panels, which closes a flyout as the focus leaves it, lets the move back pass ([`comes_back`]). The swatch list's slow
//! second click renames a row only if the focus did not move since the first, so a press in that list leaves the focus on the
//! canvas in the first place ([`press_keeps`]).

use super::{DesignApp, ScreenMode, is_canvas};
use craft_ui::runtime::{focus, overlay};
use std::collections::VecDeque;

/// The frames after a click, a key that ends a menu or a command in which the focus may still be on its way.
const SETTLING: u64 = 2;

/// What last moved the keyboard, or may have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mover {
    /// The mouse, outside the floating panels.
    #[default]
    Mouse,
    /// A command that opened the flyout of a docked panel beside the text.
    Command,
    /// A key, or a command that gives a panel the keyboard.
    Keyboard,
    /// The mouse in a floating panel.
    FloatingPanel,
    /// A screen reader or another assistive technology, used on a control.
    Assistive,
}

/// What waits, in the order it came.
enum Held {
    /// The events of a frame of the main window.
    Input(Vec<egui::Event>),
    /// The synthetic events, which stay in the app's queues until their turn and then go one after the other.
    Synthetic,
    /// A command of the native menu bar and its parameters.
    Command((String, serde_json::Value)),
}

/// What the main window knows of how the keyboard left its text. The New Window holds nothing but a canvas.
#[derive(Default)]
pub(crate) struct PanelFocus {
    mover: Mover,
    /// A control had the keyboard, not the canvas, when no menu, list, dialog or command search was last in use.
    on_control: bool,
    /// What had the focus when the last pass ended.
    focused: Option<egui::Id>,
    /// Whether the text was to have the keyboard back before the keys of this frame.
    gave_back: bool,
    /// The main window's last frame with a mouse button released, a key that ends a menu, or a command that opened a flyout.
    acted: u64,
    /// The keys that wait for the focus to settle and what came after them.
    held: VecDeque<Held>,
    /// The input of this frame is some that waited.
    replays: bool,
}

impl PanelFocus {
    /// A command opened the flyout of a docked panel in the main window's frame `frame`. It opens beside the text, unless a
    /// control had the keyboard already or assistive technology ran the command.
    pub(crate) fn command_opened_flyout(&mut self, frame: u64) {
        if !self.on_control && self.mover != Mover::Assistive {
            self.mover = Mover::Command;
            self.acted = frame;
        }
    }

    /// A command moves the keyboard to a control on purpose, or shows a floating panel, which takes it.
    pub(crate) fn command_gave_keyboard(&mut self) {
        self.mover = Mover::Keyboard;
    }

    /// A command of the native menu bar came. It runs after all that waits and after the `synthetic` events, if any are queued.
    pub(crate) fn command_came(&mut self, command: (String, serde_json::Value), synthetic: bool) {
        self.hold_synthetic(synthetic);
        self.held.push_back(Held::Command(command));
    }

    /// The native command whose turn it is.
    pub(crate) fn next_command(&mut self) -> Option<(String, serde_json::Value)> {
        let Some(Held::Command(command)) = self.held.front().filter(|_| !self.replays) else { return None };
        let command = command.clone();
        self.held.pop_front();
        Some(command)
    }

    pub(crate) fn commands_wait(&self) -> bool {
        self.held.iter().any(|held| matches!(held, Held::Command(_)))
    }

    /// Gives the `synthetic` events a place, if any are queued and have none.
    fn hold_synthetic(&mut self, synthetic: bool) {
        if synthetic && !self.held.iter().any(|held| matches!(held, Held::Synthetic)) {
            self.held.push_back(Held::Synthetic);
        }
    }

    /// The command that just ran made synthetic events, which act before what waits behind it.
    pub(crate) fn command_made_events(&mut self) {
        self.held.push_front(Held::Synthetic);
    }

    fn gives_back(&self) -> bool {
        matches!(self.mover, Mover::Mouse | Mover::Command)
    }

    fn settling(&self, ctx: &egui::Context) -> bool {
        main_frame(ctx) <= self.acted + SETTLING
    }
}

/// The number of the main window's frame. Every window counts its own.
pub(crate) fn main_frame(ctx: &egui::Context) -> u64 {
    ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT)
}

/// Whether the focus is in a text or number field, or in a list that takes typed letters for Select by Name.
fn takes_typing(ctx: &egui::Context) -> bool {
    use craft_behavior::focus::OwnerClass;
    ctx.text_edit_focused()
        || crate::list_select::naming(ctx)
        || focus::focused_rec(ctx).is_some_and(|rec| rec.stop.text || matches!(rec.stop.keys.owner, OwnerClass::Text | OwnerClass::Recorder))
}

/// Whether `key` takes the focus out of the text on purpose: F6 to the next pane or tool window, with Shift to the previous
/// one, and F10 to the menu bar. Shift+F10 asks for a context menu, and Tab belongs to the text.
fn leaves_text(key: egui::Key, modifiers: egui::Modifiers) -> bool {
    key == egui::Key::F6 || key == egui::Key::F10 && modifiers.is_none()
}

/// Whether `key` moves the focus away from a control. In a field the arrows, Home and End belong to the text.
fn moves_focus(ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) -> bool {
    use egui::Key;
    match key {
        Key::Tab => true,
        _ if leaves_text(key, modifiers) => true,
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::PageUp | Key::PageDown => !takes_typing(ctx),
        _ => false,
    }
}

/// Whether a press that needs no focus leaves it where it is: while text is edited and the canvas has it.
pub(crate) fn press_keeps(app: &mut DesignApp, ctx: &egui::Context) -> bool {
    app.session.wants_text() && ctx.memory(|m| m.focused()).is_some_and(|id| is_canvas(ctx, id))
}

/// Whether the keyboard goes to text: text is edited, and the window shows the panels beside it.
fn text_takes_keys(app: &mut DesignApp) -> bool {
    app.session.wants_text() && app.ui.screen_mode != ScreenMode::Presentation
}

/// Whether a menu, a list or a dialog is open. The flyout is a popup too, and the only one that leaves the keyboard to the
/// text.
fn menu_or_dialog_open(app: &DesignApp, ctx: &egui::Context) -> bool {
    let flyout = usize::from(crate::panel_docking::any_flyout_open(app));
    crate::panel_docking::modal_open(app) || egui::Popup::is_any_open(ctx) || overlay::open_popups(ctx).len() > flyout
}

/// Whether `event` ends a menu or a list, if one is open, or a use of the mouse.
fn ends_use(event: &egui::Event, menu: bool) -> bool {
    use egui::{Event, Key};
    match event {
        Event::PointerButton { pressed: false, .. } => true,
        Event::Key { key, pressed: true, .. } => menu && matches!(key, Key::Escape | Key::Enter | Key::Space | Key::Tab),
        _ => false,
    }
}

/// Whether assistive technology's `action` is the user's use of a control. It scrolls, and moves its reading place, by itself.
fn uses_control(action: egui::accesskit::Action) -> bool {
    use egui::accesskit::Action;
    matches!(
        action,
        Action::Click
            | Action::Focus
            | Action::Collapse
            | Action::Expand
            | Action::ShowContextMenu
            | Action::CustomAction
            | Action::Decrement
            | Action::Increment
            | Action::SetValue
            | Action::ReplaceSelectedText
    )
}

/// Before a pass of the main window, with the input `raw` that it will have: notes what moves the keyboard.
pub(crate) fn note_input(app: &mut DesignApp, ctx: &egui::Context, raw: &egui::RawInput) {
    use egui::{Event, Key};
    if raw.viewport_id != egui::ViewportId::ROOT {
        return;
    }
    let canvas = ctx.memory(|m| m.focused()).is_none_or(|id| is_canvas(ctx, id));
    let busy = menu_or_dialog_open(app, ctx);
    app.panel_focus.gave_back = app.panel_focus.gives_back();
    if !busy {
        if !crate::chrome::command_bar_has_focus(ctx) {
            app.panel_focus.on_control = !canvas;
        }
        // The keys of a menu, a list or a dialog move the focus among the panel's controls no more than one pressed while the
        // mouse holds a control does. One that reaches the canvas may be the shortcut of a command that moves the focus, but
        // while a click or a command still moves it, such a key goes to the text.
        let held = ctx.input(|i| i.pointer.any_down());
        let settled = !app.panel_focus.settling(ctx);
        let moves = |key: Key, modifiers| if canvas { settled || leaves_text(key, modifiers) } else { moves_focus(ctx, key, modifiers) };
        if !held && raw.events.iter().any(|event| matches!(event, Event::Key { key, pressed: true, modifiers, .. } if moves(*key, *modifiers))) {
            app.panel_focus.mover = Mover::Keyboard;
        }
    }
    // After the keys: a press of the same frame has the focus last.
    for event in &raw.events {
        if let Event::PointerButton { pos, pressed: true, .. } = event {
            // Menus, lists and dialogs stand above the windows. What opened one decides, not a press in it.
            let above = ctx.layer_id_at(*pos).is_some_and(|layer| layer.order > egui::Order::Middle);
            if !above && !crate::panel_docking::modal_open(app) {
                let floating = crate::panel_docking::in_floating_window(ctx, *pos);
                app.panel_focus.mover = if floating { Mover::FloatingPanel } else { Mover::Mouse };
            }
        }
        if ends_use(event, busy) {
            app.panel_focus.acted = main_frame(ctx);
        }
    }
    if raw.events.iter().any(|event| matches!(event, Event::AccessKitActionRequest(request) if uses_control(request.action))) {
        app.panel_focus.mover = Mover::Assistive;
    }
}

/// Before a pass of the main window: takes the keys out of `raw`, with what came after them, while the focus is off the text
/// that is to have it back in a moment, or while a key that leaves the text has to wait. They come back in later passes, a
/// frame's events in each, and the new ones behind them. Returns whether the `synthetic` events, if any are queued, are to wait too.
pub(crate) fn hold_keys(app: &mut DesignApp, ctx: &egui::Context, raw: &mut egui::RawInput, synthetic: bool) -> bool {
    use egui::Event;
    if raw.viewport_id != egui::ViewportId::ROOT {
        return false;
    }
    app.panel_focus.replays = false;
    if matches!(app.panel_focus.held.front(), Some(Held::Synthetic)) && !synthetic {
        app.panel_focus.held.pop_front();
    }
    if !app.panel_focus.held.is_empty() {
        // Those were queued before this frame.
        app.panel_focus.hold_synthetic(synthetic);
        let held = &mut app.panel_focus.held;
        let new = std::mem::take(&mut raw.events);
        // The mouse's way joins the events before it, so that frames with nothing else empty the queue. After a button it
        // stays apart: it may be a drag.
        let way = |event: &Event| matches!(event, Event::PointerMoved(_) | Event::MouseMoved(_) | Event::MouseWheel { .. });
        match held.back_mut() {
            Some(Held::Input(last)) if new.iter().all(way) && !last.iter().any(|event| matches!(event, Event::PointerButton { .. })) => {
                last.extend(new);
            }
            _ if new.is_empty() => {}
            _ => held.push_back(Held::Input(new)),
        }
        if let Some(Held::Input(events)) = held.front_mut() {
            raw.events = std::mem::take(events);
            held.pop_front();
            app.panel_focus.replays = true;
        }
    }
    let gives_back = app.panel_focus.gives_back();
    let beside_text = text_takes_keys(app) && !crate::panel_docking::modal_open(app);
    // The field that a command was run from (Quick Apply, the command search) goes with the command.
    let off_text = gives_back
        && beside_text
        && ctx.memory(|m| m.focused()).is_some_and(|id| !is_canvas(ctx, id))
        && (app.panel_focus.mover == Mover::Command || !takes_typing(ctx));
    let settling = app.panel_focus.settling(ctx);
    // A click and a key may come in one frame, when the one before it was slow.
    let menu = menu_or_dialog_open(app, ctx);
    let from = if settling { Some(0) } else { raw.events.iter().position(|event| ends_use(event, menu)).map(|at| at + 1) };
    let typed = |event: &Event| {
        matches!(event, Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) | Event::Ime(_))
    };
    let to_text = from.filter(|_| off_text).and_then(|from| Some(from + raw.events.iter().skip(from).position(typed)?));
    // A key that leaves the text goes after what the click or the key before it does, which may be a command that opens a
    // flyout: in a frame of its own, once the focus has settled.
    let mut after = gives_back && settling;
    let leaving = raw.events.iter().position(|event| {
        let leaves = matches!(event, Event::Key { key, pressed: true, modifiers, .. } if leaves_text(*key, *modifiers));
        let waits = leaves && after;
        after |= typed(event) || matches!(event, Event::PointerButton { .. });
        waits
    });
    if let Some(at) = to_text.into_iter().chain(leaving.filter(|_| beside_text)).min() {
        let later = raw.events.split_off(at);
        app.panel_focus.held.push_front(Held::Input(later));
    }
    let focus = &mut app.panel_focus;
    let turn = !focus.replays && matches!(focus.held.front(), None | Some(Held::Synthetic));
    let waits = off_text && settling || !turn;
    if waits {
        focus.hold_synthetic(synthetic);
    }
    if waits || !focus.held.is_empty() {
        ctx.request_repaint();
    }
    waits
}

/// Before the main window's panels show: whether the focus went back to the text since the last pass, after the mouse or
/// a command had taken it into a panel. A flyout that closes as the focus leaves it stays open then.
pub(crate) fn comes_back(app: &mut DesignApp, ctx: &egui::Context) -> bool {
    let on_canvas = |id: Option<egui::Id>| id.is_some_and(|id| is_canvas(ctx, id));
    (app.panel_focus.gave_back || app.panel_focus.gives_back())
        && !on_canvas(app.panel_focus.focused)
        && on_canvas(ctx.memory(|m| m.focused()))
        && text_takes_keys(app)
}

/// At the end of a window's pass: whether the canvas takes the keyboard back for the text that is edited.
pub(super) fn gives_back(app: &mut DesignApp, ctx: &egui::Context) -> bool {
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        return false;
    }
    let focused = ctx.memory(|m| m.focused());
    // A menu or a flyout that opens in this pass takes the focus before it counts as open.
    let opening = focus::focus_came_with_open(ctx) && app.panel_focus.focused != focused;
    app.panel_focus.focused = focused;
    if !text_takes_keys(app) {
        // What the mouse does now takes the keyboard from no text: a panel in use when text begins to be edited keeps it.
        app.panel_focus.mover = Mover::Keyboard;
        return false;
    }
    if focused.is_some_and(|id| is_canvas(ctx, id)) {
        return false;
    }
    if opening {
        ctx.request_repaint();
        return false;
    }
    !menu_or_dialog_open(app, ctx) && (focused.is_none() || app.panel_focus.gives_back() && !takes_typing(ctx))
}
