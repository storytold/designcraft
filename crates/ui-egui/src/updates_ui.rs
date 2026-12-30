//! Software updates, background check at startup, and startup prompt modal.

use serde_json::Value;

use crate::DesignApp;

#[cfg(not(target_arch = "wasm32"))]
use craft_ui_panels::dialog::DialogHost;
#[cfg(not(target_arch = "wasm32"))]
use craft_update::stack_dialogs::{CheckChoice, UpdateCheckDialog};
#[cfg(not(target_arch = "wasm32"))]
use craft_update::updater::Status;
#[cfg(not(target_arch = "wasm32"))]
use craft_update::updater::{Action, Updater};

pub(crate) struct Runtime {
    #[cfg(not(target_arch = "wasm32"))]
    updater: Updater,
    #[cfg(not(target_arch = "wasm32"))]
    dialogs: DialogHost,
    /// The desktop app turns the check at start on; tests and the web build leave it off.
    #[cfg(not(target_arch = "wasm32"))]
    startup_check: bool,
    #[cfg(not(target_arch = "wasm32"))]
    check_requested: bool,
    /// The context of the last frame, to wake the UI when a check is queued from a menu callback.
    #[cfg(not(target_arch = "wasm32"))]
    repaint: Option<egui::Context>,
    /// The web build has no updater; its Help ▸ Check for Updates opens a window with a fixed message.
    #[cfg(target_arch = "wasm32")]
    pub(crate) manual_window_open: bool,
    /// A copy whose updates another program installs (a Launcher Nightly): Help ▸ Check for Updates
    /// says so, and the updater never runs or offers a build that would replace this channel.
    #[cfg(not(target_arch = "wasm32"))]
    managed: Option<&'static str>,
    /// The managed-copy message window is open.
    #[cfg(not(target_arch = "wasm32"))]
    managed_window_open: bool,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            updater: Updater::new(&crate::UPDATE_APP, env!("CARGO_PKG_VERSION")),
            #[cfg(not(target_arch = "wasm32"))]
            dialogs: DialogHost::new(),
            #[cfg(not(target_arch = "wasm32"))]
            startup_check: false,
            #[cfg(not(target_arch = "wasm32"))]
            check_requested: false,
            #[cfg(not(target_arch = "wasm32"))]
            repaint: None,
            #[cfg(target_arch = "wasm32")]
            manual_window_open: false,
            #[cfg(not(target_arch = "wasm32"))]
            managed: None,
            #[cfg(not(target_arch = "wasm32"))]
            managed_window_open: false,
        }
    }
}

impl DesignApp {
    /// Whether the app asks for a newer release when it starts (off until the desktop app turns it on).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_startup_update_check(&mut self, on: bool) {
        self.updates_rt.startup_check = on;
    }

    /// This copy's updates are installed by `who` (the Launcher for a Nightly): no check, no offer,
    /// and Help ▸ Check for Updates explains who updates it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_updates_managed(&mut self, who: Option<&'static str>) {
        self.updates_rt.managed = who;
        if who.is_some() {
            self.updates_rt.startup_check = false;
            self.updates_rt.check_requested = false;
        }
    }

    /// Whether another program installs this copy's updates.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn updates_managed(&self) -> bool {
        self.updates_rt.managed.is_some()
    }
}

pub(crate) fn check(app: &mut DesignApp) -> Result<Value, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if app.updates_rt.managed.is_some() {
            // Explain the Launcher instead of offering a build that would replace this channel.
            app.updates_rt.managed_window_open = true;
            if let Some(ctx) = &app.updates_rt.repaint {
                ctx.request_repaint();
            }
            return Ok(Value::Null);
        }
        app.updates_rt.check_requested = true;
        if let Some(ctx) = &app.updates_rt.repaint {
            ctx.request_repaint();
        }
        Ok(Value::Null)
    }
    #[cfg(target_arch = "wasm32")]
    {
        app.updates_rt.manual_window_open = true;
        Ok(Value::Null)
    }
}

