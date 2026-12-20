//! The clipboard control requests use instead of the system clipboard: what Copy and Cut write
//! under control lands here, `ui.clipboard.set` plays another application's copy, and
//! `ui.clipboard.get` reads it back. The user's real clipboard is never read or written.

use std::{cell::RefCell, rc::Rc};

use designcraft_engine::clipboard::{OwnCopy, PRIVATE_MIME};
use designcraft_engine::cmd::ClipboardFormats;

use super::clipboard::Pasted;
use super::{DesignApp, Value};
use crate::services::Services;

/// The type another application's HTML copy is offered under.
const HTML_MIME: &str = "text/html";

#[derive(Default)]
struct ControlClip {
    text: Option<String>,
    /// The `text/html` flavour another application put beside the text.
    html: Option<String>,
    /// DesignCraft's own flavour of an object copy.
    private: Option<Vec<u8>>,
    /// What marks the last copy as made here, while nothing replaced it.
    own: Option<OwnCopy>,
}

#[derive(Default)]
pub(crate) struct ControlClipboard {
    clip: Rc<RefCell<ControlClip>>,
    /// Whether pastes under control read this clipboard. Off until `ui.clipboard.set`, so scripts
    /// that never play another application keep pasting the session's own copy.
    routed: bool,
}

impl ControlClipboard {
    /// The text the clipboard holds.
    pub(crate) fn text(&self) -> Option<String> {
        self.clip.borrow().text.clone()
    }

    /// The HTML flavour another application's copy put beside the text.
    pub(crate) fn html(&self) -> Option<String> {
        self.clip.borrow().html.clone()
    }

    /// Another application copies `text`, with `html` beside it when it offers that flavour:
    /// whatever was copied here before is gone.
    pub(crate) fn set_from_elsewhere(&mut self, text: String, html: Option<String>) {
        *self.clip.borrow_mut() = ControlClip { text: Some(text), html, ..Default::default() };
        self.routed = true;
    }

    /// Whether a paste that brings `text` is the paste of the clipboard's own copy, which holds
    /// an HTML flavour beside that text.
    fn holds_html_beside(&self, text: &str) -> bool {
        let clip = self.clip.borrow();
        clip.html.is_some() && clip.text.as_deref() == Some(text)
    }

    fn services(&self) -> Services {
        let (text, own, objects) = (self.clip.clone(), self.clip.clone(), self.clip.clone());
        Services {
            clipboard_text: Some(Box::new(move || text.borrow().text.clone())),
            clipboard_own: Some(Box::new(move || own.borrow().own.clone())),
            clipboard_objects: Some(Box::new(move |mimes, _| {
                let clip = objects.borrow();
                let wants = |mime: &str| mimes.iter().any(|m| m.eq_ignore_ascii_case(mime));
                if let Some(private) = clip.private.clone().filter(|_| wants(PRIVATE_MIME)) {
                    return Some((PRIVATE_MIME.to_string(), private));
                }
                clip.html.clone().filter(|_| wants(HTML_MIME)).map(|html| (HTML_MIME.to_string(), html.into_bytes()))
            })),
            ..Default::default()
        }
    }
}

/// Swap the clipboard services of `a` and `b`.
fn swap_clipboard_services(a: &mut Services, b: &mut Services) {
    std::mem::swap(&mut a.clipboard_text, &mut b.clipboard_text);
    std::mem::swap(&mut a.clipboard_svg, &mut b.clipboard_svg);
    std::mem::swap(&mut a.clipboard_image, &mut b.clipboard_image);
    std::mem::swap(&mut a.clipboard_write, &mut b.clipboard_write);
    std::mem::swap(&mut a.clipboard_own, &mut b.clipboard_own);
    std::mem::swap(&mut a.clipboard_objects, &mut b.clipboard_objects);
}

impl DesignApp {
    /// What a command is run with once Paste has read its clipboard: the system clipboard for the
    /// person's runs, the control clipboard for control's once a script set it, none otherwise.
    /// A paste that brings its own text (`ui.paste`, not empty) pastes that text, and reads the
    /// clipboard besides when that text is the copy's own and an HTML flavour sits beside it. `Err` is the
    /// finished result of a paste that became another command or found nothing.
    pub(super) fn paste_input(&mut self, id: &str, params: Value, system_clipboard: bool) -> Result<(Value, Vec<String>), Result<Value, String>> {
        let pasted = if system_clipboard {
            self.with_system_clipboard(id, params)
        } else if self.control_clipboard.routed && self.pastes_a_replaced_copy(id) {
            return Err(self.nothing_to_paste());
        } else if self.control_clipboard.routed
            && match params.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                Some(text) => self.control_clipboard.holds_html_beside(text),
                None => true,
            }
        {
            self.with_control_clipboard(id, params)
        } else {
            return Ok((params, Vec::new()));
        };
        match pasted {
            Pasted::Params { params, dropped } => Ok((params, dropped)),
            Pasted::Image(image) => Err(self.paste_clipboard_image(image)),
            Pasted::Nothing => Err(self.nothing_to_paste()),
        }
    }

    /// Paste in Place and Paste Into at an insertion point paste the session's copy and read no
    /// clipboard text, so after `ui.clipboard.set` they would paste the copy it replaced.
    fn pastes_a_replaced_copy(&self, id: &str) -> bool {
        matches!(id, "edit.pasteInPlace" | "edit.pasteInto")
            && self.session.active().is_some_and(|d| d.selection.text.is_some())
            && self.control_clipboard.clip.borrow().own.is_none()
    }

    /// [`Self::with_system_clipboard`] over the control clipboard.
    pub(super) fn with_control_clipboard(&mut self, id: &str, params: Value) -> Pasted {
        let mut control = self.control_clipboard.services();
        swap_clipboard_services(&mut self.services, &mut control);
        let pasted = self.with_system_clipboard(id, params);
        swap_clipboard_services(&mut self.services, &mut control);
        pasted
    }

    /// Put what `edit.copy` or `edit.cut` copied (`copied`, the command's result) on the control
    /// clipboard. Only the flavours made without rendering: nothing reads the rendered ones.
    pub(super) fn copy_to_control_clipboard(&mut self, copied: &Value) {
        let (formats, own) = if let Some(text) = copied.get("text").and_then(Value::as_str) {
            let own = self.session.text_clipboard.as_ref().map(|(slice, _, _)| OwnCopy::Text(slice.clone()));
            (ClipboardFormats { text: Some(text.to_string()), ..Default::default() }, own)
        } else if let Some(objects) = designcraft_engine::cmd::copied_objects(&self.session) {
            let snapshot = objects.snapshot();
            (ClipboardFormats::unrendered(&snapshot), Some(OwnCopy::Objects(snapshot)))
        } else {
            return;
        };
        *self.control_clipboard.clip.borrow_mut() = ControlClip { text: formats.text, private: formats.private, own, ..Default::default() };
    }
}
