//! The system clipboard, through craft-platform. Copy writes through one long-lived handle
//! (`Services::clipboard_write`), which also tells whether the clipboard still holds that copy
//! (`clipboard_holds_ours`). Edit › Paste (`clipboard_text`, `clipboard_svg`, `clipboard_image`)
//! reads SVG under its own type, text, then a PDF or EPS, a bitmap or copied files. Every read except the text's, formats included, runs on its own
//! thread with its own clipboard handle, and Paste waits for it at most the wait it has left
//! (`designcraft_ui_egui::CLIPBOARD_WAIT` in all), so an application that is slow to hand over the
//! clipboard does not freeze the window. While a read that timed out is still waiting, Paste starts
//! no other.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use craft_platform::clipboard::{BITMAP, Clipboard, EPS, Flavor, PDF, PNG, SVG, SystemClipboard};
use designcraft_engine::cmd::ClipboardFormats;
use designcraft_ui_egui::ClipboardImage;

/// The largest image file Paste reads from a copied file list, in bytes.
const MAX_FILE_BYTES: u64 = 256 << 20;

/// A clipboard read is running.
static READING: AtomicBool = AtomicBool::new(false);

/// The window's handle on the system clipboard; clones share it.
#[derive(Clone)]
pub struct SystemClip(Rc<RefCell<Clipboard>>);

impl SystemClip {
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(Clipboard::new(SystemClipboard::new()))))
    }

    /// Replace the clipboard's contents with `formats`, best first (PDF, PNG, text), in one write.
    pub fn write(&self, formats: ClipboardFormats) {
        let ClipboardFormats { pdf, png, text } = formats;
        let flavors: Vec<Flavor> = [pdf.map(|pdf| Flavor::new(PDF, pdf)), png.map(|png| Flavor::new(PNG, png)), text.as_deref().map(Flavor::text)]
            .into_iter()
            .flatten()
            .collect();
        if flavors.is_empty() {
            return;
        }
        if let Err(e) = self.0.borrow_mut().write(&flavors) {
            log::warn!("clipboard: the copy could not be written: {e}");
        }
    }

    /// Nothing was copied since the last [`write`](Self::write), here or in another app.
    pub fn holds_ours(&self) -> bool {
        self.0.borrow_mut().holds_ours()
    }

    /// The clipboard's text, `None` when it holds none.
    pub fn text(&self) -> Option<String> {
        self.0.borrow_mut().read_text().ok().flatten()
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
        within(&READING, wait, || {
            let mut clipboard = Clipboard::new(SystemClipboard::new());
            // A PDF or EPS that can't be read leaves the bitmap beside it to paste.
            let flavor = [&[PDF, EPS, BITMAP][..], &[BITMAP]].into_iter().find_map(|mimes| {
                let read = clipboard.try_read_later(mimes).map_err(|e| log::warn!("clipboard image: {e}")).ok().flatten()?;
                read().map_err(|e| log::warn!("clipboard image: {e}")).ok().flatten()
            });
            if let Some(flavor) = flavor {
                match &*flavor.mime {
                    PDF => return Some(ClipboardImage::File { name: "Pasted graphic.pdf".into(), bytes: flavor.data }),
                    EPS => return Some(ClipboardImage::File { name: "Pasted graphic.eps".into(), bytes: flavor.data }),
                    _ => {
                        let image = flavor.rgba8_image()?;
                        return Some(ClipboardImage::Pixels { width: image.width, height: image.height, rgba: image.rgba });
                    }
                }
            }
            first_image_file(&clipboard.read_files().ok().flatten()?)
        })
    }
}

/// The first of `mimes` the clipboard holds, read on a thread of its own within `wait`.
fn read_flavor(mimes: &'static [&'static str], wait: Duration) -> Option<craft_platform::clipboard::Flavor> {
    if wait.is_zero() {
        return None;
    }
    within(&READING, wait, move || {
        let read = Clipboard::new(SystemClipboard::new()).try_read_later(mimes).map_err(|e| log::warn!("clipboard: {e}")).ok().flatten()?;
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

/// The first of `paths` that is an image file no larger than [`MAX_FILE_BYTES`], with its name.
fn first_image_file(paths: &[PathBuf]) -> Option<ClipboardImage> {
    paths.iter().find_map(|path| {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if !designcraft_engine::cmd::IMAGE_EXTENSIONS.contains(&ext.as_str()) || std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
            return None;
        }
        // At most one byte past the limit is read, should the file grow after the size check.
        let bytes = designcraft_engine::io::read_capped(path, MAX_FILE_BYTES).ok().filter(|b| b.len() as u64 <= MAX_FILE_BYTES)?;
        Some(ClipboardImage::File { name: file_name(path), bytes })
    })
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn a_copied_file_list_pastes_its_first_image_file() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("designcraft-clipboard-files-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let (text, missing, png) = (dir.join("notes.txt"), dir.join("gone.png"), dir.join("Photo.PNG"));
        std::fs::write(&text, b"text").unwrap();
        std::fs::write(&png, b"png bytes").unwrap();
        let picked = first_image_file(&[text, missing, png.clone()]);
        let none = first_image_file(&[dir.join("a.txt")]);
        let _ = std::fs::remove_dir_all(&dir);
        match picked {
            Some(ClipboardImage::File { name, bytes }) => assert_eq!((name.as_str(), bytes.as_slice()), ("Photo.PNG", b"png bytes".as_slice())),
            _ => panic!("the image file is picked"),
        }
        assert!(none.is_none());
    }
}