pub(crate) fn tick(app: &mut DesignApp, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let rt = &mut app.updates_rt;
        rt.repaint = Some(ctx.clone());
        if rt.managed.is_some() {
            // Never tick a managed copy's updater: it would offer the stable channel's build.
            return;
        }
        if std::mem::take(&mut rt.check_requested) {
            rt.updater.check_now();
        } else if rt.startup_check {
            rt.updater.check_at_start();
        }
        rt.updater.tick(ctx);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

/// Show every non-idle check result (including the previous install's outcome), never over the update prompt.
#[cfg(not(target_arch = "wasm32"))]
fn sync_result_dialog(dialogs: &mut DialogHost, ctx: &egui::Context, status: &Status, prompt_open: bool) {
    if prompt_open || matches!(status, Status::Idle) {
        if dialogs.cancel::<UpdateCheckDialog>(ctx) {
            // Replacing the result with the prompt is not the user dismissing the updater's status.
            let _ = dialogs.take::<UpdateCheckDialog>();
        }
    } else if let Some(dialog) = dialogs.get_mut::<UpdateCheckDialog>() {
        dialog.set_status(status.clone());
    } else {
        // The separate prompt owns install eligibility; status-only dialogs need no install probe.
        let mut dialog = UpdateCheckDialog::new(env!("CARGO_PKG_VERSION")).with_self_updating(false);
        dialog.set_status(status.clone());
        dialogs.open(dialog);
    }
}

pub(crate) fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let own = crate::dialogs::framework::own_windows(app);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let rt = &mut app.updates_rt;
        if let Some(who) = rt.managed {
            if rt.managed_window_open {
                let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_string();
                let message = tr("Updates are managed by {who}.").replace("{who}", who);
                rt.managed_window_open =
                    message_dialog(&ctx, &app.ui.language, own, "updates_managed_dialog", tr("DesignCraft Updates"), message, tr("OK"));
            }
            return;
        }
        // Start installing and ask to close only with no unsaved documents. The install helper starts at exit.
        let clean = !app.session.documents().iter().any(|d| d.is_dirty());
        let installing = rt.updater.is_installing();
        match rt.updater.run(&mut rt.dialogs, clean) {
            Action::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            Action::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => {}
        }
        if !installing && rt.updater.is_installing() {
            // The worker started after this frame's tick, so wake the tick that starts polling it.
            ctx.request_repaint();
        }
        sync_result_dialog(&mut rt.dialogs, &ctx, rt.updater.status(), rt.updater.prompt_open());
        crate::framework_host::in_app_env(ui, &app.ui.language, |ui| rt.dialogs.run(ui));
        if let Some(answer) = rt.dialogs.take::<UpdateCheckDialog>() {
            match answer.ok() {
                Some(CheckChoice::CheckNow | CheckChoice::CheckAgain) => rt.check_requested = true,
                Some(CheckChoice::RestartToUpdate) => rt.updater.restart_to_update(),
                Some(CheckChoice::Close) | None => rt.updater.dismiss_status(),
                // Update and Download are choices of the separate update prompt, not this status dialog.
                _ => {}
            }
            ctx.request_repaint();
        }
    }

    #[cfg(target_arch = "wasm32")]
    if app.updates_rt.manual_window_open {
        let tr = |s: &str| crate::i18n::tr(&app.ui.language, s).to_string();
        let message = tr("Update check is not supported in the web browser.");
        app.updates_rt.manual_window_open =
            message_dialog(&ctx, &app.ui.language, own, "updates_web_dialog", tr("DesignCraft Updates"), message, tr("OK"));
    }
}

