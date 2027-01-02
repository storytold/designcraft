use super::{DesignApp, canvas, chrome, json, new_document, now_ms, theme, updates_ui};

impl DesignApp {
    /// Install the UI fonts on the first frame, and again when the language or the system fonts change.
    fn update_fonts(&mut self, ctx: &egui::Context) {
        if !self.styled {
            // The UI scale is a preference (applied above); egui's own Cmd+Plus/Minus/0 would rescale the
            // whole window instead of the canvas, only to be reset next frame.
            ctx.options_mut(|o| o.zoom_with_keyboard = false);
            self.fonts_system = theme::install_fonts(ctx, &self.ui.language);
            self.fonts_lang = self.ui.language.clone();
            self.styled = true;
            self.restyle = true;
        } else {
            if self.fonts_lang != self.ui.language || (!self.fonts_system && theme::system_fonts_ready()) {
                self.fonts_system = theme::install_fonts(ctx, &self.ui.language);
                self.fonts_lang = self.ui.language.clone();
            }
            self.fonts_ready = true;
        }
    }

    /// Work whose identity is a consumed queue item, revision or deadline.
    pub(super) fn logic_tick(&mut self, ctx: &egui::Context) {
        self.update_screenshot_epoch(ctx);
        // A linked image loaded in the background (to draw it): text wraps around its outline.
        self.session.refresh_outlines_after_image_loads();
        self.drain_control(ctx);
        canvas::hidden::settle_pass(self);
        updates_ui::tick(self, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_copy();
        #[cfg(not(target_arch = "wasm32"))]
        let _ = self.dialog_wake.set(ctx.clone());
        // Host-ordered work (an injected batch, a native menu action) holds the deliveries back for the rest of the frame
        // it was seen in, not only for the pass: they resume with the next host iteration. A frame can run a second pass
        // (the framework asks for one when a measured layout changed), and that pass must not open a file right after a
        // native action ran in the first one.
        let frame = ctx.cumulative_frame_nr();
        if self.host_order_pending() {
            self.host_order_frame = Some(frame);
        } else if self.host_order_frame == Some(frame) {
            ctx.request_repaint();
        }
        if self.fonts_ready && !self.host_order_pending() && self.host_order_frame != Some(frame) {
            #[cfg(not(target_arch = "wasm32"))]
            self.handle_file_dialog_answers();
            self.drain_inbox();
            self.open_os_documents();
            #[cfg(not(target_arch = "wasm32"))]
            self.poll_opening(ctx);
            self.show_queued_open_dialog();
            self.poll_link_checks(ctx);
            self.poll_link_open(ctx);
            #[cfg(not(target_arch = "wasm32"))]
            crate::book_preflight::poll(self);
        }
        if self.host_order_pending() {
            ctx.request_repaint();
        }
        let live: Vec<crate::list_select::DocKey> = self.session.documents().iter().map(|st| (st.uid, st.identity_epoch)).collect();
        self.ui.lists.retain_docs(&live);
        self.layers_view.retain_docs(&live);
        self.collect_screenshots(ctx);
        // Ending a stale preview is state cleanup after a control/menu action, not a frame effect:
        // it stays here so a hidden tick still closes a preview whose dialog has gone.
        if !self.host_order_pending() {
            new_document::end_stale_preview(self);
        }
        self.request_hidden_paint_for_pending_input(ctx);
        self.handle_quit(ctx);
        self.sync_window_title(ctx);
        self.flush_window_commands(ctx);
    }

    /// The window's title: `<document> — DesignCraft` (the channel's name, [`crate::channel::name`],
    /// as the window opens with), with ` •` after the name while it has unsaved changes, or the name
    /// alone with none open. The desktop shows it where the system
    /// lists windows (taskbar, window switcher); a host embedding the web build reads it to tell
    /// which document a drop opened and whether it is saved (#1356).
    pub fn window_title(&self) -> String {
        let app = crate::channel::name();
        let Some(d) = self.session.active() else { return app.into() };
        let mut name = d.title();
        // X11 window titles are C strings: a NUL from a file name or title would not reach the window.
        name.retain(|c| c != '\0');
        format!("{name}{} — {app}", if d.is_dirty() { " •" } else { "" })
    }

    /// Send the window title when it changed: a viewport command schedules a repaint, so sending
    /// it every tick would keep an idle window redrawing. Runs from `logic_tick`, so a document
    /// opened or renamed while the window is hidden updates it too.
    fn sync_window_title(&mut self, ctx: &egui::Context) {
        let title = self.window_title();
        if title != self.sent_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.sent_title = title;
        }
    }

