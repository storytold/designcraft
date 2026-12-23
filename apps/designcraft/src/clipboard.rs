//! The system clipboard, through craft-platform. Copy writes through one long-lived handle
//! (`Services::clipboard_write`): a copy goes with what marks it as this process's (an object copy's
//! snapshot, a text copy's slice), which Paste takes back (`clipboard_own`) while the clipboard still
//! holds that copy, in any window of the process. Edit ›
//! Paste otherwise reads another DesignCraft's or Craft app's objects (`clipboard_objects`: the
//! private flavour, else craft-objects), then SVG under its own type, text, a PDF or EPS, a bitmap or
//! copied files (`clipboard_svg`, `clipboard_text`, `clipboard_image`), none of them larger than Paste
//! takes ([`LIMITS`]). Every read except the text's,
//! formats included, runs on its own thread with its own clipboard handle, and Paste waits for it at
//! most the wait it has left (`designcraft_ui_egui::CLIPBOARD_WAIT` in all), so an application that is
//! slow to hand over the clipboard does not freeze the window. While a read that timed out is still
//! waiting, Paste starts no other.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use craft_platform::clipboard::{
    BITMAP, CRAFT_OBJECTS, ClipCopy, ClipFormat, Clipboard, ClipboardBackend, ClipboardError, ClipboardLimits, CopyPart, EPS, Flavor, PDF, PNG, SVG,
    SystemClipboard,
};
use designcraft_engine::clipboard::{OwnCopy, PRIVATE_MIME};
use designcraft_engine::cmd::ClipboardFormats;
use designcraft_ui_egui::ClipboardImage;

/// DesignCraft's own clipboard flavour: another DesignCraft pastes the copy exactly.
pub static PRIVATE: ClipFormat = ClipFormat { mime: PRIVATE_MIME, macos: "com.storytold.designcraft.clip.v1", windows: "DesignCraft Clip v1" };

/// The largest image, PDF or EPS Paste reads from the clipboard or a copied file list, in bytes: the most
/// Paste takes.
const MAX_PASTED_BYTES: u64 = designcraft_engine::cmd::MAX_PASTED_BYTES as u64;

/// What the clipboard is read within: craft-platform's limits, but no image, PDF or EPS larger than
/// Paste takes ([`MAX_PASTED_BYTES`]). The app flavours keep craft-platform's limit, which every Craft
/// app writes and reads them within.
const LIMITS: ClipboardLimits = {
    let mut limits = ClipboardLimits::DEFAULT;
    limits.image_bytes = MAX_PASTED_BYTES;
    limits
};

/// A clipboard read is running.
static READING: AtomicBool = AtomicBool::new(false);

/// The window's handle on the system clipboard; clones share it.
#[derive(Clone)]
pub struct SystemClip(Rc<RefCell<Held>>);

struct Held {
    clipboard: Clipboard,
    /// After a copy from this window that could not be written: the earlier copy of this process the
    /// clipboard still holds, and the copy that replaces it for Paste here while it does.
    superseded: Option<(OwnCopy, OwnCopy)>,
}

impl SystemClip {
    pub fn new() -> Self {
        PRIVATE.register();
        Self::over(SystemClipboard::new())
    }

    fn over(backend: impl ClipboardBackend + 'static) -> Self {
        Self(Rc::new(RefCell::new(Held { clipboard: clipboard(backend), superseded: None })))
    }

    /// Replace the clipboard's contents with `formats`, best first, in one write, with what marks
    /// the copy as this process's (`own`) for [`own`](Self::own).
    pub fn write(&self, formats: ClipboardFormats, own: Option<OwnCopy>) {
        let ClipboardFormats { private, objects, pdf, png, text } = formats;
        let parts: Vec<CopyPart> = [
            private.map(|bytes| Flavor::new(PRIVATE.mime, bytes)),
            objects.map(|bytes| Flavor::new(CRAFT_OBJECTS.mime, bytes)),
            pdf.map(|pdf| Flavor::new(PDF, pdf)),
            png.map(|png| Flavor::new(PNG, png)),
            text.as_deref().map(Flavor::text),
        ]
        .into_iter()
        .flatten()
        .map(CopyPart::from)
        .collect();
        let held = &mut *self.0.borrow_mut();
        let written = !parts.is_empty() && {
            let mut copy = ClipCopy::new(parts);
            if let Some(own) = own.clone() {
                copy = copy.local(Arc::new(own));
            }
            held.clipboard.copy(copy).map_err(|e| log::warn!("clipboard: the copy could not be written: {e}")).is_ok()
        };
        // The clipboard keeps the copy before this one, and with it that copy's mark: Paste here takes
        // this one instead while the clipboard holds it.
        held.superseded = if written { None } else { held_copy(&mut held.clipboard).zip(own) };
    }

