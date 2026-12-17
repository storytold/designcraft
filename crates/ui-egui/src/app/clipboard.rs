use std::sync::Arc;

use designcraft_engine::clipboard::{ClipSnapshot, OBJECTS_MIME, PRIVATE_MIME};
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
}

/// The object flavours Paste reads, best first.
const OBJECT_FLAVOURS: &[&str] = &[PRIVATE_MIME, OBJECTS_MIME];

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
    /// text is only an address) becomes a placed image. At an insertion point, Paste takes the
    /// objects copied here as anchored objects, and formatted text from another Craft app.
    pub(super) fn with_system_clipboard(&mut self, id: &str, mut params: Value) -> Pasted {
        let started = web_time::Instant::now();
        let typing = self.session.active().is_some_and(|d| d.selection.text.is_some());
        // Whether copies made elsewhere (another DesignCraft, another Craft app) are read too.
        let elsewhere = match id {
            "edit.paste" => true,
            "edit.pasteInPlace" | "edit.pasteInto" if !typing => true,
            "edit.pasteWithoutFormatting" if typing => false,
            _ => return Pasted::Params { params, dropped: Vec::new() },
        };
        let left = || CLIPBOARD_WAIT.saturating_sub(started.elapsed());
        // The copied objects themselves, not their text, PDF or picture.
        let dropped = if self.take_own_copy() {
            Some(Vec::new())
        } else if !elsewhere {
            None
        } else if typing {
            self.take_objects_text(left()).then(Vec::new)
        } else {
            self.take_objects_from_elsewhere(left())
        };
        if let Some(dropped) = dropped {
            if let Some(o) = params.as_object_mut() {
                o.remove("text");
            }
            return Pasted::Params { params, dropped };
        }
        if elsewhere && id != "edit.paste" {
            return Pasted::Params { params, dropped: Vec::new() };
        }
        // Empty text counts as no text, so an image beside it still pastes.
        if params.get("text").is_none()
            && let Some(text) = self.services.clipboard_text.as_mut().and_then(|f| f()).filter(|t| !t.is_empty())
            && let Some(o) = params.as_object_mut()
        {
            o.insert("text".into(), Value::String(text));
        }
        // Web: the text is still what the last object copy wrote, so Paste pastes those objects.
        #[cfg(target_arch = "wasm32")]
        if self.session.text_clipboard.is_none()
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
        Pasted::Params { params, dropped: Vec::new() }
    }

    /// The objects copied last in this process become the session's clipboard while the system
    /// clipboard still holds their copy (nothing was copied since, here or in another app), or
    /// while their formats are still being made.
    fn take_own_copy(&mut self) -> bool {
        let own = match &self.copying {
            Some((_, snapshot)) => Some(snapshot.clone()),
            None => self.services.clipboard_own.as_mut().and_then(|own| own()),
        };
        let Some(snapshot) = own else { return false };
        self.session.clipboard = Some(ClipSnapshot::clone(&snapshot));
        self.session.text_clipboard = None;
        true
    }

    /// Objects another DesignCraft or another Craft app copied become the session's clipboard,
    /// read within `wait`: DesignCraft's own flavour, else craft-objects. A flavour that can't be
    /// read leaves the next one to try. → what the paste loses, when one was read.
    fn take_objects_from_elsewhere(&mut self, wait: std::time::Duration) -> Option<Vec<String>> {
        let started = web_time::Instant::now();
        let read = self.services.clipboard_objects.as_mut()?;
        let mut flavours = OBJECT_FLAVOURS;
        let (snapshot, dropped) = loop {
            let (mime, bytes) = read(flavours, wait.saturating_sub(started.elapsed()))?;
            let private = mime.eq_ignore_ascii_case(PRIVATE_MIME);
            let decoded = if private {
                designcraft_engine::clipboard::decode_private(&bytes).map(|snapshot| (snapshot, Vec::new()))
            } else {
                designcraft_engine::clipboard::decode_objects(&bytes)
            };
            match decoded {
                Ok(decoded) => break decoded,
                Err(e) => log::warn!("paste: the clipboard's {mime} could not be read: {e}"),
            }
            if !private {
                return None;
            }
            flavours = &OBJECT_FLAVOURS[1..];
        };
        self.session.clipboard = Some(snapshot);
        self.session.text_clipboard = None;
        Some(dropped)
    }

    /// Formatted text another Craft app copied (craft-objects), read within `wait`, becomes the
    /// session's text clipboard for a paste at the insertion point.
    fn take_objects_text(&mut self, wait: std::time::Duration) -> bool {
        let Some((_, bytes)) = self.services.clipboard_objects.as_mut().and_then(|read| read(&OBJECT_FLAVOURS[1..], wait)) else { return false };
        let Some(text) = designcraft_engine::clipboard::text_from_objects_bundle(&bytes) else { return false };
        self.session.text_clipboard = Some(text);
        true
    }

    /// Put what `edit.copy` or `edit.cut` copied (`copied`, the command's result) on the system
    /// clipboard: copied text at once; copied objects in every flavour, made on a worker thread
    /// and written with the copy's snapshot when they arrive ([`Self::poll_copy`]).
    pub(super) fn copy_to_system_clipboard(&mut self, copied: &Value) {
        if self.services.clipboard_write.is_none() {
            return;
        }
        // A copy still being made is replaced by this one.
        self.copying = None;
        #[cfg(target_arch = "wasm32")]
        {
            self.object_clip_text = None;
        }
        if let Some(text) = copied.get("text").and_then(Value::as_str) {
            self.write_clipboard(ClipboardFormats { text: Some(text.to_string()), ..Default::default() }, None);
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
            let (send, made) = std::sync::mpsc::channel();
            let wake = self.egui_ctx.clone();
            let spawned = std::thread::Builder::new().name("designcraft-copy".into()).spawn(move || {
                let formats = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| objects.formats()))
                    .unwrap_or_else(|_| ClipboardFormats { text: objects.text(), ..Default::default() });
                // A later copy may have replaced this one: nobody to tell then.
                let _ = send.send(formats);
                if let Some(ctx) = wake {
                    ctx.request_repaint();
                }
            });
            match spawned {
                Ok(_) => self.copying = Some((made, snapshot)),
                Err(e) => {
                    log::warn!("copying to the system clipboard without a thread: {e}");
                    if let Some(objects) = designcraft_engine::cmd::copied_objects(&self.session) {
                        self.write_clipboard(objects.formats(), Some(snapshot));
                    }
                }
            }
        }
    }

    /// Write the copied objects' formats to the system clipboard once the worker has made them.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn poll_copy(&mut self) {
        let Some((made, _)) = &self.copying else { return };
        match made.try_recv() {
            Ok(formats) => {
                if let Some((_, snapshot)) = self.copying.take() {
                    self.write_clipboard(formats, Some(snapshot));
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.copying = None,
        }
    }

    /// Wait for the copied objects' formats and write them (tests).
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn finish_copy(&mut self) {
        if let Some((made, snapshot)) = self.copying.take()
            && let Ok(formats) = made.recv()
        {
            self.write_clipboard(formats, Some(snapshot));
        }
    }

    fn write_clipboard(&mut self, formats: ClipboardFormats, snapshot: Option<Arc<ClipSnapshot>>) {
        if let Some(write) = self.services.clipboard_write.as_mut() {
            write(formats, snapshot);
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
            self.status(notes.join("; "));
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

#[cfg(all(test, not(target_arch = "wasm32")))]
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

    /// Another DesignCraft process copied: the clipboard holds the flavours, and no snapshot of
    /// this process's.
    fn as_if_from_another_process(app: &mut DesignApp, clip: &FakeClipboard) {
        clip.borrow_mut().snapshot = None;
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

    fn objects_bundle() -> Vec<u8> {
        craft_objects::bundle::encode(&craft_objects::fixtures::minimal()).unwrap()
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
    #[ignore = "needs the converter"]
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
}
