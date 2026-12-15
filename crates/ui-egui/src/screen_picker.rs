//! Screen colour picks for the Color Picker's eyedropper, over the framework's one [`ScreenPick`]: a click on the
//! eyedropper button captures every monitor and shows the capture over each, where a click takes the colour under it;
//! a drag from the button let go outside the app's windows takes the colour there. The capture, its windows, the loupe
//! and the pixel mapping are the framework's (`craft_color_ui::ui::{ScreenPick, ScreenColorPicker}`).

use crate::DesignApp;
use craft_color_ui::ui::{ScreenColorPicker, ScreenPickGesture, ScreenPickerWords};
use craft_theme::Srgba;
use craft_ui::runtime::env::Env;
use std::hash::{Hash, Hasher};

/// What a pick belongs to: the active document and the open dialog. A pick whose target changes before it ends is
/// cancelled, and a colour it left is dropped.
fn target(app: &DesignApp) -> u64 {
    let doc = app.session.active().map(|d| d.uid);
    let dialog = app.ui.dialog.as_ref().map(|d| d.id.as_str());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (doc, dialog).hash(&mut hasher);
    hasher.finish()
}

/// Runs the pick for one pass: starts a requested capture (the test source in `services.screen_capture`, else the
/// platform's) and settles a finished one.
pub(crate) fn tick(app: &mut DesignApp, ctx: &egui::Context) {
    let target = target(app);
    match &app.services.screen_capture {
        Some(make) => app.screen_pick.tick_with(ctx, target, &|| make()),
        None => app.screen_pick.tick(ctx, target),
    }
}

/// Follows the eyedropper button's press for `owner`: a click starts a capture, and a drag let go outside the app's
/// windows takes the colour there.
pub(crate) fn hold(app: &mut DesignApp, ctx: &egui::Context, owner: impl Hash, gesture: ScreenPickGesture) -> Option<Srgba> {
    app.screen_pick.hold(ctx, owner, gesture)
}

/// The colour `owner`'s pick ended with, once.
pub(crate) fn take(app: &mut DesignApp, owner: impl Hash) -> Option<Srgba> {
    app.screen_pick.take(owner)
}

/// Whether a pick runs or waits for its capture; shortcuts wait meanwhile.
pub(crate) fn busy(app: &DesignApp) -> bool {
    app.screen_pick.busy()
}

/// Shows the running pick's capture windows, once per pass after the app's UI, and puts a capture failure (screen
/// recording not allowed, no capture on this platform) in the status bar.
pub(crate) fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    ScreenColorPicker::new(&mut app.screen_pick, "DesignCraft").show(ui);
    let words = Env::of(ui).words::<ScreenPickerWords>();
    if let Some(message) = app.screen_pick.take_status(&words) {
        app.status(message.text.as_str().to_owned());
    }
}
