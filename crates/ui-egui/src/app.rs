#[cfg(not(target_arch = "wasm32"))]
use super::PendingDrop;
use super::clock::now_ms;
use super::services::Services;
use super::state::{CanvasCache, ImportRequest, ImportedFile, Perf, ScreenMode, UiState, View, second_window_viewport};
use super::{
    ControlRequest, ControlResponse, DesignApp, HashMap, InputGeneration, LivePreview, QuitState, Receiver, SCREENSHOT_MAX_AGGREGATE_BYTES,
    SCREENSHOT_MAX_IMAGE_BYTES, SCREENSHOT_MAX_REQUESTS, ScreenshotGeometry, Sender, Session, ShotRequest, UiRequest, Value, ViewInfo, about, canvas,
    chrome, cursors, dialogs, json, menus, new_document, page_history, panel_docking, screen_picker, shortcut_import, story_editor, theme, toolbar,
    updates_ui,
};

pub(crate) mod clipboard;
mod commands;
mod control;
pub(crate) mod control_clipboard;
pub(crate) mod file_dialogs;
mod files;
mod frame;
mod ime;
mod input;
mod keys;
pub(crate) mod link_open;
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
        // The menu bar's editing commands reach a text field in a dialog's own window.
        crate::menus::window_fields::install(ctx);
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
        #[cfg(not(target_arch = "wasm32"))]
        let file_panels = {
            let wake = dialog_wake.clone();
            let (service, panels) = craft_dialogs::service::FileService::new(craft_dialogs::Wake::new(move || {
                if let Some(ctx) = wake.get() {
                    egui::Context::request_repaint(ctx);
                }
            }));
            crate::framework_host::set_files(std::sync::Arc::new(service));
            panels
        };
        DesignApp {
            pending_pdf: None,
            pending_pdf_rest: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            file_dialogs: file_dialogs::new_dialogs(dialog_wake.clone()),
            #[cfg(not(target_arch = "wasm32"))]
            file_panels,
            #[cfg(not(target_arch = "wasm32"))]
            asked: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            held_answers: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            dialog_wake,
            #[cfg(not(target_arch = "wasm32"))]
            last_dialog: None,
            #[cfg(not(target_arch = "wasm32"))]
            dialog_closed_frame: None,
            session,
            ui: UiState::default(),
            services,
            views: HashMap::new(),
            page_history: HashMap::new(),
            pdf_export_names: HashMap::new(),
            pdf_export_file_keys: HashMap::new(),
            preset_rows: Default::default(),
            canvas: CanvasCache::new(),
            #[cfg(not(target_arch = "wasm32"))]
            links_worker: crate::links_worker::State::default(),
            link_open: Default::default(),
            find_missing: None,
            preflight: crate::preflight_worker::State::default(),
            canvas_rect: None,
            screen_pick: Default::default(),
            split: false,
            second_window: false,
            detached: None,
            second_window_place: SecondWindowPlace::default(),
            pane: 0,
            focus_pane: 0,
            home_over: None,
            other_pane: None,
            power_zoom: None,
            color_applied: false,
            queued_open_dialogs: Default::default(),
            asked_paste: None,
            perf: Perf::default(),
            synthetic: vec![],
            control_synthetic: vec![],
            native_actions: Default::default(),
            native_events_pending: Default::default(),
            host_order_frame: None,
            control_input_frame: Default::default(),
            clipboard_guard_installed: false,
            control_clipboard: Default::default(),
            story_editor: None,
            story_editor_view: Default::default(),
            spelling_context: None,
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
            appearance: crate::appearance::Appearance::memory(),
            fonts_ready: false,
            os_documents: Vec::new(),
            integrated_titlebar: false,
            custom_titlebar: false,
            window_maximized: false,
            window_fitted: false,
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
            copy_from_elsewhere: false,
            #[cfg(not(target_arch = "wasm32"))]
            copying: None,
            #[cfg(target_arch = "wasm32")]
            object_clip_text: None,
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
            data_merge_notice: None,
            clipboard_size_status: None,
        }
    }

    pub fn status(&mut self, s: impl Into<String>) {
        self.ui.status = s.into();
        self.clipboard_size_status = None;
    }

    /// [`DesignApp::status`] for a message that comes away from the keyboard focus: the status
    /// line shows it and the polite live region says it on the next frame.
    pub fn status_announced(&mut self, s: impl Into<String>) {
        self.status(s);
        self.ui.status_announce = Some(self.ui.status.clone());
    }

    /// "<feature>: <error>" in the status bar: the feature name is translated, the engine's own
    /// error text stays as the engine wrote it.
    pub fn status_error(&mut self, feature: &str, error: impl std::fmt::Display) {
        self.status(format!("{}: {error}", crate::i18n::tr(&self.ui.language, feature)));
    }

    /// Once, before the first file opens (desktop startup) or else on the first frame: load the saved colour profiles,
    /// make the saved Color Settings the working settings, and give the shown document its colour context under them.
    pub fn apply_saved_color_settings(&mut self) {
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
            if let Err(e) = designcraft_color::cms::set_working(&known) {
                log::warn!("Color Settings: {e}");
                self.status_error("Color Settings", e);
            }
            self.session.sync_color();
        }
        // Documents opened before the settings were applied (from the command line) have Detect
        // Edges outlines traced under the defaults.
        self.session.refresh_outlines();
    }

    /// The documents' profile notices ("Profile <name> isn't available; using <working name>") in the status line, and
    /// through the live region: they come from an open or a switch of document, away from where the focus is.
    fn show_profile_notices(&mut self, ctx: &egui::Context) {
        let notices = self.session.take_profile_notices();
        if notices.is_empty() {
            return;
        }
        let text = notices.join("; ");
        self.status(text.clone());
        craft_ui_widgets::contract::announce(ctx, text, craft_ui_widgets::contract::Politeness::Polite);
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
        // The dock asks for the Paragraph panel menu's rows again in this window's passes; a frame with no pass (a
        // minimized window) keeps what the last one asked.
        if ctx.current_pass_index() == 0 {
            self.ui.paragraph_menu_asked = false;
        }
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
        let (text, content) =
            self.session.active().map(|st| (st.selection.items.is_empty() && st.selection.text.is_some(), st.selection.content)).unwrap_or_default();
        self.ui.effects_selection_ended(text, content);
        // Input consumers run once, in the live first UI pass, before layout. Hidden logic ticks
        // must not replay shortcuts or dropped files from stale input.
        screen_picker::tick(self, &ctx);
        if ctx.current_pass_index() == 0 {
            #[cfg(not(target_arch = "wasm32"))]
            self.take_pending_drops();
            // A screen pick takes the keys while it runs: Escape cancels it in its capture windows.
            if !screen_picker::busy(self) {
                menus::shortcuts(self, &ctx);
            }
            self.show_profile_notices(&ctx);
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
        // A focus request for a Control panel that isn't drawn this frame (the document closed or
        // Presentation began first) lapses instead of taking focus later, unasked.
        if presenting || !self.ui.control_bar || self.session.active().is_none() || self.ui.hidden_panels != 0 {
            self.ui.control_bar_focus_pending = false;
        }
        // Settled every frame, drawn or not, so a hidden Control panel doesn't bring back a stale choice.
        crate::selection_context::settle_table_choice(self);
        // A hidden Control panel announces nothing on its return, and a choice made meanwhile doesn't silence the
        // next change.
        if presenting || !self.ui.control_bar || self.session.active().is_none() || self.ui.hidden_panels != 0 {
            self.ui.control_bar_last_mode = None;
            self.ui.control_bar_mode_chosen = false;
        }
        if !presenting {
            chrome::app_bar(self, ui);
            if dbg {
                eprintln!("after app bar {:?}", ui.available_rect_before_wrap());
            }
            // Drawn before `status_bar` so a bottom-docked Control panel sits below the status bar (outer-in).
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
        // A detached document closed elsewhere (File › Close) returns the second window to the view
        // of the active document.
        if let Some(uid) = self.detached
            && !self.session.documents().iter().any(|d| d.uid == uid)
        {
            self.end_second_ime_viewport();
            self.detached = None;
        }
        // New Window: pane 1 in a window of its own, or the detached document in it.
        if !self.second_window && self.detached.is_none() {
            // Nothing of it is open: the next New Window is placed from where its parent and its display are then.
            self.second_window_place.closed();
        }
        let detached = self.detached.and_then(|uid| {
            let doc = self.session.documents().iter().find(|d| d.uid == uid)?;
            Some((uid, doc.title()))
        });
        if !presenting && let Some((uid, title)) = detached {
            let fill = t.pasteboard;
            let band_fill = t.tab_strip;
            let rule = t.border;
            let ctx = ui.ctx().clone();
            // The root viewport's own facts: the parent window in monitor space, the decoration around its content, and
            // the size of the monitor it is on. They are read to place the window once, when it opens; every pass after
            // that builds the same viewport, so dragging either window to another display, or plugging one in, cannot
            // resize or move the window.
            let (parent, frame, monitor) = ctx.input(|i| {
                let v = i.viewport();
                let frame = match (v.outer_rect, v.inner_rect) {
                    (Some(outer), Some(inner)) => (outer.size() - inner.size()).max(egui::Vec2::ZERO),
                    _ => egui::Vec2::ZERO,
                };
                (v.outer_rect, frame.max(least_frame()), v.monitor_size)
            });
            let second = second_window_builder(title, self.second_window_place.opening(parent, frame, monitor, edge_room()));
            ctx.show_viewport_immediate(second_window_viewport(), second, |ui, class| {
                let Some(index) = self.session.documents().iter().position(|d| d.uid == uid) else {
                    self.end_second_ime_viewport();
                    self.detached = None;
                    return;
                };
                let Some((title, dirty)) = self.session.documents().get(index).map(|d| (d.title(), d.is_dirty())) else {
                    self.end_second_ime_viewport();
                    self.detached = None;
                    return;
                };
                let lang = self.ui.language.clone();
                let tr = |s: &str| crate::i18n::tr(&lang, s).to_string();
                let mut events = Vec::new();
                let band = egui::Panel::top("detached_tab_band").frame(egui::Frame::NONE.fill(band_fill)).resizable(false).show(ui, |ui| {
                    let tab = craft_ui_widgets::tabs::DocumentTab::new(uid, crate::rtl::isolate(&title))
                        .modified(dirty)
                        .close_label(format!("{} {title}", tr("Close")));
                    let tabs = [tab];
                    let strip = craft_ui_widgets::tabs::DocumentTabs::new(tr("Documents"), &tabs).selected(uid).reorderable(true).tear_off(true);
                    strip.show(ui).events
                });
                // The rule along the band's bottom edge, as the main strip has it.
                ui.painter().line_segment([band.response.rect.left_bottom(), band.response.rect.right_bottom()], egui::Stroke::new(1.0, rule));
                events.extend(band.inner);
                egui::CentralPanel::default().frame(egui::Frame::NONE.fill(fill)).show(ui, |ui| {
                    let previous = self.session.swap_active(Some(index));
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
                    if ui.input(|i| i.pointer.any_pressed() || i.viewport().focused == Some(true)) {
                        self.focus_pane = 1;
                    }
                    canvas::show(self, ui);
                    let count = self.session.documents().len();
                    let restore = match previous {
                        Some(i) if count > 0 => Some(i.min(count - 1)),
                        _ => None,
                    };
                    self.session.swap_active(restore);
                });
                // The window's own pass ends here: with nothing else focused in it, its canvas takes the keyboard
                // (Escape, Tab and the clipboard reach it), as the main window's does at the end of its pass. An
                // embedded viewport draws in the main window's pass, which takes the target there.
                if class != egui::ViewportClass::EmbeddedWindow {
                    canvas::take_key_focus(self, ui.ctx());
                }
                for event in events {
                    match event {
                        craft_ui_widgets::tabs::DocumentTabsEvent::CloseRequested(tab_uid) if tab_uid == uid => {
                            crate::menus::close_document(self, Some(index));
                        }
                        craft_ui_widgets::tabs::DocumentTabsEvent::TornOff { .. } => {
                            if let Err(e) = self.run("window.attachDocument", json!({})) {
                                self.status(e);
                            }
                        }
                        _ => {}
                    }
                }
                // Closing the detached document's window returns it to the main window's tabs; it does not close the
                // document.
                if ui.input(|i| i.viewport().close_requested()) && self.detached == Some(uid) {
                    self.end_second_ime_viewport();
                    self.detached = None;
                    if let Some(i) = self.session.documents().iter().position(|d| d.uid == uid) {
                        self.session.set_active(i);
                    }
                    self.focus_pane = 0;
                }
            });
            self.switch_pane(0);
        } else if self.second_window
            && !presenting
            && let Some(title) = self.session.active().map(|d| format!("{} — 2", d.doc.title))
        {
            let fill = t.pasteboard;
            let ctx = ui.ctx().clone();
            // The root viewport's own facts: the parent window in monitor space, the decoration around its content, and
            // the size of the monitor it is on. They are read to place the window once, when it opens; every pass after
            // that builds the same viewport, so dragging either window to another display, or plugging one in, cannot
            // resize or move the New Window.
            let (parent, frame, monitor) = ctx.input(|i| {
                let v = i.viewport();
                let frame = match (v.outer_rect, v.inner_rect) {
                    (Some(outer), Some(inner)) => (outer.size() - inner.size()).max(egui::Vec2::ZERO),
                    _ => egui::Vec2::ZERO,
                };
                (v.outer_rect, frame.max(least_frame()), v.monitor_size)
            });
            let second = second_window_builder(title, self.second_window_place.opening(parent, frame, monitor, edge_room()));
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
        } else if self.second_window || self.detached.is_some() {
            // The child viewport does not run this pass (Presentation, or no document for its
            // title): its pass counter stops advancing, so treat it as gone and let the tracker
            // start a fresh context when the window is shown again.
            self.end_second_ime_viewport();
            // Its native window is gone too, so when it shows again it is placed from where its parent and display are then.
            self.second_window_place.closed();
        }
        story_editor::show(self, &ctx);
        dialogs::show_in(self, &ctx, ui.is_enabled());
        screen_picker::show(self, ui);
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

/// What a monitor keeps clear at its edge for a taskbar, Dock or menu bar — room egui cannot see, because `monitor_size`
/// is the whole monitor (`egui-winit` takes `current_monitor().size()`) and never its work area.
///
/// The rule a value states: only the monitor at the desktop origin — the primary — is charged room at its bottom edge,
/// where the taskbar that is always there sits. A second display keeps nothing, because its taskbar may be at another
/// edge or not shown at all and a Dock or menu bar may be on the left or hidden: room nothing uses would only make the
/// window smaller than the monitor it is on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum EdgeRoom {
    /// The primary monitor keeps `points` at its bottom edge for the taskbar there.
    PrimaryBottom(f32),
    /// No monitor keeps anything.
    Nothing,
}

/// The room a taskbar takes at the bottom of the primary monitor: 48 pt, its height at 100%.
const TASKBAR: f32 = 48.0;

/// The room a New Window keeps clear on the desktop it opens on: the primary monitor's bottom edge, where the taskbar that
/// is always there sits. A browser tab has no taskbar of ours inside it, so a New Window there keeps nothing clear.
fn edge_room() -> EdgeRoom {
    if cfg!(target_arch = "wasm32") { EdgeRoom::Nothing } else { EdgeRoom::PrimaryBottom(TASKBAR) }
}

/// The least decoration a New Window has around its content: a title bar. The main window's own decoration can't stand
/// in for it where the main window draws its own title bar (Windows turns its decorations off) while the New Window keeps
/// the system's, so at least this much is kept clear. A browser tab has no title bar.
fn least_frame() -> egui::Vec2 {
    if cfg!(target_arch = "wasm32") { egui::Vec2::ZERO } else { egui::vec2(0.0, TITLE_BAR) }
}

/// The height of a system title bar, at its tallest at 100% (Windows 11).
const TITLE_BAR: f32 = 32.0;

/// Where a New Window is: the size and the outer corner it opened with, worked out once, on the pass that shows it.
///
/// `show_viewport_immediate` patches a changed builder into the window that is already open, so a place worked out from
/// the parent and the display on every pass would resize and move the New Window as soon as the user drags either window
/// to another display, or plugs one in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SecondWindowPlace {
    place: Option<(egui::Vec2, Option<egui::Pos2>)>,
}

impl SecondWindowPlace {
    /// The place to open a New Window with: the root viewport's outer rect (the parent window in monitor space), the
    /// decoration around its content, the size of the monitor it is on, and the room rule to place with — worked out the
    /// first time this is asked and returned unchanged after that, until the window closes.
    fn opening(
        &mut self,
        parent: Option<egui::Rect>,
        frame: egui::Vec2,
        monitor: Option<egui::Vec2>,
        room: EdgeRoom,
    ) -> (egui::Vec2, Option<egui::Pos2>) {
        *self.place.get_or_insert_with(|| second_window_geometry(parent, frame, monitor, room))
    }

    /// The New Window closed: the next one is placed from its own parent and display, not from this one's.
    fn closed(&mut self) {
        self.place = None;
    }
}

/// The New Window's own viewport: its place, and the same values on every pass after it opens.
fn second_window_builder(title: impl Into<String>, (size, at): (egui::Vec2, Option<egui::Pos2>)) -> egui::ViewportBuilder {
    let mut builder = egui::ViewportBuilder::default().with_title(title).with_inner_size(size);
    if let Some(at) = at {
        builder = builder.with_position(at);
    }
    builder
}

/// A New Window's size and outer corner in monitor space: 960 × 720 logical points, shrunk to about 90% of its monitor's
/// work area when that is smaller, centred on the parent window `parent` (the root viewport's outer rect) and kept inside
/// the work area of the monitor the parent is on. A 1280 × 800 screen at 150% therefore still shows the whole window.
///
/// `frame` is the decoration around the window's content — the parent's outer size less its inner size, since both windows
/// of one app are decorated alike — because a position names the outer corner: the whole window is what has to fit.
///
/// The placement rule: egui reports a monitor's size and never its origin, so the monitor is taken to be the
/// monitor-sized rectangle that holds the parent's centre ([`monitor_under`]). The window is centred on the parent and
/// clamped into that rectangle's work area; where the rectangle cannot be trusted no position is sent and the platform
/// places the window, as it does the main one, since an unclamped position can put the title bar off the screen. Nothing assumes the parent is on the primary display: a display to the right, to the
/// left (negative x), above (negative y) or below is placed on itself, and the desktop origin only decides where the
/// taskbar room of `room` applies.
fn second_window_geometry(
    parent: Option<egui::Rect>,
    frame: egui::Vec2,
    monitor: Option<egui::Vec2>,
    room: EdgeRoom,
) -> (egui::Vec2, Option<egui::Pos2>) {
    /// The New Window's size when the monitor has room for it.
    const WANT: egui::Vec2 = egui::vec2(960.0, 720.0);
    /// The share of the work area the window may take.
    const SHARE: f32 = 0.9;
    let Some(monitor) = monitor.filter(|m| m.x.is_finite() && m.y.is_finite() && m.x >= 1.0 && m.y >= 1.0) else {
        // No monitor reported: the wanted size, where the platform puts it.
        return (WANT, None);
    };
    // The monitor the parent is on, so far as egui's report of it allows.
    let area = parent.and_then(|parent| monitor_under(parent, monitor));
    // The room is the primary's, so it applies where the parent is on the monitor at the desktop origin and nowhere else.
    // A monitor that cannot be placed keeps it: a window slightly smaller than it needs to be is a nuisance, while one
    // whose bottom edge is under the taskbar cannot be resized by its corner.
    let room = match room {
        EdgeRoom::PrimaryBottom(points) if area.is_none_or(|area| area.min == egui::Pos2::ZERO) => points.max(0.0),
        _ => 0.0,
    };
    let work = egui::vec2(monitor.x, (monitor.y - room).max(1.0));
    let size = egui::vec2(WANT.x.min((work.x * SHARE).floor()), WANT.y.min((work.y * SHARE).floor()));
    let Some(parent) = parent else {
        return (size, None);
    };
    // A position names the window's outer corner, so it is the whole window — its content and the decoration around it —
    // that is centred and kept inside the work area.
    let outer = size + frame.max(egui::Vec2::ZERO);
    let wanted = parent.center() - outer / 2.0;
    let Some(area) = area else {
        // A display laid out off the grid the parent's rect implies: the platform places it, rather than a position that
        // may not be on any monitor (egui-winit sends it straight to the window) or a clamp to a rectangle that may not be
        // its monitor.
        return (size, None);
    };
    let work_area = egui::Rect::from_min_max(area.min, egui::pos2(area.max.x, area.max.y - room));
    let at = egui::pos2(
        wanted.x.clamp(work_area.min.x, (work_area.max.x - outer.x).max(work_area.min.x)),
        wanted.y.clamp(work_area.min.y, (work_area.max.y - outer.y).max(work_area.min.y)),
    );
    (size, Some(at.round()))
}

/// The monitor holding `parent`'s centre, so far as egui's report of it allows: a monitor's size, never its origin.
///
/// Monitors meet at their edges and the desktop's origin is the primary monitor's top-left corner, so in the arrangements
/// a display gets — right of, left of (negative x), above (negative y) or below the primary — a monitor starts at a whole
/// multiple of its own size on each axis, which `div_euclid` finds, negatives included.
///
/// `None` when the parent does not fit inside the monitor-sized rectangle that implies: the display is laid out off that
/// grid (a neighbour of another size, an offset second screen). Nothing may then be clamped to it, and the caller only
/// centres on the parent.
fn monitor_under(parent: egui::Rect, monitor: egui::Vec2) -> Option<egui::Rect> {
    // Per axis: the multiple of the monitor's size at or below the parent's centre, without assuming the primary monitor.
    let start = |centre: f32, size: f32| centre.div_euclid(size) * size;
    let at = egui::pos2(start(parent.center().x, monitor.x), start(parent.center().y, monitor.y));
    let area = egui::Rect::from_min_size(at, monitor);
    (area.min.x <= parent.min.x && area.min.y <= parent.min.y && area.max.x >= parent.max.x && area.max.y >= parent.max.y).then_some(area)
}

#[cfg(test)]
mod second_window_geometry_tests {
    use super::*;

    /// A monitor of `size` points whose top-left corner is `at` in monitor space.
    fn monitor(at: egui::Pos2, size: egui::Vec2) -> egui::Rect {
        egui::Rect::from_min_size(at, size)
    }

    /// The rule the app places with: the primary monitor keeps 48 pt at its bottom edge.
    fn taskbar() -> EdgeRoom {
        EdgeRoom::PrimaryBottom(TASKBAR)
    }

    /// The New Window's place on `screen`, which the parent window fills, with no decoration around its content.
    fn on(screen: egui::Rect, room: EdgeRoom) -> (egui::Vec2, Option<egui::Pos2>) {
        second_window_geometry(Some(screen), egui::Vec2::ZERO, Some(screen.size()), room)
    }

    /// `screen` with `room` points kept at its bottom edge.
    fn work_area(screen: egui::Rect, room: f32) -> egui::Rect {
        egui::Rect::from_min_max(screen.min, egui::pos2(screen.max.x, screen.max.y - room))
    }

    /// Is the whole window in `place`, decoration included, inside `area`?
    fn inside(place: (egui::Vec2, Option<egui::Pos2>), frame: egui::Vec2, area: egui::Rect) -> bool {
        let (size, at) = place;
        at.is_some_and(|at| area.contains_rect(egui::Rect::from_min_size(at, size + frame)))
    }

    /// New Window: 960 × 720 where the monitor has room, centred on the main window; on a 1280 × 800 screen at 150% it
    /// shrinks to the work area, clear of the taskbar; without a monitor the wanted size goes where the platform puts it.
    #[test]
    fn the_second_window_fits_the_monitor_it_opens_on() {
        let screen = monitor(egui::Pos2::ZERO, egui::vec2(2560.0, 1440.0));
        assert_eq!(
            on(screen, taskbar()),
            (egui::vec2(960.0, 720.0), Some(egui::pos2(800.0, 360.0))),
            "room to spare: the wanted size, centred on the main window"
        );
        let small = monitor(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let place = on(small, taskbar());
        assert!(place.0.x <= 960.0 && place.0.y < 720.0, "720 pt no longer fits an 800 pt screen less the taskbar: {:?}", place.0);
        assert!(inside(place, egui::Vec2::ZERO, work_area(small, TASKBAR)), "inside the work area: {place:?}");
        assert_eq!(
            second_window_geometry(None, egui::Vec2::ZERO, None, taskbar()),
            (egui::vec2(960.0, 720.0), None),
            "no monitor reported: the wanted size, where the platform puts it"
        );
        let window = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(800.0, 600.0));
        assert_eq!(
            second_window_geometry(Some(window), egui::Vec2::ZERO, None, taskbar()),
            (egui::vec2(960.0, 720.0), None),
            "a parent but no monitor size: the platform places it"
        );
    }

    /// New Window: a main window on the display to the right of the primary (x = 1920), on one to its left (negative
    /// origin) or on one below it (y = 1080) opens its New Window on that same display, inside its work area and centred on
    /// the parent — not at the primary's origin, which is where arithmetic without an origin puts it.
    #[test]
    fn the_second_window_lands_on_the_monitor_its_parent_is_on() {
        let right = monitor(egui::pos2(1920.0, 0.0), egui::vec2(1920.0, 1440.0));
        let place = on(right, taskbar());
        assert!(inside(place, egui::Vec2::ZERO, right), "inside the display to the right: {place:?}");
        assert_eq!(place.1, Some(egui::pos2(2400.0, 360.0)), "centred on the parent there, not on the primary");
        let left = monitor(egui::pos2(-1920.0, 0.0), egui::vec2(1920.0, 1440.0));
        let place = on(left, taskbar());
        assert!(inside(place, egui::Vec2::ZERO, left), "inside the display to the left: {place:?}");
        assert_eq!(place.1, Some(egui::pos2(-1440.0, 360.0)), "a negative origin is a place like any other");
        let below = monitor(egui::pos2(0.0, 1080.0), egui::vec2(1920.0, 1080.0));
        let place = on(below, taskbar());
        assert!(inside(place, egui::Vec2::ZERO, below), "inside the display below: {place:?}");
        assert_eq!(place.1, Some(egui::pos2(480.0, 1260.0)), "centred on the parent below the primary");
    }

    /// New Window: the taskbar's 48 pt come off the primary monitor's bottom edge and off no other — the same 1280 × 800
    /// monitor placed to the right keeps the height the room allows — and `EdgeRoom::Nothing` keeps it everywhere, which
    /// is what makes the rule a parameter rather than arithmetic buried in the size.
    #[test]
    fn the_taskbar_allowance_is_kept_only_on_the_primary_monitor() {
        let primary = monitor(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let (size, at) = on(primary, taskbar());
        assert_eq!(size, egui::vec2(960.0, 676.0), "the primary's taskbar is kept clear");
        assert!(at.is_some_and(|at| at.y + size.y <= 752.0), "the window's bottom stays above the taskbar: {at:?}");
        let second = monitor(egui::pos2(1280.0, 0.0), egui::vec2(1280.0, 800.0));
        let place = on(second, taskbar());
        assert_eq!(place.0, egui::vec2(960.0, 720.0), "no taskbar is charged to a second display: the wanted size fits");
        assert!(inside(place, egui::Vec2::ZERO, second), "inside that display: {place:?}");
        assert_eq!(
            on(primary, EdgeRoom::Nothing),
            (egui::vec2(960.0, 720.0), Some(egui::pos2(160.0, 40.0))),
            "nothing reserved: the primary's whole monitor is the work area"
        );
    }

    /// New Window: a position names the window's outer corner, so the decoration around its content counts — with a 28 pt
    /// title bar on a 1280 × 800 screen the whole window still ends above the taskbar, where its content alone would not.
    #[test]
    fn the_second_windows_decoration_is_kept_inside_the_work_area() {
        let screen = monitor(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let frame = egui::vec2(0.0, 28.0);
        let place = second_window_geometry(Some(screen), frame, Some(screen.size()), taskbar());
        assert!(inside(place, frame, work_area(screen, TASKBAR)), "title bar and all, above the taskbar: {place:?}");
        let content_only = second_window_geometry(Some(screen), egui::Vec2::ZERO, Some(screen.size()), taskbar());
        assert_ne!(place, content_only, "the decoration moves the window up by half of it: {content_only:?}");
    }

    /// New Window: the place is worked out on the pass that opens the window and the builder is the same on every pass
    /// after, so dragging the New Window — and the main window with it — to a 1280 × 800 display neither resizes nor moves
    /// it, even with the display's rule for the taskbar alongside; once it closes, the next New Window is placed on the
    /// display it opens on.
    #[test]
    fn a_new_window_is_placed_once_when_it_opens() {
        let mut place = SecondWindowPlace::default();
        let screen = monitor(egui::Pos2::ZERO, egui::vec2(2560.0, 1440.0));
        let opened = second_window_builder("Report — 2", place.opening(Some(screen), egui::Vec2::ZERO, Some(screen.size()), taskbar()));
        assert_eq!(opened.position, Some(egui::pos2(800.0, 360.0)), "opened on the display the main window is on");
        let small = monitor(egui::pos2(2560.0, 0.0), egui::vec2(1280.0, 800.0));
        let later = second_window_builder("Report — 2", place.opening(Some(small), egui::Vec2::ZERO, Some(small.size()), EdgeRoom::Nothing));
        assert_eq!(later, opened, "a later pass builds the same viewport: no resize and no move while it is open");
        place.closed();
        let reopened = second_window_builder("Report — 2", place.opening(Some(small), egui::Vec2::ZERO, Some(small.size()), taskbar()));
        assert_ne!(reopened, opened, "the next New Window is placed on the display it opens on, not where the last one did");
        assert_eq!(reopened.position, Some(egui::pos2(2720.0, 40.0)), "placed on the smaller display: {:?}", reopened.inner_size);
    }

    /// New Window: a parent that no monitor-sized rectangle at the reported size holds — a display of another width,
    /// offset from the grid the desktop origin starts — gets no position: an unclamped one could put the title bar above
    /// the screen, and a clamp could be into a rectangle that isn't its monitor, so the platform places it.
    #[test]
    fn a_parent_off_the_grid_is_left_to_the_platform() {
        // The parent straddles the edge of every 2560 pt rectangle (x 2000-2800 on a 2560 pt monitor): the monitor cannot
        // be worked out.
        let parent = egui::Rect::from_min_size(egui::pos2(2000.0, 0.0), egui::vec2(800.0, 600.0));
        let (size, at) = second_window_geometry(Some(parent), egui::Vec2::ZERO, Some(egui::vec2(2560.0, 1440.0)), taskbar());
        assert_eq!(size, egui::vec2(960.0, 720.0), "the size still comes from the monitor");
        assert_eq!(at, None, "no position: the platform places it");
    }
}
