use designcraft_engine::cmd::ClipboardFormats;

use super::{DesignApp, Value, canvas, json};
use crate::services::{CLIPBOARD_WAIT, ClipboardImage};

/// What Paste takes from the system clipboard.
pub(super) enum Pasted {
    /// The command's params, with the clipboard's text when it has some.
    Params(Value),
    /// An image, pasted as a placed image instead.
    Image(ClipboardImage),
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
    /// Paste from the system clipboard. While it still holds the objects copied here, Paste
    /// pastes those objects. Otherwise, without the clipboard's text (a menu, not the paste keys),
    /// it is read here; with no insertion point, text becomes a new text frame centered in the
    /// view, and an image on the clipboard (when there is no text, or the text is only an
    /// address) becomes a placed image.
    pub(super) fn with_system_clipboard(&mut self, id: &str, mut params: Value) -> Pasted {
        let started = web_time::Instant::now();
        let typing = self.session.active().is_some_and(|d| d.selection.text.is_some());
        if !matches!(id, "edit.paste" | "edit.pasteWithoutFormatting") || !(typing || id == "edit.paste") {
            return Pasted::Params(params);
        }
        // The copied objects themselves, not their text, PDF or picture.
        if self.holds_copied_objects() {
            if let Some(o) = params.as_object_mut() {
                o.remove("text");
            }
            return Pasted::Params(params);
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
        let left = || CLIPBOARD_WAIT.saturating_sub(started.elapsed());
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
        Pasted::Params(params)
    }

    /// The system clipboard still holds the objects copied here last (nothing was copied since,
    /// here or in another app), or their formats are still being made.
    fn holds_copied_objects(&mut self) -> bool {
        if self.session.text_clipboard.is_some() || self.session.clipboard.is_none() {
            return false;
        }
        self.copying.is_some() || self.services.clipboard_holds_ours.as_mut().is_some_and(|ours| ours())
    }

    /// Put what `edit.copy` or `edit.cut` copied (`copied`, the command's result) on the system
    /// clipboard: copied text at once; copied objects as PDF, PNG and their stories' text, made on
    /// a worker thread and written when they arrive ([`Self::poll_copy`]).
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
            self.write_clipboard(ClipboardFormats { text: Some(text.to_string()), ..Default::default() });
            return;
        }
        let Some(objects) = designcraft_engine::cmd::copied_objects(&self.session) else { return };
        // The web has no threads, and its clipboard takes text only. Objects without text leave
        // U+FFFC (object replacement character), which Paste reads back as the copied objects.
        #[cfg(target_arch = "wasm32")]
        {
            let text = objects.text().unwrap_or_else(|| '\u{FFFC}'.to_string());
            self.object_clip_text = Some(text.clone());
            self.write_clipboard(ClipboardFormats { text: Some(text), ..Default::default() });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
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
                Ok(_) => self.copying = Some(made),
                Err(e) => {
                    log::warn!("copying to the system clipboard without a thread: {e}");
                    if let Some(objects) = designcraft_engine::cmd::copied_objects(&self.session) {
                        self.write_clipboard(objects.formats());
                    }
                }
            }
        }
    }

    /// Write the copied objects' formats to the system clipboard once the worker has made them.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn poll_copy(&mut self) {
        let Some(made) = &self.copying else { return };
        match made.try_recv() {
            Ok(formats) => {
                self.copying = None;
                self.write_clipboard(formats);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.copying = None,
        }
    }

    /// Wait for the copied objects' formats and write them (tests).
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn finish_copy(&mut self) {
        if let Some(formats) = self.copying.take().and_then(|made| made.recv().ok()) {
            self.write_clipboard(formats);
        }
    }

    fn write_clipboard(&mut self, formats: ClipboardFormats) {
        if let Some(write) = self.services.clipboard_write.as_mut() {
            write(formats);
        }
    }

    /// Paste an image from the system clipboard as a placed image (`edit.pasteImage`), centered
    /// in the view or in the selected empty frame. Text being edited takes no image. The picture
    /// of objects copied here (the paste keys deliver it when the copy has no text) pastes those
    /// objects instead.
    pub(crate) fn paste_clipboard_image(&mut self, image: ClipboardImage) -> Result<Value, String> {
        let user = !self.in_control && !self.control_input_frame.load(std::sync::atomic::Ordering::Relaxed);
        if user && self.holds_copied_objects() {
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
