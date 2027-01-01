//! Who has the keyboard after the mouse was used in a docked panel while text is edited.
//!
//! The rule: after any use of the mouse in a docked panel (a click, a right-click, a menu, a drop-down, a dialog opened
//! from it) and after a command opened the panel's flyout, the text has the keyboard again as soon as no menu, list or
//! dialog is open. The panel keeps it in three cases: a text or number field has the focus, or a list that renames a row or
//! takes typed letters; the keyboard or assistive technology moved the focus there; the panel floats, which makes it a
//! window of its own.
//!
//! The canvas takes the focus back at the end of a pass ([`gives_back`]). Auto-Collapse Iconic Panels, which closes a
//! flyout as the focus leaves it, lets that move pass ([`comes_back`]). The swatch list's slow second click renames a row
//! only if the focus did not move since the first, so a press in that list leaves the focus on the canvas in the first
//! place ([`press_keeps`]).

use super::{DesignApp, ScreenMode, is_canvas};
use craft_ui::runtime::{focus, keys, overlay};

/// What one window knows of how the keyboard left its canvas.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    /// The mouse, or a flyout that a command opened, took the keyboard from the text, and no key has moved the focus since.
    give_back: bool,
    /// What had the focus when the last pass ended.
    focused: Option<egui::Id>,
    /// A menu, a list or a dialog was open then.
    busy: bool,
    /// A control outside the canvas had the focus when no menu, list or dialog was last open.
    on_control: bool,
    /// The last pass with a mouse button down or released.
    pointer: u64,
}

fn seen_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique("canvas_panel_focus").with(viewport)
}

/// Assistive technology acts in the window `viewport` in the coming pass: the focus it sets is the user's choice, as one
/// set with the keyboard is.
pub(crate) fn note_assistive_action(ctx: &egui::Context, viewport: egui::ViewportId) {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Seen>(seen_id(viewport)).give_back = false);
}

/// Whether the focus is in a text or number field, or in a list that takes typed letters for Select by Name.
fn takes_typing(ctx: &egui::Context) -> bool {
    use craft_behavior::focus::OwnerClass;
    ctx.text_edit_focused()
        || crate::list_select::naming(ctx)
        || focus::focused_rec(ctx).is_some_and(|rec| rec.stop.text || matches!(rec.stop.keys.owner, OwnerClass::Text | OwnerClass::Recorder))
}

/// Whether one of the keys `pressed` in this pass moves the focus from control to control. In a field the arrows, Home
/// and End belong to the text.
fn moves_focus(ctx: &egui::Context, pressed: &[egui::Key]) -> bool {
    use egui::Key;
    let in_field = !pressed.is_empty() && takes_typing(ctx);
    pressed.iter().any(|key| match key {
        Key::Tab | Key::F6 => true,
        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::PageUp | Key::PageDown => !in_field,
        _ => false,
    })
}

/// Whether a press that needs no focus leaves it where it is: while text is edited and the canvas has it.
pub(crate) fn press_keeps(app: &mut DesignApp, ctx: &egui::Context) -> bool {
    app.session.wants_text() && ctx.memory(|m| m.focused()).is_some_and(|id| is_canvas(ctx, id))
}

/// Whether the keyboard goes to text: text is edited, and the window shows the panels beside it.
fn text_takes_keys(app: &mut DesignApp) -> bool {
    app.session.wants_text() && app.ui.screen_mode != ScreenMode::Presentation
}

/// Before the main window's panels show: whether the focus went back to the text since the last pass, after the mouse or
/// a command had taken it into a panel. A flyout that closes as the focus leaves it stays open then.
pub(crate) fn comes_back(app: &mut DesignApp, ctx: &egui::Context) -> bool {
    let seen = ctx.data(|data| data.get_temp::<Seen>(seen_id(egui::ViewportId::ROOT))).unwrap_or_default();
    let on_canvas = |id: Option<egui::Id>| id.is_some_and(|id| is_canvas(ctx, id));
    seen.give_back && !on_canvas(seen.focused) && on_canvas(ctx.memory(|m| m.focused())) && text_takes_keys(app)
}

/// At the end of a window's pass: whether the canvas takes the keyboard back for the text that is edited.
pub(super) fn gives_back(app: &mut DesignApp, ctx: &egui::Context) -> bool {
    let viewport = ctx.viewport_id();
    let pass = ctx.cumulative_pass_nr();
    let mut seen = ctx.data(|data| data.get_temp::<Seen>(seen_id(viewport))).unwrap_or_default();
    let (pressed_at, held) = ctx.input(|i| {
        let pointer = &i.pointer;
        (pointer.any_pressed().then(|| pointer.interact_pos()).flatten(), pointer.any_down() || pointer.any_released())
    });
    if held {
        seen.pointer = pass;
    }
    let main = viewport == egui::ViewportId::ROOT;
    let flyout = main && crate::panel_docking::any_flyout_open(app);
    // The flyout is a popup too, and the only one that leaves the keyboard to the text.
    let popups = overlay::open_popups(ctx);
    let busy = crate::panel_docking::modal_open(app) || egui::Popup::is_any_open(ctx) || popups.len() > usize::from(flyout);
    let pressed: Vec<egui::Key> = keys::pass_events(ctx)
        .into_iter()
        .filter_map(|(_, event)| match event {
            egui::Event::Key { key, pressed: true, .. } => Some(key),
            _ => None,
        })
        .collect();
    // The keys of a menu, a list or a dialog move no focus among the panel's controls. One that reached the canvas may run
    // a command that does (Control: Focus Control Panel).
    let was_canvas = seen.focused.is_some_and(|id| is_canvas(ctx, id));
    if !busy && !seen.busy && (moves_focus(ctx, &pressed) || (was_canvas && !pressed.is_empty())) {
        seen.give_back = false;
    }
    if let Some(at) = pressed_at {
        // A floating panel is a window of its own, which keeps the keyboard.
        seen.give_back = !main || !crate::panel_docking::in_floating_window(app, ctx, at);
    }
    let focused = ctx.memory(|m| m.focused());
    let canvas = focused.is_some_and(|id| is_canvas(ctx, id));
    // A menu or a flyout that opens in this pass takes the focus before it counts as open.
    let opened = focus::focus_came_with_open(ctx);
    let opening = opened && seen.focused != focused;
    if !busy && flyout && opened && !seen.on_control && popups.iter().any(|(layer, ..)| focus::focus_in_scope(ctx, *layer) == Some(true)) {
        // A command opened the flyout beside the text that had the keyboard; a click on its icon leaves it there.
        seen.give_back = true;
    }
    if !busy && !opening {
        seen.on_control = focused.is_some() && !canvas;
    }
    // A press moves the focus when its pass ends, and a menu it opens takes the focus as it shows, so the canvas still has
    // it for a pass or two.
    let text = text_takes_keys(app);
    if canvas && !busy && pass > seen.pointer + 2 || !text {
        seen.give_back = false;
    }
    (seen.focused, seen.busy) = (focused, busy);
    ctx.data_mut(|data| data.insert_temp(seen_id(viewport), seen));

    if text && opening {
        ctx.request_repaint();
    }
    text && !canvas && !busy && !opening && (focused.is_none() || seen.give_back && !takes_typing(ctx))
}
