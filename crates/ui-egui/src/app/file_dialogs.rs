//! File and message dialogs that never block the frame (craft-dialogs).
//!
//! A blocking dialog runs the platform's modal loop inside the frame. On macOS an event that
//! arrives meanwhile (a file dragged from Finder and held over the window) re-enters winit's
//! handler and aborts the app. So a command that needs a path asks for it with
//! [`DesignApp::ask_open`] or [`DesignApp::ask_save`] and returns; the host shows the dialog at the
//! end of the frame, or once the window of a dialog that just closed has gone
//! ([`DesignApp::show_file_dialogs`]), and the continuation runs with the chosen path on a later
//! frame. A command given a path (control channel, scripts, tests) never asks.
//!
//! The browser build has no native dialogs: Open goes through `Services::open_async` and the
//! inbox, and Save hands the suggested name to `Services::download`.

use std::path::PathBuf;

use super::{DesignApp, Value, json};

/// What runs with the chosen path, on the frame the answer arrives.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) type Then = Box<dyn FnOnce(&mut DesignApp, String) -> Result<Value, String>>;

/// What runs with the files chosen in a dialog that takes several, in the order chosen.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) type ThenMany = Box<dyn FnOnce(&mut DesignApp, Vec<String>) -> Result<Value, String>>;

/// What runs when a save dialog is cancelled, for an asker that goes on without the file.
pub(crate) type Cancelled = Box<dyn FnOnce(&mut DesignApp)>;

/// Whether an answer still needs the document that was active when the dialog was asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bound {
    /// The continuation edits or reads the active document: it runs in that document, and not
    /// at all once it has closed.
    Document,
    /// The continuation doesn't depend on a document (opening one, a library, a book).
    App,
}

/// Which dialog was asked for, by whom and for which document. Asking again with all three the
/// same (File › Open chosen twice) brings the open panel to the front instead of queueing a
/// second one; anything else queues.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, PartialEq)]
pub(crate) struct AskKey {
    request: craft_dialogs::Request,
    /// The document active when the dialog was asked for, when the answer depends on it.
    doc: Option<u64>,
    /// The code that asked (`#[track_caller]` through the asking helpers): Place, Place with
    /// Options and Choose Image share one dialog but not what they do with its answer.
    origin: &'static std::panic::Location<'static>,
}

/// A dialog's continuation: what it was asked for and what its answer does.
#[cfg(not(target_arch = "wasm32"))]
pub struct Asked {
    key: AskKey,
    /// The egui dialog open when it was asked for (Color Settings, Find): its answer may update or
    /// replace that one, but waits while any other is open.
    dialog: Option<String>,
    step: Step,
}

/// An answer waiting for the egui dialog opened since it was asked for to close, so it doesn't
/// replace it (an unsaved-changes question, Preferences with unsaved edits).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Held {
    doc: Option<u64>,
    dialog: Option<String>,
    then: Then,
    path: String,
}

#[cfg(not(target_arch = "wasm32"))]
enum Step {
    /// Open (or a folder): run `then` with the file or folder chosen.
    Open(Then),
    /// Open several: run `then` with the files chosen.
    OpenMany(ThenMany),
    /// Save: `ext`, or the extension of the one of several `formats` picked, is added to a name typed without it, then `then`
    /// runs, after the replace-file question when that names a file that exists. `cancelled` runs on Cancel.
    Save { ext: Option<String>, formats: Vec<String>, then: Then, cancelled: Option<Cancelled> },
    /// The replace-file question about `path`: Yes runs `then` with it, No runs `cancelled`.
    Replace { path: String, then: Then, cancelled: Option<Cancelled> },
    /// A question with an `accept` button, an optional `discard` button and Cancel: `accept` runs `then` with
    /// `"accept"`, `discard` with `"discard"`.
    Confirm { accept: String, discard: Option<String>, then: Then },
}

#[cfg(not(target_arch = "wasm32"))]
pub type Dialogs = craft_dialogs::Dialogs<Asked>;

/// A dialog that can't show (no window, no platform dialog) and the reason.
#[cfg(not(target_arch = "wasm32"))]
const DIALOG_UNAVAILABLE: &str = "The file dialog couldn't be shown";

/// A Save panel answered with a path that isn't Unicode text.
#[cfg(not(target_arch = "wasm32"))]
const SAVE_PATH_NOT_UNICODE: &str = "Not saved: the name of the file or of a folder it is in isn’t Unicode text";

/// The browser build has no dialog for this purpose.
#[cfg(target_arch = "wasm32")]
const NO_PICKER: &str = "needs a file picker";

/// The dialogs, with a wake-up that repaints once the first frame has given it the context.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn new_dialogs(ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>) -> Dialogs {
    craft_dialogs::Dialogs::new(craft_dialogs::Wake::new(move || {
        if let Some(ctx) = ctx.get() {
            ctx.request_repaint();
        }
    }))
}

impl DesignApp {
    /// Ask for a file to open for `purpose` (`open`, `place`, `relink`…: it sets the file types).
    /// `then` runs with its path on a later frame; Cancel runs nothing.
    #[track_caller]
    pub(crate) fn ask_open(
        &mut self,
        purpose: &str,
        bound: Bound,
        then: impl FnOnce(&mut DesignApp, String) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        self.ask_open_at(purpose, bound, None, then)
    }

