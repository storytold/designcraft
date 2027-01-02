//! DesignCraft's egui frontend: an InDesign-style UI over `designcraft-engine`.
//!
//! The UI is thin: every action goes through [`DesignApp::run`], which dispatches UI commands
//! (view/window) here and everything else to the engine. Menus, shortcuts, the ⌘K palette and
//! the control channel ([`control`]) share that entry point.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

/// DesignCraft as craft-update knows it, with its 128 px icon and accent colour: the update
/// prompt shows both, and an AppImage's menu entry gets the icon.
#[cfg(not(target_arch = "wasm32"))]
pub const UPDATE_APP: craft_update::app::App = craft_update::app::App {
    icon_png: Some(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.designcraft.png")),
    accent: Some([0x7b, 0xb5, 0x1c]),
    ..craft_update::suite::DESIGNCRAFT
};

pub mod about;
#[cfg(not(target_arch = "wasm32"))]
pub mod agents;
pub mod appearance;
mod book_preflight;
pub mod canvas;
pub mod channel;
pub mod chrome;
pub mod control;
pub mod credits;
pub mod cursors;
pub mod dialogs;
pub mod dock;
pub mod effects_dialog;
pub mod export_batch_dialog;
pub mod i18n;
mod icon_data;
pub mod icons;
mod ink_manager;
pub mod keys;
mod layout_report;
#[cfg(not(target_arch = "wasm32"))]
mod links_worker;
pub mod list_select;
pub mod menus;
mod new_document;
mod object_control;
pub mod object_style_dialog;
pub mod package_dialog;
mod page_history;
mod panel_docking;
pub mod panels;
mod preflight_options_dialog;
mod preflight_output;
mod preflight_profile_dialog;
mod preflight_worker;
mod prefs;
mod presets_dialog;
pub mod render_worker;
mod rtl;
mod screen_picker;
mod section_options;
mod selection_context;
pub mod separations;
mod shortcut_import;
mod shortcuts_dialog;
pub mod story_editor;
pub mod taskbar;
pub mod theme;
pub mod toolbar;
pub mod updates_ui;
pub mod widgets;
pub mod windowing;

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};

use designcraft_engine::{Session, SnapView, UiRequest, ViewInfo};
use designcraft_geom::{Point, Unit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use control::{ControlRequest, ControlResponse};
pub use prefs::ReadPreferences;
pub use prefs::sync::PrefsSync;

mod app;
mod clock;
mod framework_host;
#[cfg(test)]
mod framework_keys_tests;
mod framework_opacity;
#[cfg(test)]
mod framework_opacity_tests;
#[cfg(test)]
mod framework_review_numeric_owner_tests;
#[cfg(test)]
mod framework_tab_diagnostic_tests;
#[cfg(test)]
mod framework_tab_sdk_tests;
mod framework_transform;
#[cfg(test)]
mod framework_transform_tests;
mod key_dispatch;
mod key_names;
mod services;
mod state;

#[cfg(test)]
use app::browser_import_tests;
pub use app::opens_as_document;
pub use clock::now_ms;
pub use key_names::{drop_key_name_text, is_key_name};
pub use services::{
    CLIPBOARD_WAIT, ClipboardFn, ClipboardImage, ClipboardImageFn, ClipboardObjectsFn, ClipboardOwnFn, ClipboardSvgFn, ClipboardWriteFn, DownloadFn,
    Inbox, OpenAsyncFn, PointerFn, ReadFn, ScreenCaptureFn, Services, WindowFrameFn, WriteFn,
};
pub use state::{
    CanvasCache, ControlBarDock, HiddenPanels, ImportRequest, ImportedFile, PdfExportSettings, Perf, PresentationBackground, PropertiesMore,
    SavedWorkspace, ScreenMode, Shown, UiState, View, next_import_batch,
};

/// The bounded admission policy for `ui.screenshot` captures.
pub(crate) const SCREENSHOT_MAX_REQUESTS: usize = 4;
pub(crate) const SCREENSHOT_MAX_IMAGE_BYTES: usize = 128 * 1024 * 1024;
pub(crate) const SCREENSHOT_MAX_AGGREGATE_BYTES: usize = 256 * 1024 * 1024;

/// The viewport geometry a capture was admitted for.
#[derive(Clone, Copy, PartialEq, Debug)]
struct ScreenshotGeometry {
    width: usize,
    height: usize,
    /// The active document state epoch at admission; a switch or Revert invalidates it.
    document: u64,
    /// Logical size, DPI, zoom and fullscreen state. The window position is deliberately absent:
    /// moving the window does not change the captured surface or its content. eframe 0.37 exposes
    /// no portable surface-generation identity, so a same-size surface recreation is still a
    /// documented qualification gap.
    signature: [u32; 6],
}

/// The document, dialog and keyboard focus an injected input batch was captured for. If any of
/// them changed before a settled UI pass took the batch, the batch no longer belongs to the new
/// state and is discarded instead of replaying stale clicks or text.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct InputGeneration {
    document: u64,
    dialog: Option<egui::Id>,
    focus: Option<egui::Id>,
}

