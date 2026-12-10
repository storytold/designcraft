#[cfg(not(target_arch = "wasm32"))]
use super::PendingDrop;
use super::clock::now_ms;
use super::services::Services;
use super::state::{CanvasCache, ImportRequest, ImportedFile, Perf, ScreenMode, UiState, View, second_window_viewport};
use super::{
    ControlRequest, ControlResponse, DesignApp, HashMap, InputGeneration, LivePreview, QuitState, Receiver, SCREENSHOT_MAX_AGGREGATE_BYTES,
    SCREENSHOT_MAX_IMAGE_BYTES, SCREENSHOT_MAX_REQUESTS, ScreenshotGeometry, Sender, Session, ShotRequest, UiRequest, Value, ViewInfo, about, canvas,
    chrome, cursors, dialogs, json, menus, new_document, page_history, panel_docking, shortcut_import, story_editor, theme, toolbar, updates_ui,
};

mod clipboard;
mod commands;
mod control;
pub(crate) mod file_dialogs;
mod files;
mod frame;
mod ime;
mod input;
mod keys;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod opening;
mod quit;
mod screenshot;
mod view;

#[cfg(test)]
pub(crate) use files::browser_import_tests;
pub use files::opens_as_document;

impl DesignApp {
    /// Installs the craft UI framework's runtime on `ctx`, on every target: the whole UI is the framework's.
    ///
    /// The runtime's pass hooks are what give the framework's components an env, a pointer snapshot and
    /// key state, and it refuses to install inside a pass, so a host calls this once after it made the
    /// context and before the first pass: the desktop shell and the browser runner with their creation
    /// context, a test with its own. A context that already has the runtime keeps it.
    pub fn install_framework(&mut self, ctx: &egui::Context) {
        self.install_framework_with_backend(ctx, craft_host::target::Backend::default());
    }

    /// Installs the UI for the display the desktop window actually opened on. A Wayland session
    /// may also run the window through XWayland.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn install_native_framework(&mut self, ctx: &egui::Context, window: &impl raw_window_handle::HasDisplayHandle) {
        use craft_host::target::Backend;
        use raw_window_handle::RawDisplayHandle;

