use super::clipboard::PASTES;
use super::{DesignApp, UiRequest, Value, canvas, dialogs, json, menus, now_ms};

/// How long a status line is left alone by the history notice after it was set.
const STATUS_HOLD_MS: f64 = 5000.0;

/// The status line, once per session, when the history budget first releases older Undo steps.
const HISTORY_TRIMMED: &str = "Older Undo steps were released to keep memory in check";

impl DesignApp {
    /// Button actions a copy, duplicate or paste left out, because their targets did not come along,
    /// go to the status bar, after any status the result handling wrote. The status line was emptied
    /// before that handling ran; when it wrote nothing, `status_before` comes back.
    fn note_dropped_actions(&mut self, r: &Result<Value, String>, status_before: String) {
        let dropped = r.as_ref().ok().and_then(|v| v.get("droppedActions")).and_then(Value::as_u64).filter(|n| *n > 0);
        let written = !self.ui.status.is_empty();
        match dropped {
            Some(n) => {
                let note =
                    crate::i18n::tr(&self.ui.language, "{n} button actions left out: their targets were not copied").replace("{n}", &n.to_string());
                let status = if written { format!("{}; {note}", self.ui.status) } else { note };
                self.status(status);
            }
            None if !written => self.ui.status = status_before,
            None => {}
        }
    }