    /// Ask to open a file, suggesting `directory` as the starting location when given.
    #[track_caller]
    pub(crate) fn ask_open_at(
        &mut self,
        purpose: &str,
        bound: Bound,
        directory: Option<PathBuf>,
        then: impl FnOnce(&mut DesignApp, String) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut dialog = craft_dialogs::FileDialog::open();
            if let Some(directory) = directory {
                dialog = dialog.directory(directory);
            }
            for filter in open_filters(purpose) {
                dialog = dialog.filter(filter.name, filter.extensions);
            }
            self.ask_file(dialog, bound, Step::Open(Box::new(then)));
            Ok(Value::Null)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (purpose, bound, directory, then);
            Err(NO_PICKER.into())
        }
    }

    /// [`Self::ask_open_at`] for a dialog that takes several files: `then` runs with their paths,
    /// in the order chosen.
    #[track_caller]
    pub(crate) fn ask_open_many(
        &mut self,
        purpose: &str,
        bound: Bound,
        directory: Option<PathBuf>,
        then: impl FnOnce(&mut DesignApp, Vec<String>) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut dialog = craft_dialogs::FileDialog::open_many();
            if let Some(directory) = directory {
                dialog = dialog.directory(directory);
            }
            for filter in open_filters(purpose) {
                dialog = dialog.filter(filter.name, filter.extensions);
            }
            self.ask_file(dialog, bound, Step::OpenMany(Box::new(then)));
            Ok(Value::Null)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (purpose, bound, directory, then);
            Err(NO_PICKER.into())
        }
    }

    /// A missing document directory leaves the starting location up to the system picker.
    pub(crate) fn open_dialog_document_folder(&self) -> Option<PathBuf> {
        #[cfg(not(target_arch = "wasm32"))]
        return self.session.active().and_then(|d| d.path.as_deref()).and_then(folder_of).filter(|folder| folder.is_dir());
        #[cfg(target_arch = "wasm32")]
        None
    }

    /// Ask for a folder, the dialog titled `title` (File › Export Layouts and Versions), starting
    /// in the active document's folder. `then` runs with its path on a later frame; Cancel runs
    /// nothing.
    #[track_caller]
    pub(crate) fn ask_folder(
        &mut self,
        title: &str,
        bound: Bound,
        then: impl FnOnce(&mut DesignApp, String) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        #[cfg(not(target_arch = "wasm32"))]
        let directory = self.session.active().and_then(|d| d.path.as_deref()).and_then(folder_of);
        #[cfg(target_arch = "wasm32")]
        let directory = None;
        self.ask_folder_at(title, bound, directory, then)
    }

    /// [`Self::ask_folder`] starting in `directory` when given (else where the system picker
    /// chooses).
    #[track_caller]
    pub(crate) fn ask_folder_at(
        &mut self,
        title: &str,
        bound: Bound,
        directory: Option<PathBuf>,
        then: impl FnOnce(&mut DesignApp, String) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut dialog = craft_dialogs::FileDialog::folder().title(title);
            if let Some(directory) = directory {
                dialog = dialog.directory(directory);
            }
            self.ask_file(dialog, bound, Step::Open(Box::new(then)));
            Ok(Value::Null)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (title, bound, directory, then);
            Err(NO_PICKER.into())
        }
    }

    /// Where a relink picker for the graphic `asset` starts (Relink…, Relink to Folder…, Locate,
    /// Relink File Extension), by Preferences › File Handling › Default Relink Folder. Original:
    /// the folder of the graphic's stored link when that folder exists, else the document's
    /// folder. Recent: the last relink pick's folder, else as Original. Document: the document's
    /// folder, else as Original. `None` leaves the start to the system picker.
    pub(crate) fn relink_start_folder(&self, asset: Option<u64>) -> Option<PathBuf> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use designcraft_engine::RelinkFolder;
            let original = || {
                let st = self.session.active();
                let link = asset.and_then(|a| st?.doc.assets.get(&designcraft_doc::AssetId(a))?.link.as_deref());
                // A stored link may be relative to the document.
                let document = st.and_then(|st| st.path.as_deref()).map(std::path::Path::new);
                let resolved = link.and_then(|link| designcraft_engine::io::document_path(link, document).ok());
                resolved
                    .and_then(|path| folder_of(&path.to_string_lossy()))
                    .filter(|folder| designcraft_engine::io::is_dir(folder))
                    .or_else(|| self.open_dialog_document_folder())
            };
            match self.session.prefs.relink_folder {
                RelinkFolder::Original => original(),
                RelinkFolder::Recent => {
                    self.ui.last_relink_folder.as_deref().map(PathBuf::from).filter(|folder| designcraft_engine::io::is_dir(folder)).or_else(original)
                }
                RelinkFolder::Document => self.open_dialog_document_folder().or_else(original),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = asset;
            None
        }
    }

    /// Keeps the folder of a relink pick (a file's folder, or a picked folder itself) as
    /// [`crate::state::UiState::last_relink_folder`].
    pub(crate) fn remember_relink_pick(&mut self, path: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let picked = std::path::Path::new(path);
            let folder = if picked.is_dir() { Some(picked.to_path_buf()) } else { folder_of(path) };
            if let Some(folder) = folder {
                self.ui.last_relink_folder = Some(folder.to_string_lossy().into_owned());
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = path;
    }

    /// Ask where to save `name`: beside the active document once it has been saved, else in the
    /// folder of the last file saved or exported (#1653). `then` runs with the path on a later
    /// frame; Cancel runs nothing. In a browser the name is the download's and `then` runs now.
    #[track_caller]
    pub(crate) fn ask_save(
        &mut self,
        name: &str,
        bound: Bound,
        then: impl FnOnce(&mut DesignApp, String) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        self.ask_save_with(name, &[], None, bound, Box::new(then), None)
    }

    /// As [`DesignApp::ask_save`], for a file in one of several formats, each a name and its extension: the
    /// extension of the file `then` runs with tells which.
    #[track_caller]
    pub(crate) fn ask_save_as(
        &mut self,
        name: &str,
        formats: &[(&str, &str)],
        bound: Bound,
        then: impl FnOnce(&mut DesignApp, String) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        self.ask_save_with(name, formats, None, bound, Box::new(then), None)
    }

    /// As [`DesignApp::ask_save`], starting in `folder`, and running `cancelled` when the dialog is
    /// cancelled or replacing an existing file is declined: for an asker that goes on without the
    /// file (the Book panel asks for one converted copy after another).
    #[track_caller]
    pub(crate) fn ask_save_in(
        &mut self,
        name: &str,
        folder: Option<PathBuf>,
        bound: Bound,
        then: impl FnOnce(&mut DesignApp, String) -> Result<Value, String> + 'static,
        cancelled: impl FnOnce(&mut DesignApp) + 'static,
    ) -> Result<Value, String> {
        self.ask_save_with(name, &[], folder, bound, Box::new(then), Some(Box::new(cancelled)))
    }

    #[track_caller]
    fn ask_save_with(
        &mut self,
        name: &str,
        formats: &[(&str, &str)],
        folder: Option<PathBuf>,
        bound: Bound,
        then: Box<dyn FnOnce(&mut DesignApp, String) -> Result<Value, String>>,
        cancelled: Option<Cancelled>,
    ) -> Result<Value, String> {
        if self.services.download.is_some() {
            return then(self, name.to_string());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let suggested = match folder {
                Some(folder) => folder.join(name).to_string_lossy().to_string(),
                None => self.suggested_save_path(name),
            };
            let (folder, name) = save_dialog_start(&suggested);
            let ext = suggested_extension(&name).map(str::to_string);
            let mut dialog = craft_dialogs::FileDialog::save().file_name(name.as_str());
            if let Some(folder) = folder {
                dialog = dialog.directory(folder);
            }
            for (name, ext) in formats {
                dialog = dialog.filter(*name, &[*ext]);
            }
            if let Some(ext) = ext.as_ref().filter(|_| formats.is_empty()) {
                dialog = dialog.filter(ext.to_ascii_uppercase(), &[ext.as_str()]);
            }
            let formats = formats.iter().map(|(_, ext)| (*ext).to_owned()).collect();
            self.ask_file(dialog, bound, Step::Save { ext, formats, then, cancelled });
            Ok(Value::Null)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (formats, folder, bound, then, cancelled);
            Err(NO_PICKER.into())
        }
    }

    /// Asks `title` with `description` in a message box with an `accept` button, a `discard` button when given, and
    /// Cancel. On a later frame `accept` runs `then` with `true` and `discard` with `false`; Cancel and Esc run nothing.
    #[track_caller]
    pub(crate) fn ask_confirm(
        &mut self,
        bound: Bound,
        title: &str,
        description: &str,
        accept: &str,
        discard: Option<&str>,
        then: impl FnOnce(&mut DesignApp, bool) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let cancel = crate::i18n::tr(&self.ui.language, "Cancel").to_string();
            let buttons = match discard {
                Some(discard) => craft_dialogs::MessageButtons::YesNoCancelCustom(accept.to_string(), discard.to_string(), cancel),
                None => craft_dialogs::MessageButtons::OkCancelCustom(accept.to_string(), cancel),
            };
            let message = craft_dialogs::Message {
                level: craft_dialogs::MessageLevel::Warning,
                title: title.to_string(),
                description: description.to_string(),
                buttons,
            };
            let key = AskKey {
                request: craft_dialogs::Request::Message(message.clone()),
                doc: self.bound_doc(bound),
                origin: std::panic::Location::caller(),
            };
            if self.asked.contains(&key) {
                self.file_dialogs.raise();
                return Ok(Value::Null);
            }
            self.asked.push(key.clone());
            let dialog = self.ui.dialog.as_ref().map(|d| d.id.clone());
            let then: Then = Box::new(move |app, choice| then(app, choice == "accept"));
            let step = Step::Confirm { accept: accept.to_string(), discard: discard.map(str::to_string), then };
            self.file_dialogs.ask_message(message, Asked { key, dialog, step });
            Ok(Value::Null)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (bound, title, description, accept, discard, then);
            Err(NO_PICKER.into())
        }
    }

    /// `name` after the folder a save dialog starts in. Only the last part of a name goes after
    /// the folder: a title may hold a slash, and an empty name would make the folder itself the
    /// suggested file.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn suggested_save_path(&self, name: &str) -> String {
        use std::path::{Path, PathBuf};
        let folder = self
            .session
            .active()
            .and_then(|d| d.path.as_deref())
            .and_then(folder_of)
            .or_else(|| self.ui.last_save_folder.as_ref().map(PathBuf::from));
        match (folder, Path::new(name).file_name()) {
            (Some(f), Some(file)) => f.join(file).to_string_lossy().to_string(),
            _ => name.to_string(),
        }
    }

    /// The key the active document's remembered PDF export name lives under (#2712): the file it
    /// was saved under, so closing and reopening it in the session finds the name again; the
    /// document's uid while it has no file of its own, or while its file has no identity cached for
    /// it. None without an active document.
    ///
    /// A pure lookup: the proposal runs on the UI thread, with the document possibly open from a
    /// network share that is currently unreachable, so the path is never resolved here —
    /// [`DesignApp::cache_pdf_export_file_key`] did that where the I/O already was.
    fn pdf_export_name_key(&self) -> Option<crate::PdfExportNameKey> {
        let st = self.session.active()?;
        match self.pdf_export_file_keys.get(&st.uid) {
            Some(path) => Some(crate::PdfExportNameKey::File(path.clone())),
            None => Some(crate::PdfExportNameKey::Open(st.uid)),
        }
    }

    /// Caches the canonical path of the active document's file, the key its remembered PDF export
    /// name goes by (#2712). Call it only where the document was just opened or saved: resolving a
    /// path can block for as long as an unavailable share takes to time out, and the name proposal
    /// must not pay that on the UI thread — it reads the cache alone. Best effort, as before: a
    /// path that cannot be resolved keys as the document's own path. Where a save is a download
    /// (`Services::download`) there is no file to key by: that name comes from the document's title,
    /// which two different documents share, so such a document keys by its open alone and never
    /// lends another document its export name.
    pub(crate) fn cache_pdf_export_file_key(&mut self) {
        let Some((uid, path)) = self.session.active().map(|st| (st.uid, st.path.clone())) else { return };
        let file = match path.filter(|p| !p.is_empty()).filter(|_| self.services.download.is_none()) {
            Some(path) => pdf_export_file_key(&path),
            None => {
                self.pdf_export_file_keys.remove(&uid);
                return;
            }
        };
        self.pdf_export_file_keys.insert(uid, file);
    }

    /// Settles the PDF export name remembered for the active document's open when a save gives the
    /// document its file (#2712): the name an export chose before there was a file stays with that
    /// file, so the next export and a reopen propose it. A file that already has a remembered name
    /// keeps it, and the uid entry goes either way: a Save As to a second file inherits nothing,
    /// and no name is left to be found when the document is saved somewhere else first.
    pub(crate) fn settle_pdf_export_name(&mut self) {
        let Some(uid) = self.session.active().map(|st| st.uid) else { return };
        let Some(crate::PdfExportNameKey::File(file)) = self.pdf_export_name_key() else { return };
        if let Some(name) = self.pdf_export_names.remove(&crate::PdfExportNameKey::Open(uid)) {
            self.pdf_export_names.entry(crate::PdfExportNameKey::File(file)).or_insert(name);
        }
    }

    /// The file name the active document's PDF export was last saved under (#2712): its next
    /// export proposes that name instead of the document's. None until the document has been
    /// exported under a name of its own.
    pub(crate) fn pdf_export_name(&self) -> Option<&str> {
        let key = self.pdf_export_name_key()?;
        self.pdf_export_names.get(&key).map(String::as_str)
    }

    /// Remembers the file name of `path`, the name a PDF export saved under, for the active
    /// document (#2712): its next export proposes that name. A path without a usable file name is
    /// not remembered.
    pub(crate) fn remember_pdf_export_name(&mut self, path: &str) {
        let Some(key) = self.pdf_export_name_key() else { return };
        if let Some(name) = std::path::Path::new(path).file_name().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty()) {
            self.pdf_export_names.insert(key, name);
        }
    }

    /// Queues `dialog` unless the same code already asked for the same one for the same document
    /// and it is still showing or waiting: choosing File › Open again while its panel is up brings
    /// that panel to the front instead of showing a second one.
    #[cfg(not(target_arch = "wasm32"))]
    #[track_caller]
    fn ask_file(&mut self, dialog: craft_dialogs::FileDialog, bound: Bound, step: Step) {
        let key =
            AskKey { request: craft_dialogs::Request::File(dialog.clone()), doc: self.bound_doc(bound), origin: std::panic::Location::caller() };
        if self.asked.contains(&key) {
            self.file_dialogs.raise();
            return;
        }
        self.asked.push(key.clone());
        let dialog_open = self.ui.dialog.as_ref().map(|d| d.id.clone());
        self.file_dialogs.ask(dialog, Asked { key, dialog: dialog_open, step });
    }

    /// A dialog is showing or waiting to show, or its answer hasn't run yet.
    pub(crate) fn file_dialogs_pending(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return !self.asked.is_empty() || !self.held_answers.is_empty();
        #[cfg(target_arch = "wasm32")]
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn bound_doc(&self, bound: Bound) -> Option<u64> {
        match bound {
            Bound::Document => self.session.active().map(|d| d.uid),
            Bound::App => None,
        }
    }

    /// Shows the next dialog asked for. The host calls it at the end of every frame with its
    /// window: on macOS Save and message boxes are sheets on it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn show_file_dialogs<W: raw_window_handle::HasWindowHandle + raw_window_handle::HasDisplayHandle>(&mut self, parent: Option<&W>) {
        #[cfg(windows)]
        crate::dialogs::print_controls::show_driver_dialog(
            self,
            parent.and_then(|window| match window.window_handle().ok()?.as_raw() {
                raw_window_handle::RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                _ => None,
            }),
        );
        if self.dialog_window_closing() {
            return;
        }
        self.file_dialogs.show_pending(parent);
        self.file_panels.pump(parent);
    }

    /// Whether the window of a dialog that closed may still be there, keeping the main window disabled on Windows:
    /// native dialogs wait until it has gone.
    ///
    /// egui destroys the window, which enables the main window again, after the frame that no longer shows the dialog:
    /// the one after the frame the dialog closed in. A native dialog runs on a thread of its own, notes whether its
    /// owner is enabled, disables it, and enables it again at the end only if it was enabled before. If egui enables the
    /// main window between the note and the disabling, nothing enables it after the native dialog closes, and it
    /// refuses every click.
    ///
    /// A dialog that stays open while it asks for a file doesn't hold it back.
    #[cfg(not(target_arch = "wasm32"))]
    fn dialog_window_closing(&mut self) -> bool {
        let Some(ctx) = self.dialog_wake.get().filter(|ctx| !ctx.embed_viewports()) else { return false };
        // Frames, not calls: egui can run a frame's ui more than once.
        let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
        let open = self.ui.dialog.as_ref().map(|d| d.id.clone());
        if open != self.last_dialog {
            // Closed, or replaced by another dialog.
            if self.last_dialog.is_some() {
                self.dialog_closed_frame = Some(frame);
            }
            self.last_dialog = open;
        }
        // The frame it closed in, and the one that destroys its window.
        let closing = self.dialog_closed_frame.is_some_and(|closed| frame <= closed + 1);
        if closing {
            ctx.request_repaint();
        }
        closing
    }

    /// Runs the continuations of the dialogs that have answered, and of answers held until the
    /// egui dialog in their way has closed.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn handle_file_dialog_answers(&mut self) {
        use craft_dialogs::{Answer, MessageResult};
        for held in std::mem::take(&mut self.held_answers) {
            self.continue_in(held);
        }
        for (asked, answer) in self.file_dialogs.take_answers() {
            let Asked { key, dialog, step } = asked;
            if let Some(i) = self.asked.iter().position(|k| *k == key) {
                self.asked.remove(i);
            }
            let doc = key.doc;
            match (step, answer) {
                (step, Answer::Unavailable(why)) => {
                    self.status_error(DIALOG_UNAVAILABLE, why);
                    // A queue of saves waiting on this answer still moves on.
                    if let Step::Save { cancelled: Some(cancelled), .. } | Step::Replace { cancelled: Some(cancelled), .. } = step {
                        cancelled(self);
                    }
                }
                (Step::Open(then), Answer::Paths(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        self.continue_in(Held { doc, dialog, then, path: path.to_string_lossy().to_string() });
                    }
                }
                (Step::OpenMany(then), Answer::Paths(paths)) => {
                    let paths: Vec<String> = paths.into_iter().map(|p| p.to_string_lossy().to_string()).collect();
                    if let Some(first) = paths.first().cloned() {
                        // Held as one answer: it waits for a dialog in its way and returns to its
                        // document as a single file's does.
                        let then: Then = Box::new(move |app, _| then(app, paths));
                        self.continue_in(Held { doc, dialog, then, path: first });
                    }
                }
                // A Save panel answers `Saved`; `Paths` is what a dialog answered by an override may still give.
                (Step::Save { ext, formats, then, cancelled }, answer @ (Answer::Saved { .. } | Answer::Paths(_))) => {
                    let (picked, format) = match answer {
                        Answer::Saved { path, filter } => (Some(path), filter.and_then(|at| formats.get(at))),
                        Answer::Paths(paths) => (paths.into_iter().next(), None),
                        _ => (None, None),
                    };
                    let Some(picked) = picked else {
                        if let Some(cancelled) = cancelled {
                            cancelled(self);
                        }
                        continue;
                    };
                    // The engine takes its paths as text. A path that isn't Unicode would be changed on the way, to a
                    // file the dialog never asked about: nothing is written.
                    if picked.to_str().is_none() {
                        self.status(crate::i18n::tr(&self.ui.language, SAVE_PATH_NOT_UNICODE));
                        if let Some(cancelled) = cancelled {
                            cancelled(self);
                        }
                        continue;
                    }
                    let path = match format {
                        Some(format) => picked_format_path(picked.clone(), ext.as_deref(), format, &formats),
                        None => picked_save_path(picked.clone(), ext.as_deref()),
                    };
                    if path != picked && path.exists() {
                        self.ask_replace(key, dialog, path, then, cancelled);
                    } else {
                        self.saved_to(Held { doc, dialog, then, path: path.to_string_lossy().to_string() });
                    }
                }
                (Step::Replace { path, then, .. }, Answer::Message(MessageResult::Yes)) => self.saved_to(Held { doc, dialog, then, path }),
                // A native box answers a custom button with its label, or as OK; a test's override answers Yes.
                (Step::Confirm { accept, discard, then }, Answer::Message(result)) => {
                    let choice = match result {
                        MessageResult::Ok | MessageResult::Yes => Some("accept"),
                        MessageResult::No if discard.is_some() => Some("discard"),
                        MessageResult::Custom(label) if label == accept => Some("accept"),
                        MessageResult::Custom(label) if discard.as_ref() == Some(&label) => Some("discard"),
                        _ => None,
                    };
                    if let Some(choice) = choice {
                        self.continue_in(Held { doc, dialog, then, path: choice.to_string() });
                    }
                }
                (Step::Save { cancelled: Some(cancelled), .. } | Step::Replace { cancelled: Some(cancelled), .. }, _) => cancelled(self),
                // Cancel, or No to replacing the file: nothing happens.
                _ => {}
            }
        }
    }

    /// The extension added to the name typed names another file than the one the dialog checked,
    /// so replacing an existing one asks again.
    #[cfg(not(target_arch = "wasm32"))]
    fn ask_replace(&mut self, key: AskKey, dialog: Option<String>, path: std::path::PathBuf, then: Then, cancelled: Option<Cancelled>) {
        let lang = &self.ui.language;
        let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let message = craft_dialogs::Message {
            level: craft_dialogs::MessageLevel::Warning,
            title: crate::i18n::tr(lang, "Replace File?").to_string(),
            description: crate::i18n::tr(lang, "“{file}” already exists. Do you want to replace it?").replace("{file}", &file),
            buttons: craft_dialogs::MessageButtons::YesNo,
        };
        let key = AskKey { request: craft_dialogs::Request::Message(message.clone()), ..key };
        self.asked.push(key.clone());
        let path = path.to_string_lossy().to_string();
        self.file_dialogs.ask_message(message, Asked { key, dialog, step: Step::Replace { path, then, cancelled } });
    }

    /// Asks once before a save replaces those of the `files` it is about to write that exist, files
    /// the Save panel never asked about (the numbered files an export of several images makes
    /// beside the name chosen). Yes runs `then`; No or Cancel runs nothing. With none existing, it
    /// runs now. A browser download has no file to replace.
    #[track_caller]
    pub(crate) fn ask_replace_files(
        &mut self,
        bound: Bound,
        files: &[String],
        then: impl FnOnce(&mut DesignApp, String) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let existing: Vec<String> = files.iter().filter(|f| std::path::Path::new(f).exists()).cloned().collect();
            let Some(first) = existing.first() else { return then(self, String::new()) };
            let lang = &self.ui.language;
            let (title, description) = match existing.as_slice() {
                [_] => {
                    let file = std::path::Path::new(first).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    (
                        crate::i18n::tr(lang, "Replace File?").to_string(),
                        crate::i18n::tr(lang, "“{file}” already exists. Do you want to replace it?").replace("{file}", &file),
                    )
                }
                _ => (
                    crate::i18n::tr(lang, "Replace Files?").to_string(),
                    crate::i18n::tr(lang, "{count} of the files to be written already exist. Do you want to replace them?")
                        .replace("{count}", &existing.len().to_string()),
                ),
            };
            let message = craft_dialogs::Message {
                level: craft_dialogs::MessageLevel::Warning,
                title,
                description,
                buttons: craft_dialogs::MessageButtons::YesNo,
            };
            let key = AskKey {
                request: craft_dialogs::Request::Message(message.clone()),
                doc: self.bound_doc(bound),
                origin: std::panic::Location::caller(),
            };
            if self.asked.contains(&key) {
                self.file_dialogs.raise();
                return Ok(Value::Null);
            }
            self.asked.push(key.clone());
            let dialog = self.ui.dialog.as_ref().map(|d| d.id.clone());
            self.file_dialogs
                .ask_message(message, Asked { key, dialog, step: Step::Replace { path: first.clone(), then: Box::new(then), cancelled: None } });
            Ok(Value::Null)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (bound, files);
            then(self, String::new())
        }
    }

    /// A save path chosen: its folder is where the next save dialog starts.
    #[cfg(not(target_arch = "wasm32"))]
    fn saved_to(&mut self, answer: Held) {
        if let Some(folder) = folder_of(&answer.path) {
            self.ui.last_save_folder = Some(folder.to_string_lossy().to_string());
        }
        self.continue_in(answer);
    }

    /// Runs the answer's continuation in the document the dialog was asked for, made active again
    /// if the user moved to another meanwhile; nothing runs once it has closed. While an egui
    /// dialog opened since the asking is up, the answer waits for it to close.
    #[cfg(not(target_arch = "wasm32"))]
    fn continue_in(&mut self, answer: Held) {
        if self.ui.dialog.as_ref().is_some_and(|d| Some(&d.id) != answer.dialog.as_ref()) {
            self.held_answers.push(answer);
            return;
        }
        let Held { doc, then, path, .. } = answer;
        if let Some(uid) = doc {
            let Some(index) = self.session.documents().iter().position(|d| d.uid == uid) else {
                self.status(crate::i18n::tr(&self.ui.language, "Cancelled: the document the dialog was for has closed"));
                return;
            };
            if self.session.active().map(|d| d.uid) != Some(uid)
                && let Err(e) = self.run("file.activate", json!({"index": index}))
            {
                self.status(e);
                return;
            }
        }
        // As for a UI command: a dialog that replaces Find releases its scope.
        let was_find = self.ui.dialog.as_ref().is_some_and(|d| d.id == "findChange");
        if let Err(e) = then(self, path) {
            self.status(e);
        }
        if was_find && self.ui.dialog.as_ref().is_none_or(|d| d.id != "findChange") {
            self.session.reset_find_scope();
        }
    }
}

