//! The menu bar's editing commands for a text field in a dialog's own window (macOS).
//!
//! The menu bar takes ⌘A, ⌘C, ⌘X, ⌘V, ⌘Z and ⇧⌘Z before a window sees them, and the app reads its choice in the
//! main window's pass. A dialog in an OS window of its own is another viewport: egui keeps its keyboard focus apart
//! from the main window's, and its pass reads the input of its own window. [`WindowFields`] notes at the end of each
//! window's pass whether a text field there has the focus, and gives a window's next pass the events a command
//! stands for.

use egui::{Event, ViewportId, ViewportIdMap};

/// Text-field focus per window, and the events waiting for a window's next pass.
#[derive(Default)]
pub(crate) struct WindowFields {
    /// Whether a text field had the keyboard focus at the end of the window's last pass.
    focused: ViewportIdMap<bool>,
    /// The events a window's next pass gets.
    queued: ViewportIdMap<Vec<Event>>,
    /// The window a requested paste goes to. The integration answers a paste request in the main window's input.
    paste_to: Option<ViewportId>,
}

impl egui::Plugin for WindowFields {
    fn debug_name(&self) -> &'static str {
        "designcraft_window_fields"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        if input.viewport_id == ViewportId::ROOT {
            // The main window's input lists every open window: forget the closed ones.
            let open = |id: &ViewportId| *id == ViewportId::ROOT || input.viewports.contains_key(id);
            self.focused.retain(|id, _| open(id));
            self.queued.retain(|id, _| open(id));
            if self.paste_to.is_some_and(|to| !open(&to)) {
                self.paste_to = None;
            }
            if let Some(to) = self.paste_to
                && let Some(at) = input.events.iter().position(|e| matches!(e, Event::Paste(_)))
            {
                let paste = input.events.remove(at);
                self.queued.entry(to).or_default().push(paste);
                self.paste_to = None;
            }
        }
        if let Some(events) = self.queued.remove(&input.viewport_id) {
            input.events.extend(events);
        }
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        self.focused.insert(ctx.viewport_id(), ctx.text_edit_focused());
    }
}

/// Registers [`WindowFields`] on `ctx`.
pub(crate) fn install(ctx: &egui::Context) {
    ctx.add_plugin(WindowFields::default());
}

/// The window other than the one `ctx` is in that has the keyboard and a focused text field: a dialog's own window,
/// where the menu bar's editing commands go.
pub(super) fn field_window(ctx: &egui::Context) -> Option<ViewportId> {
    let current = ctx.viewport_id();
    let window = ctx.input(|i| i.raw.viewports.iter().find(|(id, info)| **id != current && info.focused == Some(true)).map(|(id, _)| *id))?;
    let focused = ctx.with_plugin(|fields: &mut WindowFields| fields.focused.get(&window).copied().unwrap_or(false)).unwrap_or(false);
    focused.then_some(window)
}

/// Gives `window`'s next pass `events`.
pub(super) fn send(ctx: &egui::Context, window: ViewportId, events: Vec<Event>) {
    ctx.with_plugin(|fields: &mut WindowFields| fields.queued.entry(window).or_default().extend(events));
}

/// Sends the paste the main window's integration answers with to `window`.
pub(super) fn paste_to(ctx: &egui::Context, window: ViewportId) {
    ctx.with_plugin(|fields: &mut WindowFields| fields.paste_to = Some(window));
}