    /// THE entry point for every action (menus, shortcuts, palette, panels, control channel).
    pub fn run(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.run_with_clipboard_event(id, params, false)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn run_clipboard_paste_event(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.run_with_clipboard_event(id, params, true)
    }

    fn run_with_clipboard_event(&mut self, id: &str, params: Value, clipboard_event: bool) -> Result<Value, String> {
        if PASTES.contains(&id) {
            return self.keeping_copies(|app| app.run_command(id, params, clipboard_event));
        }
        let r = self.run_command(id, params, clipboard_event);
        if r.is_ok() && matches!(id, "edit.copy" | "edit.cut") {
            self.copy_from_elsewhere = false;
        }
        r
    }

    fn run_command(&mut self, id: &str, params: Value, clipboard_event: bool) -> Result<Value, String> {
        canvas::hidden::action(self, id, |app| app.run_in_action(id, params, clipboard_event))
    }

    fn run_in_action(&mut self, id: &str, params: Value, clipboard_event: bool) -> Result<Value, String> {
        if let Some(r) = menus::run_ui(self, id, &params) {
            return r;
        }
        if dialogs::runs_history(id, &params) {
            dialogs::end_preview_before_history(self, id);
        }
        // Only user-initiated runs touch the system clipboard, never the control channel's.
        let system_clipboard = !self.in_control && !self.control_input_frame.load(std::sync::atomic::Ordering::Relaxed);
        let use_svg = params
            .get("plainText")
            .is_none_or(|flag| flag.as_bool().is_some_and(|plain| !plain || params.get("text").and_then(Value::as_str).is_none_or(str::is_empty)));
        let (mut params, dropped) = match self.paste_input(id, params, system_clipboard, clipboard_event) {
            Ok(input) => input,
            Err(done) => return done,
        };
        let id = self.svg_paste(id, &mut params, use_svg);
        self.run_with_input(id, params, system_clipboard, &dropped)
    }

    /// The Paste whose profile question was just answered, run with `params` (the answers in `profiles`) over the
    /// objects or formatted text it took from the clipboard when it asked: the clipboard is not read again,
    /// and the copies the session holds now stay ([`Self::keeping_copies`]).
    pub(crate) fn resume_paste(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.keeping_copies(|app| {
            let dropped = match app.asked_paste.take() {
                Some(asked) => {
                    app.session.clipboard = asked.clipboard;
                    app.session.text_clipboard = asked.text_clipboard;
                    asked.dropped
                }
                None => Vec::new(),
            };
            canvas::hidden::action(app, id, |app| app.run_with_input(id, params, true, &dropped))
        })
    }

    /// [`Self::run`] once the clipboard's content is in `params` and the session's clipboards (`dropped`: what the
    /// pasted copy loses).
    fn run_with_input(&mut self, id: &str, mut params: Value, system_clipboard: bool, dropped: &[String]) -> Result<Value, String> {
        // Copied objects paste on the spread in view.
        if matches!(id, "edit.paste" | "edit.pasteInPlace" | "edit.pasteSvg")
            && let Some(spread) = canvas::current_spread(self)
            && let Some(p) = params.as_object_mut()
        {
            p.entry("spread").or_insert(json!(spread));
        }
        Self::ask_paste_profiles(id, &mut params, !self.in_control);
        // How the views stand before the command, for what it hides or unhides.
        canvas::hidden::settle(self);
        let r = self.session.execute(id, &params).map_err(|e| e.to_string());
        self.after_engine();
        if self.ask_paste_question(id, &params, &r, dropped) {
            return r;
        }
        // Where a save or an open gave the document its file, that path is resolved once here, in
        // the I/O path that just ran (#2712): resolving can block on an unreachable share, and the
        // export-name proposal reads the cache alone rather than paying that on the UI thread. A
        // save also moves the name remembered while the document had none to that file's key, so a
        // pre-save export's name is proposed after the save and nothing is left under the uid for
        // another file to pick up.
        if r.is_ok() && matches!(id, "file.save" | "file.saveAs" | "file.open" | "file.openIdml" | "file.openBytes") {
            self.cache_pdf_export_file_key();
            if matches!(id, "file.save" | "file.saveAs") {
                self.settle_pdf_export_name();
            }
        }
        // The file was written, but the Book could not record its table of contents as current.
        if let Ok(v) = &r
            && let Some(warning) = v.get("bookTocWarning").and_then(Value::as_str)
        {
            let file = self.session.active().map(|st| st.doc.title.clone()).unwrap_or_default();
            if self.quitting.is_none() {
                self.show_warnings("Book Table of Contents", &file, &json!({"warnings": [warning]}));
            } else {
                self.status(format!("{file}: {warning}"));
            }
        }
        if matches!(id, "toc.generate" | "toc.update") && r.as_ref().is_ok_and(|v| v["pendingSave"] == true) {
            let page = self.session.active().and_then(|st| {
                let toc = st.doc.tocs.iter().find(|t| t.scope == designcraft_doc::TocScope::EntireBook)?;
                let frame = st.doc.story(toc.story)?.frames.first()?;
                st.doc.page_of_item(*frame)
            });
            if let Some(page) = page {
                canvas::go_to_page(self, page);
            }
            self.ui.status.clear();
        }
        let status_before = std::mem::take(&mut self.ui.status);
        match &r {
            Err(e) => {
                self.status(crate::panels::library::window_error(&self.ui.language, e));
                // A refused paste happens away from the keyboard focus: say it aloud too.
                if matches!(id, "edit.paste" | "edit.pasteInPlace" | "edit.pasteInto" | "edit.pasteWithoutFormatting" | "edit.pasteSvg") {
                    self.ui.status_announce = Some(e.clone());
                }
            }
            // What was copied goes to the system clipboard too, whichever way Copy was chosen.
            Ok(v) if system_clipboard && matches!(id, "edit.copy" | "edit.cut") => self.copy_to_system_clipboard(v),
            // Under control it goes to the control clipboard, never the user's.
            Ok(v) if matches!(id, "edit.copy" | "edit.cut") => self.copy_to_control_clipboard(v),
            // Pages brought from another document report, as a paste does, what came without its shortcut;
            // a new table reports that it doesn't show.
            Ok(v)
                if matches!(
                    id,
                    "edit.paste"
                        | "edit.pasteInPlace"
                        | "edit.pasteInto"
                        | "edit.pasteWithoutFormatting"
                        | "edit.pasteSvg"
                        | "layout.pages.moveToDocument"
                        | "layout.pages.copyFromDocument"
                        | "table.insert"
                        | "table.convertFromText"
                ) =>
            {
                self.paste_notice(dropped, v.get("warnings"))
            }
            Ok(v) => {
                self.row_start_notice(id, v);
                self.layout_adjusted_notice(v);
            }
        }
        self.note_dropped_actions(&r, status_before);
        if let Ok(v) = &r {
            canvas::hidden::after_jump(self, id, v);
        }
        if r.is_ok() && matches!(id, "file.open" | "file.openIdml" | "file.openBytes") {
            if self.ui.dialog.as_ref().is_some_and(|d| d.id == "findFont") {
                self.ui.dialog = None;
            }
            match self.session.execute("font.list", &json!({})) {
                Ok(fonts)
                    if fonts.as_array().is_some_and(|fonts| {
                        fonts.iter().any(|f| f["inStylesOnly"] != true && (f["missing"] == true || f["styleMissing"] == true))
                    }) =>
                {
                    self.ui.dialog = Some(dialogs::Dialog::new("findFont", json!({"_fonts": fonts, "onOpen": true})));
                }
                Err(e) => self.status(e.to_string()),
                _ => {}
            }
        }
        if r.is_ok()
            && matches!(
                id,
                "font.replace"
                    | "font.reload"
                    | "edit.undo"
                    | "edit.redo"
                    | "edit.history.go"
                    | "edit.history.delete"
                    | "edit.history.clear"
                    | "edit.history.newDocument"
            )
            && let Some(dialog) = self.ui.dialog.as_mut().filter(|d| d.id == "findFont")
        {
            dialog.fields.remove("_fonts");
        }
        // After the run's own status: a command that failed, or said something, keeps its line.
        self.announce_history_trim();
        r
    }

    /// The first time the history budget releases older Undo steps (this document's or another open
    /// document's), say so in the status bar, which is a live region. Once per session: typing on
    /// past the budget stays silent. The status bar has no severity, so the notice treats every
    /// line as news for [`STATUS_HOLD_MS`] after it was set (an error above all) and writes only
    /// over an empty line or one older than that. Until then it stays pending: one flag, never a
    /// queue, and a repaint request for the time that remains on every poll while it is blocked. Writing the line does not use the notice up: it
    /// stays pending until the status bar has drawn it ([`Self::history_trim_drawn`]), so a line
    /// that something else wrote over in the meantime is said again once that line has aged.
    /// A status line replaced more often than every [`STATUS_HOLD_MS`] keeps the notice pending for
    /// as long as that goes on: there is no upper bound. Called after every action and every frame,
    /// so edits that bypass [`Self::run`] are found too.
    pub(crate) fn announce_history_trim(&mut self) {
        if self.session.take_history_trimmed() && !self.ui.history_trim_told {
            self.ui.history_trim_pending = true;
        }
        // Lines written straight into `ui.status` (control channel, panels) are first seen here.
        if self.ui.status != self.ui.status_noted {
            self.ui.status_noted.clone_from(&self.ui.status);
            self.ui.status_since_ms = now_ms();
        }
        if !self.ui.history_trim_pending {
            return;
        }
        let notice = crate::i18n::tr(&self.ui.language, HISTORY_TRIMMED);
        if self.ui.status == notice {
            return;
        }
        let now = now_ms();
        let deadline = self.ui.status_since_ms + STATUS_HOLD_MS;
        if self.ui.status.is_empty() || now >= deadline {
            self.status(notice);
        } else if let Some(ctx) = &self.egui_ctx {
            // Asked again on every poll while blocked, with the time that remains. The pinned
            // eframe scheduler replaces a window's scheduled repaint when an input event repaints it
            // early, and drops a request that is more than one pass old, so a wake-up asked once can
            // be lost before it is due. A little late rather than early: a wake just before the
            // deadline would find the line still held.
            let wake = deadline + 50.0;
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((wake - now) / 1000.0));
            #[cfg(test)]
            {
                self.ui.history_wake_requests += 1;
                self.ui.history_wake_at_ms = Some(self.ui.history_wake_at_ms.map_or(wake, |w| w.min(wake)));
            }
        }
    }

