use super::{DesignApp, HashMap, QuitState, Value, json, menus};

impl DesignApp {
    /// Quit: close the window the way its close button does, so unsaved documents ask first.
    pub fn request_quit(&mut self) {
        self.quit_requested = true;
    }

    /// Ask about unsaved documents, then about the open book's unsaved changes, without closing any
    /// of them yet. A later Cancel must also keep documents whose earlier answer was Don't Save,
    /// including their history and recovery.
    pub(crate) fn handle_quit(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if self.host_order_pending() {
            if close_requested {
                self.close_requested_pending = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            ctx.request_repaint();
            return;
        }
        // A normal close must not kill the in-process spooler dialog. Do not replay this
        // request automatically: after finishing or cancelling the print, the user closes again.
        #[cfg(not(target_arch = "wasm32"))]
        if !self.quit_without_asking && (close_requested || self.close_requested_pending || self.quit_requested) {
            if self.session.print_in_flight() {
                self.quit_requested = false;
                self.close_requested_pending = false;
                if close_requested {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
                self.status(crate::i18n::tr(&self.ui.language, "Finish or cancel printing before quitting."));
                ctx.request_repaint();
                return;
            }
            // The worker can finish after the frame's regular poll but before this close request.
            self.poll_print(ctx);
        }
        let replay_close = std::mem::take(&mut self.close_requested_pending);
        if std::mem::take(&mut self.quit_requested) || replay_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if close_requested || replay_close {
            if self.quit_without_asking {
                self.quitting = None;
                return;
            }
            if self.quitting.is_none() && !self.session.documents().iter().any(|d| d.is_dirty()) && !self.book_modified() {
                return;
            }
            if self.quit_approved() {
                // Commit only when the backend receives the final close, after checking for
                // edits that arrived since the last answer. Closing also discards recovery data.
                if let Err(e) = self.finish_confirmed_quit() {
                    self.status(e);
                    self.cancel_quit();
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
                return;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // Dock Quit can arrive while the app is hidden or minimized. Make its question
            // visible through the normal safe window commands before asking about documents.
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if self.quitting.is_none() {
                self.quitting = Some(QuitState {
                    original_active: self.session.active().map(|d| d.uid),
                    accepted: HashMap::new(),
                    pending: None,
                    saving: None,
                    book_pending: None,
                    book_discarded: None,
                });
            }
        }
        let Some(q) = self.quitting.as_ref() else { return };
        if q.saving.is_some() {
            // Waiting for the save dialog (or the IDML loss question); cancelled, it answers
            // without saving and Quit stops.
            if !self.file_dialogs_pending() && self.lossy_save.is_none() {
                self.cancel_quit();
            }
            return;
        }
        if let Some(uid) = q.pending {
            let asking = self.ui.dialog.as_ref().is_some_and(|d| {
                d.id == "closeDocument"
                    && d.fields.get("quitting").and_then(Value::as_bool) == Some(true)
                    && d.fields.get("uid").and_then(Value::as_u64) == Some(uid)
            });
            if !asking {
                self.cancel_quit();
            }
            return;
        }
        if q.book_pending.is_some() {
            let asking = self.ui.dialog.as_ref().is_some_and(|d| {
                d.id == "closeDocument"
                    && d.fields.get("quitting").and_then(Value::as_bool) == Some(true)
                    && d.fields.get("book").and_then(Value::as_bool) == Some(true)
            });
            if !asking {
                self.cancel_quit();
            }
            return;
        }
        if self.ui.dialog.is_some() {
            self.cancel_quit();
            return;
        }
        self.ask_next_unsaved(ctx);
    }

    /// Finalize a complete, still-current quit plan at an orderly host exit. The host can
    /// terminate before egui receives its queued Close; an unfinished/stale plan leaves every
    /// document live so the host can preserve its recovery data instead.
    pub fn finish_confirmed_quit(&mut self) -> Result<(), String> {
        if !self.quit_approved() {
            return Ok(());
        }
        while !self.session.documents().is_empty() {
            self.run("file.close", json!({"index": 0}))?;
        }
        self.quitting = None;
        Ok(())
    }

    /// Every unsaved document and the open book have an answer, and no question is showing.
    fn quit_approved(&self) -> bool {
        self.quitting.as_ref().is_some_and(|q| q.pending.is_none() && q.book_pending.is_none())
            && self.ui.dialog.is_none()
            && self.next_unapproved_document().is_none()
            && !self.book_unanswered()
    }

    fn book_modified(&self) -> bool {
        self.session.book.as_ref().is_some_and(|b| b.modified)
    }

    /// The open book has unsaved changes that Quit has not asked about, or that came after its answer.
    fn book_unanswered(&self) -> bool {
        self.book_modified() && self.quitting.as_ref().is_some_and(|q| q.book_discarded != crate::panels::library::book_mark(self))
    }

    fn next_unapproved_document(&self) -> Option<(usize, u64)> {
        let q = self.quitting.as_ref()?;
        self.session
            .documents()
            .iter()
            .enumerate()
            .find(|(_, d)| d.is_dirty() && q.accepted.get(&d.uid) != Some(&d.revision))
            .map(|(i, d)| (i, d.uid))
    }

    fn cancel_quit(&mut self) {
        let Some(q) = self.quitting.take() else { return };
        if let Some(i) = q.original_active.and_then(|uid| self.session.documents().iter().position(|d| d.uid == uid)) {
            let _ = self.run("file.activate", json!({"index": i}));
        }
    }

    /// Save/Don't Save during Quit approves this UID's current revision, without destroying it.
    pub(crate) fn confirm_quit_document(&mut self, uid: u64, discard: bool) -> Result<Value, String> {
        if self.quitting.as_ref().and_then(|q| q.pending) != Some(uid) {
            return Err("Quit confirmation is no longer active".into());
        }
        let Some(i) = self.session.documents().iter().position(|d| d.uid == uid) else {
            if let Some(q) = self.quitting.as_mut() {
                q.pending = None;
            }
            return Ok(Value::Null);
        };
        if !discard {
            if let Some(q) = self.quitting.as_mut() {
                q.pending = None;
                q.saving = Some(uid);
            }
            let saved = self.run("file.activate", json!({"index": i})).and_then(|_| menus::save_then(self, move |app| app.quit_document_saved(uid)));
            if let Err(e) = saved {
                self.cancel_quit();
                return Err(e);
            }
            return Ok(Value::Null);
        }
        if let Some(q) = self.quitting.as_mut() {
            if let Some(d) = self.session.documents().iter().find(|d| d.uid == uid) {
                q.accepted.insert(uid, d.revision);
            }
            q.pending = None;
        }
        Ok(Value::Null)
    }

    /// The Save chosen during Quit has written `uid` (at once, or once its save dialog answered):
    /// approve its current revision. Still unsaved, Quit stops.
    fn quit_document_saved(&mut self, uid: u64) -> Result<Value, String> {
        if self.quitting.as_ref().and_then(|q| q.saving) != Some(uid) {
            return Ok(Value::Null);
        }
        let revision = self.session.documents().iter().find(|d| d.uid == uid).filter(|d| !d.is_dirty()).map(|d| d.revision);
        match (revision, self.quitting.as_mut()) {
            (Some(revision), Some(q)) => {
                q.accepted.insert(uid, revision);
                q.saving = None;
            }
            _ => self.cancel_quit(),
        }
        Ok(Value::Null)
    }

    /// Save/Don't Save for the open book during Quit. A Save that fails stops Quit and says why.
    pub(crate) fn confirm_quit_book(&mut self, discard: bool) -> Result<Value, String> {
        let Some(asked) = self.quitting.as_mut().and_then(|q| q.book_pending.take()) else {
            return Err("Quit confirmation is no longer active".into());
        };
        // Don't Save covers the book as it was asked about: a change since, or another book, is asked about again.
        if discard {
            if let Some(q) = self.quitting.as_mut() {
                q.book_discarded = Some(asked);
            }
            return Ok(Value::Null);
        }
        // Save writes the book that was asked about; another book opened meanwhile is asked about again.
        if self.session.book.as_ref().map(|b| &b.path) != Some(&asked.0) {
            return Ok(Value::Null);
        }
        if let Err(e) = self.run("book.save", json!({})) {
            let e = if e.contains("changed on disk") {
                crate::i18n::tr(
                    &self.ui.language,
                    "The book file changed on disk since it was opened. Quit is cancelled: use Save Book in the Book panel to replace it.",
                )
                .to_string()
            } else {
                e
            };
            self.status_error("Book", &e);
            self.cancel_quit();
            return Err(e);
        }
        Ok(Value::Null)
    }

    /// Ask about the open book's unsaved changes with the unsaved-document question, named by the book file.
    fn ask_about_book(&mut self) {
        let Some(b) = self.session.book.as_ref() else { return };
        let path = std::path::Path::new(&b.path);
        let title = path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        self.ui.dialog =
            Some(crate::dialogs::Dialog::new("closeDocument", json!({"book": true, "title": title, "discard": false, "quitting": true})));
        let mark = crate::panels::library::book_mark(self);
        if let Some(q) = self.quitting.as_mut() {
            q.book_pending = mark;
        }
    }

    /// Show the next unapproved document, then the open book's question, or request a final close
    /// that revalidates all approvals.
    fn ask_next_unsaved(&mut self, ctx: &egui::Context) {
        let Some((i, uid)) = self.next_unapproved_document() else {
            if self.book_unanswered() {
                self.ask_about_book();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        };
        if self.run("file.activate", json!({"index": i})).is_err() {
            self.cancel_quit();
            return;
        }
        menus::close_document(self, Some(i));
        if let Some(d) = self.ui.dialog.as_mut() {
            d.fields.insert("quitting".into(), json!(true));
        }
        if let Some(q) = self.quitting.as_mut() {
            q.pending = Some(uid);
        }
    }
}
