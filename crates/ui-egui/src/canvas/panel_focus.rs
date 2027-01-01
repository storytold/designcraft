//! Who has the keyboard after the mouse was used in a panel while text is edited: the text. A style is clicked between two
//! words, and typing goes on. A control reached with the keyboard keeps it, and so does a clicked text field.

use super::{DesignApp, ScreenMode, is_canvas};
use craft_ui::runtime::{focus, keys, overlay};

/// How long after a click the canvas waits before it takes egui's focus: a list that waits for the double-click time to
/// pass, to rename the row clicked a second time, gives up when another widget has the focus. Nothing has it meanwhile,
/// and the canvas reads typed text and the tool's keys then too.
const SETTLE_TIME: f64 = craft_behavior::press::MULTI_CLICK_TIME + 0.1;

/// What one window knows of how the keyboard left its canvas.
#[derive(Clone, Copy, Debug)]
struct Seen {
    /// The mouse, or a flyout that opened, took the keyboard from the text, and no key has moved the focus since.
    give_back: bool,
    /// The canvas had the focus when the last pass ended.
    canvas: bool,
    /// Nothing had it then.
    nothing: bool,
    /// The last pass with a mouse button down or released, and its time.
    pointer: (u64, f64),
}

impl Default for Seen {
    fn default() -> Self {
        Seen { give_back: false, canvas: false, nothing: true, pointer: (0, f64::NEG_INFINITY) }
    }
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

/// What the end of a window's pass does about the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keyboard {
    /// The canvas takes it back from a panel.
    Canvas,
    /// Nothing has it until the canvas takes it ([`SETTLE_TIME`]).
    Nobody,
    /// It stays with the control that has it; the canvas takes it when nothing has it.
    Stays,
}

/// At the end of a window's pass: whether the keyboard goes back from a panel to the text. A control that the mouse, or
/// its flyout's opening, gave the focus loses it here at once.
pub(super) fn settle(app: &mut DesignApp, ctx: &egui::Context) -> Keyboard {
    let viewport = ctx.viewport_id();
    let pass = ctx.cumulative_pass_nr();
    let mut seen = ctx.data(|data| data.get_temp::<Seen>(seen_id(viewport))).unwrap_or_default();
    let (pressed_at, down, released, now) = ctx.input(|i| {
        let pointer = &i.pointer;
        (pointer.primary_pressed().then(|| pointer.interact_pos()).flatten(), pointer.any_down(), pointer.any_released(), i.time)
    });
    if down || released {
        seen.pointer = (pass, now);
    }
    let pressed: Vec<egui::Key> = keys::pass_events(ctx)
        .into_iter()
        .filter_map(|(_, event)| match event {
            egui::Event::Key { key, pressed: true, .. } => Some(key),
            _ => None,
        })
        .collect();
    // A key that reached the canvas may run a command that moves the focus (Control: Focus Control Panel).
    if moves_focus(ctx, &pressed) || (seen.canvas && !pressed.is_empty()) {
        seen.give_back = false;
    }
    let main = viewport == egui::ViewportId::ROOT;
    if let Some(at) = pressed_at {
        // A floating panel is a window of its own, which keeps the keyboard.
        seen.give_back = !main || !crate::panel_docking::in_floating_window(app, ctx, at);
    }
    let focused = ctx.memory(|m| m.focused());
    let canvas = focused.is_some_and(|id| is_canvas(ctx, id));
    let flyout = main && crate::panel_docking::any_flyout_open(app);
    if flyout && focused.is_some() && !canvas && (seen.canvas || seen.nothing) && focus::focus_came_with_open(ctx) {
        seen.give_back = true;
    }
    // A press moves the focus when its pass ends, and a menu it opens takes the focus as it shows, so the canvas still has
    // it for a pass or two.
    if canvas && pass > seen.pointer.0 + 2 || !app.session.wants_text() || app.ui.screen_mode == ScreenMode::Presentation {
        seen.give_back = false;
    }
    (seen.canvas, seen.nothing) = (canvas, focused.is_none());
    ctx.data_mut(|data| data.insert_temp(seen_id(viewport), seen));

    // The flyout is a popup too, and the only one that leaves the keyboard to the text.
    let popup_open = overlay::open_popups(ctx).len() > usize::from(flyout) || egui::Popup::is_any_open(ctx);
    // With Auto-Collapse Iconic Panels the framework closes a flyout when the focus leaves it.
    let closes = flyout && app.ui.dock_auto_collapse;
    if !seen.give_back || down || canvas || popup_open || closes || crate::panel_docking::modal_open(app) || takes_typing(ctx) {
        return Keyboard::Stays;
    }
    if let Some(id) = focused {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    let wait = seen.pointer.1 + SETTLE_TIME - now;
    if wait > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        return Keyboard::Nobody;
    }
    Keyboard::Canvas
}
