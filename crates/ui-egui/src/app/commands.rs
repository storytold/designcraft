use super::clipboard::PASTES;
use super::{DesignApp, UiRequest, Value, canvas, dialogs, json, menus};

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
        self.show_idml_file_warnings(id, r.as_ref().ok());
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
        r
    }

    fn show_idml_file_warnings(&mut self, id: &str, result: Option<&Value>) {
        if let Some(v) = result
            && matches!(id, "file.save" | "file.saveAs" | "file.saveACopy" | "file.revert")
            && let Some(path) = v["path"].as_str()
            && designcraft_engine::SaveFormat::of_path(path) == designcraft_engine::SaveFormat::Idml
        {
            let file = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);
            self.show_warnings(if id == "file.revert" { "Import Warnings" } else { "Save Warnings" }, file, v);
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
