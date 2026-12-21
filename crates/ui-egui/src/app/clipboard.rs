#[cfg(not(target_arch = "wasm32"))]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use designcraft_engine::clipboard::{ClipSnapshot, OBJECTS_MIME, OwnCopy, PRIVATE_MIME};
use designcraft_engine::cmd::ClipboardFormats;

use super::{DesignApp, Value, canvas, json};
use crate::services::{CLIPBOARD_WAIT, ClipboardImage};

/// What Paste takes from the system clipboard.
pub(super) enum Pasted {
    /// The command's params, with the clipboard's text when it has some, and the names of what
    /// objects pasted from another Craft app lost on the way ("gradient shape").
    Params { params: Value, dropped: Vec<String> },
    /// An image, pasted as a placed image instead.
    Image(ClipboardImage),
    /// The clipboard holds another app's copy that nothing here can paste: Paste doesn't fall back
    /// on a copy made here before it ([`DesignApp::nothing_to_paste`]).
    Nothing,
}

/// A copy's rendered clipboard formats, being made on a worker thread. Dropping it (a later copy
/// replaces it) stops the rendering.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Copying {
    made: std::sync::mpsc::Receiver<ClipboardFormats>,
    own: OwnCopy,
    stop: Arc<AtomicBool>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Copying {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The object flavours Paste reads, best first.
const OBJECT_FLAVOURS: &[&str] = &[PRIVATE_MIME, OBJECTS_MIME];
/// Another application's formatted copy as HTML (a spreadsheet's or word processor's table).
const HTML_FLAVOUR: &[&str] = &["text/html"];

/// Text that is only the address of a file or a web page: what a browser puts beside a copied
/// image. Paste prefers the image to such text.
fn is_bare_address(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && !t.contains(char::is_whitespace)
        && ["http://", "https://", "file://", "data:image/"]
            .iter()
            .any(|scheme| t.get(..scheme.len()).is_some_and(|s| s.eq_ignore_ascii_case(scheme)))
}

impl DesignApp {
    /// Paste from the system clipboard. Paste, Paste in Place and Paste Into with no insertion
    /// point take objects, best first: the copy made in this process while the clipboard still
    /// holds it, another DesignCraft's copy, another Craft app's (craft-objects). Each becomes the
    /// session's clipboard for the command. Otherwise Paste reads the clipboard's text here when
    /// the paste keys didn't bring it (a menu); with no insertion point, SVG pastes as paths, text
    /// becomes a new text frame centered in the view, and an image (when there is no text, or the
    /// text is only an address) becomes a placed image. At an insertion point, Paste, Paste in
    /// Place and Paste Into take the objects copied here as anchored objects, the text copied here
    /// while the clipboard still holds it, and formatted text from another Craft app. With
    /// Clipboard Handling set to text only, another Craft app's formatted text is not read. At a
    /// caret in a table cell, tab-separated text fills the cells from that cell, so another Craft
    /// app's copy is not read beside it. With cells selected, Paste reads no objects from the
    /// clipboard, only its text, which fills them; with no text there, the objects copied here are
    /// anchored at the cell selection's insertion point, as at a caret. At a caret outside table
    /// cells, Paste of tab-separated text also takes the HTML beside it: another application's
    /// table, which the engine pastes as a table.
    pub(super) fn with_system_clipboard(&mut self, id: &str, mut params: Value) -> Pasted {
        // Change to's clipboard codes (^c ^C ~c ~C) insert the system clipboard's text.
        if id == "find.change" {
            let uses_clipboard =
                params.get("change").and_then(Value::as_str).is_some_and(|c| ["^c", "^C", "~c", "~C"].iter().any(|code| c.contains(code)));
            // A clipboard that holds no text passes as empty, so a text copy made here that another
            // application has since replaced is not inserted.
            if uses_clipboard
                && params.get("clipboard").is_none()
                && let Some(read) = self.services.clipboard_text.as_mut()
                && let Some(o) = params.as_object_mut()
            {
                o.insert("clipboard".into(), Value::String(read().unwrap_or_default()));
            }
            return Pasted::Params { params, dropped: Vec::new() };
        }
        let started = web_time::Instant::now();
        let typing = self.session.active().is_some_and(|d| d.selection.text.is_some());
        // Paste Before and Paste After refuse once another app has copied since the rows or
        // columns were copied here.
        if matches!(id, "table.pasteBefore" | "table.pasteAfter") {
            self.clipboard_is_elsewhere();
            return Pasted::Params { params, dropped: Vec::new() };
        }
        let cells = self.session.active().is_some_and(|d| d.selection.cells.is_some());
        let in_cell = self.session.active().is_some_and(|d| d.selection.text.is_some_and(|t| t.cell.is_some()));
        // An insertion point in a table cell (footnote text is addressed as a cell too).
        let cell_caret = self
            .session
            .active()
            .is_some_and(|d| d.selection.text.is_some_and(|t| t.is_caret() && t.cell.is_some_and(|c| c.footnote_id().is_none())));
        let text_only = self.session.prefs.paste_from_other_apps == designcraft_engine::PasteFrom::TextOnly;
        // Whether copies made elsewhere (another DesignCraft, another Craft app) are read too.
        let elsewhere = match id {
            "edit.paste" | "edit.pasteInPlace" | "edit.pasteInto" => true,
            "edit.pasteWithoutFormatting" if typing => false,
            _ => return Pasted::Params { params, dropped: Vec::new() },
        };
        let left = || CLIPBOARD_WAIT.saturating_sub(started.elapsed());
        // The copied objects themselves, not their text, PDF or picture. Selected cells take text.
        let own_objects = !cells && self.take_own_copy();
        let own_text = !own_objects && elsewhere && typing && self.own_text_copy();
        let dropped = if own_objects {
            Some(Vec::new())
        } else if !elsewhere || own_text || cells {
            // With cells selected the clipboard's text fills them.
            None
        } else if typing {
            // At a caret in a cell, tab-separated text fills the cells (the engine's rule), ahead of
            // another Craft app's copy; another DesignCraft's copy is still read.
            if cell_caret
                && params.get("text").is_none()
                && let Some(text) = self.services.clipboard_text.as_mut().and_then(|f| f()).filter(|t| !t.is_empty())
                && let Some(o) = params.as_object_mut()
            {
                o.insert("text".into(), Value::String(text));
            }
            let tabbed = cell_caret && params.get("text").and_then(Value::as_str).is_some_and(|t| t.contains('\t'));
            self.take_objects_at_caret(text_only || tabbed, left()).then(Vec::new)
        } else {
            self.take_objects_from_elsewhere(left())
        };
        // At a caret, no object source was found: the session's object copy is stale. Drop it so
        // Paste Into with a named frame cannot paste it. Where the clipboard's owner cannot be read
        // (the web), keep it. With cells selected no object source was looked for, so it stays.
        if typing && !cells && dropped.is_none() && self.services.clipboard_own.is_some() {
            self.session.clipboard = None;
        }
        if let Some(dropped) = dropped {
            if let Some(o) = params.as_object_mut() {
                o.remove("text");
            }
            return Pasted::Params { params, dropped };
        }
        // With no insertion point Paste in Place and Paste Into only take objects. At an insertion
        // point they read the clipboard as Paste does, including another app's text.
        if elsewhere && id != "edit.paste" && !typing {
            if self.clipboard_is_elsewhere() {
                return Pasted::Nothing;
            }
            return Pasted::Params { params, dropped: Vec::new() };
        }
        // Empty text counts as no text, so an image beside it still pastes.
        if params.get("text").is_none()
            && let Some(text) = self.services.clipboard_text.as_mut().and_then(|f| f()).filter(|t| !t.is_empty())
            && let Some(o) = params.as_object_mut()
        {
            o.insert("text".into(), Value::String(text));
        }
        // Another application's table: HTML beside tab-separated lines, pasted at a caret outside cells.
        if id == "edit.paste"
            && typing
            && !in_cell
            && !own_text
            && !text_only
            && params.get("text").and_then(Value::as_str).is_some_and(|t| t.contains('\t') && t.contains('\n'))
            && let Some((_, html)) = self.services.clipboard_objects.as_mut().and_then(|read| read(HTML_FLAVOUR, left()))
            && let Some(o) = params.as_object_mut()
        {
            o.insert("html".into(), Value::String(String::from_utf8_lossy(&html).into_owned()));
        }
        // Web: the text is still what the last object copy wrote, so Paste pastes those objects.
        // With cells selected the text fills them instead.
        #[cfg(target_arch = "wasm32")]
        if !cells
            && self.session.text_clipboard.is_none()
            && self.session.clipboard.is_some()
            && let Some(copied) = &self.object_clip_text
            && params.get("text").and_then(Value::as_str).is_some_and(|t| t.replace("\r\n", "\n") == copied.replace("\r\n", "\n"))
            && let Some(o) = params.as_object_mut()
        {
            o.remove("text");
        }
        // SVG under its own type beats the text beside it: it pastes as paths (the markup takes the
        // text's place). One wait covers all of Paste's clipboard reads.
        if !typing
            && id == "edit.paste"
            && let Some(svg) = self.services.clipboard_svg.as_mut().and_then(|f| f(left()))
            && let Some(o) = params.as_object_mut()
        {
            o.insert("text".into(), Value::String(svg));
        }
        // A PDF or EPS, else a bitmap or copied files, when there is no text or only an address:
        // word processors put a PDF beside the text they copy, and that text pastes as text.
        let text = params.get("text").and_then(Value::as_str);
        if !typing
            && text.is_none_or(|t| t.trim().is_empty() || is_bare_address(t))
            && let Some(image) = self.services.clipboard_image.as_mut().and_then(|f| f(left()))
        {
            return Pasted::Image(image);
        }
        if !typing
            && params.get("text").and_then(Value::as_str).is_some_and(|t| !t.is_empty())
            && let Some((spread, at)) = canvas::view_centre(self)
            && let Ok(spread) = serde_json::to_value(spread)
            && let Some(o) = params.as_object_mut()
        {
            o.entry("spread").or_insert(spread);
            o.entry("at").or_insert(json!([at.x, at.y]));
        }
        if params.get("text").and_then(Value::as_str).is_none_or(str::is_empty) && self.clipboard_is_elsewhere() {
            return Pasted::Nothing;
        }
        Pasted::Params { params, dropped: Vec::new() }
    }

    /// Whether the system clipboard holds no copy made in this process, so the session's
    /// clipboards hold copies it has replaced since. `false` where that can't be told (the web).
    /// When it holds another app's copy, the copied rows or columns are dropped: Paste Before and
    /// Paste After would otherwise paste a copy the user has replaced.
    fn clipboard_is_elsewhere(&mut self) -> bool {
        let elsewhere = self.services.clipboard_own.as_mut().is_some_and(|own| own().is_none());
        if elsewhere {
            self.session.copied_tracks = None;
        }
        elsewhere
    }

    /// Paste found nothing on the clipboard it can paste: say so on the status line, and aloud,
    /// as the refusal happens away from the keyboard focus.
    pub(super) fn nothing_to_paste(&mut self) -> Result<Value, String> {
        let e = crate::i18n::tr(&self.ui.language, "The clipboard holds nothing DesignCraft can paste.").to_string();
        self.status(e.clone());
        self.ui.status_announce = Some(e.clone());
        Err(e)
    }

    /// The objects copied last in this process become the session's clipboard while the system
    /// clipboard still holds their copy: nothing was copied since, here or in another app.
    fn take_own_copy(&mut self) -> bool {
        let Some(OwnCopy::Objects(snapshot)) = self.services.clipboard_own.as_mut().and_then(|own| own()) else { return false };
        self.session.clipboard = Some(ClipSnapshot::clone(&snapshot));
        self.session.text_clipboard = None;
        self.session.copied_tracks = None;
        true
    }

    /// Whether the clipboard still holds the session's text clipboard as this process copied it.
    /// A paste at the insertion point then takes it, with everything it keeps, rather than the
    /// objects the copy adds for other apps (a table's).
    fn own_text_copy(&mut self) -> bool {
        let Some(slice) = self.session.text_clipboard.as_ref().map(|(slice, _, _)| slice.clone()) else { return false };
        if self.clipboard_holds(&OwnCopy::Text(slice)) {
            return true;
        }
        // Only where the system clipboard's owner can be read: the web cannot tell, so it keeps the copy.
        if self.services.clipboard_own.is_some() {
            self.session.text_clipboard = None;
        }
        false
    }

    /// Whether the system clipboard still holds the copy `own` made in this process.
    fn clipboard_holds(&mut self, own: &OwnCopy) -> bool {
        self.services.clipboard_own.as_mut().and_then(|held| held()).is_some_and(|held| held.is(own))
    }

    /// The first of `flavours` on the clipboard that `take` makes something of, read within
    /// `wait`: DesignCraft's own flavour (`take` gets `true`), else craft-objects. A flavour that
    /// can't be read leaves the next one to try.
    fn read_objects<T>(
        &mut self,
        mut flavours: &'static [&'static str],
        wait: std::time::Duration,
        mut take: impl FnMut(bool, &[u8]) -> Option<T>,
    ) -> Option<T> {
        let started = web_time::Instant::now();
        loop {
            let read = self.services.clipboard_objects.as_mut()?;
            let (mime, bytes) = read(flavours, wait.saturating_sub(started.elapsed()))?;
            let private = mime.eq_ignore_ascii_case(PRIVATE_MIME);
            if let Some(taken) = take(private, &bytes) {
                return Some(taken);
            }
            if !private {
                return None;
            }
            flavours = flavours.get(1..).filter(|rest| !rest.is_empty())?;
        }
    }

    /// Objects another DesignCraft or another Craft app copied become the session's clipboard,
    /// read within `wait`. → what the paste loses, when one was read.
    fn take_objects_from_elsewhere(&mut self, wait: std::time::Duration) -> Option<Vec<String>> {
        let (snapshot, dropped) = self.read_objects(OBJECT_FLAVOURS, wait, |private, bytes| {
            let decoded = if private {
                designcraft_engine::clipboard::decode_private(bytes).map(|snapshot| (snapshot, Vec::new()))
            } else {
                designcraft_engine::clipboard::decode_objects(bytes)
            };
            decoded
                .map_err(|e| log::warn!("paste: the clipboard's {} could not be read: {e}", if private { PRIVATE_MIME } else { OBJECTS_MIME }))
                .ok()
        })?;
        self.session.clipboard = Some(snapshot);
        self.session.text_clipboard = None;
        self.session.copied_tracks = None;
        Some(dropped)
    }

    /// What another process copied, read within `wait`, for a paste at the insertion point: the
    /// objects another DesignCraft copied become the session's clipboard (they paste as anchored
    /// objects, as the objects copied here do), else another Craft app's formatted text becomes the
    /// session's text clipboard, unless `own_only` leaves it unread.
    fn take_objects_at_caret(&mut self, own_only: bool, wait: std::time::Duration) -> bool {
        enum AtCaret {
            Objects(ClipSnapshot),
            Text(designcraft_engine::clipboard::TextClip),
        }
        let flavours = if own_only { &OBJECT_FLAVOURS[..1] } else { OBJECT_FLAVOURS };
        let taken = self.read_objects(flavours, wait, |private, bytes| {
            if private {
                designcraft_engine::clipboard::decode_private(bytes)
                    .map_err(|e| log::warn!("paste: the clipboard's {PRIVATE_MIME} could not be read: {e}"))
                    .ok()
                    .map(AtCaret::Objects)
            } else {
                designcraft_engine::clipboard::text_from_objects_bundle(bytes).map(AtCaret::Text)
            }
        });
        match taken {
            Some(AtCaret::Objects(snapshot)) => {
                self.session.clipboard = Some(snapshot);
                self.session.text_clipboard = None;
            }
            Some(AtCaret::Text(text)) => {
                self.session.text_clipboard = Some(text);
                self.session.clipboard = None;
            }
            None => return false,
        }
        self.session.copied_tracks = None;
        true
    }

    /// Put what `edit.copy` or `edit.cut` copied (`copied`, the command's result) on the system
    /// clipboard at once: copied text, or copied objects with their snapshot in the flavours made
    /// without rendering (DesignCraft's own and the text). The rendered flavours (craft-objects,
    /// PDF, PNG) are made on a worker thread and written over that write when they arrive
    /// ([`Self::poll_copy`]), while the clipboard still holds it. A text copy of exactly one table
    /// is written again the same way with the table as objects.
    pub(super) fn copy_to_system_clipboard(&mut self, copied: &Value) {
        if self.services.clipboard_write.is_none() {
            return;
        }
        // A copy still being made is replaced by this one, and its rendering stops.
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.copying = None;
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.object_clip_text = None;
        }
        if let Some(text) = copied.get("text").and_then(Value::as_str) {
            let own = self.session.text_clipboard.as_ref().map(|(slice, _, _)| OwnCopy::Text(slice.clone()));
            let own = own.or_else(|| self.session.copied_tracks.as_ref().map(|c| OwnCopy::Tracks(c.table.clone())));
            self.write_clipboard(ClipboardFormats { text: Some(text.to_string()), ..Default::default() }, own.clone());
            // The web's clipboard takes text only.
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(own) = own
                && let Some(table) = designcraft_engine::cmd::copied_table(&self.session)
            {
                // Without a thread the table stays text: rendering it would hold up the UI.
                self.copy_on_worker(move |_| table.formats(), own);
            }
            return;
        }
        let Some(objects) = designcraft_engine::cmd::copied_objects(&self.session) else { return };
        // The web has no threads, and its clipboard takes text only. Objects without text leave
        // U+FFFC (object replacement character), which Paste reads back as the copied objects.
        #[cfg(target_arch = "wasm32")]
        {
            let text = objects.text().unwrap_or_else(|| '\u{FFFC}'.to_string());
            self.object_clip_text = Some(text.clone());
            self.write_clipboard(ClipboardFormats { text: Some(text), ..Default::default() }, None);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let snapshot = objects.snapshot();
            let own = OwnCopy::Objects(snapshot.clone());
            self.write_clipboard(ClipboardFormats::unrendered(&snapshot), Some(own.clone()));
            if !self.copy_on_worker(move |stop| objects.formats(stop), own.clone())
                && let Some(objects) = designcraft_engine::cmd::copied_objects(&self.session)
            {
                self.write_clipboard(objects.formats(&AtomicBool::default()), Some(own));
            }
        }
    }

    /// Make a copy's formats on a worker thread; they are written with `own` when they arrive
    /// ([`Self::poll_copy`]). `make` stops early once its flag is set: a later copy replaced this
    /// one. `false` when no thread could be started.
    #[cfg(not(target_arch = "wasm32"))]
    fn copy_on_worker(&mut self, make: impl FnOnce(&AtomicBool) -> ClipboardFormats + Send + 'static, own: OwnCopy) -> bool {
        let (send, made) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let wake = self.egui_ctx.clone();
        let spawned = std::thread::Builder::new().name("designcraft-copy".into()).spawn(move || {
            let formats = make(&stopped);
            // A later copy replaced this one: nobody to tell.
            if stopped.load(Ordering::Relaxed) {
                return;
            }
            let _ = send.send(formats);
            if let Some(ctx) = wake {
                ctx.request_repaint();
            }
        });
        match spawned {
            Ok(_) => {
                self.copying = Some(Copying { made, own, stop });
                true
            }
            Err(e) => {
                log::warn!("copying to the system clipboard without a thread: {e}");
                false
            }
        }
    }

    /// Write a copy's formats once the worker has made them.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn poll_copy(&mut self) {
        let Some(copying) = &self.copying else { return };
        match copying.made.try_recv() {
            Ok(formats) => {
                let own = copying.own.clone();
                self.copying = None;
                self.write_made(formats, own);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            // The worker was lost: the clipboard keeps what Copy wrote at once.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.copying = None,
        }
    }

    /// Wait for the copy's formats and write them (tests).
    #[cfg(test)]
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn finish_copy(&mut self) {
        if let Some(copying) = self.copying.take()
            && let Ok(formats) = copying.made.recv()
        {
            self.write_made(formats, copying.own.clone());
        }
    }

    /// Write the formats a worker made for the copy `own` over what Copy wrote at once, while the
    /// clipboard still holds that write, so a copy made since, here or in another app, stays.
    #[cfg(not(target_arch = "wasm32"))]
    fn write_made(&mut self, formats: ClipboardFormats, own: OwnCopy) {
        if self.clipboard_holds(&own) {
            self.write_clipboard(formats, Some(own));
        }
    }

    fn write_clipboard(&mut self, formats: ClipboardFormats, own: Option<OwnCopy>) {
        if let Some(write) = self.services.clipboard_write.as_mut() {
            write(formats, own);
        }
    }

    /// The status line's notice for a paste that lost something on the way: the features objects
    /// from another Craft app lost (`dropped`), and what SVG paste changed (`warnings`).
    pub(super) fn paste_notice(&mut self, dropped: &[String], warnings: Option<&Value>) {
        let mut notes = Vec::new();
        if !dropped.is_empty() {
            notes.push(crate::i18n::tr(&self.ui.language, "Pasted without: {features}").replace("{features}", &dropped.join(", ")));
        }
        notes.extend(warnings.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
        if !notes.is_empty() {
            self.status_announced(notes.join("; "));
        }
    }

    /// Paste an image from the system clipboard as a placed image (`edit.pasteImage`), centered
    /// in the view or in the selected empty frame. Text being edited takes no image. The picture
    /// of objects copied here (the paste keys deliver it when the copy has no text) pastes those
    /// objects instead.
    pub(crate) fn paste_clipboard_image(&mut self, image: ClipboardImage) -> Result<Value, String> {
        let user = !self.in_control && !self.control_input_frame.load(std::sync::atomic::Ordering::Relaxed);
        if user && self.take_own_copy() {
            return self.run("edit.paste", json!({}));
        }
        let typing = self.session.active().is_some_and(|d| d.selection.text.is_some());
        let file = if typing {
            Err("To paste the image, stop editing the text first (Esc).".to_string())
        } else {
            match image {
                ClipboardImage::Pixels { width, height, rgba } => {
                    designcraft_engine::cmd::pasted_png(width, height, rgba).map(|png| (png, designcraft_engine::cmd::PASTED_IMAGE_NAME.to_string()))
                }
                ClipboardImage::File { name, bytes } => Ok((bytes, name)),
            }
        };
        let (bytes, name) = match file {
            Ok(file) => file,
            Err(e) => {
                self.status(e.clone());
                return Err(e);
            }
        };
        let mut params = json!({"base64": designcraft_engine::cmd::base64_encode(&bytes), "name": name});
        if let Some((spread, at)) = canvas::view_centre(self)
            && let Ok(spread) = serde_json::to_value(spread)
            && let Some(o) = params.as_object_mut()
        {
            o.insert("spread".into(), spread);
            o.insert("at".into(), json!([at.x, at.y]));
        }
        self.run("edit.pasteImage", params)
    }

    /// Keep widget clipboard output private while a queued control event is running.
    pub(crate) fn install_clipboard_guard(&mut self, ctx: &egui::Context) {
        if self.clipboard_guard_installed {
            return;
        }
        let private = self.control_input_frame.clone();
        ctx.on_end_pass(
            "control clipboard",
            std::sync::Arc::new(move |ui| {
                if private.load(std::sync::atomic::Ordering::Relaxed) {
                    ui.ctx().output_mut(|o| {
                        o.commands.retain(|cmd| !matches!(cmd, egui::OutputCommand::CopyText(_) | egui::OutputCommand::CopyImage(_)))
                    });
                }
            }),
        );
        self.clipboard_guard_installed = true;
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    use designcraft_doc::ItemId;
    use serde_json::json;

    use super::{DesignApp, Value};
    use crate::test_clipboard::{FakeClipboard, fake_clipboard};

    const SVG: &str =
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50" width="100pt" height="50pt"><path d="M0,0 L100,50" stroke="#000"/></svg>"##;

    fn app_over(text: Option<&str>) -> (DesignApp, FakeClipboard) {
        let (clip, services) = fake_clipboard(text, None);
        let mut app = DesignApp::new(designcraft_engine::Session::new(), services);
        app.session.execute("file.new", &json!({})).unwrap();
        (app, clip)
    }

    /// A text frame and a placed image, copied, with every flavour written; their ids and the
    /// image's bytes.
    fn copied() -> (DesignApp, FakeClipboard, Vec<u64>, Vec<u8>) {
        let (mut app, clip) = app_over(None);
        let text = app.session.execute("frame.create", &json!({"rect": [72, 72, 272, 132], "content": "text", "text": "Copied words"})).unwrap();
        let png = designcraft_engine::cmd::pasted_png(4, 4, vec![200; 64]).unwrap();
        let pic = app
            .session
            .execute("file.place", &json!({"base64": designcraft_engine::cmd::base64_encode(&png), "name": "dot.png", "x": 72, "y": 200}))
            .unwrap();
        let ids = vec![text["id"].as_u64().unwrap(), pic["id"].as_u64().unwrap()];
        app.session.execute("selection.set", &json!({"ids": ids})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        assert!(clip.borrow().private.is_some(), "the copy's own flavour is written");
        (app, clip, ids, png)
    }

    fn pasted(r: &Value) -> Vec<u64> {
        r["ids"].as_array().unwrap().iter().map(|id| id.as_u64().unwrap()).collect()
    }

    /// Another DesignCraft process copied: the clipboard holds the flavours, and nothing marks the
    /// copy as this process's.
    fn as_if_from_another_process(app: &mut DesignApp, clip: &FakeClipboard) {
        clip.borrow_mut().own = None;
        app.session.clipboard = None;
    }

    #[test]
    fn paste_in_the_process_that_copied_takes_the_copy_itself() {
        let (mut app, clip, _, _) = copied();
        // The snapshot the clipboard holds, not what the session kept.
        app.session.clipboard = None;
        let r = app.run("edit.paste", json!({})).unwrap();
        assert_eq!(pasted(&r).len(), 2, "{r}");
        assert_eq!(clip.borrow().object_reads, 0, "no flavour is read");
    }

    #[test]
    fn paste_of_another_designcraft_process_copy_reads_its_own_flavour() {
        let (mut app, clip, copied, png) = copied();
        as_if_from_another_process(&mut app, &clip);
        let r = app.run("edit.paste", json!({})).unwrap();
        let ids = pasted(&r);
        assert_eq!(ids.len(), 2, "{r}");
        assert!(ids.iter().all(|id| !copied.contains(id)), "fresh ids: {ids:?} after {copied:?}");
        let doc = &app.session.active().unwrap().doc;
        let items: Vec<_> = ids.iter().map(|id| doc.item(ItemId(*id)).expect("a pasted item")).collect();
        let story = items.iter().find_map(|it| it.text_frame()).map(|tf| doc.story(tf.story).unwrap().text.clone());
        assert_eq!(story.as_deref(), Some("Copied words"));
        let graphic = items.iter().find_map(|it| it.graphic()).expect("the image");
        assert_eq!(doc.assets[&graphic.asset].data.load().unwrap().as_slice(), png.as_slice(), "the image's bytes");
        assert_eq!(clip.borrow().object_reads, 1);
    }

    #[test]
    fn paste_in_place_and_paste_into_are_available_for_another_process_s_copy() {
        let (mut app, clip, ids, _) = copied();
        as_if_from_another_process(&mut app, &clip);
        assert!(crate::menus::enabled(&app, "edit.pasteInPlace"), "the session's clipboard is empty, the system's isn't");
        assert!(!crate::menus::enabled(&app, "edit.pasteInto"), "two objects selected: no frame to paste into");
        app.session.execute("selection.set", &json!({"ids": [ids[1]]})).unwrap();
        assert!(crate::menus::enabled(&app, "edit.pasteInto"), "the placed image's frame");
        app.session.clipboard = None;
        let r = app.run("edit.pasteInPlace", json!({})).unwrap();
        let new = pasted(&r);
        assert_eq!(new.len(), 2, "{r}");
        let doc = &app.session.active().unwrap().doc;
        let at = |id: u64| doc.item(ItemId(id)).unwrap().bounds();
        assert_eq!(at(new[0]), at(ids[0]), "in place");
        // A frame named by `id` takes the paste whatever is selected.
        app.session.execute("selection.set", &json!({"ids": []})).unwrap();
        app.session.execute("edit.pasteInto", &json!({"id": ids[1]})).unwrap();
    }

    #[test]
    fn paste_in_place_and_paste_into_at_a_caret_use_the_system_clipboard() {
        for id in ["edit.pasteInPlace", "edit.pasteInto"] {
            let (mut app, clip) = app_over(None);
            let source = app.session.execute("frame.create", &json!({"rect": [72, 72, 300, 150], "content": "text", "text": "Older words"})).unwrap();
            let source = designcraft_doc::StoryId(source["story"].as_u64().unwrap());
            app.session.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": 11})).unwrap();
            app.run("edit.copy", json!({})).unwrap();
            app.finish_copy();
            let target = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "target"})).unwrap();
            let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
            app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
            // Another app copied since: the older formatted copy must not paste.
            crate::test_clipboard::copy_elsewhere(&clip, Some("Elsewhere"), None);
            app.run(id, json!({})).unwrap();
            assert_eq!(app.session.active().unwrap().doc.story(target).unwrap().text, "Elsewheretarget", "{id}");
            // Nothing readable on the clipboard: say so and leave the older copy alone.
            crate::test_clipboard::copy_elsewhere(&clip, None, None);
            clip.borrow_mut().objects = Some(b"not a bundle".to_vec());
            let before = app.session.active().unwrap().doc.story(target).unwrap().text.clone();
            assert!(app.run(id, json!({})).is_err(), "{id}");
            assert_eq!(app.session.active().unwrap().doc.story(target).unwrap().text, before, "{id}");
        }
    }

    #[test]
    fn paste_in_place_and_paste_into_at_a_caret_keep_our_formatted_copy() {
        for id in ["edit.pasteInPlace", "edit.pasteInto"] {
            let (mut app, _clip) = app_over(None);
            let source = app.session.execute("frame.create", &json!({"rect": [72, 72, 300, 150], "content": "text", "text": "Bold target"})).unwrap();
            let source = designcraft_doc::StoryId(source["story"].as_u64().unwrap());
            app.session.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": 4})).unwrap();
            app.run("type.bold", json!({})).unwrap();
            app.run("edit.copy", json!({})).unwrap();
            app.finish_copy();
            let target = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "target"})).unwrap();
            let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
            app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
            app.run(id, json!({})).unwrap();
            let st = app.session.active().unwrap().doc.story(target).unwrap();
            assert_eq!(st.text, "Boldtarget", "{id}");
            assert_eq!(st.char_format_at(0).over.font_style.as_deref(), Some("Bold"), "{id}");
        }
    }

    #[test]
    fn paste_at_a_caret_does_not_use_a_replaced_formatted_copy() {
        for id in ["edit.paste", "edit.pasteInPlace", "edit.pasteInto"] {
            let (mut app, clip) = app_over(None);
            let source = app.session.execute("frame.create", &json!({"rect": [72, 72, 300, 150], "content": "text", "text": "Bold"})).unwrap();
            let source = designcraft_doc::StoryId(source["story"].as_u64().unwrap());
            app.session.execute("text.select", &json!({"story": source.0, "anchor": 0, "focus": 4})).unwrap();
            app.run("type.bold", json!({})).unwrap();
            app.run("edit.copy", json!({})).unwrap();
            app.finish_copy();
            let target = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "target"})).unwrap();
            let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
            app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
            // Another app copied the same plain text: the older bold copy must not paste.
            crate::test_clipboard::copy_elsewhere(&clip, Some("Bold"), None);
            app.run(id, json!({})).unwrap();
            let st = app.session.active().unwrap().doc.story(target).unwrap();
            assert_eq!(st.text, "Boldtarget", "{id}");
            assert_ne!(st.char_format_at(0).over.font_style.as_deref(), Some("Bold"), "{id}");
            assert!(app.session.text_clipboard.is_none(), "{id}: the replaced copy is dropped");
        }
    }

    #[test]
    fn paste_into_a_named_frame_at_a_caret_does_not_use_a_replaced_object_copy() {
        let (mut app, clip) = app_over(None);
        let source = app.session.execute("frame.create", &json!({"rect": [72, 72, 200, 150]})).unwrap()["id"].as_u64().unwrap();
        let frame = app.session.execute("frame.create", &json!({"rect": [250, 250, 350, 350]})).unwrap()["id"].as_u64().unwrap();
        app.session.execute("selection.set", &json!({"ids": [source]})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        let target = app.session.execute("frame.create", &json!({"rect": [72, 400, 300, 480], "content": "text", "text": "target"})).unwrap();
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        // Another app copied text: the older object copy must not paste into the frame.
        crate::test_clipboard::copy_elsewhere(&clip, Some("Elsewhere"), None);
        assert!(app.run("edit.pasteInto", json!({"id": frame})).is_err());
        let st = app.session.active().unwrap();
        assert!(!st.doc.item(designcraft_doc::ItemId(frame)).unwrap().has_nested_items(), "the named frame stays empty");
        assert_eq!(st.doc.story(target).unwrap().text, "target", "the text is untouched");
    }

    /// The items in the clipboard's DesignCraft flavour.
    fn private_items(clip: &FakeClipboard) -> usize {
        let c = clip.borrow();
        designcraft_engine::clipboard::decode_private(c.private.as_deref().expect("DesignCraft's own flavour")).unwrap().doc.spreads[0].items.len()
    }

    #[test]
    fn a_cut_is_on_the_clipboard_before_its_rendering_is_done_and_stays_after_quitting() {
        let (mut app, clip, ids, _) = copied();
        app.session.execute("selection.set", &json!({"ids": [ids[0]]})).unwrap();
        app.run("edit.cut", json!({})).unwrap();
        assert_eq!(private_items(&clip), 1, "the cut frame, not the copy before it");
        assert_eq!(clip.borrow().text.as_deref(), Some("Copied words"));
        // Quit while the rendered formats are still being made.
        drop(app);
        assert_eq!(private_items(&clip), 1, "the cut frame stays on the clipboard");
    }

    #[test]
    fn a_copy_made_elsewhere_while_ours_renders_is_kept_and_pasted() {
        let (mut app, clip, ids, _) = copied();
        app.session.execute("selection.set", &json!({"ids": [ids[1]]})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        crate::test_clipboard::copy_elsewhere(&clip, Some("Elsewhere"), None);
        app.run("edit.paste", json!({})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.stories.values().any(|st| st.text == "Elsewhere"), "the other app's copy pastes");
        app.finish_copy();
        let c = clip.borrow();
        assert_eq!(c.text.as_deref(), Some("Elsewhere"), "the rendered formats don't replace the other app's copy");
        assert!(c.private.is_none() && c.graphic.is_none());
    }

    #[test]
    fn a_newer_copy_stops_the_older_copy_s_rendering() {
        let (mut app, clip, ids, _) = copied();
        app.run("edit.copy", json!({})).unwrap();
        let older = app.copying.as_ref().expect("the copy renders").stop.clone();
        app.session.execute("selection.set", &json!({"ids": [ids[0]]})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        assert!(older.load(std::sync::atomic::Ordering::Relaxed), "the older rendering stops");
        app.finish_copy();
        assert!(clip.borrow().written.last().is_some_and(|w| w.pdf.is_some() && w.png.is_some()), "the newer copy's rendered formats");
        assert_eq!(private_items(&clip), 1, "the newer copy");
    }

    #[test]
    fn paste_at_a_caret_anchors_another_designcraft_process_s_copied_objects() {
        let (mut app, clip, _, _) = copied();
        as_if_from_another_process(&mut app, &clip);
        let target = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "target"})).unwrap();
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        app.session.execute("tool.select", &json!({"tool": "type"})).unwrap();
        app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        // The paste keys bring the copy's text too.
        app.run("edit.paste", json!({"text": "Copied words"})).unwrap();
        let story = app.session.active().unwrap().doc.story(target).unwrap();
        assert_eq!(story.objects.len(), 2, "the text frame and the image are anchored: {:?}", story.text);
        assert!(story.text.ends_with("target") && !story.text.contains("Copied words"), "{:?}", story.text);
        assert_eq!(clip.borrow().object_reads, 1, "DesignCraft's own flavour");
    }

    #[test]
    fn an_object_flavour_that_cant_be_read_leaves_the_next_one_to_paste() {
        let (mut app, clip) = app_over(Some("Plain words"));
        {
            let mut c = clip.borrow_mut();
            c.private = Some(b"DCCLIP\0\x01 cut short".to_vec());
            c.objects = Some(b"not a bundle".to_vec());
        }
        app.run("edit.paste", json!({})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.stories.values().any(|st| st.text == "Plain words"), "the text pastes as a text frame");
        assert!(app.session.clipboard.is_none());
        assert_eq!(clip.borrow().object_reads, 2, "DesignCraft's flavour, then craft-objects");
    }

    /// Regression: Paste in Place asks the profile question Paste asks, and its answer pastes the objects it asked
    /// about, in place, though another app copied something else while the question was open.
    #[test]
    fn paste_in_place_asks_and_its_answer_pastes_what_it_asked_about() {
        use designcraft_color::cms;
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let (mut app, clip) = app_over(None);
        let other = if cms::working().cmyk == cms::GENERIC_CMYK { cms::COATED_FOGRA39 } else { cms::GENERIC_CMYK };
        app.session.execute("color.assignProfiles", &json!({"cmyk": other})).unwrap();
        let frame = app.session.execute("frame.create", &json!({"rect": [72, 72, 172, 172]})).unwrap()["id"].as_u64().unwrap();
        app.session.execute("object.color", &json!({"color": {"c": 60, "m": 10, "y": 0, "k": 0}, "ids": [frame]})).unwrap();
        let copied = app.session.active().unwrap().doc.item(ItemId(frame)).unwrap().bounds();
        app.session.execute("selection.set", &json!({"ids": [frame]})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        app.session.execute("file.new", &json!({})).unwrap();
        app.session.execute("color.assignProfiles", &json!({"cmyk": "working"})).unwrap();
        app.session.execute("color.settings", &json!({"askPasteMismatch": true})).unwrap();
        let items = |app: &DesignApp| app.session.active().unwrap().doc.spreads[0].items.clone();
        app.run("edit.pasteInPlace", json!({})).unwrap();
        assert!(items(&app).is_empty(), "asking pastes nothing");
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("profileAlert"));
        crate::test_clipboard::copy_elsewhere(&clip, Some("other words"), None);
        crate::dialogs::confirm(&mut app).unwrap();
        let pasted = items(&app);
        assert_eq!(pasted.len(), 1, "{pasted:?}");
        let item = &pasted[0];
        assert!(item.text_frame().is_none(), "the copied frame, not the other app's text");
        assert_eq!(item.bounds(), copied, "in place");
    }

    /// Regression: formatted text copied from a document of another profile, while an earlier object copy is still the
    /// session's, pastes formatted once its profile question is answered, at a caret and as a new text frame.
    #[test]
    fn an_answered_paste_question_pastes_the_formatted_text_it_asked_about() {
        use designcraft_color::cms;
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let (mut app, _clip) = app_over(None);
        let other = if cms::working().cmyk == cms::GENERIC_CMYK { cms::COATED_FOGRA39 } else { cms::GENERIC_CMYK };
        app.session.execute("color.assignProfiles", &json!({"cmyk": other})).unwrap();
        app.session.execute("swatch.create", &json!({"name": "Press", "color": {"c": 60, "m": 10, "y": 0, "k": 0}})).unwrap();
        let from = app.session.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "inked"})).unwrap();
        app.session.execute("selection.set", &json!({"ids": [from["id"]]})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        app.session.execute("text.select", &json!({"story": from["story"], "anchor": 0, "focus": 5})).unwrap();
        app.session.execute("type.char", &json!({"attrs": {"fill": "Press"}})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        assert!(app.session.clipboard.is_some(), "the object copy stays the session's");
        let has_press = |app: &DesignApp| app.session.active().unwrap().doc.swatches.iter().any(|w| w.name == "Press");
        let answer = |app: &mut DesignApp| {
            assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("profileAlert"));
            assert!(!has_press(app), "asking pastes nothing");
            crate::dialogs::confirm(app).unwrap();
            assert!(has_press(app), "the formatted text pastes, with the swatch it uses");
        };
        let new_doc = |app: &mut DesignApp| {
            app.session.execute("file.new", &json!({})).unwrap();
            app.session.execute("color.assignProfiles", &json!({"cmyk": "working"})).unwrap();
            app.session.execute("color.settings", &json!({"cmykPolicy": "preserve", "askPasteMismatch": true})).unwrap();
        };

        new_doc(&mut app);
        let to = app.session.execute("frame.create", &json!({"rect": [72, 72, 400, 200], "content": "text", "text": "keep"})).unwrap();
        app.session.execute("text.select", &json!({"story": to["story"], "anchor": 0, "focus": 4})).unwrap();
        app.run("edit.paste", json!({})).unwrap();
        answer(&mut app);
        let story = designcraft_doc::StoryId(to["story"].as_u64().unwrap());
        let text = app.session.active().unwrap().doc.story(story).unwrap().text.clone();
        assert!(text.contains("inked") && !text.contains("keep"), "at the caret: {text:?}");

        new_doc(&mut app);
        app.run("edit.paste", json!({})).unwrap();
        answer(&mut app);
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.stories.values().any(|st| st.text.contains("inked")), "as a new text frame");
    }

    #[test]
    fn paste_after_another_app_s_unreadable_copy_never_pastes_the_older_copy_made_here() {
        let (mut app, clip, _, _) = copied();
        // Another app copied a shape DesignCraft can't read, with no text beside it.
        crate::test_clipboard::copy_elsewhere(&clip, None, None);
        clip.borrow_mut().objects = Some(b"not a bundle".to_vec());
        let items = |app: &DesignApp| app.session.active().unwrap().doc.spreads[0].items.len();
        let before = items(&app);
        for id in ["edit.paste", "edit.pasteInPlace"] {
            assert!(app.run(id, json!({})).is_err(), "{id}");
        }
        assert_eq!(items(&app), before, "nothing pasted");
        assert!(!app.ui.status.is_empty(), "the status line says why");
        let target = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "target"})).unwrap();
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        app.session.execute("tool.select", &json!({"tool": "type"})).unwrap();
        app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        assert!(app.run("edit.paste", json!({})).is_err());
        let story = app.session.active().unwrap().doc.story(target).unwrap();
        assert!(story.objects.is_empty() && story.text == "target", "nothing anchored: {:?}", story.text);
    }

    #[test]
    fn craft_objects_with_nothing_designcraft_can_paste_leave_the_svg_beside_them_to_paste() {
        let (mut app, clip) = app_over(None);
        let nothing =
            craft_objects::bundle::encode(&craft_objects::model::Payload::new(Default::default()), &craft_objects::Limits::DEFAULT).unwrap();
        {
            let mut c = clip.borrow_mut();
            (c.objects, c.svg) = (Some(nothing), Some(SVG.into()));
        }
        app.run("edit.paste", json!({})).unwrap();
        let st = app.session.doc().unwrap();
        let it = st.doc.item(*st.selection.items.first().expect("the SVG's line is selected")).unwrap();
        assert_eq!(it.shape, designcraft_doc::Shape::GraphicLine, "the SVG's line");
        assert!(app.session.clipboard.is_none(), "the empty bundle is not the session's clipboard");
    }

    /// A text frame at `y` holding a table of `rows` rows, selected as text; its story.
    fn select_table(app: &mut DesignApp, rows: u32, y: f64) -> u64 {
        let frame = json!({"rect": [72.0, y, 400.0, y + 200.0], "content": "text", "text": "Before"});
        let story = app.session.execute("frame.create", &frame).unwrap()["story"].as_u64().unwrap();
        app.session.execute("text.select", &json!({"story": story, "anchor": 6, "focus": 6})).unwrap();
        app.session.execute("table.insert", &json!({"rows": rows, "cols": 2})).unwrap();
        let text = app.session.active().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().text.clone();
        let at = text.find(designcraft_doc::TABLE_ANCHOR).expect("the table's anchor");
        let end = (at + designcraft_doc::TABLE_ANCHOR.len_utf8() + 1).min(text.len());
        app.session.execute("text.select", &json!({"story": story, "anchor": at, "focus": end})).unwrap();
        story
    }

    /// Paste at the start of a new text frame; the row counts of the tables it then holds.
    fn paste_at_caret(app: &mut DesignApp) -> Vec<usize> {
        let target = app.session.execute("frame.create", &json!({"rect": [72, 600, 400, 700], "content": "text", "text": "target"})).unwrap();
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        app.session.execute("tool.select", &json!({"tool": "type"})).unwrap();
        app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        app.run("edit.paste", json!({})).unwrap();
        app.session.active().unwrap().doc.story(target).unwrap().tables.values().map(|t| t.nrows()).collect()
    }

    #[test]
    fn paste_at_a_caret_of_a_table_copied_here_takes_the_formatted_copy() {
        let (mut app, clip) = app_over(None);
        select_table(&mut app, 3, 72.0);
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        assert!(clip.borrow().objects.is_some(), "the worker wrote the table for other apps");
        assert_eq!(paste_at_caret(&mut app), [3]);
        assert_eq!(clip.borrow().object_reads, 0, "the copy's own slice, not its craft-objects");
    }

    #[test]
    fn a_table_s_pending_formats_never_replace_a_later_copy() {
        let (mut app, clip) = app_over(None);
        let other = app.session.execute("frame.create", &json!({"rect": [72, 400, 400, 500], "content": "text", "text": "Other words"})).unwrap();
        let table = select_table(&mut app, 2, 72.0);
        app.run("edit.copy", json!({})).unwrap();
        // A later copy here, before the worker is done.
        app.session.execute("text.select", &json!({"story": other["story"], "anchor": 0, "focus": 5})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        assert_eq!(clip.borrow().text.as_deref(), Some("Other"));
        assert!(clip.borrow().objects.is_none(), "no table on the clipboard");
        // A later copy in another app.
        let text = app.session.active().unwrap().doc.story(designcraft_doc::StoryId(table)).unwrap().text.clone();
        let at = text.find(designcraft_doc::TABLE_ANCHOR).unwrap();
        app.session
            .execute("text.select", &json!({"story": table, "anchor": at, "focus": at + designcraft_doc::TABLE_ANCHOR.len_utf8() + 1}))
            .unwrap();
        app.run("edit.copy", json!({})).unwrap();
        crate::test_clipboard::copy_elsewhere(&clip, Some("Elsewhere"), None);
        app.finish_copy();
        assert_eq!(clip.borrow().text.as_deref(), Some("Elsewhere"));
        assert!(clip.borrow().objects.is_none(), "no table on the clipboard");
    }

    #[test]
    fn paste_at_a_caret_of_another_process_s_table_takes_that_table() {
        let (mut app, clip) = app_over(None);
        select_table(&mut app, 3, 72.0);
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        let (text, objects) = (clip.borrow().text.clone(), clip.borrow().objects.clone());
        // This process copies a table too; then another process's table copy replaces it.
        select_table(&mut app, 2, 300.0);
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        as_if_from_another_process(&mut app, &clip);
        {
            let mut c = clip.borrow_mut();
            (c.text, c.objects) = (text, objects);
        }
        assert_eq!(paste_at_caret(&mut app), [3], "the other process's table");
    }

    /// At a caret in a table cell, another app's table copy fills the cells from that cell with its
    /// tab-separated text, as any tab-separated text does there, instead of nesting the table.
    #[test]
    fn paste_at_a_cell_caret_of_another_process_s_table_fills_the_cells() {
        let (mut app, clip) = app_over(None);
        let story = designcraft_doc::StoryId(select_table(&mut app, 2, 72.0));
        app.session
            .edit(|d, _| {
                let t = d.story_mut(story).and_then(|st| st.tables.values_mut().next()).map(std::sync::Arc::make_mut).unwrap();
                for (r, c, text) in [(0, 0, "a"), (0, 1, "b"), (1, 0, "c"), (1, 1, "d")] {
                    t.cell_mut(r, c).unwrap().text.insert(0, text);
                }
                Ok(())
            })
            .unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        let (text, objects) = (clip.borrow().text.clone(), clip.borrow().objects.clone());
        assert!(objects.is_some() && text.as_deref().is_some_and(|t| t.contains('\t')), "{text:?}");
        // This process copies another table; then another process's table copy replaces it.
        select_table(&mut app, 2, 300.0);
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        as_if_from_another_process(&mut app, &clip);
        {
            let mut c = clip.borrow_mut();
            (c.text, c.objects) = (text, objects);
        }
        let target = app.session.execute("frame.create", &json!({"rect": [72, 560, 400, 760], "content": "text", "text": "Target"})).unwrap();
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        app.session.execute("tool.select", &json!({"tool": "type"})).unwrap();
        app.session.execute("text.select", &json!({"story": target.0, "anchor": 6, "focus": 6})).unwrap();
        let table = app.session.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
        assert!(app.session.active().unwrap().selection.text.is_some_and(|t| t.is_caret() && t.cell.is_some()), "a caret in the first cell");
        app.run("edit.paste", json!({})).unwrap();
        let t = app.session.active().unwrap().doc.story(target).unwrap().tables[&table].clone();
        let cell = |r: usize, c: usize| t.cell(r, c).unwrap().text.text.clone();
        assert_eq!([cell(0, 0), cell(0, 1), cell(1, 0), cell(1, 1)], ["a", "b", "c", "d"], "the copied cells' text fills the cells");
        assert_eq!(cell(2, 2), "", "outside the copied cells");
    }

    fn objects_bundle() -> Vec<u8> {
        craft_objects::bundle::encode(&craft_objects::fixtures::minimal(), &craft_objects::Limits::DEFAULT).unwrap()
    }

    #[test]
    fn paste_order_puts_designcraft_s_own_flavour_before_craft_objects_svg_and_text() {
        let (mut app, clip, _, _) = copied();
        as_if_from_another_process(&mut app, &clip);
        {
            let mut c = clip.borrow_mut();
            (c.objects, c.svg, c.text) = (Some(objects_bundle()), Some(SVG.into()), Some("Plain words".into()));
        }
        let r = app.run("edit.paste", json!({})).unwrap();
        assert_eq!(pasted(&r).len(), 2, "the two copied items: {r}");
        assert!(r.get("warnings").is_none(), "not the SVG: {r}");
    }

    #[test]
    fn paste_order_puts_craft_objects_before_svg_and_text() {
        let (mut app, clip) = app_over(Some("Plain words"));
        {
            let mut c = clip.borrow_mut();
            (c.objects, c.svg) = (Some(objects_bundle()), Some(SVG.into()));
        }
        let r = app.run("edit.paste", json!({})).unwrap();
        assert_eq!(pasted(&r).len(), 1, "the bundle's rectangle: {r}");
        assert!(r.get("warnings").is_none(), "not the SVG: {r}");
        assert!(app.session.clipboard.is_some(), "the bundle's objects are the session's clipboard");
    }

    /// The flavours Paste asks the clipboard for, recorded from now on; the clipboard also holds
    /// `html` as HTML.
    fn record_reads(app: &mut DesignApp, clip: &FakeClipboard, html: &str) -> std::rc::Rc<std::cell::RefCell<Vec<&'static str>>> {
        let reads = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (log, clip, html) = (reads.clone(), clip.clone(), html.to_string());
        app.services.clipboard_objects = Some(Box::new(move |mimes, _| {
            log.borrow_mut().extend_from_slice(mimes);
            let c = clip.borrow();
            mimes.iter().find_map(|&mime| {
                let held = match mime {
                    super::PRIVATE_MIME => c.private.clone(),
                    super::OBJECTS_MIME => c.objects.clone(),
                    "text/html" => Some(html.clone().into_bytes()),
                    _ => None,
                };
                held.map(|bytes| (mime.to_string(), bytes))
            })
        }));
        reads
    }

    #[test]
    fn paste_with_cells_selected_routes_foreign_text_to_the_cells() {
        let html = "<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>";
        let (mut app, clip) = app_over(Some("a\tb\nc\td\n"));
        clip.borrow_mut().objects = Some(objects_bundle());
        let reads = record_reads(&mut app, &clip, html);
        let frame = app.session.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text"})).unwrap();
        let story = designcraft_doc::StoryId(frame["story"].as_u64().unwrap());
        app.session.execute("text.insert", &json!({"text": "Intro"})).unwrap();
        let table = app.session.execute("table.insert", &json!({"rows": 3, "cols": 3})).unwrap()["table"].as_u64().unwrap();
        app.session.execute("table.select", &json!({"rows": [1, 1], "cols": [1, 1]})).unwrap();
        app.run("edit.paste", json!({})).unwrap();
        let t = app.session.active().unwrap().doc.story(story).unwrap().tables[&table].clone();
        assert_eq!((t.cell(1, 1).unwrap().text.text.as_str(), t.cell(2, 2).unwrap().text.text.as_str()), ("a", "d"), "spread over the cells");
        assert!(reads.borrow().is_empty(), "neither craft-objects nor HTML is read: {:?}", reads.borrow());
        // At a caret outside cells, HTML beside tab-separated text is read unless Clipboard Handling is text only.
        for (paste_from, formatted) in [("formatted", true), ("textOnly", false)] {
            app.session.execute("prefs.set", &json!({"clipboardPaste": paste_from})).unwrap();
            let target = app.session.execute("frame.create", &json!({"rect": [72, 400, 400, 700], "content": "text", "text": "target"})).unwrap();
            let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
            app.session.execute("tool.select", &json!({"tool": "type"})).unwrap();
            app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
            reads.borrow_mut().clear();
            app.run("edit.paste", json!({})).unwrap();
            let read = |mime: &str| reads.borrow().contains(&mime);
            assert_eq!((read("text/html"), read(super::OBJECTS_MIME)), (formatted, formatted), "{paste_from}: {:?}", reads.borrow());
            let tables = app.session.active().unwrap().doc.story(target).unwrap().tables.len();
            assert_eq!(tables > 0, formatted, "{paste_from}");
        }
    }

    /// Change to's `^c` doesn't insert a text copy made here once another application has replaced it
    /// with something that isn't text.
    #[test]
    fn find_change_clipboard_code_skips_a_copy_another_app_replaced() {
        let (mut app, clip) = app_over(None);
        let f = app.session.execute("frame.create", &json!({"rect": [72, 72, 272, 132], "content": "text", "text": "cat dog"})).unwrap();
        let story = f["story"].as_u64().unwrap();
        app.session.execute("text.select", &json!({"story": story, "anchor": 0, "focus": 3})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        crate::test_clipboard::copy_elsewhere(&clip, None, Some((4, 4)));
        let r = app.run("find.change", json!({"find": "dog", "change": "^c"}));
        assert!(r.is_err(), "the clipboard holds no text: {r:?}");
        let text = &app.session.doc().unwrap().doc.story(designcraft_doc::StoryId(story)).unwrap().text;
        assert!(text.ends_with("dog"), "nothing changed: {text:?}");
    }
}
