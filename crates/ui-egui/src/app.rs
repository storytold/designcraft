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
        // The main window's frame: the app's own title bar where decorations are off, the bar under the macOS traffic lights.
        let chrome = if self.custom_titlebar {
            craft_host::target::WindowChrome::Integrated
        } else if self.integrated_titlebar {
            craft_host::target::WindowChrome::Inset
        } else {
            craft_host::target::WindowChrome::Native
        };
        crate::framework_transform::install_with(ctx, chrome);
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

    /// Take what the background exports have done: their progress while they run, then the file
    /// each wrote or the error that stopped it. The status bar shows the newest busy one as a
    /// progress bar; the Exports panel lists them all.
    /// Register a job the engine queued, whoever asked for it: the Exports panel lists every
    /// background export, including one started through the control channel or an agent.
    pub fn adopt_export_job(&mut self, job: u64, params: &Value) {
        if self.ui.export_jobs.iter().any(|j| j.id == job) {
            return;
        }
        let path = params.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
        let (uid, title) = self.session.active().map(|d| (d.uid, d.doc.title.clone())).unwrap_or((0, String::new()));
        self.ui.export_jobs.push(crate::state::ExportJob::queued(job, uid, title, "PDF", path));
    }

    /// Take each running job's progress. Returns whether a job finished on this poll, so the frame
    /// can draw once more without its progress bar even when nothing is left to poll.
    pub fn poll_export(&mut self) -> bool {
        if self.ui.export_jobs.is_empty() {
            return false;
        }
        let language = self.ui.language.clone();
        let mut finished: Option<u64> = None;
        for job in &mut self.ui.export_jobs {
            if !job.busy {
                continue;
            }
            let v = match self.session.execute("file.export.progress", &json!({"job": job.id})) {
                Ok(v) => v,
                Err(_) => {
                    // The job is gone (the session was replaced, or it was dropped): stop asking,
                    // and report the interruption like any other outcome so it reaches the bar.
                    job.busy = false;
                    job.result = Some(crate::state::ExportResult {
                        path: String::new(),
                        bytes: 0,
                        pages: 0,
                        warnings: Vec::new(),
                        error: Some(crate::i18n::tr(&language, "the export was interrupted").to_string()),
                        cancelled: false,
                    });
                    finished = Some(job.id);
                    continue;
                }
            };
            job.phase = v["phase"].as_str().unwrap_or("").to_string();
            job.done = v["done"].as_u64().unwrap_or(0) as usize;
            job.total = v["total"].as_u64().unwrap_or(0) as usize;
            job.page = v["page"].as_str().unwrap_or("").to_string();
            if v["busy"].as_bool().unwrap_or(false) {
                continue;
            }
            job.busy = false;
            job.result = Some(crate::state::ExportResult {
                path: v["path"].as_str().unwrap_or_default().to_string(),
                bytes: v["bytes"].as_u64().unwrap_or(0),
                pages: v["pages"].as_u64().unwrap_or(0),
                warnings: v["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
                error: v["error"].as_str().map(str::to_string),
                cancelled: v["cancelled"].as_bool().unwrap_or(false),
            });
            finished = Some(job.id);
        }
        let Some(id) = finished else { return false };
        let report = self.ui.export_jobs.iter().find(|j| j.id == id).and_then(|j| j.result.clone());
        let Some(result) = report else { return false };
        if let Some(e) = &result.error {
            self.status_error("Export PDF", e);
        } else if result.cancelled {
            self.status(crate::i18n::tr(&language, "Export cancelled"));
        } else {
            let mut message = crate::i18n::tr(&language, "Exported {path}").replace("{path}", &result.path);
            if !result.warnings.is_empty() {
                message.push_str(" (");
                message.push_str(&result.warnings.join("; "));
                message.push(')');
            }
            self.status(message);
        }
        true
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
            ctx.show_viewport_immediate(
                second_window_viewport(),
                egui::ViewportBuilder::default().with_title(title).with_inner_size([960.0, 720.0]),
                |ui, class| {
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
                },
            );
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