/// One native file drop captured from the raw input. The generation travelled with it so a
/// document, dialog or focus change before the next settled UI pass discards the stale drop.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
struct PendingDrop {
    path: String,
    pointer: Option<egui::Pos2>,
    /// Where the system said the pointer was in the window when this drop's raw input arrived,
    /// for a drop that brought no pointer events ([`crate::Services::pointer`]). Each drop keeps
    /// its own, converted with the window's place and the UI scale of that input.
    system: Option<egui::Pos2>,
    /// Which drop this file came with: files of one raw input share it, so drops that arrive
    /// before the same UI pass stay separate.
    batch: u64,
    // A window without a canvas (e.g. a floating panel) has different placement semantics.
    viewport: egui::ViewportId,
    generation: InputGeneration,
}

/// One admitted `ui.screenshot` request. The token, path, deadline and epoch are app-owned; the
/// shared capture slot only correlates one completion with this record.
struct ShotRequest {
    /// Without a `path`, the PNG goes in the reply (`ui.screenshot {inline: true}`).
    inline: bool,
    token: u64,
    path: Option<String>,
    reply: Sender<ControlResponse>,
    deadline: f64,
    viewport: egui::ViewportId,
    epoch: u64,
    geometry: ScreenshotGeometry,
    reserved_bytes: usize,
    slot: Option<craft_ui::runtime::windows::ScreenshotSlot>,
}

/// What a document's remembered PDF export name is keyed by (#2712): the file the document was
/// saved under, so closing and reopening it in the session finds the name again, or the document's
/// uid while it has no file of its own.
#[derive(PartialEq, Eq, Hash)]
pub(crate) enum PdfExportNameKey {
    File(std::path::PathBuf),
    Open(u64),
}

/// A save that waits for the checks of document `uid`'s linked files ([`DesignApp::waiting_save`]).
pub(crate) struct WaitingSave {
    pub(crate) uid: u64,
    /// The folders in force when the save was asked for (an agent's): it runs inside them later.
    pub(crate) roots: Option<std::sync::Arc<designcraft_engine::file_access::AutomationRoots>>,
    pub(crate) save: Box<dyn FnOnce(&mut DesignApp) -> Result<Value, String>>,
}

/// The session's clipboards as a Paste that asked its profile question saw them: the objects and the formatted
/// text it was pasting, and what the pasted copy loses.
pub(crate) struct AskedPaste {
    pub(crate) clipboard: Option<designcraft_engine::clipboard::ClipSnapshot>,
    pub(crate) text_clipboard: Option<designcraft_engine::clipboard::TextClip>,
    pub(crate) dropped: Vec<String>,
}