    /// What marks the last copy made in this process as its own, while the clipboard still holds it;
    /// after a copy from this window that could not be written, that copy's mark while the clipboard
    /// still holds the one before it.
    pub fn own(&self) -> Option<OwnCopy> {
        let held = &mut *self.0.borrow_mut();
        let copy = held_copy(&mut held.clipboard)?;
        match &held.superseded {
            Some((earlier, later)) if copy.is(earlier) => Some(later.clone()),
            _ => Some(copy),
        }
    }

    /// The first of `mimes` the clipboard holds, with its type.
    pub fn objects(&self, mimes: &'static [&'static str], wait: Duration) -> Option<(String, Vec<u8>)> {
        read_flavor(mimes, wait).map(|flavor| (flavor.mime.into_owned(), flavor.data))
    }

    /// The clipboard's text, `None` when it holds none.
    pub fn text(&self) -> Option<String> {
        self.0.borrow_mut().clipboard.read_text().ok().flatten()
    }

    /// The clipboard's SVG markup under its own type; `None` when it holds none or it is not SVG.
    pub fn svg(&self, wait: Duration) -> Option<String> {
        let flavor = read_flavor(&[SVG], wait)?;
        svg_text(&flavor.data).filter(|svg| designcraft_engine::cmd::is_svg_markup(svg))
    }

    /// The clipboard's PDF, else EPS, else bitmap, else the first image file of copied files.
    pub fn image(&self, wait: Duration) -> Option<ClipboardImage> {
        if wait.is_zero() {
            return None;
        }
        let (rejection, known_rejection) = mpsc::sync_channel(1);
        let started = Instant::now();
        within(&READING, wait, move || {
            read_image(
                &mut clipboard(SystemClipboard::new()),
                |dimensions| {
                    let _ = rejection.try_send(dimensions);
                },
                || started.elapsed() < wait,
            )
        })
        .or_else(|| known_rejection.try_recv().ok().map(|dimensions| ClipboardImage::BitmapTooLarge { dimensions }))
    }
}

/// The copy of this process `clipboard` holds, by its mark.
fn held_copy(clipboard: &mut Clipboard) -> Option<OwnCopy> {
    clipboard.own_copy::<OwnCopy>().map(|own| OwnCopy::clone(&own))
}

/// A clipboard over `backend`, read within [`LIMITS`].
fn clipboard(backend: impl ClipboardBackend + 'static) -> Clipboard {
    Clipboard::new(backend).limits(LIMITS)
}

