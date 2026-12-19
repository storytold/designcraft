use super::{DesignApp, ImportRequest, ImportedFile, Value, canvas, dialogs, file_dialogs, json, shortcut_import};
#[cfg(test)]
use super::{Services, Session};
#[cfg(test)]
use crate::Inbox;
#[cfg(test)]
use crate::test_window;

/// A folder's Document Fonts warnings, held until all handed-over folders are imported so a
/// later folder does not replace the alert of an earlier one.
struct FontWarnings {
    label: String,
    result: Value,
}

impl DesignApp {
    /// Ask the host for a file to open (`open`) or place (`place`). A native dialog answers on a
    /// later frame ([`Self::open_picked`]); in a browser the file arrives through the inbox.
    #[track_caller]
    pub fn pick_and_open(&mut self, purpose: &str) -> Result<Value, String> {
        if self.services.open_async.is_some() {
            // With the selection asked from: a place replaces its graphic when the file arrives.
            let request = self.import_request(purpose);
            if let Some(open) = self.services.open_async.as_mut() {
                open(request);
            }
            return Ok(Value::Null);
        }
        let directory = self.open_dialog_document_folder();
        // File › Place takes several files: they load the place cursor in the order chosen.
        if purpose == "place" {
            return self.ask_open_many(purpose, file_dialogs::Bound::Document, directory, |app, paths| match paths.as_slice() {
                [path] => app.open_picked("place", path.clone()),
                _ => app.place_paths(paths).map(|()| Value::Null),
            });
        }
        let purpose_owned = purpose.to_string();
        self.ask_open_at(purpose, file_dialogs::Bound::App, directory, move |app, path| app.open_picked(&purpose_owned, path))
    }

    /// Open (`open`) or place (`place`) the file at `path`, chosen in a dialog or passed by a script.
    pub(crate) fn open_picked(&mut self, purpose: &str, path: String) -> Result<Value, String> {
        if purpose == "place" {
            return self.place_path(&path, false);
        }
        self.open_path(&path)
    }

    /// Open the file at `path` as File › Open does: a book file (.dcbook) opens in the Book panel,
    /// as the panel's Open… does, rather than being read as a document (#2727); anything else opens
    /// as a new document ([`Self::open_document`]).
    pub(crate) fn open_path(&mut self, path: &str) -> Result<Value, String> {
        if !designcraft_engine::cmd::book::is_book_file(path) {
            return self.open_document(path.to_string());
        }
        let opened = self.open_file("book.open", json!({"path": path}))?;
        if let Err(e) = self.run("window.panel.activate", json!({"panel": "book"})) {
            log::warn!("{path}: {e}");
        }
        Ok(opened)
    }

    /// [`Self::open_path`] for the control channel's `app.open`: a book file opens in the Book
    /// panel and anything else as `file.open` opens it (no `path` is `file.open`'s error). An error
    /// is answered, not shown in an alert, so automation never waits on a click.
    pub(crate) fn open_scripted(&mut self, path: Option<&str>) -> Result<Value, String> {
        let Some(book) = path.filter(|p| designcraft_engine::cmd::book::is_book_file(p)) else { return self.run("file.open", json!({"path": path})) };
        let opened = self.run("book.open", json!({"path": book}))?;
        if let Err(e) = self.run("window.panel.activate", json!({"panel": "book"})) {
            log::warn!("{book}: {e}");
        }
        Ok(opened)
    }

    /// Open the document file at `path` as `file.open` does. Chosen by the person (File › Open,
    /// Open Recent, a drop, the operating system), the file is read on a worker thread where the
    /// host allows it ([`crate::Services::open_in_background`]) and opens on a later frame, with
    /// `Ok(Null)` now. Scripts and the control channel open it at once, so their next command
    /// finds it open.
    pub(crate) fn open_document(&mut self, path: String) -> Result<Value, String> {
        #[cfg(not(target_arch = "wasm32"))]
        if self.opens_in_background() {
            return self.open_in_background(path);
        }
        self.open_file("file.open", json!({"path": path}))
    }