pub struct DesignApp {
    pending_pdf: Option<ImportedFile>,
    /// The files of the batch after `pending_pdf`, which wait for its Import Options.
    pending_pdf_rest: Vec<ImportedFile>,
    /// File and message dialogs: asked for during a frame, shown by the host at its end, answered
    /// on a later frame (see `app/file_dialogs.rs`).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) file_dialogs: app::file_dialogs::Dialogs,
    /// The panels of the framework's file service (`framework_host`): the pickers framework features ask for, such
    /// as Import Theme… in Preferences, shown with the app's own dialogs.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) file_panels: craft_dialogs::service::FilePanels,
    /// The dialogs asked for and not yet answered, in order: the same one isn't asked twice.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) asked: Vec<app::file_dialogs::AskKey>,
    /// Dialog answers waiting for an egui dialog to close.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) held_answers: Vec<app::file_dialogs::Held>,
    /// The context the dialogs' wake-up repaints, once the first frame has run.
    #[cfg(not(target_arch = "wasm32"))]
    dialog_wake: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
    /// The id of the dialog open at the last [`DesignApp::show_file_dialogs`].
    #[cfg(not(target_arch = "wasm32"))]
    last_dialog: Option<String>,
    /// The frame a dialog last closed or was replaced in: native dialogs wait until its window has gone.
    #[cfg(not(target_arch = "wasm32"))]
    dialog_closed_frame: Option<u64>,
    pub session: Session,
    pub ui: UiState,
    pub services: Services,
    pub views: HashMap<u64, View>,
    /// Layout ▸ Go Back / Go Forward, by view (like `views`).
    pub(crate) page_history: HashMap<u64, page_history::PageHistory>,
    /// The targeted page of each view, keyed as `views` (session state).
    pub(crate) page_targets: HashMap<u64, state::PageTarget>,
    /// View › Show Hidden Spreads of each view, and what goes with it (session state).
    pub(crate) hidden_spreads: canvas::hidden::HiddenSpreads,
    /// The file name each document's PDF export was last saved under (#2712): its next export
    /// proposes that name instead of the document's. Keyed by the file the document was saved
    /// under, so closing and reopening it in the session finds the name again; a document without
    /// a file of its own is keyed by its uid, and a name remembered there moves to the file's key
    /// when the document is first saved. Where a save is a download the name it went under is no
    /// file, so there it stays keyed by the uid. Like `views` and `page_history`, session state, not
    /// persisted.
    pub(crate) pdf_export_names: HashMap<PdfExportNameKey, String>,
    /// The canonical path each open document's file has, cached for `pdf_export_names`' key
    /// (#2712): filled where the document was opened or saved, because resolving a path can block
    /// on an unreachable share and the export-name proposal must not do that on the UI thread.
    pub(crate) pdf_export_file_keys: HashMap<u64, std::path::PathBuf>,
    /// The preset manager's rows, kept until what they show changes.
    pub(crate) preset_rows: presets_dialog::RowCache,
    /// File › Print's window, while its draft is the open dialog.
    pub(crate) print_dialog: dialogs::print_dialog::host::Runtime,
    /// The canvas cache and rect of the pane in `pane` (the other pane's are in `other_pane`).
    pub canvas: CanvasCache,
    /// Native link checks run separately because an unavailable network share may block for an
    /// operating-system timeout.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) links_worker: links_worker::State,
    pub(crate) link_open: crate::app::link_open::LinkOpen,
    pub(crate) find_missing: Option<Box<dialogs::find_missing::FindMissing>>,
    /// Live preflight: the issues last found for the active document.
    pub(crate) preflight: preflight_worker::State,
    /// The Layers panel's model and view state.
    pub(crate) layers_view: panels::layers::LayersView,
    pub(crate) book_preflight: book_preflight::State,
    pub canvas_rect: Option<egui::Rect>,
    /// The Color Picker eyedropper's screen pick: one at a time, ticked and shown once per pass.
    pub(crate) screen_pick: screen_picker::Picks,
    /// Window › Arrange › Split Window: two views of the document side by side.
    pub split: bool,
    /// Window › Arrange › New Window: the second view in its own window (pane 1).
    pub second_window: bool,
    /// Where that window opened: worked out when it opens and kept while it is open, so a later pass never moves it.
    pub(crate) second_window_place: app::SecondWindowPlace,
    /// The current pane (0 or 1): views, cache and rect refer to it.
    pub pane: u8,
    /// The pane last clicked (menu zoom and scroll go there).
    pub focus_pane: u8,
    /// The document that was active when Home was pressed: the start screen shows over it until another document is
    /// opened or a tab is picked.
    pub(crate) home_over: Option<u64>,
    /// Home, shown in the main window, passed the focus from its pane to the second window's: the pane takes it back when
    /// it is drawn again.
    pub(crate) home_took_focus: bool,
    pub other_pane: Option<(CanvasCache, Option<egui::Rect>)>,
    /// Power Zoom in progress: the zoom to return to and the canvas point it will centre on.
    pub power_zoom: Option<(f64, designcraft_geom::Point)>,
    /// The persisted colour settings have been applied this session.
    pub color_applied: bool,
    /// Dialogs of opens that finished while an open's profile alert waited for its answer, shown in turn once no
    /// dialog is open: a later open never replaces or answers an earlier one's question. Each holds the document
    /// `(uid, identity_epoch)` it is about, if any.
    pub(crate) queued_open_dialogs: std::collections::VecDeque<(Option<(u64, u64)>, dialogs::Dialog)>,
    /// What a Paste that asked its profile question took from the clipboard, so its answer pastes that copy even
    /// when the clipboard holds another one by then.
    pub(crate) asked_paste: Option<AskedPaste>,
    pub perf: Perf,
    pub synthetic: Vec<egui::Event>,
    /// Control input stays separate from native-menu input until its frame is processed.
    pub(crate) control_synthetic: Vec<egui::Event>,
    /// Resolved native menu choices, kept stable across menu rebuilds until input settles.
    native_actions: std::collections::VecDeque<(String, Value)>,
    native_events_pending: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The last frame (`Context::cumulative_frame_nr`) a logic call saw host-ordered work pending in: deliveries wait
    /// for the next one ([`DesignApp::logic`]).
    host_order_frame: Option<u64>,
    control_input_frame: std::sync::Arc<std::sync::atomic::AtomicBool>,
    clipboard_guard_installed: bool,
    /// What control requests copy to and paste from, in place of the system clipboard.
    control_clipboard: app::control_clipboard::ControlClipboard,
    /// Story open in the Story Editor.
    pub story_editor: Option<story_editor::Target>,
    /// The Story Editor's table views and focus moves.
    pub story_editor_view: story_editor::EditorView,
    /// The spelling section of the text context menu, worked out at the right-click.
    pub spelling_context: Option<menus::SpellingContext>,
    control_rx: Option<Receiver<ControlRequest>>,
    /// Agents in the open window through the ArtCraft Launcher's switch ([`agents::Agents`]).
    #[cfg(not(target_arch = "wasm32"))]
    agents: Option<agents::Agents>,
    /// The folders of the agent whose queued input is still being applied: what that input runs is
    /// the agent's, and stays inside them ([`DesignApp::logic`], [`DesignApp::ui`]).
    agent_input_roots: Option<std::sync::Arc<designcraft_engine::file_access::AutomationRoots>>,
    pending_shots: Vec<ShotRequest>,
    queued_shots: Vec<(u64, f64, u32)>,
    shot_token: u64,
    /// The viewport geometry the live screenshot requests were admitted for.
    screenshot_geometry: Option<ScreenshotGeometry>,
    /// Advanced whenever the viewport size, DPI, zoom or surface changes (even back again).
    screenshot_epoch: u64,
    /// A synthetic input step was injected and has not yet reached a settled UI pass.
    synthetic_injected: bool,
    /// The exact events of that batch, so a generation change can remove them from the host's
    /// pending raw input before they reach a UI pass.
    injected_events: Vec<egui::Event>,
    /// The batch came from the control channel (private clipboard and provenance).
    injected_private: bool,
    /// The text of injected batches that no UI pass (settled or discarded) has seen yet. It
    /// outlives its batch: the framework holds what follows a press for the next frame.
    injected_text: Vec<InjectedText>,
    /// For each text in this pass's input, whether each of its occurrences, in order, is one an
    /// injected batch sent.
    injected_text_now: Vec<(String, std::collections::VecDeque<bool>)>,
    /// What the document, dialog and focus were when that batch was injected.
    injected_generation: InputGeneration,
    /// The batch is in the host's pending raw input and not yet consumed by a settled pass.
    injected_pending: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// A settled `run_ui` pass ended since the batch was injected; the next host iteration
    /// acknowledges it. This also covers harnesses that consume the raw input without `app.ui`.
    injected_settled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The end-of-pass settlement observer is installed on the egui context.
    injected_settle_hook: bool,
    /// Native dropped files with the input generation they were captured for, buffered from the
    /// raw input before a pass so hidden logic cannot replay a previous drop.
    #[cfg(not(target_arch = "wasm32"))]
    pending_drops: Vec<PendingDrop>,
    #[cfg(test)]
    logic_tick_ticks: u32,
    #[cfg(test)]
    logic_frame_ticks: u32,
    #[cfg(test)]
    input_ticks: u32,
    styled: bool,
    /// The interface language the UI fonts were installed for (it orders the CJK fallbacks).
    fonts_lang: String,
    /// The installed CJK faces are among the UI fonts (false while the system fonts are still
    /// being cataloged: the fonts are installed again when they are).
    fonts_system: bool,
    pub restyle: bool,
    /// The suite's theme selection and the look it resolves to.
    pub appearance: appearance::Appearance,
    fonts_ready: bool,
    /// Files the operating system asked to open (macOS Finder, Dock, Open With), opened once the
    /// window is ready; see [`DesignApp::open_documents_later`].
    os_documents: Vec<String>,
    pub integrated_titlebar: bool,
    /// The desktop host uses our caption controls and window drag/resize regions (Windows).
    pub custom_titlebar: bool,
    pub(crate) window_maximized: bool,
    /// The main window was checked against its monitor (`fit_window_once`).
    window_fitted: bool,
    pub(crate) pending_window_commands: Vec<egui::ViewportCommand>,
    /// The host installed a native menu bar (macOS): don't draw menus in the window.
    pub native_menu: bool,
    /// The commands the native menu bar gives a key equivalent, with that shortcut: the egui
    /// shortcut handler leaves that key to the bar and runs the command's other bindings itself.
    pub native_shortcuts: std::collections::HashMap<String, String>,
    /// Every command's shortcuts, with the user's changes (`ui.shortcuts`) applied.
    pub keymap: craft_keymap::Keymap,
    pub(crate) key_dispatcher: key_dispatch::Dispatcher,
    /// The open Keyboard Shortcuts dialog.
    pub(crate) shortcut_dialog: Option<Box<shortcuts_dialog::Host>>,
    /// Answers the user gave in an import review (item → command, or none for "No equivalent"), for later imports.
    pub(crate) shortcut_answers: std::collections::BTreeMap<String, Option<craft_keymap::CommandRef>>,
    /// The key codes the user answered in an import review (`key:N` / `mods:N` → chord text, or none), for later imports.
    pub(crate) shortcut_codes: std::collections::BTreeMap<String, Option<String>>,
    last_time: f64,
    /// When recovery data was last written (seconds on the monotonic clock; see [`now_ms`]).
    pub last_recovery: f64,
    /// Recovery data is being written in the background: poll for it, and keep repainting.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) recovery_writing: bool,
    /// The egui context (set by the first UI pass).
    egui_ctx: Option<egui::Context>,
    /// A control-channel request is being handled: commands it runs never read or write the
    /// user's system clipboard (a control client must not see or replace it).
    pub(crate) in_control: bool,
    /// The session's clipboards hold what a paste brought from another process, not a copy made here
    /// ([`DesignApp::keeping_copies`]).
    copy_from_elsewhere: bool,
    /// The last copy's rendered clipboard formats, being made on a worker thread; they are written
    /// when they arrive ([`DesignApp::poll_copy`]).
    #[cfg(not(target_arch = "wasm32"))]
    copying: Option<app::clipboard::Copying>,
    /// Web only: the text the last object copy put on the browser clipboard, which has no owner
    /// signal. Paste with exactly this text pastes the copied objects. Stands in until the shared
    /// clipboard covers the web.
    #[cfg(target_arch = "wasm32")]
    object_clip_text: Option<String>,
    /// The marked text the system IME last sent (`None` once it commits or clears). When the
    /// composition ends some other way (a click, a tool switch), the IME is told to drop it.
    pub(crate) ime_marked: Option<String>,
    /// The keyboard input source the system has selected, as the host last read it (macOS: its
    /// ID, such as `com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese`). `None` where the host
    /// can't tell: see [`Self::set_input_source`].
    pub(crate) input_source: Option<String>,
    /// The system IME must drop its marked text (see [`Self::take_ime_discard`]).
    pub(crate) ime_discard: bool,
    /// The canvas asked for the system IME in the last frame (the web build's text input has the
    /// keyboard then).
    pub(crate) canvas_ime: bool,
    /// Owner/generation/cause bookkeeping for the canvas story's custom IME producer.
    pub(crate) ime_tracker: egui::ime_context::ImeContextTracker,
    /// An IME delete-surrounding request waiting for the Commit in the same event batch.
    pub(crate) pending_ime_delete: Option<(usize, usize, bool)>,
    /// The owner the current composition began in: a late commit may only land there.
    pub(crate) ime_target: Option<egui::ime_context::ImeTarget>,
    /// This pass dropped a late commit or delete for a composition that had already ended: the
    /// system IME must interrupt its copy (as for a click away).
    pub(crate) ime_interrupt: bool,
    /// What the canvas recorded for this pass's IME observation, applied at the end of the pass.
    pub(crate) ime_canvas: Option<canvas::CanvasIme>,
    /// Quit was chosen: close the window on the next frame, as its close button does.
    quit_requested: bool,
    /// An OS close event deferred while a synthetic gesture or native action is pending.
    close_requested_pending: bool,
    /// Close the window without asking about unsaved changes (the control channel's `app.quit`).
    pub(crate) quit_without_asking: bool,
    /// No document is discarded until every unsaved document has an up-to-date approval.
    quitting: Option<QuitState>,
    /// A save waiting for the answer to "IDML can't keep all of this document" (`idmlLoss`).
    pub(crate) lossy_save: Option<menus::LossySave>,
    /// Documents (by uid) whose IDML losses were accepted with Don't ask again: for this session
    /// only, never saved.
    pub(crate) idml_loss_accepted: std::collections::HashSet<u64>,
    /// A save asked for while the open-time checks of the document's linked files run: it runs
    /// once they are done, so the first save already writes the links they confirm.
    pub(crate) waiting_save: Option<WaitingSave>,
    /// Document files being read on worker threads, in the order they were asked for.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) opening: Vec<app::opening::Opening>,
    /// The tool cursor bitmaps handed to the OS.
    pub cursors: cursors::Images,
    /// A panel's live preview (a slider being dragged), committed when it is let go.
    live_preview: LivePreview,
    /// The pilot's field rects from the last pass, as the framework laid them out (tests and `ui.inspect`).
    pub(crate) framework_fields: Vec<(String, egui::Rect)>,
    /// The Opacity pilot's row rects from the last pass (`opacity`, `more`, `slider`), for the tests and
    /// `ui.inspect`.
    pub(crate) framework_opacity_fields: Vec<(String, egui::Rect)>,
    /// The Opacity pilot field's Tab stops from the last pass, as the framework recorded them (index, rect):
    /// the geometry a test needs to say whether the keyboard landed on the component or beside it.
    pub(crate) framework_opacity_component_stops: Vec<(usize, egui::Rect)>,
    pub(crate) updates_rt: updates_ui::Runtime,
    /// What the Data Merge panel's last command reported (a refusal or warnings), shown in the panel.
    pub(crate) data_merge_notice: Option<panels::datamerge::Notice>,
    pub(crate) clipboard_size_status: Option<app::clipboard::BitmapSizeStatus>,
}

