use super::state::{ImportRequest, ImportedFile};

pub type ReadFn = Box<dyn Fn(&str) -> Result<Vec<u8>, String>>;

pub type WriteFn = Box<dyn FnMut(&str, &[u8]) -> Result<(), String>>;

pub type OpenAsyncFn = Box<dyn FnMut(ImportRequest)>;

/// Asks for a folder (a browser's folder picker): its documents and font files arrive later
/// through [`Services::inbox`], all at once, each named by its path in the folder.
pub type PickFolderFn = Box<dyn FnMut(ImportRequest)>;

/// Starts a browser download; an error means no file was handed to the user.
pub type DownloadFn = Box<dyn FnMut(&str, &[u8]) -> Result<(), String>>;

pub type ClipboardFn = Box<dyn FnMut() -> Option<String>>;

/// Open a file in its default application, or with `reveal`, show it in the file manager.
pub type OpenPathFn = Box<dyn FnMut(&std::path::Path, bool) -> Result<(), String>>;
/// An image on the system clipboard.
pub enum ClipboardImage {
    /// A bitmap (a screenshot, an image copied in a browser): unpremultiplied RGBA, rows top to
    /// bottom.
    Pixels { width: u32, height: u32, rgba: Vec<u8> },
    /// A bitmap that exceeds the clipboard byte limit or the paste pixel limit.
    BitmapTooLarge { dimensions: Option<(u32, u32)> },
    /// An image file copied in a file manager, or a PDF or EPS the clipboard holds under its own
    /// type: its name and contents.
    File { name: String, bytes: Vec<u8> },
}

impl ClipboardImage {
    /// An image egui delivered with Ctrl/Cmd+V (`Event::PasteImage`). The pixels of an image
    /// past the paste limit are not copied, and pasting it is refused by its size.
    pub fn from_color_image(image: &egui::ColorImage) -> Self {
        let [w, h] = image.size.map(|n| u32::try_from(n).unwrap_or(u32::MAX));
        let rgba = if designcraft_engine::cmd::check_pasted_size(w, h).is_ok() {
            image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect()
        } else {
            Vec::new()
        };
        ClipboardImage::Pixels { width: w, height: h, rgba }
    }
}

/// How long one Paste waits for the system clipboard in all: the reads of one Paste share it.
pub const CLIPBOARD_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// The system clipboard's SVG markup, under its own type (`image/svg+xml`: VectorCraft, Inkscape). The
/// argument is what is left of [`CLIPBOARD_WAIT`]; `None` when there is none or it doesn't answer in time.
pub type ClipboardSvgFn = Box<dyn FnMut(std::time::Duration) -> Option<String>>;

/// The system clipboard's image for Paste chosen from a menu: a PDF, else an EPS, else a bitmap,
/// else the first image file of a copied file list. The argument is what is left of
/// [`CLIPBOARD_WAIT`]; `None` when it holds none or does not answer in time.
pub type ClipboardImageFn = Box<dyn FnMut(std::time::Duration) -> Option<ClipboardImage>>;

/// Replaces the system clipboard's contents with a copy's formats, all in one write, and what
/// marks the copy as this process's for [`ClipboardOwnFn`] (an object copy's snapshot, a text
/// copy's slice).
pub type ClipboardWriteFn = Box<dyn FnMut(designcraft_engine::cmd::ClipboardFormats, Option<designcraft_engine::clipboard::OwnCopy>)>;

/// The [`OwnCopy`](designcraft_engine::clipboard::OwnCopy) [`ClipboardWriteFn`] wrote last while
/// the system clipboard still holds that write: nothing was copied since, here, in another window
/// of this process or in another app. A write that failed leaves the clipboard with the write before
/// it; while it does, its window answers the failed write's copy, the copy made last.
pub type ClipboardOwnFn = Box<dyn FnMut() -> Option<designcraft_engine::clipboard::OwnCopy>>;

/// The first of the given object flavours the system clipboard holds (DesignCraft's own,
/// craft-objects), with its MIME type, read within what is left of [`CLIPBOARD_WAIT`] (the
/// duration); `None` when it holds none or does not answer in time.
pub type ClipboardObjectsFn = Box<dyn FnMut(&'static [&'static str], std::time::Duration) -> Option<(String, Vec<u8>)>>;

/// Keeps the window's frame as the app needs it; called once per frame, before it is laid out.
pub type WindowFrameFn = Box<dyn FnMut()>;

/// Where the pointer is on the screen now, in the system's points from the top left of the main
/// display, before the UI scale: the app divides them by egui's zoom factor to compare them with
/// the window's `inner_rect`. `None` when the system doesn't say.
pub type PointerFn = Box<dyn Fn() -> Option<egui::Pos2>>;