    /// Whether [`Self::open_document`] reads the file on a worker thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn opens_in_background(&self) -> bool {
        self.services.open_in_background && !self.in_control
    }

    /// File › Place of the file at `path`, asking a multi-page PDF's Image Import Options first.
    /// With `append`, an image that loads the cursor queues after the ones already loaded rather
    /// than replacing them.
    pub(crate) fn place_path(&mut self, path: &str, append: bool) -> Result<Value, String> {
        // Image Import Options: a multi-page PDF asks which page, a multi-artboard .ai which artboard.
        let lower = path.to_ascii_lowercase();
        let artboards = lower.ends_with(".ai");
        if artboards || lower.ends_with(".pdf") {
            let target = self.session.active().map(|d| d.uid);
            let pages = self
                .services
                .read
                .as_mut()
                .and_then(|r| r(path).ok())
                .filter(|b| !artboards || designcraft_render::is_pdf(b))
                .and_then(|b| designcraft_render::pdf_page_count(&b))
                .unwrap_or(1);
            if pages > 1 {
                self.ui.dialog = Some(dialogs::Dialog::new(
                    "pdfImport",
                    json!({"path": path, "page": "1", "pages": pages, "target": target, "append": append, "artboards": artboards}),
                ));
                return Ok(Value::Null);
            }
        }
        self.place_file(if append { json!({"path": path, "append": true}) } else { json!({"path": path}) })
    }

    /// Place an ordered batch of files, as File › Place with several chosen. A multi-page PDF's
    /// Import Options pause the batch: the files after it wait in the dialog and carry on when it
    /// is confirmed, and Cancel ends the batch. Any other dialog (an alert, one already open) stops
    /// it, as the inbox's does. Every file that loads the cursor adds to what the earlier ones
    /// loaded, in the order the files were chosen (images in a row load together, before the file
    /// after them). A file that can't be placed gets an alert and stops the batch; its error is
    /// returned, so automation doesn't carry on as if the batch had loaded.
    pub(crate) fn place_paths(&mut self, paths: Vec<String>) -> Result<(), String> {
        let mut images = Vec::new();
        // Several files go to the place cursor, even a PDF first with a frame selected.
        let batch = paths.len() > 1;
        // Images already in the place cursor stay: the batch queues after them.
        let mut loaded = self.session.loaded.is_some();
        let mut paths = paths.into_iter();
        loop {
            // `None` at the end loads the images left.
            let path = paths.next();
            if let Some(p) = &path
                && is_cursor_image(p)
            {
                images.push(json!({"path": p}));
                continue;
            }
            if path.is_none() && images.is_empty() {
                return Ok(());
            }
            if self.ui.dialog.is_some() {
                self.status(crate::i18n::tr(&self.ui.language, "Place cancelled while a dialog is open"));
                return Ok(());
            }
            if !images.is_empty() {
                let r = self.load_place_cursor(std::mem::take(&mut images), loaded)?;
                loaded |= r.get("loaded").and_then(Value::as_bool) == Some(true);
            }
            let Some(p) = path else { return Ok(()) };
            let r = self.place_path(&p, batch || loaded)?;
            loaded |= r.get("loaded").and_then(Value::as_bool) == Some(true);
            if let Some(d) = self.ui.dialog.as_mut().filter(|d| d.id == "pdfImport") {
                d.fields.insert(dialogs::PDF_IMPORT_REST.into(), json!(paths.collect::<Vec<_>>()));
                return Ok(());
            }
        }
    }

    /// `place.load` of `files` (`{path}` or `{name, base64}` each), queued after the images
    /// already loaded when `append`. An image that can't be read gets an alert, as a placed one does.
    fn load_place_cursor(&mut self, files: Vec<Value>, append: bool) -> Result<Value, String> {
        self.open_named_file("place.load", json!({"files": files, "append": append}), String::new())
    }

    /// Load Styles: ask the host for a document whose styles to load; `kind` is `paragraph`,
    /// `character` or empty for both. A native dialog's answer opens the dialog that chooses
    /// among the file's styles; in a browser they all load when the file arrives.
    #[track_caller]
    pub fn pick_styles(&mut self, kind: &str) -> Result<Value, String> {
        designcraft_engine::cmd::has_doc(&self.session)?;
        if let Some(open) = self.services.open_async.as_mut() {
            let purpose = if kind.is_empty() { "styles".to_string() } else { format!("styles:{kind}") };
            open(ImportRequest { purpose, target: self.session.active().map(|d| d.uid), ..Default::default() });
            return Ok(Value::Null);
        }
        let kind = kind.to_string();
        self.ask_open("styles", file_dialogs::Bound::Document, move |app, path| {
            let found = app.run("style.load.list", json!({"path": path}))?;
            let of = |k: &str| if kind.is_empty() || kind == k { found[k].clone() } else { json!([]) };
            app.ui.dialog = Some(dialogs::Dialog::new(
                "loadStyles",
                json!({"path": path, "paragraph": of("paragraph"), "character": of("character"), "conflicts": "redefine"}),
            ));
            Ok(Value::Null)
        })
    }

    /// Ask an asynchronous host (web) for files for `purpose`; they arrive through the inbox.
    /// `relink:{asset}` relinks that graphic from the chosen file; `relinkFiles` relinks every
    /// missing graphic from the chosen files of the same names.
    pub fn request_files(&mut self, purpose: &str) {
        let mut request = self.import_request(purpose);
        if purpose == "relinkFiles" {
            // Only the missing graphics' files are read from the chosen folder.
            let rows = self.session.execute("links.list", &json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
            request.wanted = rows
                .iter()
                .filter(|r| r["asset"].is_u64() && r["status"] == "missing")
                .filter_map(|r| r["path"].as_str().or(r["name"].as_str()))
                .map(|p| file_name_of(p).to_lowercase())
                .collect();
            // Nothing to relink: don't have the host read a whole folder for nothing.
            if request.wanted.is_empty() {
                self.status(crate::i18n::tr(&self.ui.language, "No missing graphics to relink"));
                return;
            }
        }
        if let Some(open) = self.services.open_async.as_mut() {
            open(request);
        }
    }

    pub fn import_request(&self, purpose: &str) -> ImportRequest {
        ImportRequest {
            purpose: purpose.into(),
            target: self.session.active().map(|d| d.uid),
            // Only selected objects: a text caret or content selection stays as it is when the file
            // arrives, so a placed text file goes in at the caret.
            selection: self.session.active().filter(|d| !d.selection.items.is_empty()).map(|d| d.selection.items.iter().map(|id| id.0).collect()),
            ..Default::default()
        }
    }

    /// Ask the host for a folder for `purpose` (`package`, `documentFonts`; see
    /// [`crate::Services::pick_folder`]): its files arrive later through the inbox, all with the
    /// purpose `folder:<purpose>` and the request's own batch. A host delivers a dropped folder
    /// the same way, as `folder:drop` with a batch of its own ([`crate::next_import_batch`]).
    pub(crate) fn pick_folder(&mut self, purpose: &str) -> Result<Value, String> {
        let request = ImportRequest { batch: crate::next_import_batch(), ..self.import_request(&format!("folder:{purpose}")) };
        let pick = self.services.pick_folder.as_mut().ok_or("no folder picker here: the desktop app reads the folder beside the file")?;
        pick(request);
        Ok(Value::Null)
    }

    /// Take the folders handed over out of `inbox` and import each (see [`Self::import_folder`]):
    /// a folder's files arrive with a `folder:` purpose and its batch, named by their paths in it.
    /// Two folders handed over at once stay two.
    fn import_folders(&mut self, inbox: &crate::Inbox) -> (Vec<FontWarnings>, Vec<String>) {
        let folders: Vec<ImportedFile> = {
            let mut files = inbox.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let (folders, rest) = std::mem::take(&mut *files).into_iter().partition(|f| f.request.purpose.starts_with("folder:"));
            *files = rest;
            folders
        };
        let mut folders = folders;
        let (mut warnings, mut errors): (Vec<FontWarnings>, Vec<String>) = (Vec::new(), Vec::new());
        while let Some((purpose, batch)) = folders.first().map(|f| (f.request.purpose.clone(), f.request.batch)) {
            let (folder, rest): (Vec<ImportedFile>, Vec<ImportedFile>) =
                folders.into_iter().partition(|f| f.request.purpose == purpose && f.request.batch == batch);
            folders = rest;
            let Some(first) = folder.first() else { continue };
            // A dialog open before a folder cancels it and the folders after it. Document Fonts
            // warnings do not open a dialog until all folders are imported (see
            // `show_folder_warnings`), so they do not cancel the folders that follow.
            if self.ui.dialog.as_ref().is_some_and(|d| d.id != "findFont") {
                self.status(crate::i18n::tr(&self.ui.language, "Folder cancelled while a dialog is open; choose it again"));
                break;
            }
            let request = ImportRequest { purpose: purpose.trim_start_matches("folder:").to_string(), ..first.request.clone() };
            if let Err(e) = self.import_folder(&request, folder, &mut warnings) {
                errors.push(e);
            }
        }
        (warnings, errors)
    }

    /// Show the warnings of all the folders' imports together and keep the folders' errors and the
    /// status set by the files imported in the same drain: one alert keeps every warning, and the
    /// status line names each folder and its warnings. An alert from another import stays up; the
    /// warnings still go to the status line.
    fn show_folder_reports(&mut self, warnings: &[FontWarnings], errors: &[String]) {
        let (mut all_warnings, mut all_items, mut warning_status) = (Vec::new(), Vec::new(), Vec::new());
        for w in warnings {
            let items = w.result.get("warningItems").and_then(Value::as_array);
            let mut texts = Vec::new();
            for (i, warning) in w.result.get("warnings").and_then(Value::as_array).into_iter().flatten().enumerate() {
                let Some(text) = warning.as_str().filter(|t| !t.is_empty()) else { continue };
                texts.push(text.to_string());
                all_warnings.push(json!(text));
                all_items.push(items.and_then(|a| a.get(i)).cloned().unwrap_or(Value::Null));
            }
            if !texts.is_empty() {
                warning_status.push(format!("{}: {}", w.label, texts.join("; ")));
            }
        }
        // Each folder error once: `run` already put a failed command's error in the status.
        let mut parts: Vec<String> = Vec::new();
        let current = std::mem::take(&mut self.ui.status);
        if !current.is_empty() {
            parts.push(current);
        }
        for e in errors {
            if !parts.iter().any(|p| p.contains(e.as_str())) {
                parts.push(e.clone());
            }
        }
        if !warning_status.is_empty() {
            parts.push(warning_status.join("; "));
        }
        let status = parts.join("; ");
        if !all_warnings.is_empty() && self.ui.dialog.as_ref().is_none_or(|d| d.id == "findFont") {
            let files: Vec<&str> = warnings.iter().map(|w| w.label.as_str()).collect();
            self.show_warnings("Import Warnings", &files.join("; "), &json!({"warnings": all_warnings, "warningItems": all_items}));
        }
        if !status.is_empty() {
            self.status(status);
        }
    }

    /// A folder handed over (picked or dropped), each file named by its path in it: `package`
    /// opens its document with the `Document Fonts` beside it; `documentFonts` gives its fonts to
    /// the document that asked; `drop` does the first when the folder holds a document, else the
    /// second for the active document.
    fn import_folder(&mut self, request: &ImportRequest, files: Vec<ImportedFile>, warnings: &mut Vec<FontWarnings>) -> Result<Value, String> {
        let list: Vec<Value> = files.iter().map(|f| json!({"path": f.name, "base64": designcraft_engine::cmd::base64_encode(&f.bytes)})).collect();
        let has_document =
            files.iter().any(|f| opens_as_document(&f.name) && !f.name.rsplit(['/', '\\']).next().is_some_and(|n| n.starts_with("._")));
        let folder = files.first().and_then(|f| f.name.split(['/', '\\']).next()).unwrap_or_default().to_string();
        if request.purpose == "package" || (request.purpose == "drop" && has_document) {
            let r = self.run("file.openPackage", json!({"files": list}));
            match &r {
                Err(e) => {
                    if self.ui.dialog.as_ref().is_some_and(|d| d.id == "findChange") {
                        self.session.reset_find_scope();
                    }
                    self.ui.dialog = Some(dialogs::Dialog::new("alert", json!({"title": "Can't Open the File", "file": folder, "message": e})));
                }
                Ok(result)
                    if result
                        .get("warnings")
                        .and_then(Value::as_array)
                        .is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|t| !t.is_empty()))) =>
                {
                    // A warning about a frame offers Show: show it now, while the document it
                    // names is active, and let the alert stop the folders and files after it.
                    // Plain warnings join the folder reports, shown after the other deliveries.
                    let links_frame = result.get("warningItems").and_then(Value::as_array).is_some_and(|items| items.iter().any(|i| !i.is_null()));
                    if links_frame {
                        self.show_warnings("Import Warnings", &folder, result);
                    } else {
                        warnings.push(FontWarnings { label: folder, result: result.clone() });
                    }
                }
                Ok(_) => {}
            }
            return r;
        }
        // The document that asked, which needn't be the active one any more; a dropped folder of
        // fonts is for the active one.
        let index = if request.purpose == "documentFonts" {
            self.import_target_index(request)?
        } else {
            self.session.active_index().ok_or_else(|| crate::i18n::tr(&self.ui.language, "The folder holds no document to open").to_string())?
        };
        let r = self.run("font.loadDocumentFonts", json!({"files": list, "index": index}))?;
        let faces = r.get("documentFonts").and_then(Value::as_u64).unwrap_or(0);
        let title = self.session.documents().get(index).map(|d| d.title()).unwrap_or_default();
        let loaded = crate::i18n::tr(&self.ui.language, "{count} document fonts loaded for “{title}”")
            .replace("{count}", &faces.to_string())
            .replace("{title}", &title);
        // Font files skipped by the load (damaged, oversized or surplus) are reported, not dropped.
        // The loaded count and document stay in the status and the alert, so a partial load is clear.
        let skipped: Vec<&str> =
            r.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|w| !w.is_empty()).collect();
        if skipped.is_empty() {
            self.status(loaded);
        } else {
            let label = if folder.is_empty() { loaded } else { format!("{loaded} ({folder})") };
            warnings.push(FontWarnings { label, result: r.clone() });
        }
        // Find Font, if open, lists the fonts again: the missing ones may be found now.
        if let Some(d) = self.ui.dialog.as_mut().filter(|d| d.id == "findFont") {
            d.fields.remove("_fonts");
        }
        Ok(r)
    }

    pub(crate) fn activate_import_target(&mut self, request: &ImportRequest) -> Result<(), String> {
        let index = self.import_target_index(request)?;
        self.run("file.activate", json!({"index": index}))?;
        if request.purpose == "place"
            && let Some(ids) = &request.selection
        {
            // An object locked or deleted while the file was on its way keeps its graphic; the import
            // goes on without it as a target (a PDF may still wait on Import Options).
            let doc = &self.session.doc().map_err(|e| e.to_string())?.doc;
            let usable: Vec<u64> = ids.iter().copied().filter(|id| doc.item(designcraft_doc::ItemId(*id)).is_some_and(|it| !it.locked)).collect();
            let locked = ids.iter().any(|id| doc.item(designcraft_doc::ItemId(*id)).is_some_and(|it| it.locked));
            let current: Vec<u64> = self.session.doc().map_err(|e| e.to_string())?.selection.items.iter().map(|id| id.0).collect();
            // An unchanged selection keeps its content and anchor parts.
            if current != usable {
                self.run("selection.set", json!({ "ids": usable }))?;
            }
            if locked {
                self.status(crate::i18n::tr(&self.ui.language, "The frame is locked, so the file is not placed into it"));
            }
        }
        Ok(())
    }

    /// The index of the document `request` was made for; a message when it has closed.
    pub(crate) fn import_target_index(&mut self, request: &ImportRequest) -> Result<usize, String> {
        let Some(index) = request.target.and_then(|uid| self.session.documents().iter().position(|d| d.uid == uid)) else {
            let message = "Import cancelled: the originating document has closed";
            self.status(crate::i18n::tr(&self.ui.language, message));
            return Err(message.into());
        };
        Ok(index)
    }

    pub(crate) fn cancel_pdf_import(&mut self) {
        self.release_pending_pdf();
    }

    fn release_pending_pdf(&mut self) {
        self.pending_pdf = None;
        self.pending_pdf_rest = Vec::new();
    }

    /// Import Options confirmed for the delivered PDF; a placed one is added to the place cursor
    /// when `append`, so the images loaded before it stay. The files of its batch that waited for
    /// the options carry on; if it can't be placed, the batch ends, as a native one does.
    pub(crate) fn confirm_pdf_import(&mut self, page: u64, crop: String, append: bool) -> Result<Value, String> {
        let file = self.pending_pdf.take().ok_or("PDF import cancelled: no pending file")?;
        let rest = std::mem::take(&mut self.pending_pdf_rest);
        self.activate_import_target(&file.request)?;
        let params = json!({"name": file.name, "base64": designcraft_engine::cmd::base64_encode(&file.bytes), "pdfPage": page, "pdfCrop": crop, "append": append});
        if file.request.purpose != "place" {
            return self.open_file("file.place", params);
        }
        let placed = self.place_file(params)?;
        self.import_delivered(rest, true);
        Ok(placed)
    }

    /// A single unresolved PDF owns its bytes. Later deliveries cancel explicitly rather than
    /// replacing its options. Cancellation, replacement and target closure release its payload.
    pub(super) fn drain_inbox(&mut self) {
        if let Some(file) = &self.pending_pdf {
            let target_exists = self.session.documents().iter().any(|d| Some(d.uid) == file.request.target);
            let owns_dialog =
                self.ui.dialog.as_ref().is_some_and(|d| d.id == "pdfImport" && d.fields.get("async").and_then(Value::as_bool) == Some(true));
            if !target_exists || !owns_dialog {
                self.release_pending_pdf();
                if !target_exists {
                    if owns_dialog {
                        self.ui.dialog = None;
                    }
                    self.status(crate::i18n::tr(&self.ui.language, "PDF import cancelled: the originating document has closed"));
                }
            }
        }
        let Some(inbox) = self.services.inbox.clone() else { return };
        // Only a status message set in this drain joins the folder reports: an earlier report
        // must not be carried forward and repeated.
        let previous_status = std::mem::take(&mut self.ui.status);
        let (warnings, errors) = self.import_folders(&inbox);
        let files = std::mem::take(&mut *inbox.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        let files = self.relink_from_inbox(files);
        // A browser delivers one Place's files together. Several go to the place cursor, even a
        // PDF first with a frame selected, as a native batch's do.
        let batch = files.iter().filter(|f| f.request.purpose == "place").count() > 1;
        self.import_delivered(files, batch);
        // The folders' warnings show after the other deliveries: their alert must not cancel an
        // unrelated file that came in the same drain, and the status keeps that file's message.
        self.show_folder_reports(&warnings, &errors);
        if self.ui.status.is_empty() {
            self.ui.status = previous_status;
        }
    }

    /// Imports `files` in the order they came; placed ones are added to the place cursor when
    /// `append`, and after the first that loads it. A multi-page PDF's Import Options pause a
    /// Place: the files after it wait with it and carry on when it is confirmed, and Cancel ends
    /// the batch.
    fn import_delivered(&mut self, files: Vec<ImportedFile>, mut append: bool) {
        let cursor_image = |file: &ImportedFile| {
            matches!(file.request.purpose.as_str(), "place" | "drop")
                && !file.name.to_ascii_lowercase().ends_with(".pdf")
                && (is_cursor_image(&file.name) || designcraft_render::image_size(&file.bytes).is_some())
        };
        // Consecutive images for the same document load the place cursor together.
        let mut files = files.into_iter().peekable();
        while let Some(file) = files.next() {
            if file.request.purpose == "shortcuts" {
                shortcut_import::import_delivered(self, &file.bytes);
                continue;
            }
            let placing = matches!(file.request.purpose.as_str(), "place" | "drop");
            let mut group = vec![];
            if cursor_image(&file) {
                while let Some(next) =
                    files.next_if(|n| cursor_image(n) && n.request.target == file.request.target && n.request.purpose == file.request.purpose)
                {
                    group.push(next);
                }
            }
            // Several images, or one dropped (a browser drop has no position to place it at or
            // frame to fill): into the place cursor.
            if !group.is_empty() || (file.request.purpose == "drop" && cursor_image(&file)) {
                if self.ui.dialog.is_some() {
                    self.status(crate::i18n::tr(&self.ui.language, "Image import cancelled while a dialog is open"));
                    continue;
                }
                if self.activate_import_target(&file.request).is_err() {
                    continue;
                }
                let sources: Vec<_> = std::iter::once(file)
                    .chain(group)
                    .map(|f| json!({"name": f.name, "base64": designcraft_engine::cmd::base64_encode(&f.bytes)}))
                    .collect();
                // They queue after images already in the cursor, as a native batch's do.
                let queue_after = append || self.session.loaded.is_some();
                if self.load_place_cursor(sources, queue_after).is_ok() {
                    append = true;
                }
                continue;
            }
            if self.ui.dialog.is_some() {
                self.status(
                    crate::i18n::tr(&self.ui.language, "{name}: import cancelled while a dialog is open; choose the file again")
                        .replace("{name}", &file.name),
                );
                continue;
            }
            let name = file.name.clone();
            let target = file.request.target;
            match self.import_file(file, append) {
                Ok(_) if placing => append = true,
                Ok(_) => {}
                Err(e) => self.status(format!("{name}: {e}")),
            }
            if placing && self.pending_pdf.is_some() {
                while let Some(next) = files.next_if(|n| n.request.purpose == "place" && n.request.target == target) {
                    self.pending_pdf_rest.push(next);
                }
            }
        }
    }

    /// Imports `file`; a placed one is added to the place cursor when `append`.
    fn import_file(&mut self, file: ImportedFile, append: bool) -> Result<Value, String> {
        let format = craft_file_formats::detect(&file.name, &file.bytes);
        if let Some(kind) = file.request.purpose.strip_prefix("styles") {
            self.activate_import_target(&file.request)?;
            let mut params = json!({"name": file.name, "base64": designcraft_engine::cmd::base64_encode(&file.bytes)});
            match kind {
                ":paragraph" => params["character"] = json!([]),
                ":character" => params["paragraph"] = json!([]),
                _ => {}
            }
            return self.run("style.load", params);
        }
        // A zipped package (a document with its Document Fonts) opens like the document.
        let layout = opens_as_document(&file.name)
            || matches!(
                format,
                Some(craft_file_formats::Format::DesignCraft | craft_file_formats::Format::DesignCraftJson | craft_file_formats::Format::Idml)
            )
            || designcraft_engine::cmd::is_zipped_package(&file.bytes);
        let place = file.request.purpose == "place"
            || (matches!(file.request.purpose.as_str(), "drop" | "open") && !layout && format != Some(craft_file_formats::Format::Ase));
        if place || format == Some(craft_file_formats::Format::Ase) || file.request.purpose == "swatches" {
            self.activate_import_target(&file.request)?;
        }
        let detected = craft_file_formats::detect(&file.name, &file.bytes);
        let artboards = detected == Some(craft_file_formats::Format::Illustrator) && designcraft_render::is_pdf(&file.bytes);
        if place && (detected == Some(craft_file_formats::Format::Pdf) || artboards) {
            let pages = designcraft_render::pdf_page_count(&file.bytes).unwrap_or(1);
            if pages > 1 {
                self.ui.dialog = Some(dialogs::Dialog::new(
                    "pdfImport",
                    json!({"async": true, "name": file.name.clone(), "page": "1", "pages": pages, "append": append, "artboards": artboards}),
                ));
                self.pending_pdf = Some(file);
                return Ok(Value::Null);
            }
        }
        let b64 = designcraft_engine::cmd::base64_encode(&file.bytes);
        if format == Some(craft_file_formats::Format::Ase) || file.request.purpose == "swatches" {
            self.run("swatch.load", json!({"base64": b64}))
        } else if file.request.purpose == "place" {
            self.place_file(json!({"name": file.name, "base64": b64, "append": append}))
        } else if place {
            self.open_file("file.place", json!({"name": file.name, "base64": b64}))
        } else {
            self.open_file("file.openBytes", json!({"name": file.name, "base64": b64}))
        }
    }

    /// A file dropped on the window: documents open, a book opens in the Book panel, the swatches
    /// in a swatch exchange (.ase) file are loaded, and placeable files are placed on the spread
    /// in view (a parent spread while parents are being edited), or queued when the place cursor
    /// already holds images. A file without an extension opens when its content is a DesignCraft
    /// or IDML document.
    pub fn open_dropped(&mut self, path: &str) -> Result<Value, String> {
        self.open_dropped_at(path, None)
    }

    /// Files dropped on the window together, each with the pointer it was dropped at, handled in
    /// the order they came. Each that isn't an image opens or is placed as
    /// [`Self::open_dropped_at`] does at its own pointer. One image is dropped as that does too
    /// (filling the frame under the pointer, else placed where it lands, or queued when the place cursor holds images); several load the place
    /// cursor, each run of them where it came in the order, after any images it already holds,
    /// whatever is under the pointer: click to place them one by one, drag with the arrow keys for
    /// a grid. The rest of the drop is cancelled once a file opens a dialog (a multi-page PDF's
    /// Import Options, an alert): unlike File › Place with several chosen, nothing waits for a
    /// PDF's options to be confirmed.
    pub fn open_dropped_batch(&mut self, drops: Vec<(String, Option<egui::Pos2>)>) {
        let several = drops.iter().filter(|(p, _)| is_cursor_image(p)).count() > 1;
        // Only the first graphic of a drop fills the frame under the pointer.
        let mut frame_free = true;
        let mut images = Vec::new();
        // `None` at the end flushes the images left.
        for drop in drops.into_iter().map(Some).chain([None]) {
            if several
                && let Some((path, _)) = &drop
                && is_cursor_image(path)
            {
                images.push(path.clone());
                continue;
            }
            // A file that can't be placed has its alert, which cancels the rest below.
            if !images.is_empty() {
                let _ = self.place_paths(std::mem::take(&mut images));
            }
            let Some((path, pointer)) = drop else { break };
            if self.ui.dialog.is_some() {
                self.status(crate::i18n::tr(&self.ui.language, "Place cancelled while a dialog is open"));
                return;
            }
            let _ = self.place_dropped(&path, pointer, &mut frame_free);
        }
    }

    /// [`Self::open_dropped`] at the pointer: a graphic dropped on an empty or graphic frame fills
    /// it; elsewhere an image is placed where it lands (or queued when the place cursor holds images), and another graphic's top left lands
    /// where the file was dropped on the canvas; text goes to a new frame on the document page there.
    pub fn open_dropped_at(&mut self, path: &str, pointer: Option<egui::Pos2>) -> Result<Value, String> {
        self.place_dropped(path, pointer, &mut true)
    }

    /// [`Self::open_dropped_at`] for one file of a drop. `frame_free` is whether the frame under the
    /// pointer can still be filled: the first graphic of a drop takes it, or a frame of its own at
    /// the pointer when there is none, and clears the flag, so the files after it land at the
    /// pointer instead of replacing that graphic.
    pub(crate) fn place_dropped(&mut self, path: &str, pointer: Option<egui::Pos2>, frame_free: &mut bool) -> Result<Value, String> {
        if craft_file_formats::detect(path, &[]) == Some(craft_file_formats::Format::Ase) {
            return self.run("swatch.load", json!({"path": path}));
        }
        if designcraft_engine::cmd::book::is_book_file(path) {
            return self.open_path(path);
        }
        let document = opens_as_document(path)
            || (std::path::Path::new(path).extension().is_none()
                && designcraft_engine::io::read_capped(path, designcraft_engine::cmd::DOCUMENT_SNIFF_BYTES)
                    .is_ok_and(|b| designcraft_engine::cmd::is_document(&b)));
        if document {
            return self.open_document(path.to_string());
        }
        // A graphic dropped on a frame that takes one fills it, as File > Place does. Text keeps
        // getting a frame of its own, so it never replaces the image in a graphic frame.
        let is_text = designcraft_textimport::is_text_file(path);
        let frame = if *frame_free && !is_text { canvas::drop_frame(self, pointer) } else { None };
        if let Some(frame) = frame {
            let placed = self.open_file("file.place", json!({"path": path, "frame": frame.0}));
            if placed.is_ok() {
                *frame_free = false;
            }
            return placed;
        }
        // A single image dropped anywhere else is placed where it lands, unless the place cursor
        // already holds images: it then queues after them. Several images load the cursor in
        // `open_dropped_batch`.
        if is_cursor_image(path) && self.session.loaded.is_some() {
            return self.open_file("place.load", json!({"path": path, "append": true}));
        }
        let mut params = json!({"path": path});
        if let (Some((sr, at)), Some(o)) = (canvas::drop_point(self, pointer), params.as_object_mut()) {
            o.insert("spread".into(), serde_json::to_value(sr).unwrap_or(Value::Null));
            o.insert("x".into(), json!(at.x));
            o.insert("y".into(), json!(at.y));
            if let (designcraft_doc::SpreadRef::Doc(si), Some(st)) = (sr, self.session.active()) {
                let pi = st.doc.spreads.get(si).and_then(|s| s.page_at_x(at.x)).unwrap_or(0);
                o.insert("page".into(), json!(st.doc.first_page_of_spread(si) + pi + 1));
            }
        }
        let placed = self.open_file("file.place", params);
        // A graphic placed in a frame of its own (dropped on a line or on the page) is under the
        // pointer too, so the next file of the drop must not replace it (#2290).
        if placed.is_ok() && !is_text {
            *frame_free = false;
        }
        placed
    }

    /// Queue files the operating system asked the app to open. They can arrive before the window
    /// exists (the event that launched the app); the first ready frame opens them as File › Open
    /// does: a book in the Book panel, anything else as a new document through `file.open`.
    pub fn open_documents_later(&mut self, paths: impl IntoIterator<Item = String>) {
        self.os_documents.extend(paths);
    }

    pub(crate) fn open_os_documents(&mut self) {
        for path in std::mem::take(&mut self.os_documents) {
            if let Err(e) = self.open_path(&path) {
                log::warn!("{path}: {e}");
            }
        }
    }

    /// File › Place: the file fills the selected empty or graphic frame; with none, an image loads
    /// into the place cursor (click to place at its natural size, drag to draw the frame).
    pub(crate) fn place_file(&mut self, mut params: Value) -> Result<Value, String> {
        if let Some(o) = params.as_object_mut() {
            o.insert("loadCursor".into(), json!(true));
        }
        self.open_file("file.place", params)
    }

    /// Open (`file.open`, `file.openBytes`) or place (`file.place`) a file the user chose. A file
    /// that can't be opened or placed gets an alert with the reason, as well as the status line.
    /// A successful import with warnings keeps the document and shows the warnings in an alert.
    pub fn open_file(&mut self, cmd: &str, params: Value) -> Result<Value, String> {
        let file = match params.get("path").and_then(Value::as_str) {
            Some(path) => std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().to_string()),
            None => params.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
        };
        self.open_named_file(cmd, params, file)
    }

    /// [`Self::open_file`] for a command whose params don't name the file: `file` is shown in the
    /// alert or warnings.
    pub fn open_named_file(&mut self, cmd: &str, params: Value, file: String) -> Result<Value, String> {
        let r = self.run(cmd, params);
        if let Err(e) = &r {
            let title = if cmd == "file.place" || cmd == "place.load" { "Can't Place the File" } else { "Can't Open the File" };
            if self.ui.dialog.as_ref().is_some_and(|d| d.id == "findChange") {
                self.session.reset_find_scope();
            }
            self.ui.dialog = Some(dialogs::Dialog::new("alert", json!({"title": title, "file": file, "message": e})));
        } else if let Ok(result) = &r {
            self.show_warnings("Import Warnings", &file, result);
        }
        r
    }

    /// The `warnings` of an import or export `result` about `file`: in the status line, and in an
    /// alert titled `title` that offers Show on each warning naming a frame (`warningItems`).
    /// Nothing happens when there are none.
    pub(crate) fn show_warnings(&mut self, title: &str, file: &str, result: &Value) {
        // Each warning with the frame it is about (`warningItems`), if any.
        let items = result.get("warningItems").and_then(Value::as_array);
        let (warnings, lines): (Vec<&str>, Vec<Value>) = result
            .get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, w)| Some((i, w.as_str()?)))
            .filter(|(_, warning)| !warning.is_empty())
            .map(|(i, w)| (w, json!({"text": w, "item": items.and_then(|a| a.get(i)).cloned().unwrap_or(Value::Null)})))
            .unzip();
        if warnings.is_empty() {
            return;
        }
        self.status(format!("{file}: {}", warnings.join("; ")));
        // Find Font, offered for the document's missing fonts, stays up: the status line keeps
        // the warnings.
        if self.ui.dialog.as_ref().is_none_or(|d| d.id != "findFont") {
            self.ui.dialog =
                Some(dialogs::Dialog::new("alert", json!({"title": title, "file": file, "message": warnings.join("\n"), "lines": lines})));
        }
    }

    /// Relink graphics from delivered files, returning the files left to import. Files chosen
    /// to relink (`relink:{asset}`, `relinkFiles`) relink, each request's files in one undo step;
    /// every other file (a dropped one too) is placed or opened as before. A relink waits when a
    /// dialog is open, as an import does: it must not make another document active behind an alert.
    fn relink_from_inbox(&mut self, files: Vec<ImportedFile>) -> Vec<ImportedFile> {
        let mut rest = Vec::new();
        // (request, files) in arrival order; a request's files arrive together.
        let mut batches: Vec<(ImportRequest, Vec<ImportedFile>)> = Vec::new();
        for file in files {
            if !file.request.purpose.starts_with("relink") {
                rest.push(file);
                continue;
            }
            match batches.iter_mut().find(|(r, _)| r.purpose == file.request.purpose && r.target == file.request.target) {
                Some((_, b)) => b.push(file),
                None => batches.push((file.request.clone(), vec![file])),
            }
        }
        for (request, batch) in batches {
            if self.ui.dialog.is_some() {
                self.status(crate::i18n::tr(&self.ui.language, "Relink cancelled while a dialog is open; choose the files again"));
                continue;
            }
            if self.activate_import_target(&request).is_err() {
                continue;
            }
            // A file from a chosen folder is named by its path in it (which tells same-named
            // files apart).
            let list: Vec<Value> = batch
                .iter()
                .map(|f| json!({"name": file_name_of(&f.name), "path": f.name, "base64": designcraft_engine::cmd::base64_encode(&f.bytes)}))
                .collect();
            let mut params = json!({"files": list});
            if let Some(aid) = request.purpose.strip_prefix("relink:").and_then(|a| a.parse::<u64>().ok()) {
                params["asset"] = json!(aid);
            }
            match self.run("links.relinkFiles", params) {
                Ok(v) => {
                    let n = v["relinked"].as_u64().unwrap_or(0);
                    let unsure = v["ambiguous"].as_array().map_or(0, Vec::len);
                    let unread: Vec<&str> = v["failed"].as_array().map(|f| f.iter().filter_map(|f| f["name"].as_str()).collect()).unwrap_or_default();
                    if !unread.is_empty() {
                        // Matching files that couldn't be read: their graphics stay missing.
                        self.status(
                            crate::i18n::tr(&self.ui.language, "Relinked {count}; couldn't read {files}")
                                .replace("{count}", &n.to_string())
                                .replace("{files}", &unread.join(", ")),
                        );
                    } else if unsure > 0 {
                        // Files named like graphics they couldn't be told apart for: neither
                        // relinked nor placed.
                        self.status(
                            crate::i18n::tr(&self.ui.language, "Relinked {count}; {unsure} left missing: same-named files couldn't be told apart")
                                .replace("{count}", &n.to_string())
                                .replace("{unsure}", &unsure.to_string()),
                        );
                    } else {
                        self.status(crate::i18n::tr(&self.ui.language, "Relinked {count}").replace("{count}", &n.to_string()));
                    }
                }
                Err(e) => self.status(e),
            }
        }
        rest
    }

    /// Applies what the background checks of linked files found, shows the notice about images
    /// that will be saved as links once, and repaints at a low rate while checks run so the
    /// Links panel's statuses fill in.
    pub(crate) fn poll_link_checks(&mut self, ctx: &egui::Context) {
        // Running any command ends a text composition in progress: ask only while files are checked.
        if !self.session.active().is_some_and(|st| st.links.checking()) && self.waiting_save.is_none() {
            return;
        }
        // An opened package's proxies can take a minute: what the checks find, a waiting save
        // and its Esc (the IME's while it composes) wait until the composition has ended.
        if self.session.tool_composing() {
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
            return;
        }
        let Ok(progress) = self.session.execute("links.progress", &json!({})) else { return };
        if let Some(notice) = progress["notice"].as_str() {
            self.status(notice.to_string());
        }
        if progress["checking"].as_bool() == Some(true) || self.waiting_save.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }
        let now = self.waiting_save.is_some() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        self.run_waiting_save(now);
    }

    /// The status line while a save waits for the checks of linked files ([`crate::menus::save_when_checked`]).
    pub(crate) fn show_save_wait(&mut self, remaining: usize) {
        self.status(crate::i18n::tr(&self.ui.language, "Checking {n} linked images…").replace("{n}", &remaining.max(1).to_string()));
    }

    /// Run the save waiting for the checks of its document's linked files once they are done, or
    /// at once when `now` (Esc). It saves its own document, which is made active for that and
    /// the active one again after. A document closed meanwhile drops it.
    pub(crate) fn run_waiting_save(&mut self, now: bool) {
        let Some(uid) = self.waiting_save.as_ref().map(|w| w.uid) else { return };
        let Some(st) = self.session.documents().iter().find(|d| d.uid == uid) else {
            self.waiting_save = None;
            return;
        };
        if st.links.checking() && !now {
            let remaining = st.links.remaining();
            self.show_save_wait(remaining);
            return;
        }
        let Some(waiting) = self.waiting_save.take() else { return };
        let active = self.session.active().map(|d| d.uid);
        let index_of = |app: &Self, uid: u64| app.session.documents().iter().position(|d| d.uid == uid);
        if active != Some(uid)
            && let Some(i) = index_of(self, uid)
            && let Err(e) = self.run("file.activate", json!({"index": i}))
        {
            self.status_error("Save", e);
            return;
        }
        // The count of files left goes; what the save reports stays.
        self.status(String::new());
        // An agent's save runs inside its folders; a person's runs unconfined, even when it resumes
        // while an agent's queued input is being applied.
        let saved = match waiting.roots.as_ref() {
            Some(roots) => designcraft_engine::file_access::confine(Some(roots), || (waiting.save)(self)),
            None => designcraft_engine::file_access::unconfined(|| (waiting.save)(self)),
        };
        if active != Some(uid)
            && let Some(i) = active.and_then(|a| index_of(self, a))
        {
            let _ = self.run("file.activate", json!({"index": i}));
        }
        if let Err(e) = saved {
            self.status_error("Save", e);
        }
    }

    /// Deliver window actions to the host without persisting them in UI preferences.
    pub(crate) fn flush_window_commands(&mut self, ctx: &egui::Context) {
        for command in std::mem::take(&mut self.pending_window_commands) {
            ctx.send_viewport_cmd(command);
        }
    }
}