    /// The first pass of a real `run_ui`: fonts, theme, scale and window state, before any widget
    /// is laid out. It must run before the font gate in [`Self::ui`], or the app would wait for
    /// fonts that this function is what installs.
    pub(crate) fn ui_setup(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        {
            self.logic_frame_ticks += 1;
        }
        if self.egui_ctx.is_none() {
            self.egui_ctx = Some(ctx.clone());
        }
        crate::keys::note_platform(ctx);
        self.sync_keymap();
        self.window_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        self.fit_window_once(ctx);
        self.apply_saved_color_settings();
        let scale = self.ui.ui_scale.clamp(0.5, 3.0);
        if (ctx.zoom_factor() - scale).abs() > 1e-3 {
            ctx.set_zoom_factor(scale);
        }
        self.update_fonts(ctx);
        if !self.fonts_system {
            // The font scan runs in the background: look again shortly.
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        // The suite's selection (another app or ThemeCraft may have changed it) and the OS's appearance.
        let system = craft_ui_widgets::runtime::env::system_appearance(ctx).appearance;
        if self.appearance.sync(&mut self.ui.theme, system) {
            self.restyle = true;
            // The framework read the theme before this pass; draw once more so its parts take the new look too.
            ctx.request_repaint();
        }
        // A theme change from the menu, a command or another app is said aloud; a pick on the Appearance page isn't.
        if let Some((name, mode)) = self.appearance.take_announcement() {
            use craft_ui::runtime::access::{Politeness, announce};
            let lang = &self.ui.language;
            let theme = crate::i18n::tr(lang, "Theme");
            let variant = crate::i18n::tr(lang, if mode == craft_theme::Mode::Dark { "Dark" } else { "Light" });
            announce(ctx, format!("{theme}: {name}, {variant}"), Politeness::Polite);
        }
        if let Some(message) = self.ui.status_announce.take() {
            craft_ui::runtime::access::announce(ctx, message, craft_ui::runtime::access::Politeness::Polite);
        }
        // A change a style dialog made away from the focus, read whichever panels are open.
        if let Some(text) = self.ui.style_announcement.take() {
            craft_ui::runtime::access::announce(ctx, text, craft_ui::runtime::access::Politeness::Polite);
        }
        if self.restyle {
            self.ui.brightness = self.appearance.look().level();
            theme::apply(ctx, &self.appearance.look().tokens);
            self.restyle = false;
        }
        let rtl = crate::i18n::is_rtl(&self.ui.language);
        if ctx.global_style().right_to_left != rtl {
            ctx.all_styles_mut(|s| s.right_to_left = rtl);
        }
    }

    /// Maximize the main window, once its monitor is known, when it doesn't fit the monitor less its taskbar. The start
    /// size is 1440 × 900 pt, taller than a 1080p screen at 125 % (864 pt), where the window opened running under the
    /// taskbar instead of filling the screen. Never on macOS, which keeps a new window inside the screen's visible frame
    /// itself, nor in a browser, where the page sets the size.
    fn fit_window_once(&mut self, ctx: &egui::Context) {
        if self.window_fitted {
            return;
        }
        let Some(maximize) = ctx.input(|i| opens_maximized(i.viewport(), i.content_rect().size())) else { return };
        self.window_fitted = true;
        if maximize && !cfg!(any(target_os = "macos", target_arch = "wasm32")) {
            log::info!("the window doesn't fit its monitor, so it opens maximized");
            // The size the window returns to on Restore Down: the start size would again run under the taskbar.
            let restored = ctx.input(|i| i.viewport().monitor_size.map(|monitor| restore_size(i.content_rect().size(), monitor)));
            if let Some(size) = restored {
                self.pending_window_commands.push(egui::ViewportCommand::InnerSize(size));
            }
            self.pending_window_commands.push(egui::ViewportCommand::Maximized(true));
            ctx.request_repaint();
        }
    }

    /// The end of a settled `run_ui` pass: pacing, recovery and screenshot settlement. Recovery
    /// uses the monotonic clock, so a wall-clock/NTP jump cannot postpone or advance it.
    pub(super) fn ui_frame_end(&mut self, ctx: &egui::Context) {
        let now = now_ms() / 1000.0;
        // Crash recovery: unsaved documents are written to the recovery folder every 30 s, on a
        // background thread — writing a catalogue with gigabytes of placed files took minutes, and
        // on the interface thread the window stopped answering for all of it.
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.session.recovery_dir.is_some() && now - self.last_recovery > (self.session.prefs.recovery_minutes * 60.0).max(5.0) {
                self.last_recovery = now;
                if self.session.documents().iter().any(|d| d.is_dirty()) {
                    match self.session.execute("file.recovery.save", &json!({"background": true})) {
                        Ok(v) if v["queued"].as_u64().unwrap_or(0) > 0 => self.recovery_writing = true,
                        Ok(_) => {}
                        Err(e) => self
                            .status(crate::i18n::tr(&self.ui.language, "Couldn't write recovery data: {error}").replace("{error}", &e.to_string())),
                    }
                }
            }
            if self.recovery_writing {
                self.poll_recovery();
                // Keep the frames coming while the writer works; it has no interface to ask.
                if self.recovery_writing {
                    ctx.request_repaint_after(std::time::Duration::from_millis(150));
                }
            }
        }
        let dt = now - self.last_time;
        if dt > 0.0 {
            self.perf.fps = self.perf.fps * 0.9 + (1.0 / dt).min(240.0) * 0.1;
        }
        self.last_time = now;
        self.issue_screenshots(ctx);
    }