        let backend = match window.display_handle().map(|handle| handle.as_raw()) {
            Ok(RawDisplayHandle::Wayland(_)) => Backend::Wayland,
            _ => Backend::X11,
        };
        self.install_framework_with_backend(ctx, backend);
    }

    fn install_framework_with_backend(&mut self, ctx: &egui::Context, backend: craft_host::target::Backend) {
        // The main window's frame: the app's own title bar where decorations are off, the bar under the macOS traffic lights.
        let chrome = if self.custom_titlebar {
            craft_host::target::WindowChrome::Integrated
        } else if self.integrated_titlebar {
            craft_host::target::WindowChrome::Inset
        } else {
            craft_host::target::WindowChrome::Native
        };
        crate::framework_transform::install_with(ctx, chrome, backend);
        // The canvas's tool cursor images reach the window past the runtime's cursor stage.
        crate::cursors::install(ctx);
    }

    /// Start the background font scan, establish the monotonic timing origin, and initialize document, view, input, screenshot, dialog and control state.
    pub fn new(session: Session, services: Services) -> Self {
        // The font menus and the first file opened need the installed fonts: catalog them now.
        designcraft_fonts::FontDb::global().scan_in_background();
        Self::new_state(session, services)
    }

    /// Construct the same app state for panel interactions without starting font discovery.
    /// Services, dialog state and timing initialization are otherwise the shipping initializer.
    #[cfg(test)]
    pub(crate) fn new_for_panel_tests(session: Session, services: Services) -> Self {
        Self::new_state(session, services)
    }

    fn new_state(session: Session, services: Services) -> Self {
        // The app owns the monotonic origin for recovery timing and frame pacing; `now_ms` itself
        // is process-global so screenshot deadlines stay comparable across hosts.
        let now = now_ms() / 1000.0;
        #[cfg(not(target_arch = "wasm32"))]
        let dialog_wake = std::sync::Arc::new(std::sync::OnceLock::new());
        DesignApp {
            pending_pdf: None,
            pending_pdf_rest: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            file_dialogs: file_dialogs::new_dialogs(dialog_wake.clone()),
            #[cfg(not(target_arch = "wasm32"))]
            asked: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            held_answers: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            dialog_wake,
            session,
            ui: UiState::default(),
            services,
            views: HashMap::new(),
            page_history: HashMap::new(),
            pdf_export_names: HashMap::new(),
            pdf_export_file_keys: HashMap::new(),
            canvas: CanvasCache::new(),
            #[cfg(not(target_arch = "wasm32"))]
            links_worker: crate::links_worker::State::default(),
            preflight: crate::preflight_worker::State::default(),
            canvas_rect: None,
            split: false,
            second_window: false,
            pane: 0,
            focus_pane: 0,
            other_pane: None,
            power_zoom: None,
            color_applied: false,
            perf: Perf::default(),
            synthetic: vec![],
            control_synthetic: vec![],
            native_actions: Default::default(),
            native_events_pending: Default::default(),
            host_order_frame: None,
            control_input_frame: Default::default(),
            clipboard_guard_installed: false,
            story_editor: None,
            control_rx: None,
            #[cfg(not(target_arch = "wasm32"))]
            agents: None,
            agent_input_roots: None,
            pending_shots: vec![],
            queued_shots: vec![],
            shot_token: 0,
            screenshot_geometry: None,
            screenshot_epoch: 0,
            synthetic_injected: false,
            injected_events: Vec::new(),
            injected_private: false,
            injected_generation: InputGeneration::default(),
            injected_pending: Default::default(),
            injected_settled: Default::default(),
            injected_settle_hook: false,
            #[cfg(not(target_arch = "wasm32"))]
            pending_drops: Vec::new(),
            #[cfg(test)]
            logic_tick_ticks: 0,
            #[cfg(test)]
            logic_frame_ticks: 0,
            #[cfg(test)]
            input_ticks: 0,
            styled: false,
            framework_fields: Vec::new(),
            framework_opacity_fields: Vec::new(),
            framework_opacity_component_stops: Vec::new(),
            fonts_lang: String::new(),
            fonts_system: false,
            restyle: false,
            fonts_ready: false,
            os_documents: Vec::new(),
            integrated_titlebar: false,
            custom_titlebar: false,
            window_maximized: false,
            pending_window_commands: vec![],
            native_menu: false,
            native_shortcuts: Default::default(),
            keymap: crate::keys::new_keymap(craft_keymap::Overrides::new()),
            key_dispatcher: crate::key_dispatch::Dispatcher::new(),
            shortcut_dialog: None,
            shortcut_answers: Default::default(),
            shortcut_codes: Default::default(),
            last_time: now,
            last_recovery: now,
            recovery_writing: false,
            egui_ctx: None,
            in_control: false,
            object_clip_text: None,
            object_clip_change: None,
            ime_marked: None,
            input_source: None,
            ime_discard: false,
            canvas_ime: false,
            ime_tracker: egui::ime_context::ImeContextTracker::new(),
            pending_ime_delete: None,
            ime_target: None,
            ime_interrupt: false,
            ime_canvas: None,
            quit_requested: false,
            close_requested_pending: false,
            quit_without_asking: false,
            quitting: None,
            lossy_save: None,
            idml_loss_accepted: Default::default(),
            waiting_save: None,
            #[cfg(not(target_arch = "wasm32"))]
            opening: Vec::new(),
            cursors: cursors::Images::default(),
            live_preview: LivePreview::default(),
            updates_rt: updates_ui::Runtime::default(),
        }
    }

    pub fn status(&mut self, s: impl Into<String>) {
        self.ui.status = s.into();
    }

    /// "<feature>: <error>" in the status bar: the feature name is translated, the engine's own
    /// error text stays as the engine wrote it.
    pub fn status_error(&mut self, feature: &str, error: impl std::fmt::Display) {
        self.ui.status = format!("{}: {error}", crate::i18n::tr(&self.ui.language, feature));
    }

    /// First frame only: load the saved colour profiles and make the saved Color Settings active.
    fn apply_saved_color_settings(&mut self) {
        if self.color_applied {
            return;
        }
        self.color_applied = true;
        for path in self.ui.color_profiles.clone() {
            if let Err(e) = self.session.execute("color.loadProfile", &json!({"path": path})) {
                log::warn!("Color Settings: {e}");
                self.status_error("Color Settings", e);
            }
        }
        if let Some(cs) = self.ui.color_settings.clone() {
            let known = cs.with_known_profiles();
            for (saved, used) in [(&cs.rgb, &known.rgb), (&cs.cmyk, &known.cmyk)] {
                if saved != used {
                    let e = format!("saved profile {saved} is not available; using {used}");
                    log::warn!("Color Settings: {e}");
                    self.status_error("Color Settings", e);
                }
            }
            let _ = designcraft_color::cms::set_active(&known);
        }
    }

    /// Queue and deadline work, run once per app callback.
    ///
    /// `logic_tick` runs on every call (a first pass, a later discarded pass, or a hidden
    /// `run_logic` tick) and consumes queues and deadlines once. Work that is genuinely once per
    /// presented layout frame lives in [`Self::ui_setup`] / [`Self::ui_frame_end`], which only a
    /// real `run_ui` pass calls. A hidden `run_logic` tick also reports pass index zero, so the
    /// pass index alone cannot identify a UI pass.
    pub fn logic(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        {
            self.logic_tick_ticks += 1;
        }
        // While an agent's queued input is applied, what it runs stays inside the agent's folders.
        let roots = self.agent_input_roots.clone();
        designcraft_engine::file_access::confine(roots.as_ref(), || self.logic_tick(ctx));
        self.release_agent_input();
    }

    /// Lay out the whole window. While an agent's queued input is applied, the commands it runs
    /// (shortcuts, clicks on menus and dialogs) stay inside the agent's folders.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let roots = self.agent_input_roots.clone();
        designcraft_engine::file_access::confine(roots.as_ref(), || self.ui_pass(ui));
        self.release_agent_input();
    }

    fn ui_pass(&mut self, ui: &mut egui::Ui) {
        #[cfg(test)]
        {
            self.input_ticks += 1;
        }
        let ctx = ui.ctx().clone();
        // The Transform pilot's field rects are this frame's only: a frame that draws no pilot field
        // (bespoke units, no selection, Properties hidden) reports none rather than the last ones.
        self.framework_fields.clear();
        self.framework_opacity_fields.clear();
        self.framework_opacity_component_stops.clear();
        self.canvas_ime = false;
        self.ime_canvas = None;
        self.ime_interrupt = false;
        // Fonts/theme must be installed from the real UI pass, before the font gate below: doing
        // this only from a hidden logic tick would make the first shown pass wait forever.
        if ctx.current_pass_index() == 0 {
            self.ui_setup(&ctx);
        }
        if !self.fonts_ready {
            // The first pass installs fonts and returns before any widget sees this frame's input.
            // Put an injected step back rather than acknowledge it as consumed.
            self.requeue_injected_batch();
            ctx.request_repaint();
            return;
        }
        crate::control::object_style_witness::begin(&ctx, self.ui.dialog.as_ref().is_some_and(|dialog| dialog.id == crate::object_style_dialog::ID));
        self.settle_live_preview();
        // Input consumers run once, in the live first UI pass, before layout. Hidden logic ticks
        // must not replay shortcuts or dropped files from stale input.
        if ctx.current_pass_index() == 0 {
            #[cfg(not(target_arch = "wasm32"))]
            self.take_pending_drops();
            menus::shortcuts(self, &ctx);
        }
        let t0 = now_ms();
        let t = theme::Tokens::get(&ctx);
        let presenting = self.ui.screen_mode == ScreenMode::Presentation;
        if presenting || self.ui.hidden_panels != 0 {
            panel_docking::cancel_gesture(&ctx);
        }
        canvas::begin_frame(&ctx);
        let dbg = std::env::var_os("DESIGNCRAFT_DEBUG_LAYOUT").is_some();
        if dbg {
            eprintln!("root start {:?}", ui.available_rect_before_wrap());
        }
        if !presenting {
            chrome::app_bar(self, ui);
            if dbg {
                eprintln!("after app bar {:?}", ui.available_rect_before_wrap());
            }
            if self.ui.control_bar && self.session.active().is_some() && self.ui.hidden_panels == 0 {
                chrome::control_bar(self, ui);
            }
            chrome::status_bar(self, ui);
            if dbg {
                eprintln!("after status {:?}", ui.available_rect_before_wrap());
            }
            if self.ui.hidden_panels != 1 {
                toolbar::show(self, ui);
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.pasteboard)).show(ui, |ui| {
            // The panel layout holds the canvas as its protected `canvas` panel.
            if presenting || self.ui.hidden_panels != 0 {
                self.canvas_area(ui, presenting);
            } else {
                panel_docking::show(self, ui);
            }
        });
        // New Window: pane 1 in a window of its own.
        if self.second_window
            && !presenting
            && let Some(title) = self.session.active().map(|d| format!("{} — 2", d.doc.title))
        {
            let fill = t.pasteboard;
            let ctx = ui.ctx().clone();
            let (size, at) = second_window_geometry(ctx.input(|i| i.viewport().monitor_size));
            let mut second = egui::ViewportBuilder::default().with_title(title).with_inner_size(size);
            if let Some(at) = at {
                second = second.with_position(at);
            }
            ctx.show_viewport_immediate(second_window_viewport(), second, |ui, class| {
                egui::CentralPanel::default().frame(egui::Frame::NONE.fill(fill)).show(ui, |ui| {
                    self.switch_pane(1);
                    if self.view().is_none() {
                        self.switch_pane(0);
                        let v = self.view().copied();
                        self.switch_pane(1);
                        if let (Some(mut v), Some(m)) = (v, self.view_mut()) {
                            v.fitted = false;
                            *m = v;
                        }
                    }
                    if ui.input(|i| i.pointer.any_pressed()) {
                        self.focus_pane = 1;
                    }
                    canvas::show(self, ui);
                });
                // The window's own pass ends here: with nothing else focused in it, its canvas takes the keyboard
                // (Escape, Tab and the clipboard reach it), as the main window's does at the end of its pass. An
                // embedded viewport draws in the main window's pass, which takes the target there.
                if class != egui::ViewportClass::EmbeddedWindow {
                    canvas::take_key_focus(self, ui.ctx());
                }
                if ui.input(|i| i.viewport().close_requested()) {
                    self.end_second_ime_viewport();
                    self.second_window = false;
                    self.focus_pane = 0;
                }
            });
            self.switch_pane(self.focus_pane);
        } else if self.second_window {
            // The child viewport does not run this pass (Presentation, or no document for its
            // title): its pass counter stops advancing, so treat it as gone and let the tracker
            // start a fresh context when the window is shown again.
            self.end_second_ime_viewport();
        }
        story_editor::show(self, &ctx);
        dialogs::show_in(self, &ctx, ui.is_enabled());
        about::show(self, &ctx);
        updates_ui::show(self, ui);
        menus::palette(self, &ctx);
        // Nothing else holds egui focus: the canvas does, so the runtime leaves Escape, Tab and the clipboard to the app.
        canvas::take_key_focus(self, &ctx);
        // The Escape the runtime's key stage kept from egui and nothing in this pass took.
        menus::window_escape(self, &ctx);
        // The IME is observed once, here: after the canvas, the floating panels, the story editor,
        // dialogs and Quick Apply have all applied this pass's commands and focus changes.
        canvas::ime_observe(self, &ctx);
        if self.custom_titlebar {
            chrome::resize_borders(self, ui);
        }
        for url in std::mem::take(&mut self.ui.pending_urls) {
            ctx.open_url(egui::OpenUrl::new_tab(url));
        }
        crate::control::object_style_witness::finish(&ctx, self.ui.dialog.as_ref().is_some_and(|dialog| dialog.id == crate::object_style_dialog::ID));
        if !ctx.will_discard() {
            // A settled UI pass has taken the injected step (a discarded pass has not). Keep
            // `injected_private` until the next raw-input hook, so this pass's end-pass clipboard
            // guard still sees the control provenance.
            self.synthetic_injected = false;
            self.injected_events.clear();
            self.injected_pending.store(false, std::sync::atomic::Ordering::Relaxed);
            self.injected_settled.store(false, std::sync::atomic::Ordering::Relaxed);
            self.ui_frame_end(&ctx);
        }
        self.perf.frame_ms = now_ms() - t0;
    }
}

