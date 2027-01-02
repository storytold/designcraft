#[cfg(not(target_arch = "wasm32"))]
use super::PendingDrop;
use super::{DesignApp, InputGeneration, Value, menus};

impl DesignApp {
    /// Keep pending synthetic input and screenshot settlement repainting while the window may be
    /// hidden.
    ///
    /// `visible() == None` means unknown and is treated like hidden. The command holds for one
    /// frame and is sent once per tick until a settled UI pass has taken the injected step or
    /// issued the queued capture.
    pub(super) fn request_hidden_paint_for_pending_input(&self, ctx: &egui::Context) {
        let pending = self.host_order_pending() || !self.queued_shots.is_empty();
        if !pending || ctx.input(|i| i.viewport().visible()) == Some(true) {
            return;
        }
        // The 0.37 web backend ignores `RequestPaintWhileHidden` until the fork carries it. Do not
        // pretend a hidden-tab capture or gesture will run there; the request times out instead.
        #[cfg(not(target_arch = "wasm32"))]
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
    }

    /// The framework's root values for this frame, from the app's: the layout direction of the interface language, and
    /// the theme DesignCraft shows (with its rules), its variant, contrast and motion, so framework surfaces and the
    /// native ones draw from one resolved theme.
    fn root_env(&self) -> craft_ui_widgets::runtime::env::RootEnv {
        use craft_theme::{Contrast, ContrastChoice, MotionChoice};
        use craft_ui_widgets::runtime::env::{Direction, RootEnv};
        let direction = if crate::i18n::is_rtl(&self.ui.language) { Direction::Rtl } else { Direction::Ltr };
        let look = self.appearance.look();
        let mut root = RootEnv::new().direction(direction).mode(look.mode);
        if let Some(def) = &look.def {
            root = root.library_theme(def.clone());
        }
        root.contrast = if look.contrast == Contrast::High { ContrastChoice::High } else { ContrastChoice::Standard };
        root.motion = if look.reduced_motion { MotionChoice::Reduced } else { MotionChoice::Full };
        // The framework sets egui's zoom from this each frame: it has to be the app's UI Size, which `ui_setup` sets too.
        root.scale = craft_ui_widgets::runtime::env::Scale::new(self.ui.ui_scale.clamp(0.5, 3.0));
        // Document tabs cut a long name short (at most 22 digits wide) and shrink before they overflow, so a very long
        // file name never pushes the close button and the tabs after it out of the strip (#603).
        root.values.set(craft_ui_widgets::tabs::DocumentTabLook::Shrinking);
        // Icon groups in the dock's iconic columns part with a thin rule, not a grip strip over each, so a full column
        // of the app's nineteen groups fits the window. Set at the root: the dock sizes iconic columns from it.
        root.values.set(craft_ui::docking::IconGroupSeparator::Rule);
        // Number fields as the app has always shown them: the number and its unit as one run in the interface face
        // ("12 pt", "0°", "100%"), not a centred mono number with the unit apart, and percentages whole.
        root.values.set(craft_ui_widgets::text::NumberLook::Inline);
        root.values.set(craft_ui_widgets::text::NumberPrecision::Measured);
        // New Document's preset cards in the outline look with the preset's name in the strong body type, as the framework's
        // pattern shows them; the dialog's card grid reads the look back from these values.
        root.values.set(craft_ui::patterns::form_dialogs::PresetCardLook::OutlineStrong);
        root
    }