    /// Take what the background recovery writer finished: its checkpoints, and what failed.
    #[cfg(not(target_arch = "wasm32"))]
    fn poll_recovery(&mut self) {
        let Ok(v) = self.session.execute("file.recovery.progress", &json!({})) else { return };
        self.recovery_writing = v["busy"].as_bool().unwrap_or(false);
        let errors: Vec<String> = v["errors"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(str::to_string)).collect();
        for e in errors {
            let message = crate::i18n::tr(&self.ui.language, "Couldn't write recovery data: {error}").replace("{error}", &e);
            self.status(message);
        }
    }

    /// The document area: the start screen, or the document tabs over one or two canvas panes.
    pub(crate) fn canvas_area(&mut self, ui: &mut egui::Ui, presenting: bool) {
        // The dock's group gives the area its size, so a sizing or measuring run of its body only takes the space: the
        // tabs, the panes, the pane a press focuses and the canvases belong to the run that is drawn (see `canvas::show`).
        if ui.is_sizing_pass() || craft_ui_widgets::runtime::measure::active(ui.ctx()) {
            ui.allocate_rect(ui.available_rect_before_wrap(), egui::Sense::hover());
            return;
        }
        let t = theme::Tokens::get(ui.ctx());
        if self.session.active().is_none() {
            chrome::start_screen(self, ui);
            return;
        }
        if !presenting {
            chrome::doc_tabs(self, ui);
        }
        // Home shows the start screen under the tabs, so a tab click goes back to its document. Presentation has no
        // tabs and shows the document itself.
        if !presenting && self.home_visible() {
            chrome::start_screen(self, ui);
            // Only the second window, if there is one, shows the document then.
            if self.second_window && self.focus_pane == 0 {
                self.focus_pane = 1;
                self.home_took_focus = true;
                self.switch_pane(1);
            }
            return;
        }
        let from_home = !presenting && std::mem::take(&mut self.home_took_focus);
        let split_layout = (self.split && !presenting).then(|| split_panes(ui.available_rect_before_wrap())).flatten();
        if let Some((first, divider, second)) = split_layout {
            // Two panes with a divider; each has its own view (zoom, scroll) and render cache.
            ui.painter().rect_filled(divider, 0.0, t.border);
            // Resolve the clicked pane before either canvas handles this frame's keys.
            if let Some(p) = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
                if first.contains(p) {
                    self.focus_pane = 0;
                } else if second.contains(p) {
                    self.focus_pane = 1;
                }
            }
            for (k, half) in [first, second].into_iter().enumerate() {
                self.switch_pane(k as u8);
                self.start_second_view();
                ui.scope_builder(egui::UiBuilder::new().max_rect(half), |ui| canvas::show(self, ui));
            }
            self.switch_pane(self.focus_pane);
        } else {
            // Presentation shows the pane the commands act on, though that is otherwise the split's second one or in a
            // window of its own.
            self.switch_pane(if presenting { self.focus_pane } else { 0 });
            self.start_second_view();
            // With a second window, the main one takes the focus back when clicked.
            let clicked = || ui.input(|i| i.pointer.any_pressed()) && ui.ui_contains_pointer();
            if !presenting && (from_home || !self.second_window || clicked()) {
                self.focus_pane = 0;
            }
            canvas::show(self, ui);
            // The panels drawn after it act on the pane the commands do.
            self.switch_pane(self.focus_pane);
        }
    }

    /// What New Window's own window shows: the second pane.
    pub(crate) fn second_window_area(&mut self, ui: &mut egui::Ui) {
        self.switch_pane(1);
        self.start_second_view();
        if ui.input(|i| i.pointer.any_pressed()) {
            self.focus_pane = 1;
        }
        canvas::show(self, ui);
    }

    /// The New Window's close button: as Window › New Window turned off.
    pub(crate) fn close_second_window(&mut self) {
        let _ = self.run("window.newWindow", json!({"on": false}));
    }

    /// The second pane, when it is the current one and hasn't shown the document, starts at the first one's view.
    pub(super) fn start_second_view(&mut self) {
        if self.pane == 1
            && self.view().is_none()
            && let Some((key, v)) = self.view_key().zip(canvas::hidden::second_pane_view(self))
        {
            self.views.insert(key, v);
        }
    }
}

