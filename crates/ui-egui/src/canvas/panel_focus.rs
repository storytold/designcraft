//! Who has the keyboard after something moved it out of the text that is edited.
//!
//! The rule: what moved the keyboard last decides ([`Mover`]). After the mouse in a docked panel (a click, a right-click, a
//! menu, a drop-down, a dialog opened from it) and after a command that opened a docked panel's flyout, the text has the
//! keyboard again as soon as no menu, list or dialog is open. After a key, an action of assistive technology or a press in
//! a floating panel, which is a window of its own, the panel keeps it. A text or number field always keeps it, and so does a
//! list that renames a row or takes typed letters.
//!
//! Each mover is recorded where it acts, never read from where the focus went: the window's input before its pass
//! ([`note_input`]), and the command that opens the flyout or hands the keyboard over ([`PanelFocus::command_opened_flyout`],
//! [`PanelFocus::command_gave_keyboard`]).
//!
//! The canvas takes the focus back at the end of a pass ([`gives_back`]). A menu takes a frame or two to close, and a flyout
//! to open, and a key of those frames waits for the focus to come back ([`hold_keys`]). Auto-Collapse Iconic Panels, which
//! closes a flyout as the focus leaves it, lets the move back pass ([`comes_back`]). The swatch list's slow second click
//! renames a row only if the focus did not move since the first, so a press in that list leaves the focus on the canvas in
//! the first place ([`press_keeps`]).

use super::{DesignApp, ScreenMode, is_canvas};
use craft_ui::runtime::{focus, overlay};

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
    /// A screen reader or another assistive technology.
    Assistive,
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
    /// The last frame with a mouse button released, a key that ends a menu, or a command that opened a flyout.
    acted: u64,
    /// The keys that wait for the focus to settle, and what came after them.
    held: Vec<egui::Event>,
}

impl PanelFocus {
    /// A command opened the flyout of a docked panel in the frame `frame`. It opens beside the text, unless a control had the
    /// keyboard already or assistive technology ran the command.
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

    fn gives_back(&self) -> bool {
        matches!(self.mover, Mover::Mouse | Mover::Command)
    }

    fn settling(&self, ctx: &egui::Context) -> bool {
        ctx.cumulative_frame_nr() <= self.acted + SETTLING
    }
}

/// Whether the focus is in a text or number field, or in a list that takes typed letters for Select by Name.
fn takes_typing(ctx: &egui::Context) -> bool {
    use craft_behavior::focus::OwnerClass;
    ctx.text_edit_focused()
        || crate::list_select::naming(ctx)
        || focus::focused_rec(ctx).is_some_and(|rec| rec.stop.text || matches!(rec.stop.keys.owner, OwnerClass::Text | OwnerClass::Recorder))
}

/// Whether `key` moves the focus from control to control. In a field the arrows, Home and End belong to the text.
fn moves_focus(ctx: &egui::Context, key: egui::Key) -> bool {
    use egui::Key;
    match key {
        Key::Tab | Key::F6 => true,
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
        let moves = |key: Key| if canvas { settled || key == Key::F6 } else { moves_focus(ctx, key) };
        if !held && raw.events.iter().any(|event| matches!(event, Event::Key { key, pressed: true, .. } if moves(*key))) {
            app.panel_focus.mover = Mover::Keyboard;
        }
    }
    // After the keys: a press of the same frame has the focus last.
    for event in &raw.events {
        if let Event::PointerButton { pos, pressed: true, .. } = event {
            // Menus, lists and dialogs stand above the windows. What opened one decides, not a press in it.
            let above = ctx.layer_id_at(*pos).is_some_and(|layer| layer.order > egui::Order::Middle);
            if !above && !crate::panel_docking::modal_open(app) {
                let floating = crate::panel_docking::in_floating_window(app, ctx, *pos);
                app.panel_focus.mover = if floating { Mover::FloatingPanel } else { Mover::Mouse };
            }
        }
        if ends_use(event, busy) {
            app.panel_focus.acted = ctx.cumulative_frame_nr();
        }
    }
    if raw.events.iter().any(|event| matches!(event, Event::AccessKitActionRequest(_))) {
        app.panel_focus.mover = Mover::Assistive;
    }
}

/// Before a pass of the main window: takes the keys out of `raw`, with what came after them, while the focus is off the text
/// that is to have it back in a moment. They come back in a later pass, in their order. Returns whether synthetic keys are to
/// wait too.
pub(crate) fn hold_keys(app: &mut DesignApp, ctx: &egui::Context, raw: &mut egui::RawInput) -> bool {
    use egui::Event;
    if raw.viewport_id != egui::ViewportId::ROOT {
        return false;
    }
    let held = std::mem::take(&mut app.panel_focus.held);
    raw.events.splice(0..0, held);
    // The field that a command was run from (Quick Apply, the command search) goes with the command.
    let off_text = app.panel_focus.gives_back()
        && ctx.memory(|m| m.focused()).is_some_and(|id| !is_canvas(ctx, id))
        && text_takes_keys(app)
        && !crate::panel_docking::modal_open(app)
        && (app.panel_focus.mover == Mover::Command || !takes_typing(ctx));
    let settling = app.panel_focus.settling(ctx);
    // A click and a key may come in one frame, when the one before it was slow.
    let menu = menu_or_dialog_open(app, ctx);
    let from = if settling { Some(0) } else { raw.events.iter().position(|event| ends_use(event, menu)).map(|at| at + 1) };
    let typed = |event: &Event| {
        matches!(event, Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) | Event::Ime(_))
    };
    if off_text
        && let Some(from) = from
        && let Some(at) = raw.events.iter().skip(from).position(typed)
    {
        app.panel_focus.held = raw.events.split_off(from + at);
    }
    let waits = off_text && settling;
    if waits || !app.panel_focus.held.is_empty() {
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