/// The last component of a delivered file's name (either kind of separator).
fn file_name_of(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

/// Graphics that can wait in the place cursor, several at a time: raster images, SVG, PSD and
/// EPS. A PDF can't (it may ask which page), nor can text, media or documents.
pub(crate) fn is_cursor_image(name: &str) -> bool {
    std::path::Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "psd" | "eps")
    })
}

/// Files that open as documents (when dropped or picked) rather than being placed: DesignCraft,
/// IDML, and InDesign documents and templates (converted to IDML on open).
pub fn opens_as_document(name: &str) -> bool {
    matches!(
        craft_file_formats::detect(name, &[]),
        Some(craft_file_formats::Format::DesignCraft | craft_file_formats::Format::Idml | craft_file_formats::Format::Indd)
    )
}

#[cfg(test)]
mod import_warning_tests {
    use super::*;
    use std::io::Write;

    fn idml(missing_parts: bool) -> Vec<u8> {
        let missing = if missing_parts { r#"<idPkg:Spread src="Spreads/missing.xml"/><idPkg:Story src="Stories/missing.xml"/>"# } else { "" };
        let map = format!(
            r#"<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" Self="d"><idPkg:Spread src="Spreads/one.xml"/>{missing}</Document>"#
        );
        let spread = r#"<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging"><Spread Self="s"><Page Self="p" GeometricBounds="0 0 100 100" ItemTransform="1 0 0 1 0 0"/><Rectangle Self="r" ItemTransform="1 0 0 1 0 0"/></Spread></idPkg:Spread>"#;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, text) in [("mimetype", designcraft_idml::MIMETYPE), ("designmap.xml", &map), ("Spreads/one.xml", spread)] {
            zip.start_file(name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn app() -> DesignApp {
        let mut app = DesignApp::new(Session::new(), Services { inbox: Some(Inbox::default()), ..Default::default() });
        app.run("file.new", json!({"title": "Existing work"})).unwrap();
        app.run("frame.create", json!({"rect": [10, 10, 50, 50]})).unwrap();
        app
    }

    fn assert_partial_import_warning(app: &mut DesignApp, file: &str) {
        let dialog = app.ui.dialog.as_ref().expect("partial import must show an alert");
        assert_eq!(dialog.id, "alert");
        assert_eq!(dialog.fields["title"], "Import Warnings");
        assert_eq!(dialog.fields["file"], file);
        assert!(dialog.fields["lines"].as_array().unwrap().iter().all(|l| l["item"].is_null()), "missing parts name no frame");
        for part in ["Spreads/missing.xml", "Stories/missing.xml"] {
            assert!(dialog.fields["message"].as_str().unwrap().contains(part), "every missing part is named");
            assert!(app.ui.status.contains(part), "the status line retains the warning");
        }
        assert_eq!(app.session.documents().len(), 2);
        assert_eq!(app.session.documents()[0].doc.title, "Existing work");
        assert!(app.session.documents()[0].is_dirty(), "existing unsaved work stays intact");
        assert_eq!(app.session.documents()[0].doc.spreads[0].items.len(), 1);
        assert_eq!(app.session.doc().unwrap().doc.spreads.len(), 1);
        assert_eq!(app.session.doc().unwrap().doc.spreads[0].items.len(), 1, "available document content is kept");
        dialogs::confirm(app).unwrap();
        assert!(app.ui.dialog.is_none(), "OK dismisses the warning");
        assert_eq!(app.session.documents().len(), 2, "dismissing the warning keeps the imported document");
    }

    #[test]
    fn byte_open_reports_partial_import_warnings_without_losing_documents() {
        let mut app = app();
        let result =
            app.open_file("file.openBytes", json!({"name": "partial.idml", "base64": designcraft_engine::cmd::base64_encode(&idml(true))})).unwrap();
        assert_eq!(result["warnings"].as_array().unwrap().len(), 2);
        assert_partial_import_warning(&mut app, "partial.idml");
    }

    #[test]
    fn native_open_reports_partial_import_warnings_without_losing_documents() {
        let path = std::env::temp_dir().join(format!("designcraft-partial-import-{}", std::process::id())).join("partial.idml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, idml(true)).unwrap();
        let picked = path.to_string_lossy().to_string();
        let mut app = app();
        let result = app.run("app.openDialog", json!({"path": picked}));
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
        assert_eq!(result.unwrap()["warnings"].as_array().unwrap().len(), 2);
        assert_partial_import_warning(&mut app, "partial.idml");
    }

    #[test]
    fn inbox_open_reports_partial_import_warnings_without_losing_documents() {
        let mut app = app();
        let request = app.import_request("open");
        app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request, name: "partial.idml".into(), bytes: idml(true) });
        app.drain_inbox();
        assert_partial_import_warning(&mut app, "partial.idml");
    }

    #[test]
    fn find_font_on_open_outranks_the_warning_alert() {
        let mut app = app();
        app.run("frame.create", json!({"rect": [0, 0, 200, 200], "content": "text", "text": "Sample"})).unwrap();
        let d = std::sync::Arc::make_mut(&mut app.session.doc_mut().unwrap().doc);
        let sid = *d.stories.keys().next().unwrap();
        let story = d.story_mut(sid).unwrap();
        story.format_chars(0..6, |f| f.over.font_family = Some("Unavailable Test Family".into()));
        story.paras[0].para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: "Keep".into(), pattern: "[a-".into() }]);
        let path = std::env::temp_dir().join(format!("designcraft-font-warning-{}.designcraft", std::process::id()));
        app.run("file.save", json!({"path": path})).unwrap();
        let result = app.open_file("file.open", json!({"path": path}));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(result.unwrap()["warnings"].as_array().unwrap().len(), 1);
        assert_eq!(app.ui.dialog.as_ref().unwrap().id, "findFont");
        assert!(app.ui.status.contains("GREP style not applied"), "{}", app.ui.status);
    }

    #[test]
    fn complete_import_does_not_show_a_warning() {
        let mut app = app();
        let result = app
            .open_file("file.openBytes", json!({"name": "complete.idml", "base64": designcraft_engine::cmd::base64_encode(&idml(false))}))
            .unwrap();
        assert_eq!(result["warnings"], json!([]));
        assert!(app.ui.dialog.is_none());
        assert!(app.ui.status.is_empty());
        assert_eq!(app.session.documents().len(), 2);
    }
}

#[cfg(test)]
pub(crate) mod browser_import_tests {
    use super::*;

    fn app() -> DesignApp {
        let mut app = DesignApp::new(Session::new(), Services { inbox: Some(Inbox::default()), ..Default::default() });
        app.run("file.new", json!({"title": "A"})).unwrap();
        app
    }
    /// The placed graphic's link made missing, as an IDML opened in the browser without its
    /// Links folder leaves it.
    fn make_missing(app: &mut DesignApp) -> designcraft_doc::AssetId {
        let aid = *app.session.doc().unwrap().doc.assets.keys().next().unwrap();
        app.session
            .edit(|d, _| {
                let a = std::sync::Arc::make_mut(d.assets.get_mut(&aid).unwrap());
                a.link = Some("/Users/someone/Links/a.svg".into());
                a.name = "a.svg".into();
                a.data = designcraft_doc::AssetData::embedded(Vec::new());
                // No copy of its own: a link whose file wasn't read.
                a.link_hash = None;
                Ok(())
            })
            .unwrap();
        aid
    }
    fn items(app: &DesignApp) -> usize {
        app.session.doc().unwrap().doc.spreads.iter().map(|s| s.items.len()).sum()
    }