    /// What the app sets for the framework before each frame: the root values, the host with the interface language's command
    /// labels (which the Keyboard Shortcuts dialog shows) and the command catalog. The tools are commands on the board, with
    /// the app keymap's chords shown only, so the Tools rail resolves, fires and shows them while the app's keymap dispatches
    /// their keys; while Quick Apply is open, its commands and the document's styles are too, so its palette resolves and
    /// picks them.
    pub(crate) fn frame_input(&self) -> craft_ui_widgets::runtime::frame::FrameInput {
        use craft_ui_widgets::runtime::commands::CommandInput;
        use craft_ui_widgets::runtime::frame::FrameInput;
        // Quick Apply's catalog is native-only; the web build has the Tools rail's alone.
        #[cfg(not(target_arch = "wasm32"))]
        let quick_apply = menus::quick_apply_catalog(self);
        #[cfg(target_arch = "wasm32")]
        let quick_apply = None;
        let catalog = quick_apply.or_else(|| crate::toolbar::tool_catalog(&self.ui.language, &self.keymap));
        let commands = match catalog {
            Some(catalog) => CommandInput::new().catalog(catalog),
            // The board refused both catalogs: the frame has no app commands, and the UI's own controls still work.
            None => CommandInput::new(),
        };
        let options = &self.session.prefs.preflight;
        let preflight = PreflightChecks {
            for_all: options.enable_for_all,
            before_output: options.check_before_output,
            document: self.session.active().is_some(),
        };
        let commands =
            with_framework_command_states(&self.ui, crate::panels::separations::MenuState::of(self), preflight, |states| commands.states(states));
        FrameInput::new(self.root_env()).host(crate::framework_host::host(&self.ui.language)).commands(commands)
    }

    /// Runs the commands the framework fired that the app dispatches: those of [`APP_DISPATCHED`], by their UI command.
    /// Every other fired command is dropped, as before: the app's keymap and the tools' own controls run those.
    fn run_fired(&mut self, fired: Vec<craft_ui_widgets::runtime::commands::Fired>) {
        use craft_ui_widgets::runtime::commands::{FirePhase, FireSource};
        for f in fired {
            let Some((_, feature)) = APP_DISPATCHED.iter().find(|(id, _)| *id == f.command.id) else { continue };
            // A panel menu's row carries parameters. Without any it is Quick Apply's pick, which Quick Apply runs.
            if f.phase == FirePhase::Press
                && f.source != FireSource::Key
                && !f.command.params.is_null()
                && let Some(Err(e)) = crate::menus::run_ui(self, &f.command.id, &f.command.params)
            {
                self.status_error(feature, e);
            }
        }
    }

    /// Reads the Paragraph panel menu for this frame when the dock asked for its rows in the last frame that drew the
    /// window (the panel is its group's front tab, the group minimized or not), so the rows the dock lists and their
    /// states on the board agree; else nothing is read.
    fn read_paragraph_menu(&mut self) {
        let asked = self.ui.paragraph_menu_asked;
        self.ui.paragraph_menu = asked.then(|| crate::panels::properties::paragraph_menu::panel_menu(self));
    }

    /// Reads the states of the Trap Presets panel menu for this frame, as [`Self::read_paragraph_menu`].
    fn read_trap_presets_menu(&mut self) {
        let asked = self.ui.trap_presets_menu_asked;
        self.ui.trap_presets_menu = asked.then(|| crate::panels::trap_presets::menu(self));
    }

    /// Inject synthetic events (one pointer event per host iteration), retaining control
    /// provenance until a settled UI pass has actually taken the batch.
    pub fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // The runtime's documented per-frame step (`runtime::frame::set_input`, "before the pass, from eframe's
        // `App::raw_input_hook`"): it is what gives the framework's focus/key services their `RootEnv` and host
        // for the coming pass. Without it `install` still takes the window's keys (docs, "Host the runtime from
        // your own eframe `App`"), but the services have no frame to route them in.
        //
        // The app keeps every native authority: of the framework's fired commands only those of `APP_DISPATCHED` are
        // run (by `run_fired`), and neither the close path nor window fitting is taken over.
        // Only a context the runtime is installed on has the services to route the frame in.
        if crate::panel_docking::runtime_on(ctx) {
            use craft_ui_widgets::runtime::frame::{set_input, take_output};
            let mut output = take_output(ctx);
            // `.crafttheme` files dropped on a window install into the suite's library; one dropped on a presentation is
            // let go, as other files are.
            if self.ui.screen_mode != crate::ScreenMode::Presentation {
                self.appearance.take_dropped(&mut output);
            }
            self.run_fired(output.fired);
            self.read_paragraph_menu();
            self.read_trap_presets_menu();
            let mut input = self.frame_input();
            self.appearance.frame(ctx, &mut input);
            set_input(ctx, input);
        }