/// `p` with `key` set to the chosen path: a command re-run with the answer to its dialog.
pub(crate) fn with_path(p: &Value, key: &str, path: String) -> Value {
    let mut q = if p.is_object() { p.clone() } else { json!({}) };
    q[key] = json!(path);
    q
}

/// The key form of a saved document's path (#2712): its canonical path, so a symlinked folder, a
/// `.` segment or the spelling a case-insensitive file system reads back key alike, and the path as
/// typed when it cannot be resolved. Only called where the document was just opened or saved: this
/// is a file-system call, and it may block on an unreachable share.
fn pdf_export_file_key(path: &str) -> std::path::PathBuf {
    let path = std::path::Path::new(path);
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(not(target_arch = "wasm32"))]
fn folder_of(path: &str) -> Option<std::path::PathBuf> {
    std::path::Path::new(path).parent().filter(|f| !f.as_os_str().is_empty()).map(std::path::Path::to_path_buf)
}

/// One file-type row in an open dialog.
#[cfg(not(target_arch = "wasm32"))]
struct OpenFilter {
    name: &'static str,
    extensions: &'static [&'static str],
}

#[cfg(not(target_arch = "wasm32"))]
const GRAPHICS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "tif", "tiff", "bmp", "psd", "svg", "pdf", "ai", "eps"];