    /// The status bar drew `shown`: if that is the pending trim notice, it has been told.
    pub(crate) fn history_trim_drawn(&mut self, shown: &str) {
        if self.ui.history_trim_pending && shown == crate::i18n::tr(&self.ui.language, HISTORY_TRIMMED) {
            self.ui.history_trim_pending = false;
            self.ui.history_trim_told = true;
        }
    }

    /// Handle requests produced by tools/commands (dialogs, view changes, file pickers), and keep
    /// the agent roots of a document a command just opened ([`Self::note_link_open_roots`]).
    pub fn after_engine(&mut self) {
        self.note_link_open_roots();
        // A document the command opened is laid out as this window shows it before a request below looks at it.
        canvas::hidden::sync(self);
        let reqs = std::mem::take(&mut self.session.ui_requests);
        for r in reqs {
            let was_find = self.ui.dialog.as_ref().is_some_and(|d| d.id == "findChange");
            match r {
                UiRequest::Dialog { id, params } if id == "colorTheme" => dialogs::open_color_theme(self, params),
                UiRequest::Dialog { id, params } if id == "frameSize" => {
                    let d = dialogs::frame_size_dialog(self, params);
                    dialogs::replace_dialog(self, d);
                }
                UiRequest::Dialog { id, params } if id == dialogs::INTERACTIVE_PDF_EXPORT => {
                    match dialogs::interactive_pdf_export_dialog(self, params) {
                        Ok(d) => dialogs::replace_dialog(self, d),
                        Err(e) => self.status(e),
                    }
                }
                UiRequest::Dialog { id, params } => dialogs::replace_dialog(self, dialogs::Dialog::new(&id, params)),
                UiRequest::View { params } => canvas::apply_view_request(self, &params),
                UiRequest::Pick { purpose, params } => {
                    let _ = params;
                    let _ = self.pick_and_open(&purpose);
                }
            }
            // Release only when the request actually replaces Find, including a native PDF picker.
            if was_find && self.ui.dialog.as_ref().is_none_or(|d| d.id != "findChange") {
                self.session.reset_find_scope();
            }
        }
        canvas::apply_view_shifts(self);
        // New documents get a fitted view.
        if let Some(st) = self.session.active() {
            let uid = st.uid;
            self.views.entry(uid).or_default();
        }
        // Nor does the second pane wait for a document it hasn't shown to be drawn, if commands act on it.
        self.start_second_view();
        crate::panels::pages::reconcile_selection(self);
        crate::panels::pages::follow_parent(self);
    }