    /// With no missing graphic, Relink to Folder doesn't ask the host for a folder at all.
    #[test]
    fn relink_to_folder_needs_a_missing_graphic() {
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut app = app();
        let seen = asked.clone();
        app.services.open_async = Some(Box::new(move |r: ImportRequest| seen.borrow_mut().push(r)));
        let b64 = designcraft_engine::cmd::base64_encode(&image());
        app.run("file.place", json!({"name": "a.svg", "base64": b64, "x": 50, "y": 50})).unwrap();
        app.request_files("relinkFiles");
        assert!(asked.borrow().is_empty());
        assert_eq!(app.ui.status, "No missing graphics to relink");
    }

    /// Relink to Folder asks the host only for the missing graphics' files, and a chosen folder's
    /// files arrive named by their paths in it, which tell same-named files apart.
    #[test]
    fn relink_to_folder_asks_for_the_missing_names_and_matches_by_path() {
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut app = app();
        let seen = asked.clone();
        app.services.open_async = Some(Box::new(move |r: ImportRequest| seen.borrow_mut().push(r)));
        let b64 = designcraft_engine::cmd::base64_encode(&image());
        app.run("file.place", json!({"name": "a.svg", "base64": b64, "x": 50, "y": 50})).unwrap();
        let aid = make_missing(&mut app);
        app.request_files("relinkFiles");
        let request = asked.borrow_mut().pop().unwrap();
        assert_eq!(request.wanted, ["a.svg"]);
        // The link is /Users/someone/Links/a.svg: the file in a folder named Links is the one.
        let wrong = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"/>"##.to_vec();
        for (name, bytes) in [("Volume/Old/a.svg", wrong), ("Volume/Links/a.svg", image())] {
            app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request: request.clone(), name: name.into(), bytes });
        }
        app.drain_inbox();
        let a = &app.session.doc().unwrap().doc.assets[&aid];
        assert_eq!(a.data.resident().as_deref(), Some(&image()), "the Links folder's file: {}", app.ui.status);
    }

    /// The web build relinks from files it is handed: chosen with Relink… (one graphic) or
    /// Relink to Folder… (several at once). A dropped image is placed as before, even one named
    /// like a missing graphic.
    #[test]
    fn delivered_files_relink_missing_graphics() {
        let mut app = app();
        let b64 = designcraft_engine::cmd::base64_encode(&image());
        app.run("file.place", json!({"name": "a.svg", "base64": b64, "x": 50, "y": 50})).unwrap();
        let aid = make_missing(&mut app);
        let n = items(&app);
        let has_data = |app: &DesignApp| !app.session.doc().unwrap().doc.assets[&aid].data.is_empty();
        let request = app.import_request("relinkFiles");
        deliver(&mut app, request, "a.svg", image());
        assert!(has_data(&app), "{}", app.ui.status);
        assert_eq!(app.session.doc().unwrap().doc.assets[&aid].link.as_deref(), Some("/Users/someone/Links/a.svg"));
        // A dropped image goes to the place cursor, as any does, even when it is named like a
        // missing graphic.
        make_missing(&mut app);
        app.run("edit.deselectAll", json!({})).unwrap();
        let request = app.import_request("drop");
        deliver(&mut app, request, "A.SVG", image());
        assert!(!has_data(&app), "the dropped file doesn't relink");
        assert!(app.session.loaded.is_some(), "it is in the place cursor");
        assert_eq!(items(&app), n, "nothing placed yet");
        // Relink… for one graphic: the chosen file, whatever its name.
        make_missing(&mut app);
        let request = app.import_request(&format!("relink:{}", aid.0));
        deliver(&mut app, request, "renamed.svg", image());
        assert_eq!(app.session.doc().unwrap().doc.assets[&aid].link.as_deref(), Some("renamed.svg"));
        // A matching file that can't be read is named in the status, its graphic left missing.
        make_missing(&mut app);
        let request = app.import_request("relinkFiles");
        deliver(&mut app, request, "a.svg", b"not an image".to_vec());
        assert!(!has_data(&app));
        assert!(app.ui.status.contains("couldn't read a.svg"), "{}", app.ui.status);
    }

    fn deliver(app: &mut DesignApp, request: ImportRequest, name: &str, bytes: Vec<u8>) {
        app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request, name: name.into(), bytes });
        app.drain_inbox();
    }

    /// A relink handed over with a package folder whose frame warning opens an alert does not
    /// activate the relink's document behind the alert: Show stays with the package's document.
    #[test]
    fn a_package_frame_warning_stops_a_relink_in_the_same_drain() {
        let mut app = app();
        let b64 = designcraft_engine::cmd::base64_encode(&image());
        app.run("file.place", json!({"name": "a.svg", "base64": b64, "x": 50, "y": 50})).unwrap();
        let aid = make_missing(&mut app);
        let target = app.session.active().map(|d| d.uid);
        // An IDML whose text story has a GREP style that can't compile: its warning names the
        // story's frame, so the package folder shows the warning alert at once.
        let idml = {
            let mut s = designcraft_engine::Session::new();
            s.execute("file.new", &json!({})).unwrap();
            s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Hello"})).unwrap();
            let doc = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let sid = doc.stories.iter().find(|(_, st)| !st.frames.is_empty()).map(|(id, _)| *id).expect("a story with a frame");
            let mut story = doc.stories.remove(&sid).expect("the story");
            let owned = std::sync::Arc::make_mut(&mut story);
            owned.id = designcraft_doc::StoryId(2);
            owned.paras[0].para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: String::new(), pattern: "(".into() }]);
            doc.stories.insert(designcraft_doc::StoryId(2), story);
            for i in 0..doc.spreads.len() {
                let spread = std::sync::Arc::make_mut(&mut doc.spreads[i]);
                for k in 0..spread.items.len() {
                    let item = std::sync::Arc::make_mut(spread.items.get_mut(k).unwrap());
                    if let designcraft_doc::Content::Text(tf) = &mut item.content {
                        tf.story = designcraft_doc::StoryId(2);
                    }
                }
            }
            designcraft_idml::export_idml_with(&s.doc().unwrap().doc, &designcraft_idml::ExportOptions { embed_images: true })
        };
        app.services.inbox.as_ref().unwrap().lock().unwrap().extend([
            ImportedFile {
                request: ImportRequest { purpose: "folder:package".into(), batch: 1, ..Default::default() },
                name: "Pack/Pack.idml".into(),
                bytes: idml,
            },
            ImportedFile {
                request: ImportRequest { purpose: "relinkFiles".into(), target, ..Default::default() },
                name: "a.svg".into(),
                bytes: image(),
            },
        ]);
        app.drain_inbox();
        assert_eq!(app.session.documents().len(), 2, "{}", app.ui.status);
        assert_eq!(app.session.active().map(|d| d.title()), Some("Pack".to_string()), "the package stays active: {}", app.ui.status);
        assert!(app.session.documents()[0].doc.assets[&aid].data.is_empty(), "the relink waits: {}", app.ui.status);
        assert!(app.ui.status.contains("Relink cancelled while a dialog is open"), "{}", app.ui.status);
        let d = app.ui.dialog.as_ref().expect("the package's frame warning alert");
        assert_eq!(d.id, "alert");
        let lines = d.fields.get("lines").and_then(serde_json::Value::as_array).expect("warning lines");
        assert!(lines.iter().any(|l| l["item"].is_u64()), "a frame-linked warning offers Show: {lines:?}");
    }

    /// A document chosen or dropped in the browser is titled by its file name less one extension,
    /// as on the desktop: the extension comes off once, in the engine.
    #[test]
    fn browser_opens_title_a_document_by_its_name_without_one_extension() {
        let mut app = app();
        let native = designcraft_engine::cmd::base64_decode(app.run("file.serialize", json!({})).unwrap()["base64"].as_str().unwrap());
        for purpose in ["open", "drop"] {
            for (name, title) in [
                ("Brochure.designcraft", "Brochure"),
                ("Brochure.designcraft.designcraft", "Brochure.designcraft"),
                ("Brochure.v2.designcraft", "Brochure.v2"),
                ("Brochure.indd", "Brochure.indd"),
                ("Brochure.INDT", "Brochure.INDT"),
                ("日本.DESIGNCRAFT", "日本"),
                (".designcraft", ".designcraft"),
                ("Brochure", "Brochure"),
            ] {
                let before = app.session.documents().len();
                let request = app.import_request(purpose);
                deliver(&mut app, request, name, native.clone());
                assert_eq!(app.session.documents().len(), before + 1, "{purpose}: {name}");
                assert_eq!(app.session.doc().unwrap().doc.title, title, "{purpose}: {name}");
            }
        }
        let idml = designcraft_idml::export_idml(&app.session.doc().unwrap().doc);
        for purpose in ["open", "drop"] {
            for name in ["Brochure.idml", "Brochure.indd", "Brochure.INDT"] {
                let before = app.session.documents().len();
                let request = app.import_request(purpose);
                deliver(&mut app, request, name, idml.clone());
                assert_eq!(app.session.documents().len(), before + 1, "{purpose}: {name}");
                assert_eq!(app.session.doc().unwrap().doc.title, "Brochure", "{purpose}: {name}");
            }
        }
    }
    fn image() -> Vec<u8> {
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#ff0000"/></svg>"##.to_vec()
    }
    fn pdf_pages(count: usize) -> Vec<u8> {
        let kids = (0..count).map(|i| format!("{} 0 R", 3 + i * 2)).collect::<Vec<_>>().join(" ");
        let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>")];
        for (i, color) in ["1 0 0", "0 1 0", "0 0 1"].iter().take(count).enumerate() {
            let content = format!("{color} rg 0 0 200 200 re f\n");
            objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >> /Contents {} 0 R >>", 4 + i * 2));
            objects.push(format!("<< /Length {} >>\nstream\n{content}endstream", content.len()));
        }
        let mut result = "%PDF-1.4\n".to_string();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(result.len());
            result.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
        }
        let xref = result.len();
        result.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1));
        for offset in offsets {
            result.push_str(&format!("{offset:010} 00000 n \n"));
        }
        result.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1));
        result.into_bytes()
    }
    pub(crate) fn pdf() -> Vec<u8> {
        pdf_pages(3)
    }

    #[test]
    fn picker_receives_context_before_returning_and_cancel_does_not_edit() {
        let captured = std::sync::Arc::new(std::sync::Mutex::new(None));
        let copy = captured.clone();
        let mut app = app();
        app.services.open_async = Some(Box::new(move |request| *copy.lock().unwrap() = Some(request)));
        let uid = app.session.doc().unwrap().uid;
        app.pick_and_open("place").unwrap();
        app.run("file.new", json!({"title": "B"})).unwrap();
        let request = captured.lock().unwrap().take().unwrap();
        assert_eq!(request.purpose, "place");
        assert_eq!(request.target, Some(uid));
        assert!(app.session.documents().iter().all(|d| d.doc.assets.is_empty()));
        deliver(&mut app, request, "broken.pdf", b"not a PDF".to_vec());
        assert!(app.session.documents().iter().all(|d| d.doc.assets.is_empty()));
        assert!(app.pending_pdf.is_none());
    }

    #[test]
    fn delayed_place_activates_original_document_and_undo_belongs_to_it() {
        let mut app = app();
        let request = app.import_request("place");
        app.run("file.new", json!({"title": "B"})).unwrap();
        deliver(&mut app, request, "red.svg", image());
        assert_eq!(app.session.active_index(), Some(0));
        assert_eq!(app.session.documents()[0].doc.assets.len(), 1);
        assert!(app.session.documents()[1].doc.assets.is_empty());
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.session.doc().unwrap().doc.assets.is_empty());
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(app.session.doc().unwrap().doc.assets.len(), 1);
    }

    /// A place asked for with a frame selected fills that frame, even if the selection changed
    /// while the file was being chosen (Properties › Import File on the web).
    #[test]
    fn delayed_place_fills_the_frame_selected_when_it_was_asked_for() {
        let mut app = app();
        let f = app.run("frame.create", json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": [f]})).unwrap();
        let request = app.import_request("place");
        app.run("selection.set", json!({"ids": []})).unwrap();
        deliver(&mut app, request, "red.svg", image());
        let doc = &app.session.doc().unwrap().doc;
        assert!(doc.item(designcraft_doc::ItemId(f)).unwrap().graphic().is_some(), "the frame selected at the time holds the image");
    }

    /// A text file placed with the caret in a story goes in at the caret, even when it arrives later.
    #[test]
    fn delayed_place_of_text_goes_in_at_the_caret() {
        let mut app = app();
        let f = app.run("frame.create", json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Hello world"})).unwrap();
        app.run("text.select", json!({"story": f["story"], "anchor": 5, "focus": 5})).unwrap();
        let request = app.import_request("place");
        deliver(&mut app, request, "a.txt", b"PLACED".to_vec());
        let text = app.session.execute("story.get", &json!({"story": f["story"]})).unwrap()["text"].as_str().unwrap().to_string();
        assert!(text.starts_with("HelloPLACED"), "the text went in at the caret: {text:?}");
    }

    /// A frame locked while the file was on its way keeps its graphic; the file waits in the place cursor.
    #[test]
    fn delayed_place_leaves_a_frame_locked_meanwhile_alone() {
        let mut app = app();
        let f = app.run("frame.create", json!({"rect": [72, 72, 272, 172]})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": [f]})).unwrap();
        let request = app.import_request("place");
        app.run("object.lock", json!({"ids": [f]})).unwrap();
        deliver(&mut app, request, "red.svg", image());
        let doc = &app.session.doc().unwrap().doc;
        assert!(doc.item(designcraft_doc::ItemId(f)).unwrap().graphic().is_none(), "the locked frame stays empty");
        assert!(app.session.loaded.is_some(), "the file is in the place cursor");
    }

    #[test]
    fn closed_target_is_not_replaced_by_a_reused_tab_index() {
        let mut app = app();
        let request = app.import_request("place");
        app.run("file.close", json!({})).unwrap();
        app.run("file.new", json!({"title": "replacement"})).unwrap();
        deliver(&mut app, request, "red.svg", image());
        assert!(app.session.doc().unwrap().doc.assets.is_empty());
    }

    #[test]
    fn closing_earlier_tab_does_not_shift_import_target() {
        let mut app = app();
        app.run("file.new", json!({"title": "target"})).unwrap();
        let request = app.import_request("place");
        app.run("file.new", json!({"title": "other"})).unwrap();
        app.run("file.close", json!({"index": 0})).unwrap();
        deliver(&mut app, request, "red.svg", image());
        assert_eq!(app.session.doc().unwrap().doc.title, "target");
        assert_eq!(app.session.documents()[0].doc.assets.len(), 1);
        assert!(app.session.documents()[1].doc.assets.is_empty());
    }

    #[test]
    fn layout_place_and_open_preserve_explicit_intent() {
        let mut source = Session::new();
        source.execute("file.new", &json!({"title": "source"})).unwrap();
        source.execute("frame.create", &json!({"rect": [10, 10, 50, 50], "content": "text", "text": "placed"})).unwrap();
        let native = designcraft_engine::cmd::to_bytes(&source.doc().unwrap().doc).unwrap();
        let idml = designcraft_idml::export_idml(&source.doc().unwrap().doc);
        for (name, bytes) in [("source.designcraft", native), ("source.idml", idml)] {
            let mut app = app();
            let request = app.import_request("place");
            deliver(&mut app, request, name, bytes.clone());
            assert_eq!(app.session.documents().len(), 1);
            assert_eq!(app.session.doc().unwrap().doc.title, "A");
            assert!(app.session.doc().unwrap().doc.stories.values().any(|s| s.text == "placed"));
            app.run("edit.undo", json!({})).unwrap();
            assert!(app.session.doc().unwrap().doc.stories.is_empty());
            app.run("edit.redo", json!({})).unwrap();
            assert!(!app.session.doc().unwrap().doc.stories.is_empty());
            let request = app.import_request("open");
            deliver(&mut app, request, name, bytes);
            assert_eq!(app.session.documents().len(), 2);
        }
    }

    #[test]
    fn pdf_options_keep_bytes_target_and_selected_page() {
        let mut app = app();
        let bytes = pdf();
        let request = app.import_request("place");
        deliver(&mut app, request, "three.pdf", bytes.clone());
        assert!(app.session.doc().unwrap().doc.assets.is_empty());
        assert_eq!(app.ui.dialog.as_ref().unwrap().id, "pdfImport");
        app.run("file.new", json!({"title": "B"})).unwrap();
        app.ui.dialog.as_mut().unwrap().fields.insert("page".into(), json!("2"));
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(app.session.active_index(), Some(0));
        let asset = app.session.doc().unwrap().doc.assets.values().next().unwrap();
        assert_eq!(asset.page, 1);
        assert_eq!(**asset.data.embedded_bytes().unwrap(), bytes);
        assert!(app.pending_pdf.is_none());
        assert!(app.session.documents()[1].doc.assets.is_empty());
        app.run("place.drop", json!({"x": 36, "y": 36})).unwrap();
        let exported = app.run("file.exportPdf", json!({})).unwrap();
        let exported = designcraft_engine::cmd::base64_decode(exported["base64"].as_str().unwrap());
        let pixels = designcraft_render::render_pdf_page(&exported, 0, 400).unwrap();
        assert!(pixels.data().iter().filter(|p| p.g > 240 && p.r < 10 && p.b < 10).count() > 1000);
        assert_eq!(pixels.data().iter().filter(|p| p.r > 240 && p.g < 10 && p.b < 10).count(), 0);
    }

    #[test]
    fn pdf_options_refuse_a_page_range_instead_of_placing_page_one() {
        for spec in ["4-5", "2,5", "2-3", "2.5", "-3", "0", "nan", "inf"] {
            let mut app = app();
            let request = app.import_request("place");
            deliver(&mut app, request, "three.pdf", pdf());
            app.ui.dialog.as_mut().unwrap().fields.insert("page".into(), json!(spec));
            assert!(dialogs::confirm(&mut app).is_err(), "{spec}");
            assert!(app.session.doc().unwrap().doc.assets.is_empty(), "{spec}");
            assert_eq!(app.ui.dialog.as_ref().unwrap().id, "pdfImport", "{spec}");
        }
    }

    #[test]
    fn place_loads_the_cursor_unless_a_frame_can_take_the_graphic() {
        let mut app = app();
        let items = |app: &DesignApp| app.session.doc().unwrap().doc.spreads[0].items.len();
        // Nothing selected: the graphic waits in the place cursor; Escape unloads it.
        let request = app.import_request("place");
        deliver(&mut app, request, "red.svg", image());
        assert_eq!(app.session.tool_id(), "placeGun");
        assert!(app.session.loaded.is_some());
        assert_eq!(items(&app), 0);
        let mods = designcraft_tools::Mods::default();
        app.session.tool_key(designcraft_tools::ToolKey::Escape, mods, designcraft_engine::ViewInfo::at_zoom(1.0)).unwrap();
        assert_eq!(app.session.tool_id(), "selection");
        assert!(app.session.loaded.is_none());
        // A click with the loaded cursor places the graphic at its natural size.
        let request = app.import_request("place");
        deliver(&mut app, request, "red.svg", image());
        app.run("place.drop", json!({"x": 100, "y": 100})).unwrap();
        let it = app.session.doc().unwrap().doc.spreads[0].items.last().unwrap();
        assert_eq!(it.bounds(), designcraft_geom::Rect::new(100.0, 100.0, 107.5, 107.5), "10 CSS px = 7.5 pt");
        // An empty graphic frame selected: the graphic fills it.
        let f = app.run("frame.create", json!({"rect": [200, 200, 300, 300], "content": "graphic"})).unwrap()["id"].as_u64().unwrap();
        app.run("selection.set", json!({"ids": [f]})).unwrap();
        let request = app.import_request("place");
        deliver(&mut app, request, "red.svg", image());
        assert_eq!(app.session.tool_id(), "selection");
        assert!(app.session.loaded.is_none());
        assert_eq!(items(&app), 2);
        let frame = app.session.doc().unwrap().doc.item(designcraft_doc::ItemId(f)).unwrap();
        assert!(matches!(frame.content, designcraft_doc::Content::Graphic(_)));
    }

    #[test]
    fn pdf_options_reject_oversized_page_without_editing() {
        let mut app = app();
        for page in [0_u64, 4, 4_294_967_296, 4_294_967_297, u64::MAX] {
            let request = app.import_request("place");
            deliver(&mut app, request, "three.pdf", pdf());
            app.ui.dialog.as_mut().unwrap().fields.insert("page".into(), json!(page.to_string()));
            // The native dialog clamps zero to one; positive invalid pages must fail.
            if page == 0 {
                assert!(app.confirm_pdf_import(page, "crop".into(), false).is_err());
            } else {
                assert!(dialogs::confirm(&mut app).is_err());
            }
            app.ui.dialog = None;
            assert!(app.session.doc().unwrap().doc.assets.is_empty());
            assert!(app.pending_pdf.is_none());
        }
        let request = app.import_request("place");
        deliver(&mut app, request, "three.pdf", pdf());
        app.ui.dialog.as_mut().unwrap().fields.insert("page".into(), json!("2"));
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(app.session.doc().unwrap().doc.assets.values().next().unwrap().page, 1);
    }

    #[test]
    fn drop_routing_and_nonlayout_open_remain_compatible() {
        let mut app = app();
        let native = designcraft_engine::cmd::to_bytes(&app.session.doc().unwrap().doc).unwrap();
        let request = app.import_request("drop");
        deliver(&mut app, request, "document.designcraft", native);
        assert_eq!(app.session.documents().len(), 2);
        let request = app.import_request("drop");
        app.run("file.activate", json!({"index": 0})).unwrap();
        deliver(&mut app, request, "red.svg", image());
        assert_eq!(app.session.active_index(), Some(1));
        assert_eq!(app.session.doc().unwrap().doc.assets.len(), 1);
        let request = app.import_request("open");
        deliver(&mut app, request, "single.pdf", pdf_pages(1));
        assert_eq!(app.session.documents().len(), 2);
        assert!(app.pending_pdf.is_none());
        assert!(app.ui.dialog.is_none());
    }

    #[test]
    fn ase_swatches_keep_purpose_and_target() {
        let mut source = Session::new();
        source.execute("file.new", &json!({})).unwrap();
        source.execute("swatch.create", &json!({"name": "Import Teal", "color": "#108080"})).unwrap();
        let data = source.execute("swatch.save", &json!({"names": ["Import Teal"]})).unwrap();
        let bytes = designcraft_engine::cmd::base64_decode(data["base64"].as_str().unwrap());
        for (purpose, name) in [("swatches", "picker-file"), ("drop", "palette.ase")] {
            let mut app = app();
            let request = app.import_request(purpose);
            app.run("file.new", json!({"title": "B"})).unwrap();
            deliver(&mut app, request, name, bytes.clone());
            assert_eq!(app.session.active_index(), Some(0));
            assert!(app.session.documents()[0].doc.swatches.iter().any(|s| s.name == "Import Teal"));
            assert!(!app.session.documents()[1].doc.swatches.iter().any(|s| s.name == "Import Teal"));
        }
    }

    #[test]
    fn native_pdf_dialog_keeps_path_and_uid_at_confirmation() {
        let mut app = app();
        let path = std::env::temp_dir().join(format!("designcraft-native-import-{}-{}.pdf", std::process::id(), app.session.doc().unwrap().uid));
        std::fs::write(&path, pdf()).unwrap();
        let pick_path = path.to_string_lossy().to_string();
        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(pick_path)));
        app.services.read = Some(Box::new(|path| std::fs::read(path).map_err(|e| e.to_string())));
        app.pick_and_open("place").unwrap();
        app.settle_dialogs();
        assert_eq!(app.ui.dialog.as_ref().unwrap().id, "pdfImport");
        app.run("file.new", json!({"title": "B"})).unwrap();
        app.ui.dialog.as_mut().unwrap().fields.insert("page".into(), json!("2"));
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(app.session.active_index(), Some(0));
        assert_eq!(app.session.doc().unwrap().doc.assets.values().next().unwrap().page, 1);
        assert!(app.session.documents()[1].doc.assets.is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn pending_pdf_cancel_close_supersession_and_second_delivery_release_bytes() {
        let mut app = app();
        let request = app.import_request("place");
        deliver(&mut app, request.clone(), "first.pdf", pdf());
        deliver(&mut app, request.clone(), "second.svg", image());
        assert_eq!(app.pending_pdf.as_ref().unwrap().name, "first.pdf");
        assert!(app.session.doc().unwrap().doc.assets.is_empty());
        app.ui.dialog = None;
        app.drain_inbox();
        assert!(app.pending_pdf.is_none());
        deliver(&mut app, request.clone(), "first.pdf", pdf());
        app.ui.dialog = Some(dialogs::Dialog::new("newDocument", json!({})));
        app.drain_inbox();
        assert!(app.pending_pdf.is_none());
        app.ui.dialog = None;
        deliver(&mut app, request, "first.pdf", pdf());
        app.run("file.close", json!({})).unwrap();
        app.run("file.new", json!({})).unwrap();
        assert!(dialogs::confirm(&mut app).is_err());
        assert!(app.pending_pdf.is_none());
        assert!(app.session.doc().unwrap().doc.assets.is_empty());
    }

    fn png(v: u8) -> Vec<u8> {
        designcraft_render::Rendered { width: 10, height: 10, pixels: vec![v; 400] }.to_png()
    }

    /// The names of the images in the place cursor, the one a click places first.
    fn loaded_names(app: &DesignApp) -> Vec<String> {
        let doc = &app.session.doc().unwrap().doc;
        app.session.loaded.iter().chain(app.session.loaded_queue.iter()).map(|g| doc.assets[&g.asset].name.clone()).collect()
    }

    #[test]
    fn multi_image_inbox_loads_one_queue_on_its_original_document() {
        let mut app = app();
        let request = app.import_request("place");
        app.run("file.new", json!({"title": "B"})).unwrap();
        for i in 0..3 {
            app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile {
                request: request.clone(),
                name: format!("{i}.png"),
                bytes: png(200),
            });
        }
        app.drain_inbox();
        assert_eq!(app.session.doc().unwrap().uid, request.target.unwrap());
        assert_eq!(app.session.tool_id(), "placeGun");
        assert_eq!(app.session.loaded_queue.len(), 2);
        assert!(app.session.documents()[1].doc.assets.is_empty());
        app.run("app.contactSheetDialog", json!({})).unwrap();
        let result = dialogs::confirm(&mut app).unwrap();
        assert_eq!(result["images"], 3);
        assert_eq!(result["pages"], 1);
    }

    /// Files dropped together are placed in the order they came: images around a PDF go into the
    /// place cursor before and after it, and each adds to the cursor rather than replacing it.
    #[test]
    fn inbox_places_images_and_a_pdf_in_their_order_into_one_cursor() {
        let mut app = app();
        let request = app.import_request("place");
        for (name, bytes) in [("a.png", png(200)), ("one.pdf", pdf_pages(1)), ("b.png", png(90))] {
            app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request: request.clone(), name: name.into(), bytes });
        }
        app.drain_inbox();
        assert_eq!(loaded_names(&app), ["a.png", "one.pdf", "b.png"], "in the order dropped, all in the cursor");
    }

    /// A browser drop of one image (it has no position or frame under it) loads the place
    /// cursor; images dropped together load it at once, after what it holds.
    #[test]
    fn browser_dropped_images_load_the_place_cursor() {
        let mut app = app();
        let request = app.import_request("drop");
        deliver(&mut app, request, "one.png", png(200));
        assert_eq!(app.session.tool_id(), "placeGun");
        assert!(app.session.doc().unwrap().doc.spreads[0].items.is_empty(), "nothing placed yet");
        let request = app.import_request("drop");
        for (name, v) in [("two.png", 90), ("three.png", 60)] {
            app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request: request.clone(), name: name.into(), bytes: png(v) });
        }
        app.drain_inbox();
        assert_eq!(loaded_names(&app), ["one.png", "two.png", "three.png"]);
    }

    /// A graphic frame, holding a picture and selected, with an empty place cursor; the frame's id.
    fn select_a_graphic_frame(app: &mut DesignApp) -> u64 {
        let frame = app.run("frame.create", json!({"rect": [10, 10, 100, 100]})).unwrap()["id"].as_u64().unwrap();
        let b64 = designcraft_engine::cmd::base64_encode(&image());
        app.run("file.place", json!({"base64": b64, "name": "old.svg", "frame": frame})).unwrap();
        app.run("selection.set", json!({"ids": [frame]})).unwrap();
        assert!(app.session.loaded.is_none());
        frame
    }

    fn frame_asset(app: &DesignApp, frame: u64) -> String {
        let doc = &app.session.active().unwrap().doc;
        let designcraft_doc::Content::Graphic(g) = &doc.item(designcraft_doc::ItemId(frame)).unwrap().content else { panic!("a graphic") };
        doc.assets[&g.asset].name.clone()
    }

    /// #3685: Place with Import Options asks a multi-page PDF's page, as File › Place does, rather
    /// than placing its first page.
    #[test]
    fn place_with_options_asks_a_multi_page_pdf_its_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("three.pdf").to_string_lossy().to_string();
        std::fs::write(&path, pdf()).unwrap();
        let mut app = app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        app.run("app.placeWithOptions", json!({"path": path})).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("pdfImport"));
        assert!(app.session.doc().unwrap().doc.assets.is_empty(), "nothing is placed before the page is chosen");
    }

    /// A PDF first in a native batch joins the cursor like the rest; the selected frame keeps its
    /// picture. A PDF alone still fills it.
    #[test]
    fn native_batch_starting_with_a_pdf_leaves_the_selected_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = |n: &str| dir.path().join(n).to_string_lossy().to_string();
        std::fs::write(path("one.pdf"), pdf_pages(1)).unwrap();
        std::fs::write(path("a.svg"), image()).unwrap();
        let mut app = app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        let frame = select_a_graphic_frame(&mut app);
        app.place_paths(vec![path("one.pdf"), path("a.svg")]).unwrap();
        assert_eq!(loaded_names(&app), ["one.pdf", "a.svg"]);
        assert_eq!(frame_asset(&app, frame), "old.svg");

        let mut app = self::app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        let frame = select_a_graphic_frame(&mut app);
        app.place_paths(vec![path("one.pdf")]).unwrap();
        assert!(app.session.loaded.is_none());
        assert_eq!(frame_asset(&app, frame), "one.pdf");
    }

    /// The same for files a host delivers (a browser's Place), with a PDF or an image first.
    #[test]
    fn inbox_batch_leaves_the_selected_frame() {
        for names in [["one.pdf", "a.png"], ["a.png", "one.pdf"]] {
            let mut app = app();
            let frame = select_a_graphic_frame(&mut app);
            let request = app.import_request("place");
            for name in names {
                let bytes = if name.ends_with(".pdf") { pdf_pages(1) } else { png(200) };
                app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request: request.clone(), name: name.into(), bytes });
            }
            app.drain_inbox();
            assert_eq!(loaded_names(&app), names);
            assert_eq!(frame_asset(&app, frame), "old.svg");
        }
        // One file alone still fills it.
        let mut app = app();
        let frame = select_a_graphic_frame(&mut app);
        let request = app.import_request("place");
        app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request, name: "one.pdf".into(), bytes: pdf_pages(1) });
        app.drain_inbox();
        assert_eq!(frame_asset(&app, frame), "one.pdf");
    }

    /// The files a host delivered after a multi-page PDF wait for its Import Options, through a
    /// second such PDF too, keep their order and don't replace what the cursor holds.
    #[test]
    fn inbox_batch_continues_after_a_multi_page_pdf_is_confirmed() {
        let mut app = app();
        let request = app.import_request("place");
        let files =
            [("a.png", png(200)), ("three.pdf", pdf_pages(3)), ("b.png", png(90)), ("c.png", png(40)), ("two.pdf", pdf_pages(2)), ("d.png", png(20))];
        for (name, bytes) in files {
            app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request: request.clone(), name: name.into(), bytes });
        }
        app.drain_inbox();
        assert_eq!(loaded_names(&app), ["a.png"], "waiting for the first PDF's options");
        assert_eq!(app.pending_pdf_rest.len(), 4);
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("pdfImport"), "the second PDF asks in its turn");
        assert_eq!(loaded_names(&app), ["a.png", "three.pdf", "b.png", "c.png"]);
        dialogs::confirm(&mut app).unwrap();
        assert!(app.ui.dialog.is_none());
        assert_eq!(loaded_names(&app), ["a.png", "three.pdf", "b.png", "c.png", "two.pdf", "d.png"]);
        assert!(app.pending_pdf.is_none() && app.pending_pdf_rest.is_empty());
    }

    /// Cancel ends a delivered batch, as a native one's does: what it loaded stays, the waiting
    /// files are released.
    #[test]
    fn inbox_batch_ends_when_a_multi_page_pdf_is_cancelled() {
        let mut app = app();
        let request = app.import_request("place");
        for (name, bytes) in [("a.png", png(200)), ("three.pdf", pdf_pages(3)), ("b.png", png(90))] {
            app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request: request.clone(), name: name.into(), bytes });
        }
        app.drain_inbox();
        assert_eq!(app.pending_pdf_rest.len(), 1);
        dialogs::cancel(&mut app);
        assert!(app.pending_pdf.is_none() && app.pending_pdf_rest.is_empty());
        assert_eq!(loaded_names(&app), ["a.png"]);
    }

    /// A multi-page PDF after images in a native batch asks which page, then queues after them.
    #[test]
    fn native_batch_keeps_its_images_when_a_multi_page_pdf_is_confirmed() {
        let dir = tempfile::tempdir().unwrap();
        let path = |n: &str| dir.path().join(n).to_string_lossy().to_string();
        std::fs::write(path("a.svg"), image()).unwrap();
        std::fs::write(path("b.svg"), image()).unwrap();
        std::fs::write(path("three.pdf"), pdf_pages(3)).unwrap();
        let mut app = app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        app.place_paths(vec![path("a.svg"), path("b.svg"), path("three.pdf")]).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("pdfImport"));
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(loaded_names(&app), ["a.svg", "b.svg", "three.pdf"]);
    }

    /// The same for files delivered by the host (a browser's Place): the images stay.
    #[test]
    fn inbox_keeps_its_images_when_a_multi_page_pdf_is_confirmed() {
        let mut app = app();
        let request = app.import_request("place");
        for (name, bytes) in [("a.png", png(200)), ("b.png", png(90)), ("three.pdf", pdf_pages(3))] {
            app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request: request.clone(), name: name.into(), bytes });
        }
        app.drain_inbox();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("pdfImport"));
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(loaded_names(&app), ["a.png", "b.png", "three.pdf"]);
    }

    /// The files after a multi-page PDF in a native batch wait for its Import Options, through a
    /// second such PDF too, and keep the order chosen.
    #[test]
    fn native_batch_continues_after_a_multi_page_pdf_is_confirmed() {
        let dir = tempfile::tempdir().unwrap();
        let path = |n: &str| dir.path().join(n).to_string_lossy().to_string();
        for name in ["a.svg", "b.svg", "c.svg", "d.svg"] {
            std::fs::write(path(name), image()).unwrap();
        }
        std::fs::write(path("three.pdf"), pdf_pages(3)).unwrap();
        std::fs::write(path("two.pdf"), pdf_pages(2)).unwrap();
        let mut app = app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        let batch = ["a.svg", "three.pdf", "b.svg", "c.svg", "two.pdf", "d.svg"].map(path).to_vec();
        app.place_paths(batch).unwrap();
        assert_eq!(loaded_names(&app), ["a.svg"], "waiting for the first PDF's options");
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("pdfImport"), "the second PDF asks in its turn");
        assert_eq!(loaded_names(&app), ["a.svg", "three.pdf", "b.svg", "c.svg"]);
        dialogs::confirm(&mut app).unwrap();
        assert!(app.ui.dialog.is_none());
        assert_eq!(loaded_names(&app), ["a.svg", "three.pdf", "b.svg", "c.svg", "two.pdf", "d.svg"]);
    }

    /// A refused page number keeps the rest of the batch waiting; Cancel ends the batch, and what
    /// loaded before the PDF stays.
    #[test]
    fn native_batch_waits_through_a_refused_page_and_ends_at_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let path = |n: &str| dir.path().join(n).to_string_lossy().to_string();
        std::fs::write(path("a.svg"), image()).unwrap();
        std::fs::write(path("b.svg"), image()).unwrap();
        std::fs::write(path("three.pdf"), pdf_pages(3)).unwrap();
        let mut app = app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        let batch = ["a.svg", "three.pdf", "b.svg"].map(path).to_vec();
        app.place_paths(batch.clone()).unwrap();
        app.ui.dialog.as_mut().unwrap().fields.insert("page".into(), json!("4-5"));
        assert!(dialogs::confirm(&mut app).is_err());
        app.ui.dialog.as_mut().unwrap().fields.insert("page".into(), json!("2"));
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(loaded_names(&app), ["a.svg", "three.pdf", "b.svg"]);

        let mut app = self::app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        app.place_paths(batch).unwrap();
        dialogs::cancel(&mut app);
        assert!(app.ui.dialog.is_none());
        assert_eq!(loaded_names(&app), ["a.svg"]);
    }

    /// A single multi-page PDF still replaces what the cursor holds, as any single Place does.
    #[test]
    fn a_single_multi_page_pdf_replaces_the_cursor_when_confirmed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("three.pdf").to_string_lossy().to_string();
        std::fs::write(&path, pdf_pages(3)).unwrap();
        let mut app = app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        let b64 = designcraft_engine::cmd::base64_encode(&image());
        app.run("place.load", json!({"base64": b64, "name": "a.svg"})).unwrap();
        app.open_picked("place", path).unwrap();
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(loaded_names(&app), ["three.pdf"]);
    }

    #[test]
    fn batch_cancel_status_uses_the_interface_language() {
        let mut app = app();
        app.ui.language = "de".into();
        app.ui.dialog = Some(dialogs::Dialog::new("alert", json!({"title": "t", "message": "m"})));
        let request = app.import_request("place");
        for name in ["one.png", "two.png"] {
            app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request: request.clone(), name: name.into(), bytes: png(200) });
        }
        app.drain_inbox();
        assert_eq!(app.ui.status, "Bildimport bei geöffnetem Dialog abgebrochen");
        assert!(app.ui.dialog.is_some());
        assert!(app.session.loaded.is_none());
    }

    #[test]
    fn native_batch_stops_when_a_dialog_is_open_and_appends_to_the_cursor() {
        let mut app = app();
        app.ui.dialog = Some(dialogs::Dialog::new("alert", json!({"title": "t", "message": "m"})));
        let _ = app.place_paths(vec!["one.pdf".into(), "two.png".into()]);
        assert_eq!(app.ui.status, "Place cancelled while a dialog is open");
        assert!(app.session.loaded.is_none());
        app.ui.dialog = None;
        let b64 = designcraft_engine::cmd::base64_encode(&image());
        app.run("place.load", json!({"base64": b64, "name": "a.svg"})).unwrap();
        let first = app.session.loaded.as_ref().unwrap().asset;
        let files = json!([{"base64": b64, "name": "b.svg"}, {"base64": b64, "name": "c.svg"}]);
        app.run("place.load", json!({"files": files, "append": true})).unwrap();
        assert_eq!(app.session.loaded.as_ref().unwrap().asset, first);
        assert_eq!(app.session.loaded_queue.len(), 2);
        app.run("place.load", json!({"files": files})).unwrap();
        assert_eq!(app.session.loaded_queue.len(), 1);
    }

    /// Images around a single-page PDF load into the cursor in the order they were chosen.
    #[test]
    fn native_batch_keeps_the_chosen_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = |n: &str| dir.path().join(n).to_string_lossy().to_string();
        std::fs::write(path("a.svg"), image()).unwrap();
        std::fs::write(path("one.pdf"), pdf_pages(1)).unwrap();
        std::fs::write(path("b.svg"), image()).unwrap();
        let mut app = app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        app.place_paths(vec![path("a.svg"), path("one.pdf"), path("b.svg")]).unwrap();
        assert_eq!(loaded_names(&app), ["a.svg", "one.pdf", "b.svg"]);
        // A second batch queues after what the cursor still holds.
        std::fs::write(path("c.svg"), image()).unwrap();
        app.place_paths(vec![path("c.svg"), path("a.svg")]).unwrap();
        assert_eq!(loaded_names(&app), ["a.svg", "one.pdf", "b.svg", "c.svg", "a.svg"]);
    }

    /// A PDF later in a batch joins the place cursor with the images around it, even with a
    /// graphic frame selected: it doesn't fill that frame and leave the others queued.
    #[test]
    fn a_pdf_in_a_batch_queues_rather_than_filling_the_selected_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = |n: &str| dir.path().join(n).to_string_lossy().to_string();
        std::fs::write(path("a.svg"), image()).unwrap();
        std::fs::write(path("one.pdf"), pdf_pages(1)).unwrap();
        std::fs::write(path("b.svg"), image()).unwrap();
        let mut app = app();
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        let f = designcraft_doc::ItemId(
            app.run("frame.create", json!({"rect": [200, 200, 300, 300], "content": "graphic"})).unwrap()["id"].as_u64().unwrap(),
        );
        assert!(app.session.active().unwrap().selection.items.contains(&f));
        app.place_paths(vec![path("a.svg"), path("one.pdf"), path("b.svg")]).unwrap();
        assert_eq!(loaded_names(&app), ["a.svg", "one.pdf", "b.svg"]);
        let frame = app.session.active().unwrap().doc.item(f).unwrap();
        assert!(!matches!(frame.content, designcraft_doc::Content::Graphic(_)), "the selected frame stays empty");
    }

    /// File › Place with several files chosen in the dialog loads them all into the place
    /// cursor, in the order chosen; with one, it is placed as before.
    #[test]
    fn place_dialog_with_several_files_loads_them_all() {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<std::path::PathBuf> = ["b.svg", "a.svg", "c.svg"].iter().map(|n| dir.path().join(n)).collect();
        for p in &paths {
            std::fs::write(p, image()).unwrap();
        }
        let mut app = app();
        let answer = paths.clone();
        app.answer_dialogs(move |_| craft_dialogs::Answer::Paths(answer.clone()));
        app.run("app.placeDialog", json!({})).unwrap();
        app.settle_dialogs();
        assert_eq!(loaded_names(&app), ["b.svg", "a.svg", "c.svg"]);
        assert_eq!(app.session.tool_id(), "placeGun");
        // The same through the command's `paths`, as the control channel gives them.
        let mut scripted = self::app();
        let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
        scripted.run("app.placeDialog", json!({"paths": paths})).unwrap();
        assert_eq!(loaded_names(&scripted), ["b.svg", "a.svg", "c.svg"]);
    }

    #[test]
    fn contact_sheet_measures_use_the_document_unit() {
        let mut app = app();
        app.run("document.preferences", json!({"horizontalUnits": "millimeters"})).unwrap();
        app.run("app.contactSheetDialog", json!({})).unwrap();
        let d = app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.unit, designcraft_geom::Unit::Millimeters);
        assert_eq!(d.s("gutter"), "6pt");
    }

    /// A bare number in a field means the document's ruler unit, whether it was typed or came as
    /// a number over `ui.dialog.open` or `ui.dialog.set`.
    #[test]
    fn contact_sheet_numbers_are_in_the_document_unit_however_they_came() {
        let frames = |margin: Value, gutter: Value, set: bool| {
            let mut app = app();
            app.run("document.preferences", json!({"horizontalUnits": "inches"})).unwrap();
            let request = app.import_request("place");
            for name in ["one.png", "two.png"] {
                app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile {
                    request: request.clone(),
                    name: name.into(),
                    bytes: png(200),
                });
            }
            app.drain_inbox();
            let fields = json!({"columns": 2, "rows": 1, "gutter": gutter, "margin": margin});
            app.ui.dialog = Some(dialogs::contact_sheet_dialog(&app, if set { json!({"columns": 2, "rows": 1}) } else { fields.clone() }));
            if set {
                let d = app.ui.dialog.as_mut().unwrap();
                d.set_field("gutter", fields["gutter"].clone());
                d.set_field("margin", fields["margin"].clone());
            }
            dialogs::confirm(&mut app).unwrap();
            let doc = &app.session.doc().unwrap().doc;
            doc.spreads.last().unwrap().items.iter().map(|item| item.bounds()).collect::<Vec<_>>()
        };
        let typed = frames(json!("1"), json!("0.5"), false);
        assert_eq!(typed.len(), 2);
        assert_eq!(frames(json!(1), json!(0.5), false), typed, "numbers over ui.dialog.open");
        assert_eq!(frames(json!(1), json!(0.5), true), typed, "numbers over ui.dialog.set");
        assert_eq!(frames(json!("72pt"), json!("36pt"), false), typed, "an explicit unit still says what it means");
    }

    #[test]
    fn contact_sheet_validation_preserves_fields_and_pending_images() {
        let mut app = app();
        let request = app.import_request("place");
        deliver(&mut app, request, "image.png", png(200));
        app.run("app.contactSheetDialog", json!({})).unwrap();
        let before = app.session.doc().unwrap().doc.clone();
        for (field, value) in [("rows", "bad"), ("rows", "0"), ("rows", "4"), ("margin", "999999pt")] {
            app.ui.dialog.as_mut().unwrap().fields.insert(field.into(), json!(value));
            if field == "rows" && value == "4" {
                continue;
            }
            assert!(dialogs::confirm(&mut app).is_err());
            let dialog = app.ui.dialog.as_ref().unwrap();
            assert_eq!(dialog.s(field), value);
            assert!(!dialog.s("status").is_empty());
            assert!(std::sync::Arc::ptr_eq(&before, &app.session.doc().unwrap().doc));
            assert!(app.session.loaded.is_some());
        }
        app.ui.dialog.as_mut().unwrap().fields.insert("margin".into(), json!("36pt"));
        assert!(dialogs::confirm(&mut app).is_ok());
        assert!(app.ui.dialog.is_none());
    }

    #[test]
    fn multi_image_inbox_cancels_when_original_document_closed() {
        let mut app = app();
        let request = app.import_request("place");
        app.run("file.new", json!({"title": "B"})).unwrap();
        app.run("file.close", json!({"index": 0})).unwrap();
        for i in 0..2 {
            app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile {
                request: request.clone(),
                name: format!("{i}.png"),
                bytes: png(200),
            });
        }
        app.drain_inbox();
        assert!(app.session.loaded.is_none());
        assert!(app.session.doc().unwrap().doc.assets.is_empty());
    }
}