/// The preview a panel opened with `edit.preview`: it stays open while a panel holds it each frame.
#[derive(Default)]
struct LivePreview {
    open: bool,
    held: bool,
}

struct QuitState {
    original_active: Option<u64>,
    accepted: HashMap<u64, u64>,
    pending: Option<u64>,
    /// The document whose Save answer went to a save dialog that hasn't answered yet.
    saving: Option<u64>,
    /// The open book whose unsaved changes are being asked about, as `book_mark` gives it.
    book_pending: Option<(String, Vec<u8>)>,
    /// The book whose answer was Don't Save, as it was then: a change since needs its own answer (a Save that worked
    /// leaves nothing unsaved to ask about).
    book_discarded: Option<(String, Vec<u8>)>,
}

/// Whether CJK-only interface is shown (Preferences › Type › Show CJK Features): the explicit
/// preference, else on for a Japanese, Chinese or Korean interface language.
///
/// Every menu item, dialog section and panel field that only CJK typesetting uses goes behind
/// this check, as in InDesign, whose Roman edition leaves those features out. It hides interface
/// only: the commands behind it run whatever it says (from scripts, the control channel and MCP).
/// Story Direction, the vertical type tools, frame grids, Language, Digits and font naming are
/// in both editions and stay outside it.
pub fn cjk_features(app: &DesignApp) -> bool {
    app.session.prefs.cjk_features.unwrap_or_else(|| i18n::is_cjk(&app.ui.language))
}