/// A New Window's size and where to put it: 960 × 720 logical points, shrunk to about 90% of the current monitor's work
/// area (the monitor less the room a taskbar or Dock keeps) when that is smaller, and centred on it. A 1280 × 800 screen
/// at 150% therefore still shows the whole window.
pub(crate) fn second_window_geometry(monitor: Option<egui::Vec2>) -> (egui::Vec2, Option<egui::Pos2>) {
    /// The New Window's size when the monitor has room for it.
    const WANT: egui::Vec2 = egui::vec2(960.0, 720.0);
    /// The share of the work area the window may take.
    const SHARE: f32 = 0.9;
    /// The room a taskbar or Dock keeps at the monitor's bottom edge, which egui cannot see.
    const TASKBAR: f32 = 48.0;
    let Some(monitor) = monitor.filter(|m| m.x.is_finite() && m.y.is_finite() && m.x >= 1.0 && m.y >= 1.0) else {
        // No monitor reported: the wanted size, where the platform puts it.
        return (WANT, None);
    };
    let work = egui::vec2(monitor.x, (monitor.y - TASKBAR).max(1.0));
    let size = egui::vec2(WANT.x.min((work.x * SHARE).floor()), WANT.y.min((work.y * SHARE).floor()));
    let at = egui::pos2(((monitor.x - size.x) / 2.0).round().max(0.0), ((work.y - size.y) / 2.0).round().max(0.0));
    (size, Some(at))
}