#[cfg(test)]
mod load_styles_tests {
    use super::*;

    /// A client's document on disk: Head based on Body, and a Lead character style.
    fn client_bytes() -> Vec<u8> {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Body", "chars": {"size": 10}})).unwrap();
        s.execute("style.paragraph.create", &json!({"name": "Head", "basedOn": "Body", "chars": {"size": 20}})).unwrap();
        s.execute("style.character.create", &json!({"name": "Lead", "chars": {"size": 9}})).unwrap();
        designcraft_engine::cmd::base64_decode(s.execute("file.serialize", &json!({})).unwrap()["base64"].as_str().unwrap())
    }

    /// An app with a document that has its own 8 pt Body, and a picker that answers with the client's file.
    fn app_and_file(test: &str) -> (DesignApp, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("designcraft-load-styles-{}-{test}.designcraft", std::process::id()));
        std::fs::write(&path, client_bytes()).unwrap();
        let picked = path.to_string_lossy().to_string();
        let mut app = DesignApp::new(Session::new(), Services::default());
        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(Some(picked)));
        app.run("file.new", json!({})).unwrap();
        app.run("style.paragraph.create", json!({"name": "Body", "chars": {"size": 8}})).unwrap();
        (app, path)
    }

    fn names(app: &DesignApp) -> (Vec<String>, Vec<String>) {
        let st = &app.session.doc().unwrap().doc.styles;
        (st.paragraph.iter().skip(2).map(|s| s.name.clone()).collect(), st.character.iter().skip(1).map(|s| s.name.clone()).collect())
    }

    #[test]
    fn load_all_text_styles_asks_which_styles_of_the_picked_file_to_load() {
        let (mut app, path) = app_and_file("all");
        app.run("app.loadTextStyles", json!({})).unwrap();
        app.settle_dialogs();
        let d = app.ui.dialog.as_mut().expect("the Load Styles dialog");
        let row = |name: &str, conflict: bool| json!({"name": name, "conflict": conflict});
        assert_eq!(d.id, "loadStyles");
        assert_eq!(d.fields["paragraph"], json!([row("[Basic Paragraph]", false), row("Body", true), row("Head", false)]));
        assert_eq!(d.fields["character"], json!([row("Lead", false)]));
        // Lead is unchecked; the rest loads, and Body takes the file's definition.
        d.fields["character"][0]["on"] = json!(false);
        dialogs::confirm(&mut app).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(app.ui.dialog.is_none());
        assert_eq!(names(&app), (vec!["Body".to_string(), "Head".to_string()], vec![]));
        assert_eq!(app.session.doc().unwrap().doc.styles.para("Body").unwrap().chars.size, Some(10.0));
    }

    #[test]
    fn the_dialog_applies_the_chosen_conflict_rule() {
        let (mut app, path) = app_and_file("rename");
        app.run("app.loadParagraphStyles", json!({})).unwrap();
        app.settle_dialogs();
        let d = app.ui.dialog.as_mut().unwrap();
        assert_eq!(d.fields["character"], json!([]), "Load Paragraph Styles offers no character styles");
        assert_eq!(d.fields["conflicts"], "redefine");
        d.fields.insert("conflicts".into(), json!("autoRename"));
        dialogs::confirm(&mut app).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(names(&app), (vec!["Body".to_string(), "Body 2".to_string(), "Head".to_string()], vec![]));
        assert_eq!(app.session.doc().unwrap().doc.styles.para("Body").unwrap().chars.size, Some(8.0));
    }

    #[test]
    fn load_character_styles_offers_only_character_styles() {
        let (mut app, path) = app_and_file("character");
        app.run("app.loadCharacterStyles", json!({})).unwrap();
        app.settle_dialogs();
        assert_eq!(app.ui.dialog.as_ref().unwrap().fields["paragraph"], json!([]));
        dialogs::confirm(&mut app).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(names(&app), (vec!["Body".to_string()], vec!["Lead".to_string()]));
    }

    /// A script can put anything into the dialog's rows: drawing and ticking them must not panic.
    #[test]
    fn the_dialog_draws_and_ticks_rows_that_are_no_style_rows() {
        use egui_kittest::kittest::Queryable as _;
        let mut h = test_window::open(DesignApp::new(Session::new(), Services::default()), egui::vec2(1200.0, 800.0));
        h.state_mut().app.ui.dialog = Some(dialogs::Dialog::new(
            "loadStyles",
            json!({"path": "x", "conflicts": 3, "paragraph": [1, "Body", null, {"name": 7}, {"name": "Head", "conflict": true}], "character": "none"}),
        ));
        h.run_steps(3);
        let button = h.get_by_label("Deselect All").rect().center();
        test_window::click_at(&mut h, button);
        let d = h.state().app.ui.dialog.as_ref().unwrap();
        assert_eq!(d.fields["paragraph"][4]["on"], false);
        assert_eq!(d.fields["paragraph"][0], 1, "what is no style row stays as it is");
        assert!(dialogs::confirm(&mut h.state_mut().app).is_err(), "there is no file `x`");
    }

    #[test]
    fn no_file_or_no_document_opens_no_dialog() {
        let (mut app, path) = app_and_file("none");
        std::fs::remove_file(&path).unwrap();
        // The picked file can't be read: the status line says so.
        app.run("app.loadTextStyles", json!({})).unwrap();
        app.settle_dialogs();
        assert!(app.ui.dialog.as_ref().is_none_or(|d| d.id != "loadStyles"));
        assert!(!app.ui.status.is_empty());
        // The picker is cancelled.
        app.ui.dialog = None;
        app.answer_dialogs(crate::app::file_dialogs::testing::answer_with(None));
        app.run("app.loadTextStyles", json!({})).unwrap();
        app.settle_dialogs();
        assert!(app.ui.dialog.is_none());
        // No document: the picker isn't shown at all.
        app.run("file.close", json!({})).unwrap();
        app.answer_dialogs(|_| panic!("asked for a file without a document"));
        assert!(app.run("app.loadTextStyles", json!({})).is_err());
        app.settle_dialogs();
    }

    #[test]
    fn styles_from_an_asynchronous_picker_load_into_the_document_that_asked() {
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = asked.clone();
        let services = Services {
            inbox: Some(Inbox::default()),
            open_async: Some(Box::new(move |request| seen.lock().unwrap().push(request))),
            ..Default::default()
        };
        let mut app = DesignApp::new(Session::new(), services);
        app.run("file.new", json!({"title": "A"})).unwrap();
        app.run("app.loadCharacterStyles", json!({})).unwrap();
        let request = asked.lock().unwrap().pop().expect("the picker was asked");
        assert_eq!(request.purpose, "styles:character");
        // Another document is in front when the file arrives.
        app.run("file.new", json!({"title": "B"})).unwrap();
        app.services.inbox.as_ref().unwrap().lock().unwrap().push(ImportedFile { request, name: "client.designcraft".into(), bytes: client_bytes() });
        app.drain_inbox();
        assert_eq!(app.session.active_index(), Some(0));
        assert_eq!(names(&app), (vec![], vec!["Lead".to_string()]));
        assert!(app.session.documents()[1].doc.styles.char_style("Lead").is_none());
    }
}