/// Makes the capture a screen colour pick reads instead of the platform's: a fixed one in tests.
pub type ScreenCaptureFn = Box<dyn Fn() -> Box<dyn craft_color_ui::ui::CaptureSource>>;

/// Files delivered asynchronously with their original operation and document identity.
pub type Inbox = std::sync::Arc<std::sync::Mutex<Vec<ImportedFile>>>;

/// Platform services injected by the host (desktop or web). File dialogs aren't among them: the
/// app asks for them itself and the host shows them (`DesignApp::show_file_dialogs`).
#[derive(Default)]
pub struct Services {
    pub read: Option<ReadFn>,
    pub write: Option<WriteFn>,
    /// Asynchronous open dialog for a purpose (`open`, `place`); the chosen file arrives later
    /// through [`Services::inbox`]. In a browser, which has no native dialogs.
    pub open_async: Option<OpenAsyncFn>,
    /// Asynchronous folder picker for a purpose: `package` (open the package's document with its
    /// `Document Fonts`) or `documentFonts` (load a folder's fonts into the requesting document).
    /// In a browser, which can't look beside a file it opens; the desktop app reads the folder
    /// beside the file itself.
    pub pick_folder: Option<PickFolderFn>,
    /// Hand bytes to the user as a named file (browser download). When set, Save uses it
    /// instead of writing to a path, and a file saved under a name goes to the downloads with no
    /// save dialog.
    pub download: Option<DownloadFn>,
    /// Files delivered asynchronously, drained every frame with their captured request context.
    pub inbox: Option<Inbox>,
    /// The system clipboard's text, for Paste chosen from a menu (egui only delivers it with the
    /// paste keys, which a native menu bar takes first).
    pub clipboard_text: Option<ClipboardFn>,
    /// Open a linked file in its application or show it in the file manager (Edit Original,
    /// Reveal in Explorer / Finder). Without it (the web build), Edit Original and Reveal are greyed out.
    pub open_path: Option<OpenPathFn>,
    /// The system clipboard's SVG under its own type, read before its text: Paste prefers it to
    /// the text another app puts beside it.
    pub clipboard_svg: Option<ClipboardSvgFn>,
    /// The system clipboard's image (a PDF or EPS, else a bitmap, else the first image file of a
    /// copied file list), for Paste when the clipboard holds no text or only an image's address.
    pub clipboard_image: Option<ClipboardImageFn>,
    /// Copy and Cut put their formats on the system clipboard through it: text with its slice, or
    /// the copied objects in every flavour with their snapshot. `None`: Copy leaves the system
    /// clipboard alone.
    pub clipboard_write: Option<ClipboardWriteFn>,
    /// The copy made in this process, while the system clipboard still holds it, so Paste pastes
    /// it exactly rather than one of its flavours.
    pub clipboard_own: Option<ClipboardOwnFn>,
    /// Objects another DesignCraft or another Craft app copied, read before the public formats.
    pub clipboard_objects: Option<ClipboardObjectsFn>,
    /// Keeps the undecorated window borderless, so the content and the pointer stay aligned
    /// (Windows custom title bar, #1295). `None` when the window is decorated or the platform
    /// needs no fixing.
    pub window_frame: Option<WindowFrameFn>,
    /// Opens a file in an application, or in its default one (Edit › Edit Original and Edit
    /// With). `None` where no other application can be started (the browser): the commands are
    /// disabled.
    pub launch: Option<crate::edit_original::LaunchFn>,
    /// The applications that can open a file, for Edit › Edit With (macOS). `None`: the submenu
    /// has Other… only.
    pub applications: Option<crate::edit_original::ApplicationsFn>,
    /// Shows a file in the system's file manager (Links › Reveal in Finder, Explorer or File
    /// Manager). `None` where there is none (the browser): the command is disabled.
    pub reveal: Option<crate::reveal::RevealFn>,
    /// The pointer's place on the screen, asked when a file is dropped: a file dragged in from
    /// another application brings no pointer events with it (winit reports none during a drag on
    /// macOS), so without it a drop can't tell which frame it landed on. `None`: a drop without
    /// pointer events fills no frame. A single image dropped on the main window loads the place
    /// cursor instead; other graphics use the middle of the view (`canvas::drop_point`).
    pub pointer: Option<PointerFn>,
    /// Documents the person opens (File › Open, Open Recent, a drop, the operating system) are
    /// read on a worker thread while the UI keeps running, with "Opening …" in the status line.
    /// Off: they open within the command, as scripts' opens always do.
    pub open_in_background: bool,
    /// The capture a screen colour pick reads; `None` captures the screen through the platform.
    pub screen_capture: Option<ScreenCaptureFn>,
}