#[cfg(not(target_arch = "wasm32"))]
fn open_filters(purpose: &str) -> &'static [OpenFilter] {
    match purpose {
        "swatches" => &[OpenFilter { name: "Swatch Exchange (ASE)", extensions: &["ase"] }],
        "script" => &[OpenFilter { name: "Script", extensions: &["dcscript", "txt", "json"] }],
        "shortcuts" => &[OpenFilter { name: "Shortcut set (JSON, InDesign text)", extensions: &["json", "txt"] }],
        // A preset file, or a document whose embedded presets Import… takes: every extension
        // `craft_file_formats` gives a DesignCraft document.
        "presets" => &[
            OpenFilter { name: "DesignCraft presets", extensions: &["json", "designcraft", "dcdoc"] },
            OpenFilter { name: "All files", extensions: &[ALL_FILES] },
        ],
        "icc" => &[OpenFilter { name: "ICC profile", extensions: &["icc", "icm"] }],
        "coverImage" => &[OpenFilter { name: "Cover image (PNG, JPEG)", extensions: &["png", "jpg", "jpeg"] }],
        "book" => &[OpenFilter { name: "Book", extensions: &["dcbook"] }],
        "xml" => &[OpenFilter { name: "XML", extensions: &["xml"] }],
        "dtd" => &[OpenFilter { name: "DTD", extensions: &["dtd"] }],
        "library" => &[OpenFilter { name: "Object Library", extensions: &["dclib"] }],
        "relink" => &[OpenFilter { name: "Graphics", extensions: GRAPHICS }],
        "dataMerge" => &[OpenFilter { name: "Data source (CSV, TSV, text, Excel)", extensions: &["csv", "tsv", "tab", "txt", "xlsx"] }],
        "place" => &[
            OpenFilter {
                name: "Graphics and text",
                extensions: &[
                    "png",
                    "jpg",
                    "jpeg",
                    "gif",
                    "webp",
                    "tif",
                    "tiff",
                    "bmp",
                    "psd",
                    "svg",
                    "pdf",
                    "ai",
                    "eps",
                    "txt",
                    "docx",
                    "rtf",
                    "md",
                    "markdown",
                    "xlsx",
                    "xls",
                    "ods",
                    "idml",
                    "designcraft",
                    "mp4",
                    "m4v",
                    "mov",
                    "webm",
                    "mp3",
                    "m4a",
                    "wav",
                    "ogg",
                ],
            },
            OpenFilter { name: "Graphics", extensions: GRAPHICS },
            OpenFilter { name: "Text (Word, RTF, plain, Excel, ODS)", extensions: &["docx", "rtf", "txt", "md", "markdown", "xlsx", "xls", "ods"] },
            OpenFilter { name: "Video and sound", extensions: &["mp4", "m4v", "mov", "webm", "mp3", "m4a", "wav", "ogg"] },
        ],
        // A document the Book panel adds, or a document to load styles from: a book is not one.
        "document" | "styles" => &[
            OpenFilter { name: "DesignCraft, IDML or InDesign", extensions: &["designcraft", "idml", "indd", "indt"] },
            OpenFilter { name: "DesignCraft", extensions: &["designcraft"] },
            OpenFilter { name: "InDesign Markup (IDML)", extensions: &["idml"] },
            OpenFilter { name: "InDesign document or template (INDD, INDT)", extensions: &["indd", "indt"] },
            OpenFilter { name: "All files", extensions: &[ALL_FILES] },
        ],
        _ => &[
            OpenFilter { name: "DesignCraft, Book, IDML or InDesign", extensions: &["designcraft", "dcbook", "idml", "indd", "indt"] },
            OpenFilter { name: "DesignCraft", extensions: &["designcraft"] },
            OpenFilter { name: "Book", extensions: &["dcbook"] },
            OpenFilter { name: "InDesign Markup (IDML)", extensions: &["idml"] },
            OpenFilter { name: "InDesign document or template (INDD, INDT)", extensions: &["indd", "indt"] },
            // Files saved without an extension; `file.open` tells the formats apart by content.
            OpenFilter { name: "All files", extensions: &[ALL_FILES] },
        ],
    }
}