    pub fn select_tool(&mut self, id: &str) {
        let _ = self.run("tool.select", json!({"tool": id}));
        self.ui.flyout = None;
    }

    /// Vector art copied in another app (Illustrator, VectorCraft, Figma) is SVG markup on the
    /// system clipboard: with no insertion point it pastes as editable paths where text would go,
    /// unless the caller gave the text as plain text (`use_svg` false).
    fn svg_paste<'a>(&self, id: &'a str, params: &mut Value, use_svg: bool) -> &'a str {
        let typing = self.session.active().is_some_and(|d| d.selection.text.is_some());
        match params.as_object_mut() {
            Some(o)
                if id == "edit.paste"
                    && !typing
                    && use_svg
                    && o.get("text").and_then(Value::as_str).is_some_and(designcraft_engine::cmd::is_svg_markup) =>
            {
                if let Some(svg) = o.remove("text") {
                    o.insert("svg".into(), svg);
                }
                "edit.pasteSvg"
            }
            _ => id,
        }
    }

    /// A Start Row change from a shortcut happens away from focus: say it in the status bar.
    fn row_start_notice(&mut self, id: &str, result: &Value) {
        if let Some(msg) = row_start_message(id, result) {
            self.status(crate::i18n::tr(&self.ui.language, msg));
        }
    }
}