/// Package folders handed over in a browser (`Services::pick_folder`, a dropped folder), which
/// can't look beside a file: the package's document opens with its Document Fonts, and a folder
/// gives its fonts to a document already open.
#[cfg(test)]
mod folder_tests {
    use std::sync::{Arc, Mutex};

    use designcraft_fonts::testing::font_with;
    use serde_json::json;

    use super::{DesignApp, ImportRequest, ImportedFile};
    use crate::{Inbox, Services};

    /// A `.designcraft` file whose text ("Hello") is set in `family`.
    fn document_bytes(family: &str) -> Vec<u8> {
        let mut s = designcraft_engine::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let r = s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Hello"})).unwrap();
        s.execute("text.select", &json!({"story": r["story"], "anchor": 0, "focus": 5})).unwrap();
        s.execute("type.char", &json!({"fontFamily": family, "fontStyle": "Regular"})).unwrap();
        designcraft_engine::cmd::to_bytes(&s.doc().unwrap().doc).unwrap()
    }

    fn font(family: &str) -> Vec<u8> {
        font_with(family, &['H', 'e', 'l', 'o']).unwrap()
    }

    /// An app whose folder picker hands over `folder` ((path, bytes)) each time it is asked.
    fn app_with_folder(folder: Vec<(String, Vec<u8>)>) -> (DesignApp, Arc<Mutex<Vec<String>>>) {
        let inbox: Inbox = Arc::default();
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let (sink, seen) = (inbox.clone(), asked.clone());
        let services = Services {
            inbox: Some(inbox),
            pick_folder: Some(Box::new(move |request: ImportRequest| {
                seen.lock().unwrap().push(request.purpose.clone());
                sink.lock().unwrap().extend(folder.iter().map(|(name, bytes)| ImportedFile {
                    request: request.clone(),
                    name: name.clone(),
                    bytes: bytes.clone(),
                }));
            })),
            ..Default::default()
        };
        (DesignApp::new(designcraft_engine::Session::new(), services), asked)
    }

