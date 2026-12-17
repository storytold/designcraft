//! A fake system clipboard for tests: what another app copied, and what Copy wrote here.

use std::sync::Arc;

use designcraft_engine::clipboard::{ClipSnapshot, OBJECTS_MIME, PRIVATE_MIME};
use designcraft_engine::cmd::ClipboardFormats;

#[derive(Default)]
pub struct FakeClip {
    pub text: Option<String>,
    /// A bitmap of this many pixels.
    pub image: Option<(u32, u32)>,
    /// SVG markup the clipboard holds under its own type.
    pub svg: Option<String>,
    /// A PDF or EPS the clipboard holds: its name and bytes.
    pub graphic: Option<(String, Vec<u8>)>,
    /// DesignCraft's own flavour.
    pub private: Option<Vec<u8>>,
    /// A craft-objects bundle.
    pub objects: Option<Vec<u8>>,
    /// The snapshot of the last object copy from here, while the clipboard still holds it.
    pub snapshot: Option<Arc<ClipSnapshot>>,
    /// How many times Paste read the object flavours.
    pub object_reads: usize,
    /// Every write from here, in order.
    pub written: Vec<ClipboardFormats>,
}

pub type FakeClipboard = std::rc::Rc<std::cell::RefCell<FakeClip>>;

/// Another application copies `text` and an image of `image` pixels.
pub fn copy_elsewhere(clip: &FakeClipboard, text: Option<&str>, image: Option<(u32, u32)>) {
    let mut c = clip.borrow_mut();
    (c.text, c.image, c.svg, c.graphic, c.private, c.objects, c.snapshot) = (text.map(str::to_string), image, None, None, None, None, None);
}

/// Services over a fake clipboard that holds `text` and an image of `image` pixels.
pub fn fake_clipboard(text: Option<&str>, image: Option<(u32, u32)>) -> (FakeClipboard, crate::Services) {
    let clip = FakeClipboard::default();
    copy_elsewhere(&clip, text, image);
    let (t, i, a, w, o, b) = (clip.clone(), clip.clone(), clip.clone(), clip.clone(), clip.clone(), clip.clone());
    let services = crate::Services {
        clipboard_text: Some(Box::new(move || t.borrow().text.clone())),
        clipboard_svg: Some(Box::new(move |_| a.borrow().svg.clone())),
        clipboard_image: Some(Box::new(move |_| {
            if let Some((name, bytes)) = i.borrow().graphic.clone() {
                return Some(crate::ClipboardImage::File { name, bytes });
            }
            let (width, height) = i.borrow().image?;
            // Sizes past the paste limit are refused before their pixels are read.
            let len = if u64::from(width) * u64::from(height) > designcraft_engine::cmd::MAX_PASTED_PIXELS { 0 } else { width * height * 4 };
            Some(crate::ClipboardImage::Pixels { width, height, rgba: vec![90; len as usize] })
        })),
        clipboard_write: Some(Box::new(move |formats: ClipboardFormats, snapshot| {
            let mut c = w.borrow_mut();
            c.text = formats.text.clone();
            c.graphic = formats.pdf.clone().map(|pdf| ("Pasted graphic.pdf".to_string(), pdf));
            (c.private, c.objects) = (formats.private.clone(), formats.objects.clone());
            (c.image, c.svg, c.snapshot) = (None, None, snapshot);
            c.written.push(formats);
        })),
        clipboard_own: Some(Box::new(move || o.borrow().snapshot.clone())),
        clipboard_objects: Some(Box::new(move |mimes, _| {
            let mut c = b.borrow_mut();
            c.object_reads += 1;
            mimes.iter().find_map(|&mime| {
                let held = match mime {
                    PRIVATE_MIME => c.private.clone(),
                    OBJECTS_MIME => c.objects.clone(),
                    _ => None,
                };
                held.map(|bytes| (mime.to_string(), bytes))
            })
        })),
        ..Default::default()
    };
    (clip, services)
}