/// What a Start Row change says in the status bar: only a change, which the result names in
/// `start` (a typed break character's result also has `startRow`).
fn row_start_message(id: &str, result: &Value) -> Option<&'static str> {
    let start = match id {
        "table.setKeepOptions" => result.get("start")?,
        "text.insert" => result.get("startRow").and(result.get("start"))?,
        _ => return None,
    };
    Some(match start.as_str()? {
        "anywhere" => "Row starts anywhere",
        "nextColumn" => "Row starts in next column",
        "nextFrame" => "Row starts in next frame",
        "nextPage" => "Row starts on next page",
        "nextOddPage" => "Row starts on next odd page",
        "nextEvenPage" => "Row starts on next even page",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A break character that set no new Start Row (the row had it already) is not announced.
    #[test]
    fn only_a_start_row_change_is_announced() {
        let unchanged = json!({"rows": [1, 1], "changed": 0, "skipped": 0, "merged": 0, "startRow": "nextFrame"});
        assert_eq!(row_start_message("text.insert", &unchanged), None);
        assert_eq!(row_start_message("table.setKeepOptions", &unchanged), None);
        let set = json!({"rows": [1, 1], "changed": 1, "skipped": 0, "merged": 0, "start": "nextFrame", "startRow": "nextFrame"});
        assert!(row_start_message("text.insert", &set).is_some());
        assert!(row_start_message("table.setKeepOptions", &set).is_some());
        assert_eq!(row_start_message("text.insert", &json!({"start": "nextFrame"})), None, "typing that set no Start Row");
    }
}

#[cfg(test)]
mod history_trim_tests {
    use super::*;
    use designcraft_doc::{Document, SpreadRef, build::NewDocument};
    use designcraft_engine::{DocState, Session};

    /// An app with a book-sized story open and the caret in it, and a budget of a few steps.
    fn app_with_story() -> (DesignApp, designcraft_doc::StoryId) {
        let mut d = Document::new(&NewDocument::default());
        let layer = d.default_layer();
        let rect = d.spreads[0].pages[0].margin_rect();
        let text = (0..300).map(|i| format!("paragraph {i}")).collect::<Vec<_>>().join("\n");
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), rect, layer, &text, Default::default()).unwrap();
        let mut app = DesignApp::new(Session::new(), crate::services::Services::default());
        app.session.add_document(DocState::new(d, None));
        app.run("text.select", json!({"story": sid.0, "anchor": 0, "focus": 0})).unwrap();
        (app, sid)
    }

    fn type_keys(app: &mut DesignApp, n: usize) {
        for _ in 0..n {
            app.run("text.insert", json!({"text": "x"})).unwrap();
        }
    }

    /// The status line has been up for longer than the notice leaves it alone.
    fn age_status(app: &mut DesignApp) {
        app.ui.status_since_ms = now_ms() - STATUS_HOLD_MS - 1.0;
    }

    /// Typing that reaches the session without `run`, as the canvas does.
    fn type_outside_run(app: &mut DesignApp, n: usize) {
        for _ in 0..n {
            app.session.execute("text.insert", &json!({"text": "x"})).unwrap();
        }
    }

    fn one_step(app: &DesignApp, sid: designcraft_doc::StoryId) -> usize {
        app.session.active().unwrap().doc.story(sid).unwrap().owned_bytes()
    }

    #[test]
    fn the_status_bar_says_once_that_older_undo_steps_were_released() {
        let (mut app, sid) = app_with_story();
        app.session.set_history_budget(4 * one_step(&app, sid));
        type_keys(&mut app, 2);
        assert_eq!(app.ui.status, "", "nothing is released yet, so nothing is said");
        assert!(!app.ui.history_trim_told);
        type_keys(&mut app, 10);
        assert_eq!(app.ui.status, HISTORY_TRIMMED, "the first release is said");
        assert!(!app.ui.history_trim_told, "but not used up before the bar draws it");
        app.history_trim_drawn(HISTORY_TRIMMED);
        assert!(app.ui.history_trim_told);
        // Other news takes the status bar; the release is not said again on the next keys.
        app.status("Something else");
        type_keys(&mut app, 30);
        assert_eq!(app.ui.status, "Something else", "typing on, with steps released at every key, is silent");
        assert!(!app.session.take_history_trimmed(), "the flag was drained by the notice, not left set");
    }

    #[test]
    fn a_trim_outside_run_is_said_when_the_frame_polls() {
        // Typing and pointer tools reach the session without `run`: the per-frame poll finds the flag.
        let (mut app, _) = app_with_story();
        app.session.set_history_budget(1);
        type_outside_run(&mut app, 3);
        assert_eq!(app.ui.status, "");
        app.announce_history_trim();
        assert_eq!(app.ui.status, HISTORY_TRIMMED);
    }

    #[test]
    fn typing_outside_run_over_an_old_status_says_the_notice_once() {
        let (mut app, _) = app_with_story();
        app.session.set_history_budget(1);
        app.status("Saved");
        app.announce_history_trim();
        age_status(&mut app);
        type_outside_run(&mut app, 3);
        app.announce_history_trim();
        assert_eq!(app.ui.status, HISTORY_TRIMMED, "an old line is not a reason to stay silent");
        app.history_trim_drawn(HISTORY_TRIMMED);
        app.status("Something else");
        age_status(&mut app);
        type_outside_run(&mut app, 5);
        app.announce_history_trim();
        assert_eq!(app.ui.status, "Something else", "said once");
    }

    #[test]
    fn a_fresh_message_keeps_its_line_until_it_has_aged() {
        let (mut app, _) = app_with_story();
        app.session.set_history_budget(1);
        type_outside_run(&mut app, 3);
        // An error, a line written straight into the status (control channel), and a typed key.
        app.status_error("Save", "disk full");
        let error = app.ui.status.clone();
        app.announce_history_trim();
        assert_eq!(app.ui.status, error);
        assert!(app.ui.history_trim_pending, "the notice waits");
        type_outside_run(&mut app, 3);
        app.announce_history_trim();
        type_keys(&mut app, 3);
        assert_eq!(app.ui.status, error, "typing on does not write over a fresh error");
        app.ui.status = "Written by the control channel".into();
        app.announce_history_trim();
        type_keys(&mut app, 1);
        assert_eq!(app.ui.status, "Written by the control channel", "a line not set through `status` is fresh too");
        // Once the line has aged, the notice takes it, and only once.
        age_status(&mut app);
        app.announce_history_trim();
        assert_eq!(app.ui.status, HISTORY_TRIMMED);
        app.history_trim_drawn(HISTORY_TRIMMED);
        assert!(app.ui.history_trim_told && !app.ui.history_trim_pending);
        app.status("Something else");
        age_status(&mut app);
        type_keys(&mut app, 5);
        assert_eq!(app.ui.status, "Something else");
    }

    /// One frame as the pinned eframe scheduler sees it. An input event repaints the window early
    /// (`RepaintNext`): that replaces the window's scheduled repaint with "now", the paint removes
    /// it, and only the requests the paint itself makes (`RepaintAt`, merged by earliest) are left.
    /// Returns the wake-up scheduled after the frame, as an absolute `now_ms` time.
    fn early_frame(h: &mut egui_kittest::Harness<'static, crate::test_window::Window>) -> Option<f64> {
        h.state_mut().app.ui.history_wake_at_ms = None;
        h.run_steps(1);
        h.state().app.ui.history_wake_at_ms
    }

    /// While the notice is blocked it asks for a wake-up on every frame, so an early repaint (any
    /// input before the deadline, which replaces the scheduled wake-up) cannot lose it, and the
    /// notice shows at the deadline with no further input. With nothing pending, or once it has
    /// been shown, nothing is asked.
    #[test]
    fn a_blocked_notice_survives_an_early_repaint_and_shows_at_the_deadline() {
        let (mut app, _) = app_with_story();
        app.session.set_history_budget(1);
        let mut h = crate::test_window::open(app, egui::vec2(1200.0, 700.0));
        h.run_steps(5);
        assert_eq!(h.state().app.ui.history_wake_requests, 0, "nothing pending, nothing asked");
        h.state_mut().app.status("Exported 4 files");
        h.run_steps(5);
        assert_eq!(h.state().app.ui.history_wake_requests, 0, "a status line alone asks for nothing");
        for _ in 0..3 {
            h.state_mut().app.session.execute("text.insert", &json!({"text": "x"})).unwrap();
        }
        let deadline = h.state().app.ui.status_since_ms + STATUS_HOLD_MS;
        // The first frames after the typing, then more early frames (input before the deadline).
        for frame in 0..5 {
            let wake = early_frame(&mut h);
            assert!(h.state().app.ui.history_trim_pending && h.state().app.ui.status == "Exported 4 files");
            let wake = wake.unwrap_or_else(|| panic!("frame {frame} left no wake-up scheduled"));
            assert!((wake - (deadline + 50.0)).abs() < 1.0, "the wake-up is for the deadline, not for now");
        }
        // Nothing more happens until the deadline: the time arrives, and the wake-up paints the frame.
        age_status(&mut h.state_mut().app);
        h.run_steps(1);
        assert!(h.state().app.ui.history_trim_told, "the notice showed at the deadline with no further input");
        // Another line takes the place of the notice: it is said once, nothing is asked any more.
        h.state_mut().app.status("Another line");
        let asked = h.state().app.ui.history_wake_requests;
        h.run_steps(20);
        assert_eq!(h.state().app.ui.history_wake_requests, asked, "told, so idle again");
    }

    /// A new line that blocks the notice moves the wake-up to that line's deadline.
    #[test]
    fn a_new_blocking_line_moves_the_wake_up() {
        let (mut app, _) = app_with_story();
        app.session.set_history_budget(1);
        let mut h = crate::test_window::open(app, egui::vec2(1200.0, 700.0));
        h.run_steps(2);
        h.state_mut().app.status("Exported 4 files");
        for _ in 0..3 {
            h.state_mut().app.session.execute("text.insert", &json!({"text": "x"})).unwrap();
        }
        let first = early_frame(&mut h).unwrap();
        h.state_mut().app.status("Another line");
        h.state_mut().app.ui.status_since_ms += 1000.0;
        let second = early_frame(&mut h).unwrap();
        assert!(second > first, "the wake-up follows the line that blocks the notice now");
    }

    #[test]
    fn runs_without_a_trim_leave_the_status_and_the_notice_state_alone() {
        let (mut app, _) = app_with_story();
        app.status("Saved");
        age_status(&mut app);
        type_keys(&mut app, 20);
        app.announce_history_trim();
        assert_eq!(app.ui.status, "Saved");
        assert!(!app.ui.history_trim_pending && !app.ui.history_trim_told);
    }

    /// A control-channel edit trims the history and a linked-file check ends in the same tick: the
    /// link notice takes the status line before the bar draws, so the release was not shown. It is
    /// not used up: the next trim says it, and the link notice is never written over.
    #[test]
    fn a_notice_replaced_before_the_status_bar_drew_it_is_said_by_the_next_trim() {
        let (mut app, _) = app_with_story();
        app.session.set_history_budget(1);
        let mut h = crate::test_window::open(app, egui::vec2(1200.0, 700.0));
        h.run_steps(2);
        let link_notice = "1 image will be saved as a link to its file (Links ▸ Embed keeps a copy)";
        use egui_kittest::kittest::Queryable;
        let said = |h: &egui_kittest::Harness<'static, crate::test_window::Window>| h.query_all_by_label(HISTORY_TRIMMED).count() > 0;
        // The same tick: the edit's trim, then `poll_link_checks` replacing the status line.
        for _ in 0..3 {
            h.state_mut().app.run("text.insert", json!({"text": "x"})).unwrap();
        }
        h.state_mut().app.status(link_notice);
        h.run_steps(2);
        assert_eq!(h.state().app.ui.status, link_notice, "the link notice is kept");
        assert!(!said(&h) && !h.state().app.ui.history_trim_told, "the release was never on screen, so it is not used up");
        // The next trim, from a command with nothing to say, says it once the link notice has aged.
        h.state_mut().app.run("text.insert", json!({"text": "x"})).unwrap();
        h.run_steps(2);
        assert_eq!(h.state().app.ui.status, link_notice, "a fresh line is not written over");
        age_status(&mut h.state_mut().app);
        h.state_mut().app.run("text.insert", json!({"text": "x"})).unwrap();
        h.run_steps(2);
        assert!(said(&h), "the status bar shows the release");
        assert!(h.state().app.ui.history_trim_told);
        // Once drawn, it is said, and not again.
        h.state_mut().app.status("Something else");
        for _ in 0..3 {
            h.state_mut().app.run("text.insert", json!({"text": "x"})).unwrap();
        }
        h.run_steps(2);
        assert!(!said(&h), "said once");
    }

    #[test]
    fn a_run_that_fails_keeps_its_error_and_the_notice_comes_later_once() {
        let (mut app, _) = app_with_story();
        app.session.set_history_budget(1);
        // The budget released steps, then a command fails: the error is what the status bar shows.
        type_outside_run(&mut app, 3);
        let err = app.run("no.such.command", json!({})).unwrap_err();
        assert_eq!(app.ui.status, err, "the error is not overwritten");
        assert!(!app.ui.history_trim_told, "and the notice has not been used up");
        // The frame poll leaves a status line alone as well.
        app.announce_history_trim();
        assert_eq!(app.ui.status, err);
        type_keys(&mut app, 1);
        assert_eq!(app.ui.status, err, "a command that succeeds does not write over a fresh error either");
        // Once the error has aged, the next command that says nothing of its own gets the notice, once.
        age_status(&mut app);
        type_keys(&mut app, 1);
        assert_eq!(app.ui.status, HISTORY_TRIMMED);
        app.history_trim_drawn(HISTORY_TRIMMED);
        app.status("Something else");
        type_keys(&mut app, 5);
        let _ = app.run("no.such.command", json!({}));
        type_keys(&mut app, 5);
        assert_ne!(app.ui.status, HISTORY_TRIMMED, "said once, not again");
    }
}