/// The split view's two side-by-side panes of equal width and the divider between them, which takes
/// [`SPLIT_DIVIDER`] points of the width (all of it in a narrower rect). `None` for a rect with a non-finite or
/// inverted extent.
fn split_panes(rect: egui::Rect) -> Option<(egui::Rect, egui::Rect, egui::Rect)> {
    if !rect.is_finite() || rect.width() < 0.0 || rect.height() < 0.0 {
        return None;
    }
    let divider = SPLIT_DIVIDER.min(rect.width());
    let edge = rect.min.x + (rect.width() - divider) * 0.5;
    let first = egui::Rect::from_min_max(rect.min, egui::pos2(edge, rect.max.y));
    let line = egui::Rect::from_min_max(egui::pos2(edge, rect.min.y), egui::pos2(edge + divider, rect.max.y));
    let second = egui::Rect::from_min_max(egui::pos2(line.max.x, rect.min.y), rect.max);
    Some((first, line, second))
}

/// Whether a main window shown as `v`, with `content` points of content, should be maximized because it doesn't fit
/// its monitor less the taskbar: `None` until egui knows the monitor. The window's outer size counts where egui knows
/// it, else the content's (Wayland hides window positions, so egui reports no window rect there). A window already
/// maximized or full screen stays as it is.
fn opens_maximized(v: &egui::ViewportInfo, content: egui::Vec2) -> Option<bool> {
    let monitor = v.monitor_size.filter(|m| m.is_finite() && m.x > 0.0 && m.y > 0.0)?;
    let window = v.outer_rect.or(v.inner_rect).map_or(content, |r| r.size());
    if !window.is_finite() || window.x <= 0.0 || window.y <= 0.0 {
        return None;
    }
    let plain = !v.maximized.unwrap_or(false) && !v.fullscreen.unwrap_or(false);
    Some(plain && !craft_window_sdk::desktop::fits(window, monitor))
}