    fn missing(app: &mut DesignApp, family: &str) -> bool {
        let l = app.session.execute("font.list", &json!({})).unwrap();
        l.as_array().unwrap().iter().find(|f| f["family"] == family).unwrap_or_else(|| panic!("{family} in {l}"))["missing"] == true
    }

    /// File › Open Package Folder… (a browser only) opens the package's document with its fonts.
    #[test]
    fn a_package_folder_opens_with_its_fonts() {
        const FAMILY: &str = "UI Package Folder Family";
        let desktop = DesignApp::new(designcraft_engine::Session::new(), Services::default());
        assert!(!crate::menus::shown(&desktop, "app.openPackageFolder"), "the desktop looks beside the file itself");
        let (mut app, asked) =
            app_with_folder(vec![("Issue/Issue.designcraft".into(), document_bytes(FAMILY)), ("Issue/Document Fonts/f.ttf".into(), font(FAMILY))]);
        assert!(crate::menus::shown(&app, "app.openPackageFolder"));
        app.run("app.openPackageFolder", json!({})).unwrap();
        assert_eq!(*asked.lock().unwrap(), ["folder:package"]);
        app.drain_inbox();
        assert_eq!(app.session.documents().len(), 1, "{:?}", app.ui.dialog.as_ref().map(|d| &d.fields));
        assert!(!missing(&mut app, FAMILY));
    }