        // Windows coming back to the front are seen here, every frame, whether or not the Links panel is drawn: a file
        // edited meanwhile is then checked as soon as the panel (or a link badge) next asks.
        #[cfg(not(target_arch = "wasm32"))]
        for (window, info) in &raw.viewports {
            if let Some(focused) = info.focused {
                self.links_worker.note_focus(*window, focused);
            }
        }

        // An undecorated window gets its caption back when the toolkit changes its flags
        // (maximize, restore, …): take it off again before the frame is laid out (#1295).
        if let Some(window_frame) = self.services.window_frame.as_mut() {
            window_frame();
        }
        if !self.injected_settle_hook {
            let pending = self.injected_pending.clone();
            let settled = self.injected_settled.clone();
            ctx.on_end_pass(
                "injected input settlement",
                std::sync::Arc::new(move |ui| {
                    if ui.ctx().viewport_id() == egui::ViewportId::ROOT
                        && pending.load(std::sync::atomic::Ordering::Relaxed)
                        && !ui.ctx().will_discard()
                    {
                        settled.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }),
            );
            self.injected_settle_hook = true;
        }
        // A settled pass that did not go through `DesignApp::ui` (a harness consuming raw input
        // directly) still consumed the batch; acknowledge it before considering the next step.
        if self.injected_settled.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.synthetic_injected = false;
            self.injected_events.clear();
            self.injected_pending.store(false, std::sync::atomic::Ordering::Relaxed);
            self.injected_private = false;
            self.injected_text.clear();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let pointer = raw.events.iter().rev().find_map(|event| match event {
                egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, .. } => Some(*pos),
                _ => None,
            });
            let generation = self.input_generation();
            // A drop without pointer events (dragged in from another application) asks the
            // system now, while the pointer is still where the files were let go.
            let system = if pointer.is_none() && !raw.dropped_files.is_empty() { self.system_pointer(ctx, raw) } else { None };
            let batch = self.pending_drops.last().map_or(0, |d| d.batch.wrapping_add(1));
            // A theme file stays in the frame's input: the framework claims it for the suite's library.
            let (themes, files): (Vec<_>, Vec<_>) = std::mem::take(&mut raw.dropped_files)
                .into_iter()
                .partition(|file| file.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case(craft_theme::format::THEME_EXTENSION)));
            raw.dropped_files = themes;
            for file in files {
                let path = file.path().to_string_lossy().to_string();
                if !path.is_empty() {
                    self.pending_drops.push(PendingDrop { path, pointer, system, batch, viewport: raw.viewport_id, generation });
                }
            }
        }
        // A pointer event at a non-finite position is malformed, and egui refuses NaN positions: it ends the pointer's
        // gesture instead, so a later release cannot complete an earlier press.
        for event in &mut raw.events {
            if let egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, .. } = event
                && !(pos.x.is_finite() && pos.y.is_finite())
            {
                *event = egui::Event::PointerGone;
            }
        }
        self.discard_stale_injected_batch(raw);
        // A batch acknowledged by the previous pass keeps its private provenance through that
        // pass's end hook (the clipboard guard), and is cleared at the next host iteration.
        if !self.synthetic_injected {
            self.injected_private = false;
        }
        let private = self.injected_private || !self.control_synthetic.is_empty();
        self.control_input_frame.store(private, std::sync::atomic::Ordering::Relaxed);
        // While the previous batch is still unapplied (it lives in eframe's pending raw input),
        // inject nothing more: one pointer step per UI pass, not per hidden logic tick.
        if self.synthetic_injected {
            return;
        }
        let private = !self.control_synthetic.is_empty();
        let events = if private { &mut self.control_synthetic } else { &mut self.synthetic };
        let Some(first) = events.first() else { return };
        let n = match first {
            egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. } => 1,
            // A modifier change travels with the pointer event it precedes, so the frame that
            // moves or presses sees the new modifiers, as a real key press before a click does.
            egui::Event::ModifiersChanged(_) => {
                events.get(1).map_or(1, |next| if matches!(next, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }) { 2 } else { 1 })
            }
            _ => events.iter().position(|e| matches!(e, egui::Event::Key { pressed: false, .. })).map_or(events.len(), |i| i + 1),
        };
        let batch: Vec<egui::Event> = events.drain(..n).collect();
        self.injected_generation = self.input_generation();
        self.injected_private = private;
        self.injected_events = batch.clone();
        // What follows a press waits for the next frame, with the equal texts between them.
        let press = raw.events.iter().position(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }));
        for event in &batch {
            let egui::Event::Text(text) = event else { continue };
            let arrival = match press {
                Some(at) => crate::InjectedArrival::BehindPress(
                    raw.events[at..].iter().filter(|other| matches!(other, egui::Event::Text(other) if other == text)).count(),
                ),
                None => crate::InjectedArrival::Last,
            };
            self.injected_text.push(crate::InjectedText { text: text.clone(), arrival });
        }
        self.injected_pending.store(true, std::sync::atomic::Ordering::Relaxed);
        raw.events.extend(batch);
        // Held until a settled UI pass runs with the fonts installed; a hidden logic tick, a
        // discarded multipass first pass or a font-gated early return must not acknowledge it.
        self.synthetic_injected = true;
    }

    /// Notify after enqueuing a native menu event, before waking the host. The returned callback
    /// owns its state so the event handler never borrows the app.
    pub fn native_action_notifier(&self, ctx: egui::Context) -> Box<dyn Fn() + Send + Sync> {
        let pending = self.native_events_pending.clone();
        Box::new(move || {
            pending.store(true, std::sync::atomic::Ordering::Release);
            ctx.request_repaint();
        })
    }

    /// Poll from the first real UI pass, under the host's normal UI/watchdog guard. Resolve menu
    /// choices before refreshing their IDs, then execute them once synthetic input has settled.
    /// Event arrival already blocks logic deliveries, so a deferred action keeps its ordering
    /// without executing native dialogs or menu commands from a hidden logic-only tick.
    pub fn poll_native_actions(&mut self, ctx: &egui::Context, mut next: impl FnMut() -> Option<(String, Value)>) {
        // Clear before draining: a notification arriving during the drain stays set for the
        // next pass, even when its channel send races the final empty receive.
        self.native_events_pending.swap(false, std::sync::atomic::Ordering::AcqRel);
        while let Some((id, params)) = next() {
            self.native_actions.push_back((id, params));
        }
        self.apply_native_actions(ctx);
    }

    /// True while an injected batch, control synthetic event or ordinary synthetic event remains queued.
    pub(super) fn synthetic_input_pending(&self) -> bool {
        self.synthetic_injected || !self.control_synthetic.is_empty() || !self.synthetic.is_empty()
    }

    /// True when synthetic input, a queued native action or a pending native-event notification remains.
    pub(super) fn host_order_pending(&self) -> bool {
        self.synthetic_input_pending() || !self.native_actions.is_empty() || self.native_events_pending.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Execute queued native actions only after synthetic input settles, and request another repaint while host work remains.
    fn apply_native_actions(&mut self, ctx: &egui::Context) {
        while !self.synthetic_input_pending() {
            let Some((id, params)) = self.native_actions.pop_front() else { break };
            menus::activate_native(self, ctx, &id, &params);
        }
        if self.host_order_pending() {
            ctx.request_repaint();
        }
    }

    /// Open or place the files dropped since the last UI pass, at the pointer. Files dropped
    /// without pointer events (dragged in from another application) are placed where the system
    /// said the pointer was when they arrived, so one dropped on a frame still fills it. Presentation is for viewing: files
    /// dropped there are let go.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn take_pending_drops(&mut self) {
        if self.ui.screen_mode == crate::ScreenMode::Presentation {
            self.pending_drops.clear();
            return;
        }
        // Sample the generation once for the whole batch: placing the first valid file must not
        // suppress later files that belong to the same captured batch.
        let current = self.input_generation();
        let drops: Vec<_> = std::mem::take(&mut self.pending_drops).into_iter().filter(|d| d.generation == current).collect();
        // Dropped together, they go together: several images load the place cursor at once. Each
        // file keeps the pointer it was dropped at, or the system's from when it arrived. Separate
        // drops stay separate, so a single image still fills the frame it was dropped on.
        for batch in drops.chunk_by(|a, b| a.batch == b.batch) {
            // A lone image without a position should not make a new frame at a guessed point.
            // Keep the existing batch rules for multiple files and for separate panel windows.
            if let [drop] = batch
                && drop.viewport == egui::ViewportId::ROOT
                && drop.pointer.or(drop.system).is_none()
                && super::files::is_cursor_image(&drop.path)
            {
                let before = (self.session.loaded.is_some(), self.session.loaded_queue.len());
                if self.place_paths(vec![drop.path.clone()]).is_ok() && (self.session.loaded.is_some(), self.session.loaded_queue.len()) != before {
                    let message = crate::i18n::tr(&self.ui.language, "Image loaded for placement");
                    self.status(message);
                    if let Some(ctx) = &self.egui_ctx {
                        use craft_ui::runtime::access::{Politeness, announce};
                        announce(ctx, message, Politeness::Polite);
                    }
                }
                continue;
            }
            self.open_dropped_batch(batch.iter().map(|d| (d.path.clone(), d.pointer.or(d.system))).collect());
        }
    }

    /// Where the pointer is in the window, asked of the system ([`crate::Services::pointer`]),
    /// for files dropped without pointer events: dragged in from another application, they bring
    /// none. Converted with the window's place in `raw` (that input's own viewport info, else the
    /// last pass's). `None` when the system doesn't say or the window's place isn't known.
    #[cfg(not(target_arch = "wasm32"))]
    fn system_pointer(&self, ctx: &egui::Context, raw: &egui::RawInput) -> Option<egui::Pos2> {
        let at = (self.services.pointer.as_ref()?)()?;
        let inner = raw.viewports.get(&raw.viewport_id).and_then(|v| v.inner_rect).or_else(|| ctx.input(|i| i.viewport().inner_rect))?;
        screen_to_window(at, ctx.zoom_factor(), inner)
    }

    /// The current state an injected batch belongs to.
    pub(crate) fn input_generation(&self) -> InputGeneration {
        InputGeneration {
            document: self.active_document_epoch(),
            dialog: self.ui.dialog.as_ref().map(|dialog| egui::Id::unique(&dialog.id)),
            focus: self.egui_ctx.as_ref().and_then(|ctx| ctx.memory(|memory| memory.focused())),
        }
    }

    /// Is `text`, typed now, what an injected batch sent? Asked once for each text the pass
    /// types, in order.
    pub(crate) fn take_injected_text(&mut self, text: &str) -> bool {
        self.injected_text_now.iter_mut().find(|(sent, _)| sent == text).and_then(|(_, injected)| injected.pop_front()).unwrap_or(false)
    }

    /// Which of the texts of a frame's first pass injected batches sent, and the injected text
    /// still on its way after it. Of the occurrences of one text, a held one stands where it was
    /// held: after the equal texts held ahead of it and the injected ones before it. One that
    /// joined this frame with no press ahead of it is among the last. One behind a press is not
    /// here: it is held from now on.
    ///
    /// Held events lead the next frame up to its first press. A held text that is not in a pass
    /// is behind that press, less the equal texts the pass had; in a pass with no press it was
    /// dropped on the way, and is forgotten.
    pub(crate) fn injected_text_in(&self, events: &[egui::Event]) -> (Vec<(String, std::collections::VecDeque<bool>)>, Vec<crate::InjectedText>) {
        use crate::InjectedArrival::{BehindPress, Held, Last};
        let mut now: Vec<(String, std::collections::VecDeque<bool>)> = Vec::new();
        for event in events {
            if let egui::Event::Text(text) = event {
                match now.iter_mut().find(|(seen, _)| seen == text) {
                    Some((_, injected)) => injected.push_back(false),
                    None => now.push((text.clone(), std::iter::once(false).collect())),
                }
            }
        }
        let press = events.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }));
        let mut waiting = Vec::new();
        for sent in &self.injected_text {
            let occurrences = now.iter_mut().find(|(seen, _)| *seen == sent.text).map(|(_, injected)| injected);
            match sent.arrival {
                Held(ahead) => {
                    // The injected ones placed before it stand between the texts ahead of it and it.
                    let before = occurrences.as_ref().map_or(0, |injected| injected.iter().filter(|taken| **taken).count());
                    let users = occurrences.as_ref().map_or(0, |injected| injected.len() - before);
                    match occurrences.and_then(|injected| injected.get_mut(ahead + before)) {
                        Some(place) => *place = true,
                        None if press => waiting.push(crate::InjectedText { text: sent.text.clone(), arrival: Held(ahead.saturating_sub(users)) }),
                        None => {}
                    }
                }
                BehindPress(ahead) => waiting.push(crate::InjectedText { text: sent.text.clone(), arrival: Held(ahead) }),
                Last => waiting.push(sent.clone()),
            }
        }
        // Those that joined this frame end it: the last occurrences no held one stands at.
        for (text, injected) in &mut now {
            let joined = waiting.iter().filter(|sent| sent.arrival == Last && sent.text == *text).count();
            let free = injected.iter().rev().take_while(|taken| !**taken).count();
            for _ in 0..joined.min(free) {
                if let Some(at) = waiting.iter().position(|sent| sent.arrival == Last && sent.text == *text) {
                    waiting.remove(at);
                }
            }
            let from = injected.len() - joined.min(free);
            injected.iter_mut().skip(from).for_each(|taken| *taken = true);
        }
        (now, waiting)
    }

    /// The text in `events` is no longer on its way: its batch was taken back.
    fn forget_injected_text(&mut self, events: &[egui::Event]) {
        for event in events {
            if let egui::Event::Text(text) = event
                && let Some(at) = self.injected_text.iter().rposition(|sent| sent.text == *text)
            {
                self.injected_text.remove(at);
            }
        }
    }

    /// Drop a batch whose document, dialog or focus changed before a UI pass could take it.
    /// The batch is still in the host's pending raw input; remove exactly the events we appended
    /// (contiguously, in order) so a subsequent forced paint cannot replay stale input.
    fn discard_stale_injected_batch(&mut self, raw: &mut egui::RawInput) {
        if !self.synthetic_injected || self.input_generation() == self.injected_generation {
            return;
        }
        let events = std::mem::take(&mut self.injected_events);
        self.forget_injected_text(&events);
        if !events.is_empty()
            && let Some(start) = raw.events.windows(events.len()).rposition(|window| window == events.as_slice())
        {
            raw.events.drain(start..start + events.len());
        }
        self.synthetic_injected = false;
        self.injected_pending.store(false, std::sync::atomic::Ordering::Relaxed);
        self.injected_private = false;
        self.control_input_frame.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// A font-gated first pass saw the events before any widget did. Put the same batch back at
    /// the front of its queue (with the original provenance) so a later UI pass consumes it.
    pub(super) fn requeue_injected_batch(&mut self) {
        if !std::mem::take(&mut self.synthetic_injected) {
            return;
        }
        let events = std::mem::take(&mut self.injected_events);
        self.forget_injected_text(&events);
        if !events.is_empty() {
            if self.injected_private {
                self.control_synthetic.splice(0..0, events);
            } else {
                self.synthetic.splice(0..0, events);
            }
        }
        self.injected_pending.store(false, std::sync::atomic::Ordering::Relaxed);
        self.injected_private = false;
        self.control_input_frame.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A point on the screen in the system's unscaled points, in the window whose content is `inner`
/// (egui's points, divided by the UI scale `zoom`). `None` when the result isn't finite.
#[cfg(not(target_arch = "wasm32"))]
fn screen_to_window(at: egui::Pos2, zoom: f32, inner: egui::Rect) -> Option<egui::Pos2> {
    let at = if zoom.is_finite() && zoom > 0.0 { at / zoom } else { at };
    let local = at - inner.min.to_vec2();
    (local.x.is_finite() && local.y.is_finite()).then_some(local)
}

/// The commands on the framework's board that the app runs when a menu row or button fires them, by their UI command,
/// with the feature an error is reported under.
const APP_DISPATCHED: &[(&str, &str)] = &[
    (crate::panels::special_characters::VIEW_COMMAND, "Special Characters"),
    (crate::panels::properties::paragraph_menu::MENU_COMMAND, "Paragraph"),
    ("view.separations", "Separations Preview"),
    ("app.inkManager", "Ink Manager"),
    (crate::panels::trap_presets::MENU_COMMAND, "Trap Presets"),
    (crate::panels::preflight::OPTIONS_COMMAND, "Preflight"),
    (crate::panels::preflight::PROFILES_COMMAND, "Preflight"),
    (crate::panels::preflight::FOR_ALL_COMMAND, "Preflight"),
    (crate::panels::preflight::ROW_LIMIT_COMMAND, "Preflight"),
    (crate::panels::preflight::REPORT_COMMAND, "Preflight"),
    (crate::panels::preflight::BEFORE_OUTPUT_COMMAND, "Preflight"),
];

/// What the Preflight panel's menu shows of the options, and whether a document is open.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PreflightChecks {
    for_all: bool,
    before_output: bool,
    document: bool,
}

/// Runs `with` on the state of the board's commands for this frame: the Special Characters view that is on is checked,
/// so are Enable Preflight for All Documents and Check Before Export, Print And Package while they are on, Save Report
/// needs a document,
/// and the rows of the Separations Preview, Paragraph and Trap Presets panel menus have their checks and enabled states
/// (the Paragraph and Trap Presets rows their labels too). The same `Tracked` every frame while these hold, so the
/// framework reads the states again only when one changes.
fn with_framework_command_states<R>(
    ui: &crate::state::UiState,
    separations: crate::panels::separations::MenuState,
    preflight: PreflightChecks,
    with: impl FnOnce(&craft_ui_widgets::contract::Tracked<craft_ui_widgets::runtime::commands::CommandStates>) -> R,
) -> R {
    use craft_keymap::CommandRef;
    use craft_ui_widgets::contract::Tracked;
    use craft_ui_widgets::runtime::commands::{CommandState, CommandStates};
    use std::sync::{Mutex, PoisonError};
    type Paragraph = Option<Vec<Vec<crate::panels::properties::paragraph_menu::MenuEntry>>>;
    type TrapPresets = Option<Vec<Vec<crate::panels::trap_presets::MenuEntry>>>;
    type Held = (bool, PreflightChecks, crate::panels::separations::MenuState, Paragraph, TrapPresets, Tracked<CommandStates>);
    static HELD: Mutex<Option<Held>> = Mutex::new(None);
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((grid, checks, plates, paragraph, trap_presets, states)) = held.as_ref()
        && *grid == ui.special_characters_grid
        && *checks == preflight
        && *plates == separations
        && *paragraph == ui.paragraph_menu
        && *trap_presets == ui.trap_presets_menu
    {
        return with(states);
    }
    let mut states = CommandStates::new();
    for (view, grid) in [("list", false), ("grid", true)] {
        let command = CommandRef::with_params(crate::panels::special_characters::VIEW_COMMAND, serde_json::json!({ "view": view }));
        states.set(command, CommandState::new().checked(ui.special_characters_grid == grid));
    }
    use crate::panels::preflight::{BEFORE_OUTPUT_COMMAND, FOR_ALL_COMMAND, REPORT_COMMAND, menu_command};
    states.set(menu_command(FOR_ALL_COMMAND), CommandState::new().checked(preflight.for_all));
    states.set(menu_command(BEFORE_OUTPUT_COMMAND), CommandState::new().checked(preflight.before_output));
    states.set(menu_command(REPORT_COMMAND), CommandState::new().enabled(preflight.document));
    separations.set(&mut states);
    if let Some(menu) = &ui.paragraph_menu {
        crate::panels::properties::paragraph_menu::set_menu_states(menu, &mut states);
    }
    if let Some(menu) = &ui.trap_presets_menu {
        crate::panels::trap_presets::set_menu_states(menu, &mut states);
    }
    let (.., states) = held.insert((
        ui.special_characters_grid,
        preflight,
        separations,
        ui.paragraph_menu.clone(),
        ui.trap_presets_menu.clone(),
        Tracked::new(states),
    ));
    with(states)
}
