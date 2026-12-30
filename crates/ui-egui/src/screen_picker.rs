//! Screen colour picks for the Color Picker's eyedropper, over the framework's one [`ScreenPick`]: a click on the
//! eyedropper button captures every monitor and shows the capture over each, where a click takes the colour under it;
//! a drag from the button let go outside the app's windows takes the colour there. The capture, its windows, the loupe
//! and the pixel mapping are the framework's (`craft_color_ui::ui::{ScreenPick, ScreenColorPicker}`).

use crate::DesignApp;
use crate::dialogs::Dialog;
use craft_color_ui::ui::{ScreenColorPicker, ScreenPick, ScreenPickGesture, ScreenPickerWords};
use craft_theme::Srgba;
use craft_ui::runtime::access::{Politeness, announce};
use craft_ui::runtime::env::Env;
use serde_json::json;
use std::hash::{Hash, Hasher};

/// The draft field that tells one Color Picker from the next: set by its first eyedropper press.
const INSTANCE: &str = "_screenPick";

/// The app's screen pick and the dialog it was asked for.
#[derive(Default)]
pub(crate) struct Picks {
    pick: ScreenPick,
    /// The target of the dialog whose eyedropper was last pressed.
    target: Option<u64>,
    /// Numbers the dialogs that pressed it.
    instances: u64,
}

/// What a pick belongs to: the document and the dialog, this one of its kind. A pick whose target changes before it
/// ends is cancelled, and a colour it left is dropped.
fn target_of(doc: Option<u64>, dialog: Option<&Dialog>) -> u64 {
    let dialog = dialog.map(|d| (d.id.as_str(), d.fields.get(INSTANCE).and_then(serde_json::Value::as_u64)));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (doc, dialog).hash(&mut hasher);
    hasher.finish()
}

fn doc(app: &DesignApp) -> Option<u64> {
    app.session.active().map(|d| d.uid)
}

/// Runs the pick for one pass: drops a pick whose dialog closed or was replaced, even one still waiting to start, with
/// the frame a held drag kept; then starts a requested capture (the test source in `services.screen_capture`, else the
/// platform's) and settles a finished one.
pub(crate) fn tick(app: &mut DesignApp, ctx: &egui::Context) {
    let target = target_of(doc(app), app.ui.dialog.as_ref());
    let picks = &mut app.screen_pick;
    let dropped = picks.target.is_some_and(|t| t != target);
    if dropped {
        picks.pick.cancel();
    }
    // The tick settles the cancelled pick, which releases the capture's textures from the context; a pick replaced
    // without it would leave them allocated.
    match &app.services.screen_capture {
        Some(make) => picks.pick.tick_with(ctx, target, &|| make()),
        None => picks.pick.tick(ctx, target),
    }
    if dropped {
        // A fresh pick also releases a frame a held drag kept.
        picks.pick = ScreenPick::new();
        picks.target = None;
    }
}

/// Follows the eyedropper button's press in dialog `d` for `owner`: a click starts a capture, and a drag let go outside
/// the app's windows takes the colour there.
pub(crate) fn hold(app: &mut DesignApp, ctx: &egui::Context, d: &mut Dialog, owner: impl Hash, gesture: ScreenPickGesture) {
    // A held drag would only sample the app's own frame, which nothing uses (a release on the page takes its colour from
    // the page), yet costs a full-window read-back and a repaint each pass.
    if matches!(gesture, ScreenPickGesture::Held { .. }) {
        return;
    }
    let picks = &mut app.screen_pick;
    if !d.fields.contains_key(INSTANCE) {
        picks.instances += 1;
        d.fields.insert(INSTANCE.into(), json!(picks.instances));
    }
    let target = target_of(doc(app), Some(d));
    let picks = &mut app.screen_pick;
    picks.target = Some(target);
    let _ = picks.pick.hold(ctx, owner, gesture);
}

/// The colour `owner`'s pick ended with, once.
pub(crate) fn take(app: &mut DesignApp, owner: impl Hash) -> Option<Srgba> {
    app.screen_pick.pick.take(owner)
}

/// Whether a pick runs or waits for its capture; shortcuts wait meanwhile.
pub(crate) fn busy(app: &DesignApp) -> bool {
    app.screen_pick.pick.busy()
}

/// Shows the running pick's capture windows, once per pass after the app's UI, and puts a capture failure (screen
/// recording not allowed, no capture on this platform) in the status bar.
pub(crate) fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    let words = crate::framework_host::in_app_env(ui, &app.ui.language, |ui| {
        ScreenColorPicker::new(&mut app.screen_pick.pick, "DesignCraft").show(ui);
        Env::of(ui).words::<ScreenPickerWords>()
    });
    if let Some(message) = app.screen_pick.pick.take_status(&words) {
        // Focus stays on the eyedropper, so the failure is also announced through the live region.
        announce(ui.ctx(), message.text.as_str(), Politeness::Polite);
        app.status(message.text.as_str().to_owned());
    }
}