/// A message window of the updater: `title` over `message`, with one OK button, as a framework dialog in its own layer.
/// Enter, Escape and OK close it. Returns whether it is still open.
fn message_dialog(ctx: &egui::Context, lang: &str, own: bool, salt: &'static str, title: String, message: String, ok_label: String) -> bool {
    use craft_ui_panels::dialog::Dialog as FrameworkDialog;
    use craft_ui_panels::sections::{DialogRole, FooterButton};
    use craft_ui_widgets::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
    use craft_ui_widgets::display::Text;
    use craft_ui_widgets::runtime::overlay::Backdrop;
    let mut opened = true;
    let shown = crate::framework_host::dialog_area(ctx, lang, egui::Id::unique((salt, "host")), |ui| {
        let dialog = FrameworkDialog::new(title)
            .id_salt(salt)
            .opened(Bind::bound(&mut opened))
            .backdrop(Backdrop::None)
            .closable(false)
            .outer_gesture(false)
            .close_on_enter(true)
            .buttons(vec![FooterButton::new(ok_label, DialogRole::Accept)]);
        crate::dialogs::framework::in_own_window(dialog, own, true)
            .show(ui, |ui, _| {
                Text::new(message.clone()).sizing(Sizing::FillWidth).show(ui);
            })
            .output
    });
    opened && shown.inner.closed.is_none() && shown.inner.picked.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_engine::Session;

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_managed_copy_never_checks_and_explains_who_updates_it() {
        let mut app = DesignApp::new(Session::new(), Default::default());
        app.set_startup_update_check(true);
        app.set_updates_managed(Some("ArtCraft Launcher"));
        assert!(app.updates_managed());
        check(&mut app).unwrap();
        assert!(app.updates_rt.managed_window_open, "Help ▸ Check for Updates explains the Launcher");
        assert!(!app.updates_rt.check_requested, "a managed copy must not ask the stable feed");
        tick(&mut app, &egui::Context::default());
        assert!(!app.updates_rt.startup_check, "a managed copy never checks at start");
        app.set_updates_managed(None);
        assert!(!app.updates_managed());
    }

    /// Successor of the managed-copy window's egui `Window`: the framework dialog shows who updates this copy, stays open
    /// while nothing answers it, and Enter (its OK) closes it.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn the_managed_copy_dialog_shows_who_updates_it_and_enter_closes_it() {
        let mut app = DesignApp::new(Session::new(), Default::default());
        app.set_updates_managed(Some("ArtCraft Launcher"));
        check(&mut app).unwrap();
        let ctx = crate::test_window::context();
        ctx.enable_accesskit();
        let frame = |app: &mut DesignApp, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| show(app, ui));
            out.textures_delta.clear();
            out.platform_output
                .accesskit_update
                .map(|update| update.nodes.iter().filter_map(|(_, node)| node.label().map(str::to_owned)).collect::<Vec<_>>())
        };
        let mut labels = Vec::new();
        for _ in 0..3 {
            labels = frame(&mut app, Vec::new()).unwrap_or_default();
        }
        assert!(app.updates_rt.managed_window_open, "the dialog stays open while nothing answers it");
        assert!(labels.iter().any(|l| l == "Updates are managed by ArtCraft Launcher."), "the dialog says who updates this copy: {labels:?}");
        assert!(labels.iter().any(|l| l == "DesignCraft Updates"), "the dialog has its title: {labels:?}");
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }],
            );
        }
        frame(&mut app, Vec::new());
        assert!(!app.updates_rt.managed_window_open, "Enter, the dialog's OK, closes it");
    }

    #[test]
    fn default_runtime_is_idle() {
        let rt = Runtime::default();
        #[cfg(target_arch = "wasm32")]
        assert!(!rt.manual_window_open);
        #[cfg(not(target_arch = "wasm32"))]
        {
            assert!(!rt.startup_check);
            assert!(!rt.updater.prompt_open());
            assert_eq!(rt.updater.status(), &Status::Idle);
        }
    }

    /// The pinned updater polls its offer worker instead of asking it to repaint on completion.
    #[cfg(not(target_arch = "wasm32"))]
    fn offer_and_wait(updater: &mut Updater, release: craft_update::Release) {
        let ctx = egui::Context::default();
        updater.offer(release);
        assert!(updater.managed().is_none(), "the launcher manages this copy, so it ignored the offer");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !updater.prompt_open() {
            assert!(std::time::Instant::now() < deadline, "the offer opened no prompt");
            updater.tick(&ctx);
            if !updater.prompt_open() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn startup_prompt_shows_and_closes() {
        use craft_update::stack_dialogs::UpdatePromptDialog;

        let mut app = DesignApp::new(Session::new(), Default::default());
        let ctx = crate::test_window::context();
        let scratch = tempfile::tempdir().unwrap();
        app.updates_rt.updater = Updater::new(&crate::UPDATE_APP, env!("CARGO_PKG_VERSION")).with_pins_path(scratch.path().join("pins.json"));
        let release = craft_update::Release {
            tag: "v99.0.0".into(),
            version: craft_update::parse_version("99.0.0"),
            name: "DesignCraft 99.0.0".into(),
            html_url: "https://github.com/storytold/designcraft/releases/tag/v99.0.0".into(),
            ..Default::default()
        };
        offer_and_wait(&mut app.updates_rt.updater, release);

        let frame = |app: &mut DesignApp, events: Vec<egui::Event>| {
            let raw = egui::RawInput { events, ..Default::default() };
            let mut output = ctx.run_ui(raw, |ui| show(app, ui));
            output.textures_delta.clear();
        };
        for _ in 0..3 {
            frame(&mut app, Vec::new());
        }
        assert!(app.updates_rt.dialogs.is_open::<UpdatePromptDialog>());
        frame(
            &mut app,
            vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        );
        frame(&mut app, Vec::new());
        assert!(!app.updates_rt.dialogs.is_open::<UpdatePromptDialog>());
        assert!(!app.updates_rt.updater.prompt_open());
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn result_window_shows_every_status_but_idle() {
        let ctx = egui::Context::default();
        let mut dialogs = DialogHost::new();
        let shown = [
            Status::Checking,
            Status::UpToDate,
            Status::Failed("no network".into()),
            Status::RateLimited,
            Status::Installing,
            Status::Ready,
            Status::Managed,
            Status::Updated("0.2.0".into()),
            Status::InstallFailed("disk full".into()),
        ];
        for status in &shown {
            sync_result_dialog(&mut dialogs, &ctx, status, false);
            assert!(dialogs.is_open::<UpdateCheckDialog>(), "{status:?}");
            sync_result_dialog(&mut dialogs, &ctx, status, true);
            assert!(!dialogs.is_open::<UpdateCheckDialog>(), "{status:?} over the prompt");
        }
        sync_result_dialog(&mut dialogs, &ctx, &Status::Checking, false);
        sync_result_dialog(&mut dialogs, &ctx, &Status::Idle, false);
        assert!(!dialogs.is_open::<UpdateCheckDialog>());
    }
}