#[cfg(test)]
mod second_window_geometry_tests {
    use super::*;

    /// New Window: 960 × 720 where the monitor has room; on a 1280 × 800 screen at 150% it shrinks to the work area and
    /// is centred, so it never runs off the screen; an unknown monitor keeps the wanted size.
    #[test]
    fn the_second_window_fits_the_monitor_it_opens_on() {
        let (size, at) = second_window_geometry(Some(egui::vec2(2560.0, 1440.0)));
        assert_eq!((size, at), (egui::vec2(960.0, 720.0), Some(egui::pos2(800.0, 336.0))), "room to spare: as it was, centred");
        let (size, at) = second_window_geometry(Some(egui::vec2(1280.0, 800.0)));
        assert!(size.y <= (800.0 - 48.0) * 0.9 + 0.5 && size.x <= 960.0, "it fits the work area: {size:?}");
        assert!(size.y < 720.0, "720 pt no longer fits an 800 pt screen less the taskbar: {size:?}");
        let at = at.expect("a known monitor centres it");
        assert!(
            at.x >= 0.0 && at.y >= 0.0 && at.x + size.x <= 1280.0 && at.y + size.y <= 800.0 - 48.0 + 0.5,
            "inside the work area: {at:?} {size:?}"
        );
        assert_eq!(second_window_geometry(None).0, egui::vec2(960.0, 720.0), "an unknown monitor keeps the wanted size");
    }
}