    /// Find Font's Choose the Document's Folder… gives a document opened by itself the fonts of
    /// its folder, and lists the fonts again.
    #[test]
    fn find_font_loads_the_document_folder_fonts() {
        const FAMILY: &str = "UI Package Later Family";
        let (mut app, asked) =
            app_with_folder(vec![("Issue/Document Fonts/f.ttf".into(), font(FAMILY)), ("Issue/Links/a.png".into(), b"png".to_vec())]);
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FAMILY));
        app.run("file.openBytes", json!({"name": "Issue.designcraft", "base64": b64})).unwrap();
        assert!(missing(&mut app, FAMILY));
        app.ui.dialog = Some(crate::dialogs::Dialog::new("findFont", json!({"onOpen": true, "_fonts": []})));
        app.pick_folder("documentFonts").unwrap();
        assert_eq!(*asked.lock().unwrap(), ["folder:documentFonts"]);
        app.drain_inbox();
        assert!(!missing(&mut app, FAMILY), "{}", app.ui.status);
        assert!(app.ui.status.contains("1 document fonts loaded"), "{}", app.ui.status);
        let d = app.ui.dialog.as_ref().unwrap();
        assert!(d.id == "findFont" && !d.fields.contains_key("_fonts"), "Find Font stays open and lists the fonts again");
        assert!(!app.session.active().unwrap().is_dirty());
    }

    /// Font files skipped by a folder's Document Fonts load are reported in an alert, and the
    /// fonts that do load still reach the document that asked.
    #[test]
    fn skipped_document_font_files_show_an_alert() {
        const FAMILY: &str = "UI Package Warnings Family";
        let (mut app, _) = app_with_folder(vec![
            ("Issue/Document Fonts/f.ttf".into(), font(FAMILY)),
            ("Issue/Document Fonts/broken.ttf".into(), b"not a font".to_vec()),
        ]);
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FAMILY));
        app.run("file.openBytes", json!({"name": "Issue.designcraft", "base64": b64})).unwrap();
        app.ui.dialog = None;
        assert!(missing(&mut app, FAMILY));
        app.pick_folder("documentFonts").unwrap();
        app.drain_inbox();
        assert!(!missing(&mut app, FAMILY), "the good font loads");
        let d = app.ui.dialog.as_ref().expect("the skipped file is reported");
        assert_eq!(d.id, "alert");
        assert_eq!(d.s("title"), "Import Warnings");
        assert!(d.s("message").contains("broken.ttf"), "{}", d.s("message"));
        assert!(d.s("file").contains("1 document fonts loaded for “Issue”"), "{}", d.s("file"));
        assert!(app.ui.status.contains("1 document fonts loaded for “Issue”"), "{}", app.ui.status);
        assert!(app.ui.status.contains("broken.ttf"), "{}", app.ui.status);
    }

    /// A folder whose Document Fonts load reports warnings does not cancel another folder handed
    /// over at the same time: both loads still run.
    #[test]
    fn a_warnings_alert_does_not_cancel_the_next_folder() {
        const FIRST: &str = "UI Package First Family";
        const SECOND: &str = "UI Package Second Family";
        let (mut app, _) = app_with_folder(Vec::new());
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FIRST));
        app.run("file.openBytes", json!({"name": "Issue.designcraft", "base64": b64})).unwrap();
        app.ui.dialog = None;
        let inbox = app.services.inbox.clone().unwrap();
        let target = app.session.active().map(|d| d.uid);
        for (batch, folder, family) in [(1, "First", FIRST), (2, "Second", SECOND)] {
            inbox.lock().unwrap().extend([
                ImportedFile {
                    request: ImportRequest { purpose: "folder:documentFonts".into(), batch, target, ..Default::default() },
                    name: format!("{folder}/Document Fonts/{family}.ttf"),
                    bytes: font(family),
                },
                ImportedFile {
                    request: ImportRequest { purpose: "folder:documentFonts".into(), batch, target, ..Default::default() },
                    name: format!("{folder}/Document Fonts/broken.ttf"),
                    bytes: b"not a font".to_vec(),
                },
            ]);
        }
        app.drain_inbox();
        assert!(!app.ui.status.contains("cancelled"), "{}", app.ui.status);
        for folder in ["First", "Second"] {
            assert!(app.ui.status.contains(&format!("1 document fonts loaded for “Issue” ({folder})")), "{}", app.ui.status);
            assert!(app.ui.status.contains(&format!("{folder}/Document Fonts/broken.ttf")), "{}", app.ui.status);
        }
        let d = app.ui.dialog.as_ref().expect("the folders' warning alert");
        for folder in ["First", "Second"] {
            assert!(d.s("file").contains(&format!("1 document fonts loaded for “Issue” ({folder})")), "{}", d.s("file"));
            assert!(d.s("message").contains(&format!("{folder}/Document Fonts/broken.ttf")), "{}", d.s("message"));
        }
    }

    /// A folder error stays in the status line when another folder in the same hand-over shows
    /// Document Fonts warnings.
    #[test]
    fn a_folder_error_stays_when_another_folder_warns() {
        const FAMILY: &str = "UI Package Error Family";
        let (mut app, _) = app_with_folder(Vec::new());
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FAMILY));
        app.run("file.openBytes", json!({"name": "Issue.designcraft", "base64": b64})).unwrap();
        app.ui.dialog = None;
        let inbox = app.services.inbox.clone().unwrap();
        let target = app.session.active().map(|d| d.uid);
        inbox.lock().unwrap().extend([
            ImportedFile {
                request: ImportRequest { purpose: "folder:documentFonts".into(), batch: 1, target: Some(999), ..Default::default() },
                name: "Gone/Document Fonts/g.ttf".into(),
                bytes: font("UI Package Gone Family"),
            },
            ImportedFile {
                request: ImportRequest { purpose: "folder:documentFonts".into(), batch: 2, target, ..Default::default() },
                name: "Issue/Document Fonts/f.ttf".into(),
                bytes: font(FAMILY),
            },
            ImportedFile {
                request: ImportRequest { purpose: "folder:documentFonts".into(), batch: 2, target, ..Default::default() },
                name: "Issue/Document Fonts/broken.ttf".into(),
                bytes: b"not a font".to_vec(),
            },
        ]);
        app.drain_inbox();
        assert!(app.ui.status.contains("Import cancelled: the originating document has closed"), "{}", app.ui.status);
        assert!(app.ui.status.contains("broken.ttf"), "{}", app.ui.status);
        assert!(app.ui.dialog.as_ref().is_some_and(|d| d.s("message").contains("broken.ttf")));
    }

    /// A folder's Document Fonts warnings do not cancel an ordinary file handed over in the same
    /// drain: the file still opens, and the warning alert shows after it.
    #[test]
    fn a_folder_warning_does_not_cancel_an_unrelated_file() {
        const FAMILY: &str = "UI Package Drain Family";
        let (mut app, _) = app_with_folder(Vec::new());
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FAMILY));
        app.run("file.openBytes", json!({"name": "Issue.designcraft", "base64": b64})).unwrap();
        app.ui.dialog = None;
        let inbox = app.services.inbox.clone().unwrap();
        let target = app.session.active().map(|d| d.uid);
        let mut s = designcraft_engine::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let other = designcraft_engine::cmd::to_bytes(&s.doc().unwrap().doc).unwrap();
        inbox.lock().unwrap().extend([
            ImportedFile {
                request: ImportRequest { purpose: "folder:documentFonts".into(), batch: 1, target, ..Default::default() },
                name: "Issue/Document Fonts/f.ttf".into(),
                bytes: font(FAMILY),
            },
            ImportedFile {
                request: ImportRequest { purpose: "folder:documentFonts".into(), batch: 1, target, ..Default::default() },
                name: "Issue/Document Fonts/broken.ttf".into(),
                bytes: b"not a font".to_vec(),
            },
            ImportedFile { request: ImportRequest { purpose: "open".into(), ..Default::default() }, name: "Other.designcraft".into(), bytes: other },
        ]);
        app.drain_inbox();
        assert_eq!(app.session.documents().len(), 2, "the unrelated file opens: {}", app.ui.status);
        assert!(!app.ui.status.contains("cancelled"), "{}", app.ui.status);
        assert!(app.ui.status.contains("broken.ttf"), "{}", app.ui.status);
        let d = app.ui.dialog.as_ref().unwrap_or_else(|| panic!("the folder's warning alert: status={} dialog=None", app.ui.status));
        assert!(d.s("message").contains("broken.ttf"), "{}", d.s("message"));
    }

    /// An alert raised by one folder stops the folders after it, so its diagnostic stays up.
    #[test]
    fn a_folder_alert_stops_the_next_folder() {
        const FAMILY: &str = "UI Package Stopped Family";
        let (mut app, _) = app_with_folder(Vec::new());
        let inbox = app.services.inbox.clone().unwrap();
        inbox.lock().unwrap().extend([
            ImportedFile {
                request: ImportRequest { purpose: "folder:package".into(), batch: 1, ..Default::default() },
                name: "Bad/Bad.designcraft".into(),
                bytes: b"not a document".to_vec(),
            },
            ImportedFile {
                request: ImportRequest { purpose: "folder:package".into(), batch: 2, ..Default::default() },
                name: "Good/Good.designcraft".into(),
                bytes: document_bytes(FAMILY),
            },
        ]);
        app.drain_inbox();
        assert!(app.session.documents().is_empty(), "the folder after the alert does not open");
        assert!(app.ui.status.contains("Folder cancelled while a dialog is open"), "{}", app.ui.status);
        assert!(app.ui.dialog.as_ref().is_some_and(|d| d.id == "alert"));
    }

    /// Warnings from a package folder and a font-only folder in the same hand-over stay together
    /// in the final alert and status.
    #[test]
    fn a_package_folder_warning_stays_with_a_font_folder_warning() {
        const FAMILY: &str = "UI Package Aggregate Family";
        const PACKAGE: &str = "UI Package Inside Family";
        let (mut app, _) = app_with_folder(Vec::new());
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FAMILY));
        app.run("file.openBytes", json!({"name": "Issue.designcraft", "base64": b64})).unwrap();
        app.ui.dialog = None;
        let inbox = app.services.inbox.clone().unwrap();
        let target = app.session.active().map(|d| d.uid);
        let fonts = |batch: u64, target: Option<u64>| ImportRequest { purpose: "folder:documentFonts".into(), batch, target, ..Default::default() };
        inbox.lock().unwrap().extend([
            ImportedFile { request: fonts(1, target), name: "Issue/Document Fonts/f.ttf".into(), bytes: font(FAMILY) },
            ImportedFile { request: fonts(1, target), name: "Issue/Document Fonts/broken-a.ttf".into(), bytes: b"not a font".to_vec() },
            ImportedFile {
                request: ImportRequest { purpose: "folder:package".into(), batch: 2, ..Default::default() },
                name: "Pack/Pack.designcraft".into(),
                bytes: document_bytes(PACKAGE),
            },
            ImportedFile {
                request: ImportRequest { purpose: "folder:package".into(), batch: 2, ..Default::default() },
                name: "Pack/Document Fonts/p.ttf".into(),
                bytes: font(PACKAGE),
            },
            ImportedFile {
                request: ImportRequest { purpose: "folder:package".into(), batch: 2, ..Default::default() },
                name: "Pack/Document Fonts/broken-b.ttf".into(),
                bytes: b"not a font".to_vec(),
            },
        ]);
        app.drain_inbox();
        assert_eq!(app.session.documents().len(), 2, "{}", app.ui.status);
        let d = app.ui.dialog.as_ref().unwrap_or_else(|| panic!("the folders' warning alert: status={}", app.ui.status));
        assert_eq!(d.id, "alert");
        for broken in ["broken-a.ttf", "broken-b.ttf"] {
            assert!(d.s("message").contains(broken), "{broken}: {}", d.s("message"));
            assert!(app.ui.status.contains(broken), "{broken}: {}", app.ui.status);
        }
    }

    /// A folder with no font files reports its error once in the status line, not twice.
    #[test]
    fn a_font_folder_error_is_shown_once() {
        const FAMILY: &str = "UI Package Empty Folder Family";
        let (mut app, _) = app_with_folder(Vec::new());
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FAMILY));
        app.run("file.openBytes", json!({"name": "Issue.designcraft", "base64": b64})).unwrap();
        app.ui.dialog = None;
        let inbox = app.services.inbox.clone().unwrap();
        let target = app.session.active().map(|d| d.uid);
        inbox.lock().unwrap().push(ImportedFile {
            request: ImportRequest { purpose: "folder:documentFonts".into(), batch: 1, target, ..Default::default() },
            name: "Issue/Document Fonts/notes.txt".into(),
            bytes: b"not a font".to_vec(),
        });
        app.drain_inbox();
        assert!(!app.ui.status.is_empty());
        let mut seen = std::collections::HashSet::new();
        for part in app.ui.status.split("; ") {
            assert!(seen.insert(part), "status part twice: {}", app.ui.status);
        }
        assert!(app.ui.dialog.is_none(), "no warning alert: {:?}", app.ui.dialog.as_ref().map(|d| &d.fields));
    }

    /// A folder's warnings keep the error of an ordinary file imported in the same drain.
    #[test]
    fn a_folder_warning_keeps_an_ordinary_file_error() {
        const FAMILY: &str = "UI Package Ordinary Error Family";
        let (mut app, _) = app_with_folder(Vec::new());
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FAMILY));
        app.run("file.openBytes", json!({"name": "Issue.designcraft", "base64": b64})).unwrap();
        app.ui.dialog = None;
        let inbox = app.services.inbox.clone().unwrap();
        let target = app.session.active().map(|d| d.uid);
        inbox.lock().unwrap().extend([
            ImportedFile {
                request: ImportRequest { purpose: "folder:documentFonts".into(), batch: 1, target, ..Default::default() },
                name: "Issue/Document Fonts/f.ttf".into(),
                bytes: font(FAMILY),
            },
            ImportedFile {
                request: ImportRequest { purpose: "folder:documentFonts".into(), batch: 1, target, ..Default::default() },
                name: "Issue/Document Fonts/broken.ttf".into(),
                bytes: b"not a font".to_vec(),
            },
            ImportedFile {
                request: ImportRequest { purpose: "styles".into(), target: Some(999), ..Default::default() },
                name: "Styles.idml".into(),
                bytes: b"not a style".to_vec(),
            },
        ]);
        app.drain_inbox();
        assert!(app.ui.status.contains("Import cancelled: the originating document has closed"), "{}", app.ui.status);
        assert!(app.ui.status.contains("broken.ttf"), "{}", app.ui.status);
        assert!(app.ui.dialog.as_ref().is_some_and(|d| d.s("message").contains("broken.ttf")));
    }

    /// A dropped folder: a package opens; a folder of fonts goes to the open document; with no
    /// document open, nothing happens but a message. A zipped package dropped opens too.
    #[test]
    fn dropped_folders_and_zips() {
        const FAMILY: &str = "UI Package Drop Family";
        let (mut app, _) = app_with_folder(Vec::new());
        let inbox = app.services.inbox.clone().unwrap();
        let drop = |inbox: &Inbox, files: Vec<(&str, Vec<u8>)>| {
            inbox.lock().unwrap().extend(files.into_iter().map(|(name, bytes)| ImportedFile {
                request: ImportRequest { purpose: "folder:drop".into(), ..Default::default() },
                name: name.into(),
                bytes,
            }));
        };
        drop(&inbox, vec![("Document Fonts/f.ttf", font(FAMILY))]);
        app.drain_inbox();
        assert!(app.session.documents().is_empty());
        assert!(app.ui.status.contains("no document"), "{}", app.ui.status);

        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in [("Issue/Issue.designcraft", document_bytes(FAMILY)), ("Issue/Document Fonts/f.ttf", font(FAMILY))] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, &data).unwrap();
        }
        let zipped = zip.finish().unwrap().into_inner();
        inbox.lock().unwrap().push(ImportedFile {
            request: ImportRequest { purpose: "drop".into(), ..Default::default() },
            name: "Issue.zip".into(),
            bytes: zipped,
        });
        app.drain_inbox();
        assert_eq!(app.session.documents().len(), 1, "the zipped package opens");
        assert!(!missing(&mut app, FAMILY));

        drop(&inbox, vec![("Issue/Issue.designcraft", document_bytes(FAMILY)), ("Issue/Document Fonts/f.ttf", font(FAMILY))]);
        app.drain_inbox();
        assert_eq!(app.session.documents().len(), 2, "the dropped package folder opens");
        assert!(!missing(&mut app, FAMILY));
    }

    /// Two folders handed over before the inbox is read stay two folders: each package opens.
    #[test]
    fn two_folders_handed_over_at_once_stay_two() {
        const FAMILY: &str = "UI Package Twice Family";
        let (mut app, _) =
            app_with_folder(vec![("Issue/Issue.designcraft".into(), document_bytes(FAMILY)), ("Issue/Document Fonts/f.ttf".into(), font(FAMILY))]);
        app.run("app.openPackageFolder", json!({})).unwrap();
        app.run("app.openPackageFolder", json!({})).unwrap();
        app.drain_inbox();
        assert_eq!(app.session.documents().len(), 2, "{}", app.ui.status);
    }

    /// Fonts from Find Font's folder go to the document that asked, and the document active when
    /// they arrive stays active.
    #[test]
    fn find_font_folder_fonts_go_to_the_document_that_asked() {
        const FAMILY: &str = "UI Package Asked Family";
        let (mut app, _) = app_with_folder(vec![("Issue/Document Fonts/f.ttf".into(), font(FAMILY))]);
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FAMILY));
        app.run("file.openBytes", json!({"name": "A.designcraft", "base64": b64})).unwrap();
        app.pick_folder("documentFonts").unwrap();
        // Another document is opened while the folder is still being read.
        app.run("file.openBytes", json!({"name": "B.designcraft", "base64": b64})).unwrap();
        app.drain_inbox();
        assert_eq!(app.session.active_index(), Some(1), "B stays active");
        assert!(missing(&mut app, FAMILY), "B has no fonts");
        assert!(app.ui.status.contains("“A”"), "{}", app.ui.status);
        app.run("file.activate", json!({"index": 0})).unwrap();
        assert!(!missing(&mut app, FAMILY), "A has them");
    }

    /// A folder warning report replaces the earlier one in the status line: reports of earlier
    /// drains are not carried forward.
    #[test]
    fn folder_warnings_do_not_repeat_in_later_drains() {
        const FIRST: &str = "UI Package Repeat First Family";
        const SECOND: &str = "UI Package Repeat Second Family";
        let (mut app, _) = app_with_folder(Vec::new());
        let b64 = designcraft_engine::cmd::base64_encode(&document_bytes(FIRST));
        app.run("file.openBytes", json!({"name": "Issue.designcraft", "base64": b64})).unwrap();
        app.ui.dialog = None;
        let inbox = app.services.inbox.clone().unwrap();
        let target = app.session.active().map(|d| d.uid);
        let folder = |batch: u64, label: &str, family: &str| {
            [
                ImportedFile {
                    request: ImportRequest { purpose: "folder:documentFonts".into(), batch, target, ..Default::default() },
                    name: format!("{label}/Document Fonts/{family}.ttf"),
                    bytes: font(family),
                },
                ImportedFile {
                    request: ImportRequest { purpose: "folder:documentFonts".into(), batch, target, ..Default::default() },
                    name: format!("{label}/Document Fonts/broken.ttf"),
                    bytes: b"not a font".to_vec(),
                },
            ]
        };
        inbox.lock().unwrap().extend(folder(1, "First", FIRST));
        app.drain_inbox();
        assert!(app.ui.status.contains("First") && app.ui.status.contains("broken.ttf"), "{}", app.ui.status);
        // Find Font stays open, so the second folder's report goes to the status line only.
        app.ui.dialog = Some(crate::dialogs::Dialog::new("findFont", json!({"_fonts": []})));
        inbox.lock().unwrap().extend(folder(2, "Second", SECOND));
        app.drain_inbox();
        assert!(app.ui.status.contains("Second") && app.ui.status.contains("broken.ttf"), "{}", app.ui.status);
        assert!(!app.ui.status.contains("First"), "the earlier report is not carried forward: {}", app.ui.status);
    }

    /// A package folder warning that names a frame shows its alert at once, while its document
    /// is active, so Show targets that document and the next folder does not open behind it.
    #[test]
    fn a_package_frame_warning_shows_at_once() {
        let mut s = designcraft_engine::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text", "text": "Hello"})).unwrap();
        {
            let doc = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().doc);
            let sid = doc.stories.iter().find(|(_, s)| !s.frames.is_empty()).map(|(id, _)| *id).expect("a story with a frame");
            // Story 2: the imported story takes id 2, and its IDML Self id `u2` then matches the
            // numeric story warning ("story 2 …"), so the warning links to the story's frame.
            let mut story = doc.stories.remove(&sid).expect("the story");
            let owned = std::sync::Arc::make_mut(&mut story);
            owned.id = designcraft_doc::StoryId(2);
            owned.paras[0].para.grep_styles = Some(vec![designcraft_doc::GrepStyle { style: String::new(), pattern: "(".into() }]);
            doc.stories.insert(designcraft_doc::StoryId(2), story);
            for i in 0..doc.spreads.len() {
                let spread = std::sync::Arc::make_mut(&mut doc.spreads[i]);
                for k in 0..spread.items.len() {
                    let item = std::sync::Arc::make_mut(spread.items.get_mut(k).unwrap());
                    if let designcraft_doc::Content::Text(tf) = &mut item.content {
                        tf.story = designcraft_doc::StoryId(2);
                    }
                }
            }
        }
        let idml = designcraft_idml::export_idml_with(&s.doc().unwrap().doc, &designcraft_idml::ExportOptions { embed_images: true });
        let (mut app, _) = app_with_folder(Vec::new());
        let inbox = app.services.inbox.clone().unwrap();
        inbox.lock().unwrap().extend([
            ImportedFile {
                request: ImportRequest { purpose: "folder:package".into(), batch: 1, ..Default::default() },
                name: "Pack/Pack.idml".into(),
                bytes: idml,
            },
            ImportedFile {
                request: ImportRequest { purpose: "folder:package".into(), batch: 2, ..Default::default() },
                name: "Next/Next.designcraft".into(),
                bytes: document_bytes("UI Package Next Family"),
            },
        ]);
        app.drain_inbox();
        assert_eq!(app.session.documents().len(), 1, "the next folder does not open: {}", app.ui.status);
        let d = app.ui.dialog.as_ref().unwrap_or_else(|| panic!("the frame warning's alert: status={}", app.ui.status));
        assert_eq!(d.id, "alert");
        assert_eq!(d.s("title"), "Import Warnings");
        let lines = d.fields.get("lines").and_then(serde_json::Value::as_array).expect("warning lines");
        assert!(
            lines.iter().any(|l| l["item"].is_u64() && l["text"].as_str().is_some_and(|t| t.contains("GREP style not applied"))),
            "a frame-linked warning offers Show: {lines:?}"
        );
    }
}

#[cfg(test)]
mod book_open_tests {
    use super::*;

    /// A saved book opens from File › Open, a drop on the window and the system's Open With, as
    /// from the Book panel's Open…: in the Book panel, not read as a document (#2727).
    #[test]
    fn a_book_file_opens_in_the_book_panel_however_it_is_opened() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Field Guide.DCBOOK").to_string_lossy().to_string();
        let mut app = DesignApp::new(Session::new(), Services::default());
        app.run("book.new", json!({"path": path})).unwrap();
        type Open = fn(&mut DesignApp, &str);
        let ways: [(&str, Open); 3] = [
            ("File › Open", |app, path| {
                let _ = app.run("app.openDialog", json!({"path": path}));
            }),
            ("drop", |app, path| {
                let _ = app.open_dropped(path);
            }),
            ("Open With", |app, path| {
                app.open_documents_later([path.to_string()]);
                app.open_os_documents();
            }),
        ];
        for (way, open) in ways {
            app.run("book.close", json!({})).unwrap();
            let _ = app.run("window.panel.close", json!({"panel": "book"}));
            open(&mut app, &path);
            let alert = app.ui.dialog.take().map(|d| serde_json::to_string(&d.fields).unwrap_or_default());
            assert_eq!(alert, None, "{way}: no alert");
            assert_eq!(app.session.book.as_ref().map(|b| b.path.as_str()), Some(path.as_str()), "{way}: the book is open");
            assert!(app.session.documents().is_empty(), "{way}: no document opened");
            assert!(app.ui.docking.as_ref().is_some_and(|l| l.contains(&"book".into())), "{way}: the Book panel shows");
        }
    }

    /// A multi-artboard .ai asks which artboard before placing, and Object > Placed PDF Page
    /// shows another one of the placed file in the same frame.
    #[test]
    fn a_multi_artboard_illustrator_file_asks_which_artboard_and_a_placed_one_can_change() {
        let dir = std::env::temp_dir().join(format!("designcraft-artboards-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (pdf, ai) = (dir.join("two.pdf"), dir.join("two.ai"));
        let mut app = DesignApp::new(Session::new(), Services::default());
        app.services.read = Some(Box::new(|p| std::fs::read(p).map_err(|e| e.to_string())));
        app.run("file.new", json!({"pages": 2, "facingPages": false})).unwrap();
        app.run("file.exportPdf", json!({"path": pdf.to_string_lossy()})).unwrap();
        let mut bytes = std::fs::read(&pdf).unwrap();
        bytes.extend_from_slice(b"\n% /AIPrivateData1\n");
        std::fs::write(&ai, bytes).unwrap();

        app.place_path(&ai.to_string_lossy(), false).unwrap();
        let d = app.ui.dialog.as_ref().expect("the dialog asks which artboard");
        assert_eq!((d.id.as_str(), d.b("artboards")), ("pdfImport", true));
        app.ui.dialog = None;

        app.place_file(json!({"path": ai.to_string_lossy(), "x": 20, "y": 30})).unwrap();
        let id = app.session.doc().unwrap().selection.items[0];
        let page = |app: &DesignApp| {
            let d = &app.session.doc().unwrap().doc;
            d.assets[&d.item(id).unwrap().graphic().unwrap().asset].page
        };
        assert_eq!(page(&app), 0);
        app.run("app.pdfPage", json!({})).unwrap();
        let d = app.ui.dialog.as_mut().expect("the dialog offers the placed file's pages");
        assert_eq!((d.b("replace"), d.b("artboards"), d.s("page")), (true, true, "1".to_string()));
        d.fields.insert("page".into(), json!("2"));
        // OK changes the placement the dialog was opened for, even with the selection gone.
        app.session.doc_mut().unwrap().selection.items.clear();
        let draft = app.ui.dialog.clone();
        app.session.doc_mut().unwrap().revision += 1;
        assert!(dialogs::confirm(&mut app).is_err(), "a document edited since the dialog opened refuses");
        assert_eq!(page(&app), 0);
        app.ui.dialog = draft;
        app.session.doc_mut().unwrap().revision -= 1;
        dialogs::confirm(&mut app).unwrap();
        assert_eq!(page(&app), 1);
        assert!(app.session.journal.iter().any(|(c, p)| c == "object.pdfPage" && p["page"] == 2));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