/// The "All files" pattern. The macOS panel merges every filter into one list of allowed types,
/// which takes type identifiers as well as extensions: `public.data` admits any file.
#[cfg(not(target_arch = "wasm32"))]
const ALL_FILES: &str = if cfg!(target_os = "macos") { "public.data" } else { "*" };

/// The extension of the file name a save dialog suggests (`Brochure.designcraft`), if it has one.
/// The dialog filters on it, so the macOS and Windows dialogs add it to a name typed without it.
#[cfg(not(target_arch = "wasm32"))]
fn suggested_extension(name: &str) -> Option<&str> {
    std::path::Path::new(name).extension().and_then(std::ffi::OsStr::to_str).filter(|e| !e.is_empty() && !e.contains(char::is_whitespace))
}

/// The file a save dialog's answer writes: `picked` with the suggested extension added when it has
/// none (Linux dialogs don't add it). A document keeps a typed `.idml` or `.designcraft` (its
/// extension decides the format `file.save` writes) and otherwise gets the suggested one, so
/// "Issue 3.1" saves as "Issue 3.1.idml" with IDML chosen (Preferences › Save documents as).
#[cfg(not(target_arch = "wasm32"))]
fn picked_save_path(picked: std::path::PathBuf, ext: Option<&str>) -> std::path::PathBuf {
    let Some(ext) = ext else { return picked };
    if ext.eq_ignore_ascii_case("designcraft") || ext.eq_ignore_ascii_case("idml") {
        if picked.file_name().is_none() {
            return picked;
        }
        return crate::menus::run::with_save_extension(&picked.to_string_lossy(), ext).into();
    }
    if picked.extension().is_some() {
        return picked;
    }
    with_extension_added(picked, ext)
}