/// The clipboard's PDF, else EPS, that Paste can read, else bitmap, else the first image file of copied files.
fn read_image(clipboard: &mut Clipboard, report_rejection: impl FnOnce(Option<(u32, u32)>), has_time: impl Fn() -> bool) -> Option<ClipboardImage> {
    let mut read = |mimes: &[&str]| -> Result<Option<Flavor>, ClipboardError> {
        match clipboard.try_read_later(mimes)? {
            Some(read) => read(),
            None => Ok(None),
        }
    };
    // A PDF or EPS that can't be transferred (also one too large) or read leaves the formats after
    // it to paste. One that transfers but can't be read still pastes when nothing after it does,
    // so Paste says why.
    let mut unreadable = None;
    let mut vectors: &[&str] = &[PDF, EPS];
    while !vectors.is_empty() {
        match read(vectors) {
            Ok(Some(flavor)) => {
                let readable = designcraft_engine::cmd::is_readable_vector(&flavor.data);
                let pdf = flavor.mime == PDF;
                let name = if pdf { "Pasted graphic.pdf" } else { "Pasted graphic.eps" };
                let file = ClipboardImage::File { name: name.into(), bytes: flavor.data };
                if readable {
                    return Some(file);
                }
                unreadable.get_or_insert(file);
                vectors = if vectors.len() == 2 && pdf { &[EPS] } else { &[] };
            }
            Err(error) => {
                log::warn!("clipboard image: {error}");
                break;
            }
            Ok(None) => break,
        }
    }
    // Keep a PNG with physical resolution encoded so Place can use its density. If the encoded
    // image is unavailable or unreadable, the existing bitmap and file fallbacks still apply.
    if has_time()
        && let Ok(Some(flavor)) = read(&[PNG])
        && designcraft_engine::cmd::has_paste_png_resolution(&flavor.data)
    {
        return Some(ClipboardImage::File { name: designcraft_engine::cmd::PASTED_IMAGE_NAME.to_string(), bytes: flavor.data });
    }
    let rejected_bitmap = match read(&[BITMAP]) {
        Ok(Some(flavor)) => match flavor.rgba8_image().filter(craft_platform::clipboard::ClipboardImage::is_whole) {
            Some(image) => {
                if designcraft_engine::cmd::check_pasted_size(image.width, image.height).is_ok() {
                    return Some(ClipboardImage::Pixels { width: image.width, height: image.height, rgba: image.rgba });
                }
                Some(ClipboardImage::BitmapTooLarge { dimensions: Some((image.width, image.height)) })
            }
            None => {
                unreadable = None;
                None
            }
        },
        Err(error) => {
            log::warn!("clipboard image: {error}");
            matches!(error, ClipboardError::TooLarge { .. }).then_some(ClipboardImage::BitmapTooLarge { dimensions: None })
        }
        Ok(None) => None,
    };
    if let Some(ClipboardImage::BitmapTooLarge { dimensions }) = &rejected_bitmap {
        report_rejection(*dimensions);
    } else if unreadable.is_some() {
        return unreadable;
    }
    if has_time()
        && let Some(paths) = clipboard.read_files().ok().flatten()
        && let Some(file) = first_image_file(&paths, rejected_bitmap.is_some(), &has_time)
    {
        return Some(file);
    }
    rejected_bitmap
}

/// The first of `mimes` the clipboard holds, read on a thread of its own within `wait`.
fn read_flavor(mimes: &'static [&'static str], wait: Duration) -> Option<craft_platform::clipboard::Flavor> {
    if wait.is_zero() {
        return None;
    }
    within(&READING, wait, move || {
        let read = clipboard(SystemClipboard::new()).try_read_later(mimes).map_err(|e| log::warn!("clipboard: {e}")).ok().flatten()?;
        read().map_err(|e| log::warn!("clipboard: {e}")).ok().flatten()
    })
}

/// SVG markup from the bytes the clipboard holds: UTF-8, or the UTF-16LE Windows programs put there.
fn svg_text(bytes: &[u8]) -> Option<String> {
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) {
        let units: Vec<u16> =
            bytes.strip_prefix(&[0xff, 0xfe]).unwrap_or(bytes).as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        return String::from_utf16(&units).ok();
    }
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

/// Clears the in-flight flag when the read's thread ends.
struct Reading(&'static AtomicBool);

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// `read`'s result when it arrives within `wait`. A read that takes longer finishes on its own
/// thread and is dropped; until it does, `busy` stays set and no other read starts.
fn within<T: Send + 'static>(busy: &'static AtomicBool, wait: Duration, read: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    if busy.swap(true, Ordering::AcqRel) {
        log::warn!("clipboard: the previous read has not finished");
        return None;
    }
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("clipboard read".into()).spawn(move || {
        let reading = Reading(busy);
        let found = read();
        // The flag is clear before the answer arrives, so the next read of the same Paste can start.
        drop(reading);
        let _ = tx.send(found);
    });
    if let Err(e) = spawned {
        busy.store(false, Ordering::Release);
        log::warn!("clipboard: no thread to read it: {e}");
        return None;
    }
    match rx.recv_timeout(wait) {
        Ok(found) => found,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            log::warn!("clipboard: the clipboard did not answer within {} ms", wait.as_millis());
            None
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => None,
    }
}

