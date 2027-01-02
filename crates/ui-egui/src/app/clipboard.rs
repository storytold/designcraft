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

/// The commands that paste what a clipboard holds.
pub(super) const PASTES: &[&str] =
    &["edit.paste", "edit.pasteInPlace", "edit.pasteInto", "edit.pasteWithoutFormatting", "table.pasteBefore", "table.pasteAfter"];
/// The object flavours Paste reads, best first.
const OBJECT_FLAVOURS: &[&str] = &[PRIVATE_MIME, OBJECTS_MIME];
/// Another application's formatted copy as HTML (a spreadsheet's or word processor's table).
const HTML_FLAVOUR: &[&str] = &["text/html"];
const BITMAP_SIZE_ERROR: &str = "The clipboard bitmap exceeds the paste size limit.";

pub(crate) struct BitmapSizeStatus {
    text: String,
    dimensions: Option<(u32, u32)>,
}

impl BitmapSizeStatus {
    pub(crate) fn localized(&self, language: &str, status: &str) -> Option<String> {
        if status != self.text {
            return None;
        }
        let Some((width, height)) = self.dimensions else {
            return Some(crate::i18n::tr(language, BITMAP_SIZE_ERROR).to_string());
        };
        let key = "The clipboard image is {width} × {height} pixels. Paste supports up to 64 million pixels. Save the image and use File › Place.";
        let translated = crate::i18n::tr(language, key);
        if translated == key {
            return None;
        }
        Some(translated.replace("{width}", &width.to_string()).replace("{height}", &height.to_string()))
    }
}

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
    /// Paste from the system clipboard. Paste, Paste in Place and Paste Into take objects,
    /// best first: the copy made in this process while the clipboard still
    /// holds it, another DesignCraft's copy, another Craft app's (craft-objects). Each becomes the
    /// session's clipboard for the command. Otherwise Paste reads the clipboard's text here when
    /// the paste keys didn't bring it (a menu); with no insertion point, SVG pastes as paths, text
    /// becomes a new text frame centered in the view, and an image (when there is no text, or the
    /// text is only an address) becomes a placed image. At an insertion point, Paste takes the
    /// objects copied here as anchored objects, the text copied here while the clipboard still
    /// holds it, and formatted text from another Craft app. Paste in Place uses the same text
    /// routing at a caret. Paste Into always needs objects for its target frame. With Clipboard
    /// Handling set to text only, another Craft app's formatted text is not read. At a caret in a
    /// table cell, tab-separated text fills the cells from that cell, so another Craft app's copy
    /// is not read beside it. With cells selected, Paste and Paste in Place read no objects from
    /// the clipboard, only its text, which fills them. At a caret outside table cells, Paste of
    /// tab-separated text also takes the HTML beside it: another application's table, which the
    /// engine pastes as a table. A copy the session holds that this clipboard doesn't is left out
    /// of the command ([`Self::set_aside_copies_not_held`]).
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
        // Paste Before and Paste After refuse once another copy has replaced the copied rows or
        // columns on the clipboard.
        if matches!(id, "table.pasteBefore" | "table.pasteAfter") {
            self.set_aside_copies_not_held();
            return Pasted::Params { params, dropped: Vec::new() };
        }
        let text = params.get("text");
        if matches!(id, "edit.paste" | "edit.pasteInPlace")
            && (text.is_some_and(|value| !value.is_string())
                || params.get("plainText").is_some_and(|flag| !flag.is_boolean() || (flag.as_bool() == Some(true) && text.is_some())))
        {
            if !typing {
                self.text_paste_view(&mut params);
            }
            return Pasted::Params { params, dropped: Vec::new() };
        }
        let into = id == "edit.pasteInto";
        if into && text.is_some() {
            return Pasted::Params { params, dropped: Vec::new() };
        }
        let caret_paste = typing && !into;
        let objects_only = into || (id == "edit.pasteInPlace" && !typing);
        if id == "edit.pasteInPlace" && text.is_some_and(|value| !typing || value.as_str().is_none_or(str::is_empty)) {
            return Pasted::Params { params, dropped: Vec::new() };
        }
        // Selected cells take the clipboard's text.
        let cells = caret_paste && self.session.active().is_some_and(|d| d.selection.cells.is_some());
        let in_cell = self.session.active().is_some_and(|d| d.selection.text.is_some_and(|t| t.cell.is_some()));
        // An insertion point in a table cell (footnote text is addressed as a cell too).
        let cell_caret = self
            .session
            .active()
            .is_some_and(|d| d.selection.text.is_some_and(|t| t.is_caret() && t.cell.is_some_and(|c| c.footnote_id().is_none())));
        let text_only = self.session.prefs.paste_from_other_apps == designcraft_engine::PasteFrom::TextOnly;
        let into_target = || {
            params.get("id").and_then(Value::as_u64).is_some_and(|id| {
                self.session.active().is_some_and(|state| {
                    let doc = &state.doc;
                    doc.find(designcraft_doc::ItemId(id))
                        .and_then(|location| doc.item_at(&location))
                        .is_some_and(|frame| !frame.is_group() && !frame.is_text_frame())
                })
            })
        };
        // Whether copies made elsewhere (another DesignCraft, another Craft app) are read too.
        let elsewhere = match id {
            "edit.paste" | "edit.pasteInPlace" => true,
            "edit.pasteInto" if !typing || into_target() => true,
            "edit.pasteWithoutFormatting" if typing => false,
            _ => return Pasted::Params { params, dropped: Vec::new() },
        };
        let left = || CLIPBOARD_WAIT.saturating_sub(started.elapsed());
        self.set_aside_copies_not_held();
        let own_text = (caret_paste || objects_only) && self.own_text_copy();
        // The copied objects themselves, not their text, PDF or picture.
        let dropped = if !cells && self.take_own_copy() {
            Some(Vec::new())
        } else if !elsewhere || cells || (caret_paste && own_text) {
            None
        } else if caret_paste {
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
        if let Some(dropped) = dropped {
            if let Some(o) = params.as_object_mut() {
                o.remove("text");
            }
            return Pasted::Params { params, dropped };
        }
        if objects_only {
            if self.clipboard_is_elsewhere() || own_text {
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
            && params.get("plainText").and_then(Value::as_bool) != Some(true)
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
            && !(text.is_some_and(is_bare_address) && matches!(image, ClipboardImage::BitmapTooLarge { .. }))
        {
            return Pasted::Image(image);
        }
        if !typing {
            self.text_paste_view(&mut params);
        }
        let has_text = params.get("text").and_then(Value::as_str).is_some_and(|text| !text.is_empty());
        let elsewhere_copy = self.clipboard_is_elsewhere();
        let different_caret_copy = id == "edit.pasteInPlace" && caret_paste && self.services.clipboard_own.is_some() && !own_text;
        if !has_text && (elsewhere_copy || different_caret_copy) {
            return Pasted::Nothing;
        }
        if has_text
            && different_caret_copy
            && let Some(object) = params.as_object_mut()
        {
            object.insert("plainText".into(), Value::Bool(true));
        }
        Pasted::Params { params, dropped: Vec::new() }
    }

    fn text_paste_view(&self, params: &mut Value) {
        if params.get("text").and_then(Value::as_str).is_some_and(|text| !text.is_empty())
            && let Some((spread, at)) = canvas::view_centre(self)
            && let Ok(spread) = serde_json::to_value(spread)
            && let Some(object) = params.as_object_mut()
        {
            object.entry("spread").or_insert(spread);
            object.entry("at").or_insert(json!([at.x, at.y]));
        }
    }

    /// Run a paste command, then put back the copies the session held before it, also when it
    /// fails: the session may hold a copy that only the other clipboard (the person's or control's)
    /// still has, and a paste that reads one of them must not lose it. What a paste brings from
    /// another process stays in the session only while the session holds no copy made here, until a
    /// later paste brings something else.
    pub(super) fn keeping_copies<R>(&mut self, paste: impl FnOnce(&mut Self) -> R) -> R {
        let s = &self.session;
        let held = (s.clipboard.clone(), s.text_clipboard.clone(), s.copied_tracks.clone());
        let made_here = !self.copy_from_elsewhere && (held.0.is_some() || held.1.is_some() || held.2.is_some());
        let done = paste(self);
        let s = &mut self.session;
        if made_here || (s.clipboard.is_none() && s.text_clipboard.is_none() && s.copied_tracks.is_none()) {
            (s.clipboard, s.text_clipboard, s.copied_tracks) = held;
            self.copy_from_elsewhere &= !made_here;
        } else {
            self.copy_from_elsewhere = true;
        }
        done
    }

    /// Take the session's copies that the clipboard doesn't hold out of the running command
    /// ([`Self::keeping_copies`] puts them back): the engine would otherwise paste them where the
    /// clipboard gives nothing better, and takes formatted text for any equal text. Where the
    /// clipboard's owner can't be read (the web) all stay.
    fn set_aside_copies_not_held(&mut self) {
        let Some(own) = self.services.clipboard_own.as_mut().map(|own| own()) else { return };
        let holds = |copy: OwnCopy| own.as_ref().is_some_and(|own| own.is(&copy));
        let s = &mut self.session;
        let text = s.text_clipboard.as_ref().is_some_and(|(slice, _, _)| holds(OwnCopy::Text(slice.clone())));
        let tracks = text || s.copied_tracks.as_ref().is_some_and(|copy| holds(OwnCopy::Tracks(copy.table.clone())));
        let objects = match (&own, &s.clipboard) {
            (Some(OwnCopy::Objects(held)), Some(copy)) => std::sync::Arc::ptr_eq(&held.doc, &copy.doc),
            _ => false,
        };
        if !text {
            s.text_clipboard = None;
        }
        if !tracks {
            s.copied_tracks = None;
        }
        if !objects {
            s.clipboard = None;
        }
    }

    /// Whether the system clipboard holds no copy made in this process. `false` where that can't be
    /// told (the web).
    fn clipboard_is_elsewhere(&mut self) -> bool {
        self.services.clipboard_own.as_mut().is_some_and(|own| own().is_none())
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
    pub(super) fn own_text_copy(&mut self) -> bool {
        let Some(slice) = self.session.text_clipboard.as_ref().map(|(slice, _, _)| slice.clone()) else { return false };
        self.clipboard_holds(&OwnCopy::Text(slice))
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
            Some(AtCaret::Text(text)) => self.session.text_clipboard = Some(text),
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
        if user && self.services.clipboard_own.as_mut().is_some_and(|own| matches!(own(), Some(OwnCopy::Objects(_)))) {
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
                ClipboardImage::BitmapTooLarge { dimensions } => {
                    let error = dimensions
                        .and_then(|(width, height)| designcraft_engine::cmd::check_pasted_size(width, height).err())
                        .unwrap_or_else(|| BITMAP_SIZE_ERROR.into());
                    self.status(&error);
                    self.clipboard_size_status = Some(BitmapSizeStatus { text: error.clone(), dimensions });
                    return Err(error);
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

    use super::{DesignApp, Pasted, Value};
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
    fn oversized_bitmap_does_not_hide_a_bare_clipboard_address() {
        let (mut app, clip) = app_over(None);
        let address = "https://example.com/image.png";
        crate::test_clipboard::copy_elsewhere(&clip, Some(address), None);
        for dimensions in [None, Some((8_001, 8_000))] {
            app.services.clipboard_image = Some(Box::new(move |_| Some(crate::ClipboardImage::BitmapTooLarge { dimensions })));
            let super::Pasted::Params { params, .. } = app.with_system_clipboard("edit.paste", json!({})) else {
                panic!("Paste should keep the clipboard address");
            };
            assert_eq!(params["text"], address);
        }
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
    fn paste_in_place_at_a_caret_uses_the_system_clipboard() {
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
        app.run("edit.pasteInPlace", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.story(target).unwrap().text, "Elsewheretarget");
        // Nothing readable on the clipboard: say so and leave the older copy alone.
        crate::test_clipboard::copy_elsewhere(&clip, None, None);
        clip.borrow_mut().objects = Some(b"not a bundle".to_vec());
        let before = app.session.active().unwrap().doc.story(target).unwrap().text.clone();
        assert!(app.run("edit.pasteInPlace", json!({})).is_err());
        assert_eq!(app.session.active().unwrap().doc.story(target).unwrap().text, before);
    }

    #[test]
    fn paste_in_place_at_a_caret_keeps_our_formatted_copy() {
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
        app.run("edit.pasteInPlace", json!({})).unwrap();
        let st = app.session.active().unwrap().doc.story(target).unwrap();
        assert_eq!(st.text, "Boldtarget");
        assert_eq!(st.char_format_at(0).over.font_style.as_deref(), Some("Bold"));
    }

    #[test]
    fn paste_at_a_caret_does_not_use_a_replaced_formatted_copy() {
        for id in ["edit.paste", "edit.pasteInPlace"] {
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
            assert!(app.session.text_clipboard.is_some(), "{id}: the copy is left in place");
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

    /// An answered profile question about another process's objects pastes them and leaves the session's own copy,
    /// which the other clipboard may hold, as it was.
    #[test]
    fn an_answered_paste_question_leaves_the_copy_made_here_in_place() {
        use designcraft_color::cms;
        let _settings = designcraft_engine::colormgmt::lock_settings();
        let (mut app, clip) = app_over(None);
        let other = if cms::working().cmyk == cms::GENERIC_CMYK { cms::COATED_FOGRA39 } else { cms::GENERIC_CMYK };
        app.session.execute("color.assignProfiles", &json!({"cmyk": other})).unwrap();
        let frame = |app: &mut DesignApp, right: f64| {
            let id = app.session.execute("frame.create", &json!({"rect": [72, 72, right, 172]})).unwrap()["id"].clone();
            app.session.execute("object.color", &json!({"color": {"c": 60, "m": 10, "y": 0, "k": 0}, "ids": [id]})).unwrap();
            app.session.execute("selection.set", &json!({"ids": [id]})).unwrap();
        };
        frame(&mut app, 172.0);
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        clip.borrow_mut().own = None;
        frame(&mut app, 300.0);
        app.session.execute("edit.copy", &json!({})).unwrap();
        let made_here = app.session.clipboard.as_ref().unwrap().doc.clone();
        app.session.execute("file.new", &json!({})).unwrap();
        app.session.execute("color.assignProfiles", &json!({"cmyk": "working"})).unwrap();
        app.session.execute("color.settings", &json!({"askPasteMismatch": true})).unwrap();
        app.run("edit.pasteInPlace", json!({})).unwrap();
        assert_eq!(app.ui.dialog.as_ref().map(|d| d.id.as_str()), Some("profileAlert"));
        crate::dialogs::confirm(&mut app).unwrap();
        let items = &app.session.active().unwrap().doc.spreads[0].items;
        assert_eq!(items.iter().map(|i| i.bounds().width()).collect::<Vec<_>>(), [100.0], "the other process's frame");
        assert!(std::sync::Arc::ptr_eq(&app.session.clipboard.as_ref().unwrap().doc, &made_here));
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
        for id in ["edit.paste", "edit.pasteInPlace", "edit.pasteInto"] {
            assert!(app.run(id, json!({})).is_err(), "{id}");
        }
        let story = app.session.active().unwrap().doc.story(target).unwrap();
        assert!(story.objects.is_empty() && story.text == "target", "nothing anchored: {:?}", story.text);
    }

    #[test]
    fn paste_rejects_invalid_text_before_using_the_current_copy() {
        let (mut app, clip, _, _) = copied();
        let frame = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "graphic"})).unwrap();
        let count = app.session.doc().unwrap().doc.spreads[0].items.len();
        let reads = clip.borrow().object_reads;

        for id in ["edit.paste", "edit.pasteInPlace"] {
            assert!(app.run(id, json!({"text": 42})).unwrap_err().contains("clipboard text must be a string"));
        }
        assert!(app.run("edit.pasteInPlace", json!({"text": null})).unwrap_err().contains("clipboard text must be a string"));
        assert!(app.run("edit.pasteInto", json!({"id": frame["id"], "text": null})).unwrap_err().contains("Paste Into requires clipboard objects"));
        assert!(app.run("edit.paste", json!({"plainText": true, "text": null})).unwrap_err().contains("clipboard text must be a string"));
        assert!(app.run("edit.paste", json!({"plainText": true, "text": ""})).unwrap_err().contains("clipboard text must not be empty"));

        assert_eq!(app.session.doc().unwrap().doc.spreads[0].items.len(), count);
        assert_eq!(clip.borrow().object_reads, reads);
    }

    #[test]
    fn paste_in_place_at_a_caret_reads_current_system_text() {
        let (mut app, clip, _, _) = copied();
        let target = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "target"})).unwrap();
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        app.session.execute("tool.select", &json!({"tool": "type"})).unwrap();
        app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        app.run("edit.pasteInPlace", json!({"text": "Explicit "})).unwrap();
        app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        crate::test_clipboard::copy_elsewhere(&clip, Some("New "), None);
        assert!(app.run("edit.pasteInPlace", json!({"text": ""})).unwrap_err().contains("clipboard text must not be empty"));
        app.run("edit.pasteInPlace", json!({})).unwrap();
        let story = app.session.active().unwrap().doc.story(target).unwrap();
        assert_eq!(story.text, "New Explicit target");
        assert!(story.objects.is_empty());

        app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        app.run("edit.paste", json!({"text": null})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.story(target).unwrap().text, "New New Explicit target");
    }

    #[test]
    fn paste_in_place_does_not_reuse_formatting_for_matching_external_text() {
        let (mut app, clip) = app_over(None);
        let source = app.run("frame.create", json!({"rect": [72, 72, 300, 160], "content": "text", "text": "Copied"})).unwrap();
        let target = app.run("frame.create", json!({"rect": [72, 200, 300, 300], "content": "text", "text": "Target"})).unwrap();
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        app.run("tool.select", json!({"tool": "type"})).unwrap();
        app.run("text.select", json!({"story": source["story"], "anchor": 0, "focus": 6})).unwrap();
        app.run("type.char", json!({"attrs": {"fontStyle": "Bold"}})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        crate::test_clipboard::copy_elsewhere(&clip, Some("Copied"), None);

        app.run("text.select", json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        app.run("edit.pasteInPlace", json!({"text": "Copied"})).unwrap();
        let story = app.session.doc().unwrap().doc.story(target).unwrap();
        assert_eq!(story.text, "CopiedTarget");
        assert_eq!(story.char_format_at(0).over.font_style, None);

        app.run("text.select", json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        app.run("edit.pasteInPlace", json!({})).unwrap();
        let story = app.session.doc().unwrap().doc.story(target).unwrap();
        assert_eq!(story.text, "CopiedCopiedTarget");
        assert_eq!(story.char_format_at(0).over.font_style, None);
    }

    #[test]
    fn paste_in_place_does_not_reuse_formatting_from_a_different_owned_copy() {
        let (mut app, _) = app_over(None);
        let source = app.run("frame.create", json!({"rect": [72, 72, 300, 160], "content": "text", "text": "Copied"})).unwrap();
        let target = app.run("frame.create", json!({"rect": [72, 200, 300, 300], "content": "text", "text": "Target"})).unwrap();
        let target = designcraft_doc::StoryId(target["story"].as_u64().unwrap());
        app.run("tool.select", json!({"tool": "type"})).unwrap();
        app.run("text.select", json!({"story": source["story"], "anchor": 0, "focus": 6})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();

        app.run("type.char", json!({"attrs": {"fontStyle": "Bold"}})).unwrap();
        app.session.execute("edit.copy", &json!({})).unwrap();
        app.run("text.select", json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
        app.run("edit.pasteInPlace", json!({})).unwrap();
        let story = app.session.doc().unwrap().doc.story(target).unwrap();
        assert_eq!(story.text, "CopiedTarget");
        assert_eq!(story.char_format_at(0).over.font_style, None);
    }

    #[test]
    fn paste_in_place_after_copying_text_does_not_paste_earlier_objects() {
        let (mut app, _, _, _) = copied();
        let text = app.session.execute("frame.create", &json!({"rect": [72, 300, 400, 400], "content": "text", "text": "Copied text"})).unwrap();
        app.session.execute("tool.select", &json!({"tool": "type"})).unwrap();
        app.session.execute("text.select", &json!({"story": text["story"], "anchor": 0, "focus": 6})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        app.session.active_mut().unwrap().selection = Default::default();
        let before = app.session.active().unwrap().doc.spreads[0].items.len();
        assert!(app.run("edit.pasteInPlace", json!({})).is_err());
        assert_eq!(app.session.active().unwrap().doc.spreads[0].items.len(), before);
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
        let frame = app.session.execute("frame.create", &json!({"rect": [72, 400, 400, 500], "content": "graphic"})).unwrap();
        select_table(&mut app, 3, 72.0);
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        assert!(clip.borrow().objects.is_some(), "the worker wrote the table for other apps");
        assert!(matches!(app.with_system_clipboard("edit.pasteInto", json!({})), Pasted::Params { .. }));
        assert_eq!(clip.borrow().object_reads, 0);
        app.run("edit.pasteInto", json!({"id": frame["id"]})).unwrap();
        let reads_after_paste_into = clip.borrow().object_reads;
        assert!(reads_after_paste_into > 0);
        assert_eq!(paste_at_caret(&mut app), [3]);
        assert_eq!(clip.borrow().object_reads, reads_after_paste_into);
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

    /// Run `id` as the person, or as a control request does.
    fn run_by(app: &mut DesignApp, control: bool, id: &str, params: Value) -> Result<Value, String> {
        app.in_control = control;
        let r = app.run(id, params);
        app.in_control = false;
        app.finish_copy();
        r
    }

    /// The person's clipboard and the control clipboard each hold their owner's last copy. A paste
    /// that reads one of them neither uses nor loses the copy made here that only the other holds.
    #[test]
    fn a_paste_leaves_the_copy_the_other_clipboard_holds_in_place() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Copied {
            Text,
            Object,
            Row,
        }
        /// What the clipboard the paste between reads holds.
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Holds {
            /// The copy's text, copied in another app.
            SameText,
            /// Objects another DesignCraft copied (the control clipboard can't hold them).
            Objects,
            /// Text its owner copied here before the copy.
            OlderCopy,
            /// Nothing a paste can use.
            Nothing,
        }
        let foreign = copied().1.borrow().private.clone();
        let mut wrong = Vec::new();
        for (control_copies, set_first) in [(false, false), (true, false), (true, true)] {
            for copy in [Copied::Text, Copied::Object, Copied::Row] {
                for holds in [Holds::SameText, Holds::Objects, Holds::OlderCopy, Holds::Nothing] {
                    for caret in [true, false] {
                        if holds == Holds::Objects && !control_copies {
                            continue;
                        }
                        let case = format!("control copies: {control_copies} (after set: {set_first}), {copy:?}, {holds:?}, caret: {caret}");
                        let mut check = |ok: bool, what: &str| {
                            if !ok {
                                wrong.push(format!("{case}: {what}"));
                            }
                        };
                        let (mut app, clip) = app_over(None);
                        let frame = |app: &mut DesignApp, y: f64, text: &str| {
                            let rect = json!([72.0, y, 400.0, y + 60.0]);
                            app.session.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text})).unwrap()
                        };
                        let source = frame(&mut app, 72.0, "Bold");
                        let target = designcraft_doc::StoryId(frame(&mut app, 150.0, "target")["story"].as_u64().unwrap());
                        let other = frame(&mut app, 230.0, "Older");
                        let table = designcraft_doc::StoryId(select_table(&mut app, 2, 310.0));
                        app.session.execute("text.select", &json!({"story": source["story"], "anchor": 0, "focus": 4})).unwrap();
                        app.run("type.bold", json!({})).unwrap();
                        let select_row = |app: &mut DesignApp| {
                            let id = *app.session.active().unwrap().doc.story(table).unwrap().tables.keys().next().unwrap();
                            app.session.execute("table.select", &json!({"story": table.0, "table": id, "rows": [0, 0], "cols": [0, 1]})).unwrap();
                        };
                        let to_caret = |app: &mut DesignApp| {
                            app.session.execute("text.select", &json!({"story": target.0, "anchor": 0, "focus": 0})).unwrap();
                        };

                        if set_first {
                            app.control_clipboard.set_from_elsewhere("before".into());
                        }
                        if holds == Holds::OlderCopy {
                            // The control clipboard is read only once it was set.
                            app.control_clipboard.set_from_elsewhere("before".into());
                            app.session.execute("text.select", &json!({"story": other["story"], "anchor": 0, "focus": 5})).unwrap();
                            run_by(&mut app, !control_copies, "edit.copy", json!({})).unwrap();
                        }
                        match copy {
                            Copied::Text => app.session.execute("text.select", &json!({"story": source["story"], "anchor": 0, "focus": 4})).map(drop),
                            Copied::Object => app.session.execute("selection.set", &json!({"ids": [source["id"]]})).map(drop),
                            Copied::Row => {
                                select_row(&mut app);
                                Ok(())
                            }
                        }
                        .unwrap();
                        let text = run_by(&mut app, control_copies, "edit.copy", json!({})).unwrap()["text"].as_str().unwrap_or("Bold").to_string();
                        let held = match holds {
                            Holds::SameText => Some(text.as_str()),
                            Holds::OlderCopy => Some("Older"),
                            Holds::Objects | Holds::Nothing => None,
                        };
                        match (holds, control_copies) {
                            (Holds::OlderCopy, _) => {}
                            (_, true) => {
                                crate::test_clipboard::copy_elsewhere(&clip, held, None);
                                clip.borrow_mut().private = foreign.clone().filter(|_| holds == Holds::Objects);
                            }
                            (_, false) => app.control_clipboard.set_from_elsewhere(held.unwrap_or_default().to_string()),
                        }

                        // The paste between, by the other one.
                        if caret {
                            to_caret(&mut app);
                        } else {
                            app.session.active_mut().unwrap().selection = Default::default();
                            let r = run_by(&mut app, !control_copies, "edit.pasteInPlace", json!({}));
                            check(r.is_ok() == (holds == Holds::Objects), &format!("Paste in Place takes objects only: {r:?}"));
                            app.session.active_mut().unwrap().selection = Default::default();
                        }
                        let before = app.session.active().unwrap().doc.clone();
                        let r = run_by(&mut app, !control_copies, "edit.paste", json!({}));
                        check(r.is_ok() == (holds != Holds::Nothing), &format!("the paste between: {r:?}"));
                        let doc = app.session.active().unwrap().doc.clone();
                        match held {
                            Some(held) => {
                                let new =
                                    doc.stories.values().find(|st| st.text.contains(held) && before.story(st.id).is_none_or(|b| b.text != st.text));
                                let plain = new.is_some_and(|st| {
                                    st.tables.is_empty() && st.objects.is_empty() && st.char_format_at(0).over.font_style.as_deref() != Some("Bold")
                                });
                                check(plain, "the paste between brings the text alone, unformatted");
                            }
                            None if holds == Holds::Nothing => check(doc.stories == before.stories, "a refused paste changes nothing"),
                            None => {}
                        }
                        if copy == Copied::Row {
                            select_row(&mut app);
                            let r = run_by(&mut app, !control_copies, "table.pasteAfter", json!({}));
                            check(r.is_err(), &format!("Paste After refuses the other clipboard's row: {r:?}"));
                        }

                        // The copy, pasted by the one who made it.
                        if copy == Copied::Row {
                            select_row(&mut app);
                            let r = run_by(&mut app, control_copies, "table.pasteAfter", json!({}));
                            check(r.is_ok(), &format!("Paste After: {r:?}"));
                        }
                        to_caret(&mut app);
                        let r = run_by(&mut app, control_copies, "edit.paste", json!({}));
                        let doc = app.session.active().unwrap().doc.clone();
                        let st = doc.story(target).unwrap();
                        let whole = match copy {
                            Copied::Text => st.text.starts_with("Bold") && st.char_format_at(0).over.font_style.as_deref() == Some("Bold"),
                            Copied::Object => r.as_ref().is_ok_and(|r| r["anchored"] == 1),
                            Copied::Row => st.tables.values().any(|t| t.nrows() == 1),
                        };
                        check(whole, &format!("the copy pastes as it was copied: {r:?}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn a_copy_by_control_between_two_pastes_of_another_process_s_objects_stays() {
        let foreign = copied().1.borrow().private.clone();
        let (mut app, clip) = app_over(None);
        clip.borrow_mut().private = foreign;
        let paste_foreign = |app: &mut DesignApp| {
            app.session.active_mut().unwrap().selection = Default::default();
            assert_eq!(pasted(&run_by(app, false, "edit.paste", json!({})).unwrap()).len(), 2, "the other process's items");
        };
        let mut frame = |y: f64, text: &str| {
            let rect = json!([72.0, y, 400.0, y + 60.0]);
            app.session.execute("frame.create", &json!({"rect": rect, "content": "text", "text": text})).unwrap()["story"].as_u64().unwrap()
        };
        let (source, target) = (frame(72.0, "Bold"), frame(150.0, "target"));
        paste_foreign(&mut app);
        app.session.execute("text.select", &json!({"story": source, "anchor": 0, "focus": 4})).unwrap();
        app.run("type.bold", json!({})).unwrap();
        run_by(&mut app, true, "edit.copy", json!({})).unwrap();
        paste_foreign(&mut app);
        app.session.execute("text.select", &json!({"story": target, "anchor": 0, "focus": 0})).unwrap();
        run_by(&mut app, true, "edit.paste", json!({})).unwrap();
        let doc = app.session.active().unwrap().doc.clone();
        let st = doc.story(designcraft_doc::StoryId(target)).unwrap();
        assert!(st.text.starts_with("Bold"), "{}", st.text);
        assert_eq!(st.char_format_at(0).over.font_style.as_deref(), Some("Bold"));
    }

    #[test]
    fn paste_into_leaves_a_copied_row_to_paste_before_and_after() {
        let (mut app, _clip) = app_over(None);
        let frame = app.session.execute("frame.create", &json!({"rect": [72, 400, 400, 500], "content": "graphic"})).unwrap();
        let story = designcraft_doc::StoryId(select_table(&mut app, 2, 72.0));
        let table = *app.session.active().unwrap().doc.story(story).unwrap().tables.keys().next().unwrap();
        let row = json!({"story": story.0, "table": table, "rows": [0, 0], "cols": [0, 1]});
        app.session.execute("table.select", &row).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        app.session.execute("selection.set", &json!({"ids": [frame["id"]]})).unwrap();
        app.run("edit.pasteInto", json!({})).unwrap();
        for (id, rows) in [("table.pasteAfter", 3), ("table.pasteBefore", 4)] {
            app.session.execute("table.select", &row).unwrap();
            app.run(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert_eq!(app.session.active().unwrap().doc.story(story).unwrap().tables[&table].nrows(), rows, "{id}");
        }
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
    fn paste_without_formatting_announces_a_refusal_and_its_warnings() {
        let (mut app, _) = app_over(None);
        app.session.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text"})).unwrap();
        app.session.execute("text.insert", &json!({"text": "Intro"})).unwrap();
        app.session.execute("table.insert", &json!({"rows": 1, "cols": 2})).unwrap();
        app.session.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap();
        app.session.execute("table.merge", &json!({})).unwrap();
        app.session.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 0]})).unwrap();
        let error = app.run("edit.pasteWithoutFormatting", json!({"text": "a\tb\tc"})).unwrap_err();
        assert_eq!(app.ui.status_announce.take(), Some(error));
        let r = app.run("edit.pasteWithoutFormatting", json!({"text": "a\tb"})).unwrap();
        let warning = r["warnings"][0].as_str().unwrap();
        assert!(app.ui.status_announce.as_deref().is_some_and(|said| said.contains(warning)), "{r}");
    }

    /// #4907: Paste, and Paste Before and After for copied rows, show and say the shortcut of an
    /// incoming style that another style here has.
    #[test]
    fn a_paste_shows_the_shortcut_a_style_came_without() {
        let (mut app, _clip) = app_over(None);
        let row_of_new_table = |app: &mut DesignApp, style: &str| {
            app.session.execute("style.cell.create", &json!({"name": style, "shortcut": "Ctrl+Alt+2"})).unwrap();
            app.session.execute("frame.create", &json!({"rect": [72, 72, 400, 300], "content": "text"})).unwrap();
            app.session.execute("table.insert", &json!({"rows": 2, "cols": 2})).unwrap();
            app.session.execute("table.select", &json!({"rows": [0, 0], "cols": [0, 1]})).unwrap();
        };
        row_of_new_table(&mut app, "Shaded");
        app.session.execute("style.cell.apply", &json!({"name": "Shaded"})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.finish_copy();
        for id in ["edit.paste", "table.pasteBefore", "table.pasteAfter"] {
            app.session.execute("file.new", &json!({"pages": 1})).unwrap();
            row_of_new_table(&mut app, "Holder");
            app.run(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
            let said = app.ui.status_announce.take().unwrap_or_default();
            assert!(said.contains("Shaded") && app.ui.status == said, "{id}: {said:?}, {:?}", app.ui.status);
        }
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