/// The file a save dialog for several `formats` writes when its answer says that `format` was picked, each an extension. A
/// name that ends as another of them keeps it, but not the ending `suggested`, which the dialog put there itself; anything
/// else after a dot belongs to the name ("Issue 3.1").
#[cfg(not(target_arch = "wasm32"))]
fn picked_format_path(picked: std::path::PathBuf, suggested: Option<&str>, format: &str, formats: &[String]) -> std::path::PathBuf {
    let ends = |ext: &str| picked.extension().is_some_and(|own| own.eq_ignore_ascii_case(ext));
    if ends(format) {
        return picked;
    }
    if suggested.is_some_and(ends) {
        return picked.with_extension(format);
    }
    if formats.iter().any(|other| ends(other)) {
        return picked;
    }
    with_extension_added(picked, format)
}

#[cfg(not(target_arch = "wasm32"))]
fn with_extension_added(picked: std::path::PathBuf, ext: &str) -> std::path::PathBuf {
    if picked.file_name().is_none() {
        return picked;
    }
    let mut s = picked.into_os_string();
    s.push(".");
    s.push(ext);
    s.into()
}

/// The folder a save dialog starts in and the name it suggests. A suggestion with a folder in
/// front (the document's, or the last one used) starts there while that folder still exists;
/// otherwise the system picks.
#[cfg(not(target_arch = "wasm32"))]
fn save_dialog_start(suggested: &str) -> (Option<std::path::PathBuf>, String) {
    let path = std::path::Path::new(suggested);
    let name = path.file_name().map_or_else(|| suggested.to_string(), |n| n.to_string_lossy().to_string());
    let folder = path.parent().filter(|f| !f.as_os_str().is_empty() && f.is_dir()).map(std::path::Path::to_path_buf);
    (folder, name)
}

#[cfg(test)]
pub(crate) mod testing {
    use craft_dialogs::{Answer, Kind, MessageResult, Request};

    use super::DesignApp;

    /// No window: dialogs answered by an override need none.
    pub(crate) struct NoWindow;

    impl raw_window_handle::HasWindowHandle for NoWindow {
        fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }

    impl raw_window_handle::HasDisplayHandle for NoWindow {
        fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }

    /// Every file dialog answers `path` (`None`: Cancel) as its panel does, a Save with `Saved`; every message box
    /// answers Yes.
    pub(crate) fn answer_with(path: Option<String>) -> impl FnMut(&Request) -> Answer + 'static {
        move |request| match (request, &path) {
            (Request::Message(_), _) => Answer::Message(MessageResult::Yes),
            (Request::File(dialog), Some(path)) if dialog.kind == Kind::Save => Answer::Saved { path: path.into(), filter: None },
            (Request::File(_), Some(path)) => Answer::Paths(vec![path.into()]),
            (Request::File(_), None) => Answer::Cancelled,
        }
    }

    impl DesignApp {
        /// From now on, `answer` answers every dialog instead of a native one.
        pub(crate) fn answer_dialogs(&mut self, answer: impl FnMut(&Request) -> Answer + 'static) {
            self.file_dialogs.set_override(Some(Box::new(answer)));
        }

        /// Shows the dialogs asked for (the override answers them) and runs their answers, until
        /// none is left: what the frames after the asking one do.
        pub(crate) fn settle_dialogs(&mut self) {
            for _ in 0..8 {
                self.show_file_dialogs(None::<&NoWindow>);
                self.handle_file_dialog_answers();
                if !self.file_dialogs.is_open() && self.file_dialogs.queued() == 0 {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::testing::{NoWindow, answer_with};
    use super::{ALL_FILES, open_filters, picked_save_path, save_dialog_start, suggested_extension};

    /// Export PDF closes its dialog and asks where to save. On Windows the dialog's window keeps the main window disabled
    /// until egui drops it, and a native dialog opened before then can leave the main window disabled for good.
    #[test]
    fn a_save_dialog_waits_until_the_window_of_the_dialog_that_asked_has_gone() {
        use crate::app::file_dialogs::Bound;
        use crate::dialogs::Dialog;
        let shown = std::rc::Rc::new(std::cell::Cell::new(false));
        let mut app = crate::DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        let (saw, mut cancel) = (shown.clone(), answer_with(None));
        app.answer_dialogs(move |request| {
            saw.set(true);
            cancel(request)
        });
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let _ = app.dialog_wake.set(ctx.clone());
        let ask = |app: &mut crate::DesignApp| app.ask_save("Export.pdf", Bound::App, |_, _| Ok(serde_json::Value::Null)).unwrap();
        let window = |id: &str| egui::ViewportId::from_hash_of(id);
        // One frame, whose ui runs twice, as after `request_discard`: the open dialog shows its window, `act` runs, and the
        // host's call ends each run. Returns the windows egui keeps after the frame.
        let frame = |app: &mut crate::DesignApp, act: &dyn Fn(&mut crate::DesignApp)| -> Vec<egui::ViewportId> {
            let mut runs = 0;
            let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                if let Some(d) = &app.ui.dialog {
                    ui.ctx().show_viewport_deferred(window(&d.id), egui::ViewportBuilder::default(), |_, _| {});
                }
                if runs == 0 {
                    act(app);
                    ui.ctx().request_discard("a second run in the frame");
                }
                runs += 1;
                app.show_file_dialogs(None::<&NoWindow>);
            });
            let windows = out.viewport_output.keys().copied().collect();
            out.drop_without_applying_deltas();
            assert_eq!(runs, 2, "the frame's ui ran twice");
            app.handle_file_dialog_answers();
            windows
        };
        let open = |id: &'static str| move |app: &mut crate::DesignApp| app.ui.dialog = Some(Dialog::new(id, serde_json::json!({})));

        for next in [None, Some("other")] {
            for _ in 0..4 {
                frame(&mut app, &open("asks"));
            }
            frame(&mut app, &|app| {
                ask(app);
            });
            assert!(shown.replace(false), "a dialog that stays open gets its file dialog at once");

            let mut windows = frame(&mut app, &|app| {
                app.ui.dialog = next.map(|id| Dialog::new(id, serde_json::json!({})));
                ask(app);
            });
            assert!(!shown.get() && windows.contains(&window("asks")), "the frame the dialog closes in still has its window");
            for _ in 0..5 {
                let had_window = windows.contains(&window("asks"));
                windows = frame(&mut app, &|_| {});
                assert!(!(shown.get() && had_window), "the save dialog showed before the window went (then: {next:?})");
            }
            assert!(shown.replace(false), "with the window gone, the save dialog shows (then: {next:?})");
        }
    }

    #[test]
    fn relink_open_dialog_lists_graphics() {
        let exts: Vec<&str> = open_filters("relink").iter().flat_map(|filter| filter.extensions.iter().copied()).collect();
        for ext in ["png", "jpg", "tif", "psd", "svg", "pdf", "ai", "eps"] {
            assert!(exts.contains(&ext), "{ext} is missing from the relink dialog: {exts:?}");
        }
        assert!(!exts.contains(&"designcraft") && !exts.contains(&"idml"));
    }

    #[test]
    fn data_merge_open_dialog_lists_table_extensions() {
        let exts: Vec<&str> = open_filters("dataMerge").iter().flat_map(|filter| filter.extensions.iter().copied()).collect();
        for ext in ["csv", "tsv", "tab", "txt", "xlsx"] {
            assert!(exts.contains(&ext), "{ext} is missing from the dataMerge dialog: {exts:?}");
        }
        assert!(!exts.iter().any(|ext| *ext == "designcraft" || *ext == "idml"), "dataMerge must not fall through to the document filters: {exts:?}");
        let place = open_filters("place");
        assert!(place.len() > 1, "the place dialog keeps a filter for each kind of file");
        assert!(place.iter().any(|filter| filter.extensions.contains(&"png")));
        assert!(place.first().is_some_and(|filter| filter.extensions.contains(&"ods")), "ods is missing from the first Place filter");
        assert!(
            place.iter().find(|filter| filter.name.starts_with("Text")).is_some_and(|filter| filter.extensions.contains(&"ods")),
            "ods is missing from the Text Place filter"
        );
        assert!(place.first().is_some_and(|filter| filter.extensions.contains(&"xls")));
        assert!(place.iter().any(|filter| filter.name.contains("Excel") && filter.extensions.contains(&"xls")));
        let documents = open_filters("");
        for ext in ["designcraft", "idml", "indd", "indt"] {
            assert!(documents.first().is_some_and(|filter| filter.extensions.contains(&ext)), "{ext} is missing from the first Open filter");
        }
        assert!(documents.last().is_some_and(|filter| filter.extensions == [ALL_FILES]), "files without an extension can be picked");
    }

    /// The Book panel's Add Document and Load Styles take a document, never a book file, which
    /// only File › Open lists.
    #[test]
    fn document_pickers_other_than_open_leave_out_book_files() {
        let lists_books = |purpose: &str| open_filters(purpose).iter().any(|filter| filter.extensions.contains(&"dcbook"));
        assert!(lists_books("open"), "File › Open lists book files");
        for purpose in ["document", "styles"] {
            assert!(!lists_books(purpose), "{purpose} lists book files");
            assert!(open_filters(purpose).iter().any(|filter| filter.extensions.contains(&"designcraft")), "{purpose} lists documents");
        }
    }

    #[test]
    fn save_dialog_answers_get_the_suggested_extension() {
        let save = |picked: &str, name: &str| picked_save_path(PathBuf::from(picked), suggested_extension(name));
        assert_eq!(save("/d/Brochure", "Untitled.designcraft"), PathBuf::from("/d/Brochure.designcraft"));
        assert_eq!(save("/d/Brochure.idml", "Untitled.designcraft"), PathBuf::from("/d/Brochure.idml"), "a typed .idml is written as IDML");
        assert_eq!(save("/d/Brochure.designcraft", "Untitled.designcraft"), PathBuf::from("/d/Brochure.designcraft"));
        assert_eq!(save("/d/Brochure", "Untitled.pdf"), PathBuf::from("/d/Brochure.pdf"));
        assert_eq!(save("/d/Brochure.txt", "Untitled.rtf"), PathBuf::from("/d/Brochure.txt"), "another export format is kept");
        assert_eq!(save("/d/Package", "Untitled 1.2 Folder"), PathBuf::from("/d/Package"), "a folder has no extension");
    }

    /// Save Report writes the format picked in the Save panel, whose answer may be a name without its extension; a name that
    /// ends as another format says which one is wanted.
    #[test]
    fn a_report_is_saved_in_the_format_picked() {
        let (text, pdf) = (Some(0), Some(1));
        for (suggested, answered, filter, written) in [
            ("txt", "report", pdf, "report.pdf"),
            ("txt", "report", text, "report.txt"),
            ("txt", "report", None, "report.txt"),
            ("txt", "report", Some(9), "report.txt"),
            ("pdf", "report", text, "report.txt"),
            ("pdf", "report", None, "report.pdf"),
            ("txt", "report 1.2", pdf, "report 1.2.pdf"),
            ("txt", "report.txt", pdf, "report.pdf"),
            ("txt", "report.PDF", text, "report.PDF"),
            ("txt", "report.pdf", None, "report.pdf"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
            app.services.write = Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string())));
            let path = dir.path().join(answered);
            app.answer_dialogs(move |_| craft_dialogs::Answer::Saved { path: path.clone(), filter });
            app.run("file.new", serde_json::json!({})).unwrap();
            app.run(crate::panels::preflight::REPORT_COMMAND, serde_json::json!({"format": suggested})).unwrap();
            app.settle_dialogs();
            let case = format!("{answered}, {filter:?} picked, {suggested} suggested");
            let files: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|file| file.unwrap().file_name()).collect();
            assert_eq!(files, [written], "{case}");
            let bytes = std::fs::read(dir.path().join(written)).unwrap();
            assert_eq!(bytes.starts_with(b"%PDF"), written.to_lowercase().ends_with("pdf"), "{case}");
        }
    }

    /// #1653: the save dialog opens in the folder the suggestion names, unless it is gone.
    #[test]
    fn save_dialog_starts_in_the_suggested_folder_while_it_exists() {
        let folder = std::env::temp_dir();
        let suggested = folder.join("Brochure.pdf");
        assert_eq!(save_dialog_start(&suggested.to_string_lossy()), (Some(folder.clone()), "Brochure.pdf".to_string()));
        let gone = folder.join(format!("designcraft-gone-{}", std::process::id())).join("Brochure.pdf");
        assert_eq!(save_dialog_start(&gone.to_string_lossy()), (None, "Brochure.pdf".to_string()), "a folder deleted since: the system's own");
        assert_eq!(save_dialog_start("Untitled 1.2 Folder"), (None, "Untitled 1.2 Folder".to_string()), "a bare name: the system's own");
    }

    /// Place, Graphic Cell and Choose Image share the Place dialog, but each keeps its own
    /// request, as does Place asked for another document; Place asked again for the same one
    /// doesn't queue a second dialog.
    #[test]
    fn different_askers_and_documents_queue_their_own_dialogs() {
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.answer_dialogs(answer_with(None));
        app.run("file.new", serde_json::json!({})).unwrap();
        app.run("app.placeDialog", serde_json::json!({})).unwrap();
        app.run("app.graphicCell", serde_json::json!({})).unwrap();
        assert_eq!(app.file_dialogs.queued(), 2);
        app.run("file.new", serde_json::json!({})).unwrap();
        app.run("app.placeDialog", serde_json::json!({})).unwrap();
        assert_eq!(app.file_dialogs.queued(), 3);
        app.run("app.placeDialog", serde_json::json!({})).unwrap();
        assert_eq!(app.file_dialogs.queued(), 3);
    }

    /// An answer that arrives while an egui dialog opened since is up (Preferences, an
    /// unsaved-changes question) waits for it to close instead of replacing it.
    #[test]
    fn an_answer_waits_for_a_dialog_opened_after_the_asking() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Held.designcraft");
        let mut source = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        source.run("file.new", serde_json::json!({})).unwrap();
        source.run("file.saveAs", serde_json::json!({"path": path.to_string_lossy()})).unwrap();

        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.answer_dialogs(answer_with(Some(path.to_string_lossy().to_string())));
        app.run("app.openDialog", serde_json::json!({})).unwrap();
        app.ui.dialog = Some(crate::dialogs::Dialog::new("preferences", serde_json::json!({})));
        app.settle_dialogs();
        assert!(app.session.documents().is_empty(), "the answer waits");
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("preferences"));
        assert!(app.file_dialogs_pending(), "Quit still sees the answer coming");
        app.ui.dialog = None;
        app.handle_file_dialog_answers();
        assert_eq!(app.session.documents().len(), 1);
        assert!(!app.file_dialogs_pending());
    }

    /// File › Save As without a path writes the document where the Save panel says, on the frame its answer arrives.
    #[test]
    fn save_as_without_a_path_saves_where_the_save_panel_answers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Saved.designcraft");
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.answer_dialogs(answer_with(Some(path.to_string_lossy().to_string())));
        app.run("file.new", serde_json::json!({})).unwrap();
        app.run("app.saveDialog", serde_json::json!({})).unwrap();
        assert!(!path.exists(), "nothing is written before the panel has answered");
        app.settle_dialogs();
        assert!(path.exists(), "the document is written to the chosen file");
        assert_eq!(app.session.active().and_then(|d| d.path.clone()).map(PathBuf::from), Some(path));
    }

    /// A Save panel's path that isn't Unicode text can't reach the engine unchanged: nothing is written, the
    /// document keeps no file, and the status line says why.
    #[cfg(unix)]
    #[test]
    fn a_save_panel_path_that_is_not_unicode_writes_nothing() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(std::ffi::OsStr::from_bytes(b"Sav\xffed.designcraft"));
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.answer_dialogs(move |request| match request {
            craft_dialogs::Request::File(_) => craft_dialogs::Answer::Saved { path: path.clone(), filter: None },
            craft_dialogs::Request::Message(_) => craft_dialogs::Answer::Message(craft_dialogs::MessageResult::Yes),
        });
        app.run("file.new", serde_json::json!({})).unwrap();
        app.run("app.saveDialog", serde_json::json!({})).unwrap();
        app.settle_dialogs();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "no file under another name");
        assert_eq!(app.session.active().and_then(|d| d.path.clone()), None);
        assert!(!app.ui.status.is_empty(), "the status line says the save did not happen");
        assert!(!app.file_dialogs_pending());
    }

    /// File › Open without a path asks and returns at once; the document opens on a later frame,
    /// when the dialog's answer arrives. The frame never waits for the dialog.
    #[test]
    fn file_open_without_a_path_opens_the_chosen_document_when_the_dialog_answers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Chosen.designcraft");
        let mut source = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        source.run("file.new", serde_json::json!({})).unwrap();
        source.run("file.saveAs", serde_json::json!({"path": path.to_string_lossy()})).unwrap();

        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.answer_dialogs(answer_with(Some(path.to_string_lossy().to_string())));
        app.run("app.openDialog", serde_json::json!({})).unwrap();
        assert!(app.session.documents().is_empty(), "nothing opens before the dialog has answered");
        // Asking again while the dialog is up doesn't queue a second one.
        app.run("app.openDialog", serde_json::json!({})).unwrap();
        assert_eq!(app.file_dialogs.queued(), 1);
        app.settle_dialogs();
        assert_eq!(app.session.documents().len(), 1, "the chosen document opened once");
        assert_eq!(app.session.active().and_then(|d| d.path.clone()).map(PathBuf::from), Some(path));
    }
}