/// The size a window that doesn't fit its monitor returns to on Restore Down: `window` shrunk to 90 % of the monitor less
/// the taskbar, the share a New Window takes, and never larger than it already is.
fn restore_size(window: egui::Vec2, monitor: egui::Vec2) -> egui::Vec2 {
    const SHARE: f32 = 0.9;
    let work = egui::vec2(monitor.x, (monitor.y - super::TASKBAR).max(1.0));
    egui::vec2(window.x.min((work.x * SHARE).floor()), window.y.min((work.y * SHARE).floor()))
}

/// The width of the line between the split view's panes, in points.
const SPLIT_DIVIDER: f32 = 2.0;

#[cfg(test)]
mod split_tests {
    use super::split_panes;
    use egui::{Rect, pos2};

    /// The panes share the width the divider leaves, the divider sits between them, and the three cover the rect.
    #[test]
    fn the_split_view_gives_each_pane_half_of_what_the_divider_leaves() {
        let rect = Rect::from_min_max(pos2(10.0, 20.0), pos2(412.0, 300.0));
        let (first, divider, second) = split_panes(rect).unwrap();
        assert_eq!((first.width(), divider.width(), second.width()), (200.0, 2.0, 200.0));
        assert_eq!((first.min, first.max.x, divider.min.x, divider.max.x, second.max), (rect.min, 210.0, 210.0, 212.0, rect.max));
        assert!([first, divider, second].iter().all(|pane| pane.min.y == rect.min.y && pane.max.y == rect.max.y));
        // A rect narrower than the divider is all divider; an inverted one has no split.
        let (first, divider, second) = split_panes(Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 5.0))).unwrap();
        assert_eq!((first.width(), divider.width(), second.width()), (0.0, 1.0, 0.0));
        assert!(split_panes(Rect::from_min_max(pos2(5.0, 0.0), pos2(1.0, 5.0))).is_none());
    }
}

#[cfg(test)]
mod fit_tests {
    use super::{opens_maximized, restore_size};
    use egui::{Rect, ViewportInfo, pos2, vec2};

    fn shown(window: egui::Vec2, monitor: egui::Vec2) -> ViewportInfo {
        ViewportInfo { monitor_size: Some(monitor), outer_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), window)), ..Default::default() }
    }

    /// The start window is maximized on a monitor it runs past and kept as it is on one it fits, or before the monitor is known.
    #[test]
    fn a_window_taller_than_its_monitor_opens_maximized() {
        let window = vec2(1440.0, 900.0);
        let small = vec2(1536.0, 864.0); // 1920 × 1080 px at 125 %: shorter than the window.
        assert_eq!(opens_maximized(&shown(window, small), window), Some(true));
        // Room for the window and the taskbar under it.
        assert_eq!(opens_maximized(&shown(window, window + vec2(200.0, 200.0)), window), Some(false));
        let maximized = ViewportInfo { maximized: Some(true), ..shown(window, small) };
        assert_eq!(opens_maximized(&maximized, window), Some(false));
        assert_eq!(opens_maximized(&ViewportInfo { monitor_size: None, ..shown(window, window) }, window), None);
        // Wayland: no window rect, so the content's size decides.
        let positionless = ViewportInfo { monitor_size: Some(small), ..Default::default() };
        assert_eq!(opens_maximized(&positionless, window), Some(true));
    }

    /// Restore Down on the 1536 × 864 pt monitor gives a window that clears the taskbar, not the 1440 × 900 pt start size.
    #[test]
    fn the_restored_window_fits_the_monitor_less_the_taskbar() {
        let restored = restore_size(vec2(1440.0, 900.0), vec2(1536.0, 864.0));
        assert_eq!(restored, vec2(1382.0, 734.0));
        assert!(restored.y + 48.0 <= 864.0);
        // A window already smaller than that keeps its size.
        assert_eq!(restore_size(vec2(800.0, 600.0), vec2(1536.0, 864.0)), vec2(800.0, 600.0));
    }
}