/// Whether the right-to-left setup controls are shown (Preferences › Type › Show Right-to-Left
/// Features): the explicit preference, else on for a right-to-left interface language.
///
/// It shows paragraph direction in the Control panel, the Paragraph panel, Properties and
/// Paragraph Style Options, binding in New Document, Document Setup and Properties, and the Table
/// panel's direction, so right-to-left setup doesn't weigh on every interface. Like
/// [`cjk_features`] it hides interface only: the commands behind it run whatever it says. The
/// Paragraph panel menu's direction items are shown either way, for the odd paragraph.
pub fn rtl_features(app: &DesignApp) -> bool {
    app.session.prefs.rtl_features.unwrap_or_else(|| i18n::is_rtl(&app.ui.language))
}

/// Whether a right-to-left control is shown: under [`rtl_features`], or when what it sets is
/// already right to left (a right-to-left bound document, table or paragraph), so the preference
/// never hides a setting the document uses. Paragraph direction also shows for a paragraph that
/// holds right-to-left text, where someone typing Arabic or Hebrew looks for it.
pub fn show_rtl_control(app: &DesignApp, already_right_to_left: bool) -> bool {
    already_right_to_left || rtl_features(app)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod window_frame_tests;

#[cfg(test)]
pub(crate) mod test_clipboard;

/// The whole window in a headless test harness, at a chosen window size.
#[cfg(test)]
pub(crate) mod test_window {
    use egui_kittest::Harness;

    pub struct Window {
        pub app: crate::DesignApp,
        ready: bool,
    }

    /// A context with the craft UI runtime installed, as the shipping window's is: the whole UI is the framework's.
    pub fn context() -> egui::Context {
        let ctx = egui::Context::default();
        // Floating panels stay in the test window, where the accessibility tree and the pointer reach them, as they do
        // where egui embeds viewports.
        ctx.set_embed_viewports(true);
        crate::framework_transform::install(&ctx);
        crate::cursors::install(&ctx);
        crate::menus::window_fields::install(&ctx);
        // The framework's services get a frame to route keys and focus in, as `DesignApp::raw_input_hook` gives them
        // each frame in the shipping window; a test that calls the hook replaces it each frame.
        craft_ui_widgets::runtime::frame::set_input(
            &ctx,
            craft_ui_widgets::runtime::frame::FrameInput::new(craft_ui_widgets::runtime::env::RootEnv::new()),
        );
        // From then on each frame is set from the app's own state, as `DesignApp::raw_input_hook` does in the shipping window
        // (its command catalog, host and root values): the window's frame leaves them in the slot for the next frame's input hook.
        let slot = FrameSlot::default();
        ctx.data_mut(|data| data.insert_temp(frame_slot_id(), slot.clone()));
        ctx.add_plugin(FrameInputPlugin(slot));
        ctx
    }

    /// What the window's last frame left for the next frame's input hook.
    type FrameSlot = std::sync::Arc<std::sync::Mutex<Option<craft_ui_widgets::runtime::frame::FrameInput>>>;

    fn frame_slot_id() -> egui::Id {
        egui::Id::unique("test_window_frame_input")
    }

    /// Before each frame, the framework's per-frame input (before the pass, as its docs have it) from the app's state.
    struct FrameInputPlugin(FrameSlot);

    impl egui::Plugin for FrameInputPlugin {
        fn debug_name(&self) -> &'static str {
            "test_window_frame_input"
        }

        fn input_hook(&mut self, ctx: &egui::Context, _: &mut egui::RawInput) {
            let input = self.0.lock().ok().and_then(|slot| slot.clone());
            if let Some(input) = input {
                let _fired = craft_ui_widgets::runtime::frame::take_output(ctx);
                craft_ui_widgets::runtime::frame::set_input(ctx, input);
            }
        }
    }

    /// `Harness::builder()` on a [`context`] with the runtime installed.
    pub fn builder<State>() -> egui_kittest::HarnessBuilder<State> {
        egui_kittest::HarnessBuilder::<State>::default().with_context(context())
    }

    /// The window at `size` with a new document open.
    pub fn open(app: crate::DesignApp, size: egui::Vec2) -> Harness<'static, Window> {
        open_scaled(app, size, 1.0)
    }

    /// The window at a size in points and a scale, with a new document open.
    pub fn open_scaled(app: crate::DesignApp, size: egui::Vec2, pixels_per_point: f32) -> Harness<'static, Window> {
        open_stepped(app, size, pixels_per_point, 0.25)
    }

    /// As `open_scaled`, with `step_dt` seconds between frames (a double-click needs its two
    /// clicks closer together than the default quarter second).
    pub fn open_stepped(app: crate::DesignApp, size: egui::Vec2, pixels_per_point: f32, step_dt: f32) -> Harness<'static, Window> {
        open_on(builder(), app, size, pixels_per_point, step_dt)
    }

    fn open_on(
        builder: egui_kittest::HarnessBuilder<Window>,
        mut app: crate::DesignApp,
        size: egui::Vec2,
        pixels_per_point: f32,
        step_dt: f32,
    ) -> Harness<'static, Window> {
        if app.session.active().is_none() {
            app.run("file.new", serde_json::json!({})).unwrap();
        }
        let mut h = builder.with_size(size).with_pixels_per_point(pixels_per_point).with_max_steps(1000).with_step_dt(step_dt).build_ui_state(
            |ui, w: &mut Window| {
                // The builder runs a frame before the texture size can be raised: skip it.
                if !w.ready {
                    return;
                }
                let ctx = ui.ctx().clone();
                w.app.logic(&ctx);
                w.app.ui(ui);
                // The next frame's input, for a context with the runtime (the plugin of `context`).
                if let Some(slot) = ctx.data(|data| data.get_temp::<FrameSlot>(frame_slot_id()))
                    && let Ok(mut slot) = slot.lock()
                {
                    *slot = Some(w.app.frame_input());
                }
            },
            Window { app, ready: false },
        );
        h.input_mut().max_texture_side = Some(8192);
        h.state_mut().ready = true;
        h.run_steps(6);
        h
    }

    /// The mouse wheel turned over `pos`: positive `delta` moves the content right and down.
    pub fn wheel(h: &mut Harness<'static, Window>, pos: egui::Pos2, delta: egui::Vec2) {
        h.hover_at(pos);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(10);
    }

    /// Ensure a Hebrew face is available for the interface's glyph assertions.
    ///
    /// Canonical craft-fonts builds bundle the face. Optional-input builds can pass
    /// `DESIGNCRAFT_TEST_HEBREW_FONT=/abs/path/NotoSansHebrew.ttf` (the pinned OFL fixture)
    /// and otherwise skip their Hebrew-only assertions explicitly.
    pub fn install_test_hebrew_face() -> bool {
        let db = designcraft_fonts::FontDb::global();
        if db.has_family("Noto Sans Hebrew") {
            return true;
        }
        let Ok(path) = std::env::var("DESIGNCRAFT_TEST_HEBREW_FONT") else { return false };
        designcraft_engine::io::read(path).is_ok_and(|bytes| db.add_font(bytes) > 0)
    }

    /// The outer rect of a side or top panel, from egui's memory.
    ///
    /// 0.37 keys a panel by its *parent Ui's* scope: `Ui::scope_id().with_salt(salt)`. In this
    /// harness the app draws into a Ui the harness owns (a child of the viewport root Ui), so
    /// `Harness::ui_id()` — not the viewport's root id — is the parent to salt.
    pub fn panel_rect(h: &Harness<'static, Window>, id: &str) -> egui::Rect {
        egui::containers::panel::PanelState::load(&h.ctx, h.ui_id().with(id)).map(|s| s.outer_rect).unwrap()
    }

    /// A primary click at `pos`, then a few frames.
    pub fn click_at(h: &mut Harness<'static, Window>, pos: egui::Pos2) {
        h.hover_at(pos);
        h.drag_at(pos);
        h.drop_at(pos);
        h.run_steps(4);
    }
}

/// A text an injected batch sent, on its way to a UI pass.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InjectedText {
    text: String,
    /// When it comes, relative to the frame's pass it joined the input of.
    arrival: InjectedArrival,
}

/// The framework holds what follows a press for the next frame, and held events lead that frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum InjectedArrival {
    /// No press was ahead of it: it ends the pass of the frame it joined, after the user's own.
    Last,
    /// A press was ahead of it, with this many equal texts between them: it is not in the pass
    /// of the frame it joined.
    BehindPress(usize),
    /// It was held with that many equal texts ahead of it, and leads a later frame with them.
    Held(usize),
}