/// The first of `paths` that is an image file no larger than [`MAX_PASTED_BYTES`], with its name.
fn first_image_file(paths: &[PathBuf], require_readable: bool, has_time: &impl Fn() -> bool) -> Option<ClipboardImage> {
    paths.iter().take_while(|_| has_time()).find_map(|path| {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if !designcraft_engine::cmd::IMAGE_EXTENSIONS.contains(&ext.as_str()) || std::fs::metadata(path).ok()?.len() > MAX_PASTED_BYTES || !has_time()
        {
            return None;
        }
        // At most one byte past the limit is read, should the file grow after the size check.
        let bytes = designcraft_engine::io::read_capped(path, MAX_PASTED_BYTES).ok().filter(|b| has_time() && b.len() as u64 <= MAX_PASTED_BYTES)?;
        if require_readable {
            designcraft_engine::cmd::pasted_pixels(&bytes)?;
        }
        has_time().then(|| ClipboardImage::File { name: file_name(path), bytes })
    })
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use craft_platform::clipboard::{ClipboardError, MemoryClipboard, RGBA8};

    use super::*;

    #[test]
    fn a_read_that_does_not_answer_is_given_up_and_no_second_one_starts_meanwhile() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let (release, blocked) = mpsc::channel::<()>();
        // The read waits for a message that is only sent after Paste has given up on it.
        assert_eq!(within(&BUSY, Duration::ZERO, move || blocked.recv().ok().map(|()| 1)), None);
        let (started, ran) = mpsc::channel::<()>();
        let second = within(&BUSY, Duration::from_secs(60), move || started.send(()).ok().map(|()| 2));
        assert_eq!(second, None, "refused while the first read waits");
        assert!(ran.try_recv().is_err(), "the second read never ran");
        let _ = release.send(());
        while BUSY.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        assert_eq!(within(&BUSY, Duration::from_secs(60), || Some(3)), Some(3), "an answer is taken as soon as it comes");
    }

    #[test]
    fn the_object_flavours_go_under_the_types_paste_reads() {
        assert_eq!(CRAFT_OBJECTS.mime, designcraft_engine::clipboard::OBJECTS_MIME);
        assert_eq!(PRIVATE.mime, PRIVATE_MIME);
    }

    #[test]
    fn a_read_can_start_as_soon_as_the_one_before_it_answered() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        for n in 0..200 {
            assert_eq!(within(&BUSY, Duration::from_secs(60), move || Some(n)), Some(n));
        }
    }

    #[test]
    fn svg_markup_reads_as_utf8_or_the_utf16_windows_programs_put_there() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
        assert_eq!(svg_text(svg.as_bytes()).as_deref(), Some(svg));
        let mut bom = vec![0xef, 0xbb, 0xbf];
        bom.extend(svg.as_bytes());
        assert_eq!(svg_text(&bom).as_deref(), Some(svg));
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend(svg.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(svg_text(&utf16).as_deref(), Some(svg));
        // Without a byte order mark the NUL after the first character says so.
        assert_eq!(svg_text(&utf16[2..]).as_deref(), Some(svg));
        assert_eq!(svg_text(&[0xff, 0xff, 0xff]), None);
    }

    /// Another app's copy: a PDF of these bytes, with a 2 × 1 bitmap beside it when `bitmap` is set.
    struct PdfAndBitmap {
        pdf: Vec<u8>,
        bitmap: bool,
        oversized: bool,
        files: Vec<PathBuf>,
        rejection: Arc<AtomicBool>,
    }

    impl ClipboardBackend for PdfAndBitmap {
        fn write(&mut self, _: &[Flavor]) -> Result<usize, ClipboardError> {
            Err(ClipboardError::Unavailable)
        }

        fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
            if !self.pdf.is_empty() && mimes.contains(&PDF) {
                return Ok(Some(Flavor::new(PDF, self.pdf.clone())));
            }
            if self.oversized && mimes.contains(&BITMAP) {
                return Err(ClipboardError::TooLarge { limit });
            }
            if !self.files.is_empty() && mimes.contains(&BITMAP) {
                return Ok(Some(Flavor::new(RGBA8, [2u32.to_le_bytes(), 1u32.to_le_bytes()].concat())));
            }
            let mut rgba8 = [2u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
            rgba8.extend([255; 8]);
            Ok((self.bitmap && mimes.contains(&BITMAP)).then(|| Flavor::new(RGBA8, rgba8)))
        }

        fn read_image(&mut self, _: u64) -> Result<Option<craft_platform::clipboard::ClipboardImage>, ClipboardError> {
            Ok(None)
        }

        fn read_files(&mut self, _: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
            assert_eq!(self.rejection.load(Ordering::Relaxed), self.oversized);
            Ok((!self.files.is_empty()).then(|| self.files.clone()))
        }

        fn has(&mut self, mimes: &[&str]) -> bool {
            (!self.pdf.is_empty() && mimes.contains(&PDF)) || ((self.bitmap || !self.files.is_empty()) && mimes.contains(&BITMAP))
        }
    }

    #[test]
    fn the_clipboard_keeps_the_pngs_physical_resolution_for_paste() {
        use serde_json::json;

        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({})).unwrap();
        let frame = session.execute("frame.create", &json!({"rect": [0.0, 0.0, 44.0, 26.0]})).unwrap();
        session.execute("object.fill", &json!({"ids": [frame["id"]], "swatch": "[Black]"})).unwrap();
        session.execute("edit.copy", &json!({})).unwrap();
        let formats = designcraft_engine::cmd::copied_objects(&session).unwrap().formats(&AtomicBool::new(false));
        let png = formats.png.expect("the copied PNG");

        let mut backend = MemoryClipboard::default();
        backend.write(&[Flavor::new(PNG, png.clone())]).unwrap();
        let pasted = read_image(&mut clipboard(backend), |_| {}, || true);
        assert!(matches!(pasted, Some(ClipboardImage::File { bytes, .. }) if bytes == png));
    }

    #[test]
    fn a_pdf_that_is_too_large_or_unreadable_leaves_the_bitmap_beside_it_to_paste() {
        let pasted = |pdf: &[u8], bitmap| {
            let backend = PdfAndBitmap { pdf: pdf.to_vec(), bitmap, oversized: false, files: Vec::new(), rejection: Arc::default() };
            read_image(&mut clipboard(backend), |_| {}, || true)
        };
        let pdf = {
            let mut s = designcraft_engine::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let pdf = s.execute("file.exportPdf", &serde_json::json!({})).unwrap();
            designcraft_engine::cmd::base64_decode(pdf["base64"].as_str().unwrap())
        };
        let is_pdf = |image: Option<ClipboardImage>, pdf: &[u8]| matches!(image, Some(ClipboardImage::File { bytes, .. }) if bytes == pdf);
        let is_bitmap = |image| matches!(image, Some(ClipboardImage::Pixels { width: 2, height: 1, .. }));
        assert!(is_pdf(pasted(&pdf, true), &pdf), "a PDF Paste takes");
        // Zeroed, so the pages of a large one are never touched.
        assert!(is_bitmap(pasted(&vec![0; MAX_PASTED_BYTES as usize + 1], true)), "one byte over the limit: the bitmap");
        let damaged = b"%PDF-1.7\n%%EOF\n";
        assert!(is_bitmap(pasted(damaged, true)), "a PDF that can't be read: the bitmap");
        assert!(is_pdf(pasted(damaged, false), damaged), "with no bitmap, the PDF, so Paste says why it can't");
    }

    /// The in-memory clipboard, whose writes fail while `fail` is set. Clones share it, so a test
    /// copies on it as another app would.
    #[derive(Clone, Default)]
    struct Flaky {
        held: Arc<std::sync::Mutex<MemoryClipboard>>,
        fail: Arc<AtomicBool>,
    }

    impl ClipboardBackend for Flaky {
        fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
            if self.fail.load(Ordering::Relaxed) {
                return Err(ClipboardError::Busy);
            }
            self.held.lock().unwrap().write(flavors)
        }

        fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
            self.held.lock().unwrap().read(mimes, limit)
        }

        fn read_image(&mut self, limit: u64) -> Result<Option<craft_platform::clipboard::ClipboardImage>, ClipboardError> {
            self.held.lock().unwrap().read_image(limit)
        }

        fn read_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
            self.held.lock().unwrap().read_files(limit)
        }

        fn has(&mut self, mimes: &[&str]) -> bool {
            self.held.lock().unwrap().has(mimes)
        }
    }

    #[test]
    fn a_copy_that_could_not_be_written_replaces_the_one_before_it_for_paste_here() {
        let mut s = designcraft_engine::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let doc = s.doc().unwrap().doc.clone();
        let copy =
            || OwnCopy::Objects(Arc::new(designcraft_engine::clipboard::ClipSnapshot { doc: doc.clone(), origin: 0.0, source: None, copy: None }));
        let text = |t: &str| ClipboardFormats { text: Some(t.into()), ..Default::default() };
        let backend = Flaky::default();
        let clip = SystemClip::over(backend.clone());
        let held = |clip: &SystemClip, copy: &OwnCopy| clip.own().is_some_and(|own| own.is(copy));

        let (a, b, c) = (copy(), copy(), copy());
        clip.write(text("A"), Some(a.clone()));
        assert!(held(&clip, &a));
        backend.fail.store(true, Ordering::Relaxed);
        clip.write(text("B"), Some(b.clone()));
        assert_eq!(clip.text().as_deref(), Some("A"), "the clipboard still holds A");
        assert!(held(&clip, &b), "B, copied last, not A");
        backend.fail.store(false, Ordering::Relaxed);
        clip.write(text("C"), Some(c.clone()));
        assert!(held(&clip, &c));
        backend.held.lock().unwrap().write(&[Flavor::text("another app's")]).unwrap();
        assert!(clip.own().is_none(), "another app copied since");
    }

    #[test]
    fn a_copied_file_list_pastes_its_first_image_file() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("designcraft-clipboard-files-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let (text, missing, damaged, png) = (dir.join("notes.txt"), dir.join("gone.png"), dir.join("damaged.png"), dir.join("Photo.PNG"));
        std::fs::write(&text, b"text").unwrap();
        std::fs::write(&damaged, b"damaged PNG").unwrap();
        let pixels = designcraft_engine::cmd::pasted_png(1, 1, vec![0, 0, 0, 255]).unwrap();
        std::fs::write(&png, &pixels).unwrap();
        let picked = first_image_file(&[text, missing, png.clone()], false, &|| true);
        let none = first_image_file(&[dir.join("a.txt")], false, &|| true);
        assert!(first_image_file(std::slice::from_ref(&png), true, &|| false).is_none());
        let paste = |oversized, files| {
            let rejection = Arc::new(AtomicBool::new(false));
            let backend = PdfAndBitmap { pdf: Vec::new(), bitmap: false, oversized, files, rejection: Arc::clone(&rejection) };
            read_image(&mut clipboard(backend), |_| rejection.store(true, Ordering::Relaxed), || true)
        };
        let fallback = paste(false, vec![png.clone()]);
        let oversized_fallback = paste(true, vec![damaged.clone(), png]);
        let oversized_without_file = paste(true, vec![damaged]);
        let _ = std::fs::remove_dir_all(&dir);
        match picked {
            Some(ClipboardImage::File { name, bytes }) => assert_eq!((name.as_str(), bytes.as_slice()), ("Photo.PNG", pixels.as_slice())),
            _ => panic!("the image file is picked"),
        }
        assert!(none.is_none());
        assert!(
            matches!(fallback, Some(ClipboardImage::File { name, .. }) if name == "Photo.PNG"),
            "the copied file outlasts an unreadable bitmap offer"
        );
        assert!(matches!(oversized_fallback, Some(ClipboardImage::File { name, .. }) if name == "Photo.PNG"));
        assert!(matches!(oversized_without_file, Some(ClipboardImage::BitmapTooLarge { dimensions: None })));
    }
}
