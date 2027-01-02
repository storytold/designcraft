//! DesignCraft desktop app.
//!
//! Usage: `designcraft [--control <port>] [--sample] [files…]`
//!
//! `--control <port>` (or `DESIGNCRAFT_CONTROL_PORT`) starts a localhost JSON-lines control server:
//! `{"id":1,"method":"ui.inspect","params":{}}` → `{"id":1,"ok":true,"result":…}`.
//! See `designcraft_ui_egui::control` for the methods.
//!
//! The graphics backend (DirectX 12, Vulkan, Metal or OpenGL) and the adapter that draws the
//! window are chosen in `gpu`, with a fallback for a driver or adapter that fails at start-up;
//! `WGPU_BACKEND`, `WGPU_POWER_PREF` and `WGPU_ADAPTER_NAME` override them. Why the app stopped
//! is logged (`logging`), also when the window never opened.
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_os = "macos")]
mod apple_events;
// The build script includes this file by path; the crate needs it only for its tests.
#[cfg(test)]
mod build_channel;
mod build_flavor;
mod clipboard;
mod control_server;
mod gpu;
mod gpu_limits;
mod launch_profile;
mod logging;
#[cfg(target_os = "macos")]
mod native_menu;
mod nightly_session;
#[cfg(target_os = "macos")]
mod open_with;
#[cfg(target_os = "macos")]
mod pointer;
mod process_identity;
mod profile;
mod window;
mod window_frame;

use designcraft_engine::Session;
use designcraft_ui_egui::{DesignApp, Services};

struct App {
    app: DesignApp,
    #[cfg(target_os = "macos")]
    menu: Option<native_menu::NativeMenu>,
    /// The window's start: the adapter and backend chosen for it; see `gpu`.
    startup: std::sync::Arc<gpu::Startup>,
    /// Documents and quit requests from Finder, the Dock and Open With.
    #[cfg(target_os = "macos")]
    apple_events: fmv_macos_events::Inbox,
    /// Frames begun so far.
    frames: u32,
    /// The device whose uncaptured errors are logged once the window is past its start-up frames
    /// (`gpu_limits::log_uncaptured_errors`). Until then wgpu's default handler panics, so a
    /// failing adapter still makes `gpu` start again on the next one.
    log_errors_after_startup: Option<eframe::wgpu::Device>,
    /// The window's size and position, saved for the next launch.
    window: window::Tracker,
    /// The Nightly session record's owner, finished on the one exit path (`on_exit`).
    session: nightly_session::Shared,
    /// Whether this window showed the previous Nightly session's unclean-exit notice.
    unclean_notice_shown: bool,
    /// Reveals that failed on their own thread, for the status line.
    opener_failures: OpenerFailures,
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.startup.enter();
        // Queue/deadline work only. A hidden `run_logic` tick also reports pass index zero, so
        // startup counters and native-menu polling must not live here.
        self.app.logic(ctx);
        self.startup.leave();
    }
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook(ctx, raw);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.startup.enter();
        // `App::ui` is the only signal that a real layout pass ran. A discarded multipass first
        // pass reports index 0 once, so these once-per-frame counters/menu polls still run once.
        if ui.ctx().current_pass_index() == 0 {
            if let Some(note) = self.startup.take_notice() {
                self.app.status(note);
            }
            let failed = std::mem::take(&mut *self.opener_failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
            for line in failed {
                self.app.status(line);
            }
            // The third UI callback: two frames went through `ui`, so the first was presented and
            // the driver survived it (a fault at the first present is what `gpu` falls back for).
            if self.frames == 2 {
                self.startup.presented();
            }
            self.frames = self.frames.saturating_add(1);
            if u64::from(self.frames) >= gpu::STARTUP_FRAMES
                && let Some(device) = self.log_errors_after_startup.take()
            {
                gpu_limits::log_uncaptured_errors(&device);
            }
            #[cfg(target_os = "macos")]
            {
                if self.menu.is_none() && std::env::var_os("DESIGNCRAFT_NO_NATIVE_MENU").is_none() {
                    self.menu = Some(native_menu::NativeMenu::install(&mut self.app, ui.ctx()));
                }
                if let Some(m) = &mut self.menu {
                    m.poll(&mut self.app, ui.ctx());
                }
                // Noted for a start again after a graphics failure, which reopens them (`gpu::restart`).
                self.startup.opening(apple_events::poll(&self.apple_events, &mut self.app, ui.ctx()));
            }
        }
        #[cfg(target_os = "macos")]
        self.app.set_input_source(selected_input_source());
        self.app.ui(ui);
        self.startup.leave();
        #[cfg(target_os = "macos")]
        if self.app.take_ime_discard() {
            discard_marked_text();
        }
        self.window.frame(ui.ctx(), frame.winit_window().map(|window| window.as_ref()));
        // After the frame, never inside it: the dialog answers on a later frame. On macOS Save and
        // message boxes are sheets on this window.
        self.app.show_file_dialogs(Some(&*frame));
    }
    fn on_exit(&mut self) {
        // A normal exit before the third frame is not a crash.
        self.startup.presented();
        // The one exit path, including macOS Dock Quit (`with_close_requested_on_terminate`).
        nightly_session::finish_once(&self.session, self.unclean_notice_shown);
        if let Err(e) = preserve_documents_on_exit(&mut self.app) {
            log::error!("Couldn't preserve documents on exit: {e}");
            eprintln!("designcraft: couldn't preserve documents on exit: {e}");
        }
        save_prefs(&self.app);
        self.window.save();
    }
}

/// Tell the macOS input method to drop its composition (the Type tool kept the marked text as
/// typed). winit's IME toggle only clears its own copy, so the IME would type it again.
#[cfg(target_os = "macos")]
fn discard_marked_text() {
    if let Some(mtm) = objc2::MainThreadMarker::new()
        && let Some(ic) = objc2_app_kit::NSTextInputContext::currentInputContext(mtm)
    {
        ic.discardMarkedText();
    }
}

/// The keyboard input source macOS has selected (its ID), or `None` without a key window. Space
/// in a Japanese input mode types an ideographic space, which winit reports as a plain one.
#[cfg(target_os = "macos")]
fn selected_input_source() -> Option<String> {
    let mtm = objc2::MainThreadMarker::new()?;
    let id = objc2_app_kit::NSTextInputContext::currentInputContext(mtm)?.selectedKeyboardInputSource()?;
    Some(id.to_string())
}

/// Orderly OS termination can bypass egui's cancelable close event. Finish only a complete,
/// current quit plan; otherwise preserve every live document, including edits after the timer.
fn preserve_documents_on_exit(app: &mut DesignApp) -> Result<(), String> {
    app.finish_confirmed_quit()?;
    if app.session.documents().is_empty() {
        return Ok(());
    }
    if app.session.recovery_dir.is_none() {
        return if app.session.documents().iter().any(|d| d.is_dirty()) {
            Err("Recovery is unavailable; unsaved documents could not be preserved on exit".into())
        } else {
            Ok(())
        };
    }
    // Also discard stale recovery for clean documents (for example, Undo back to the saved
    // state after the last timer tick). Never choose a fallback recovery path here.
    app.run("file.recovery.save", serde_json::json!({})).map(|_| ())
}

/// `DESIGNCRAFT_NO_PREFS`: read and write nothing in the settings directory (tests, demos).
fn no_prefs() -> bool {
    std::env::var_os("DESIGNCRAFT_NO_PREFS").is_some()
}

fn prefs_path() -> Option<std::path::PathBuf> {
    profile::config_dir().map(|b| b.join("ui.json"))
}

/// Set when `ui.json` could not be read in full and no copy of it could be kept: the file is
/// then left as it is rather than overwritten.
static KEEP_UI_PREFS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Copy an unreadable (or partly unreadable) `ui.json` beside it, as `ui.unreadable.json` or the
/// first free `ui.unreadable-N.json`, before the next save replaces it. A newer DesignCraft may
/// have written it.
fn keep_unreadable_prefs(path: &std::path::Path, bytes: &[u8]) {
    use std::io::Write as _;
    for n in 1..100u32 {
        let name = if n == 1 { "ui.unreadable.json".to_string() } else { format!("ui.unreadable-{n}.json") };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(path.with_file_name(name)) {
            Ok(mut file) => {
                if file.write_all(bytes).is_ok() {
                    return;
                }
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => break,
        }
    }
    KEEP_UI_PREFS.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn load_prefs(app: &mut DesignApp) {
    if no_prefs() {
        return;
    }
    if let Some(p) = prefs_path()
        && let Ok(bytes) = std::fs::read(&p)
    {
        match designcraft_ui_egui::UiState::read_preferences(&bytes) {
            Ok(read) => {
                app.ui = read.ui;
                if !read.intact {
                    keep_unreadable_prefs(&p, &bytes);
                }
            }
            Err(_) => keep_unreadable_prefs(&p, &bytes),
        }
        app.sync_keymap();
    }
    // Engine preferences (Preferences dialog, favourites…) live beside the UI state.
    if let Some(p) = prefs_path().map(|p| p.with_file_name("prefs.json"))
        && let Ok(bytes) = std::fs::read(&p)
        && let Ok(mut prefs) = serde_json::from_slice::<designcraft_engine::Prefs>(&bytes)
    {
        prefs.sanitize();
        app.session.prefs = prefs;
    }
}

fn save_prefs(app: &DesignApp) {
    if no_prefs() {
        return;
    }
    if let Some(p) = prefs_path() {
        if let Err(e) = std::fs::create_dir_all(p.parent().unwrap_or(std::path::Path::new("."))) {
            log::warn!("prefs: cannot create the folder for {}: {e}", p.display());
        }
        if !KEEP_UI_PREFS.load(std::sync::atomic::Ordering::Relaxed)
            && let Ok(bytes) = serde_json::to_vec_pretty(&app.ui)
            && let Err(e) = std::fs::write(&p, bytes)
        {
            log::warn!("prefs: cannot write {}: {e}", p.display());
        }
        let prefs = p.with_file_name("prefs.json");
        if let Ok(bytes) = serde_json::to_vec_pretty(&app.session.prefs)
            && let Err(e) = std::fs::write(&prefs, bytes)
        {
            log::warn!("prefs: cannot write {}: {e}", prefs.display());
        }
    }
}

fn services(ctx: &egui::Context, opener_failures: &OpenerFailures) -> Services {
    let (ctx, failures) = (ctx.clone(), opener_failures.clone());
    use designcraft_engine::file_access::{check_read, check_write};
    let clip = clipboard::SystemClip::new();
    // An agent's request runs inside its agent folders (`designcraft_ui_egui::agents`): files read
    // and written through these services are checked as the engine's own are. The person's own
    // actions run with no folders in force, so nothing is checked for them.
    Services {
        read: Some(Box::new(|p: &str| {
            check_read(p)?;
            std::fs::read(p).map_err(|e| e.to_string())
        })),
        write: Some(Box::new(|p: &str, b: &[u8]| {
            check_write(p)?;
            designcraft_engine::atomic::write_atomic(std::path::Path::new(p), b).map_err(|e| e.to_string())
        })),
        clipboard_text: Some(Box::new({
            let clip = clip.clone();
            move || clip.text()
        })),
        clipboard_svg: Some(Box::new({
            let clip = clip.clone();
            move |wait| clip.svg(wait)
        })),
        clipboard_image: Some(Box::new({
            let clip = clip.clone();
            move |wait| clip.image(wait)
        })),
        clipboard_write: Some(Box::new({
            let clip = clip.clone();
            move |formats, own| clip.write(formats, own)
        })),
        clipboard_own: Some(Box::new({
            let clip = clip.clone();
            move || clip.own()
        })),
        clipboard_objects: Some(Box::new(move |mimes, wait| clip.objects(mimes, wait))),
        // Edit › Edit Original and Edit With.
        // An opener that gives up after the command returned goes to the status line.
        launch: Some(Box::new({
            let (ctx, failures) = (ctx.clone(), failures.clone());
            move |path: &std::path::Path, app: Option<&std::path::Path>| {
                let (ctx, failures, file) = (ctx.clone(), failures.clone(), path.display().to_string());
                designcraft_ui_egui::edit_original::system_launch(path, app, move |detail| {
                    failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(format!("couldn't open {file}: {detail}"));
                    ctx.request_repaint();
                })
            }
        })),
        #[cfg(target_os = "macos")]
        applications: Some(Box::new(open_with::applications)),
        // Links › Reveal in Finder (Explorer, the file manager).
        // A failure after the command returned goes to the status line, as `open_path`'s does.
        reveal: Some(Box::new({
            let (ctx, failures) = (ctx.clone(), failures.clone());
            move |path: &std::path::Path, select: bool| {
                let (ctx, failures, shown) = (ctx.clone(), failures.clone(), path.display().to_string());
                designcraft_ui_egui::reveal::system_reveal(path, select, move |detail| {
                    failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(format!("couldn't show {shown}: {detail}"));
                    ctx.request_repaint();
                })
            }
        })),
        open_path: Some(Box::new(move |path: &std::path::Path, reveal: bool| open_path(path, reveal, &failures, &ctx))),
        #[cfg(target_os = "macos")]
        pointer: Some(Box::new(pointer::screen_position)),
        open_in_background: true,
        ..Default::default()
    }
}

/// The window's agents link: the person's consent (Let AI agents use this window; with the `AI-MCP` flag the
/// ArtCraft Launcher's switch), the agent settings saved in the settings folder (where `designcraft-cli mcp` reads them) and the folders agent requests run in.
fn agents(ctx: &egui::Context, control_port: Option<u16>) -> designcraft_ui_egui::agents::Agents {
    use designcraft_mcp::agents as cli;
    let dir = profile::config_dir();
    // A file a crashed (or, on macOS, quit) launch left behind names a port nothing serves.
    if let Some(dir) = &dir {
        craft_control::agents::remove_stale_connection(dir);
    }
    let switch = craft_control::agents::AgentSwitch::watch(cli::LAUNCHER_APP_ID, {
        let ctx = ctx.clone();
        move || ctx.request_repaint()
    });
    let settings = dir.as_deref().map(cli::read_settings).unwrap_or_default();
    let consent = dir.as_deref().is_some_and(cli::read_consent);
    let save_dir = dir.clone();
    let save: designcraft_ui_egui::agents::SaveFn = Box::new(move |settings, consent| match &save_dir {
        Some(dir) => cli::write_settings(dir, settings, consent).map_err(|e| format!("couldn't save the agent settings: {e}")),
        None => Err("DesignCraft has no settings folder (no home folder), so the agent settings can't be saved".into()),
    });
    let app = format!("DesignCraft {}", env!("CARGO_PKG_VERSION"));
    let agents = designcraft_ui_egui::agents::Agents::new(dir, app, switch, settings, save, Box::new(agent_scope)).with_consent(consent);
    match control_port {
        Some(port) => agents.launched_with_control(port),
        None => agents,
    }
}

/// What agent requests in the window may do with `folders`: the folder checks a headless agent
/// session runs under (`designcraft-cli mcp`).
fn agent_scope(folders: &craft_control::agents::AgentFolders) -> Result<designcraft_ui_egui::control::AgentScope, String> {
    let roots = designcraft_mcp::agents::roots_for(folders, profile::config_dir().as_deref())?;
    Ok(designcraft_ui_egui::control::AgentScope { folders: designcraft_mcp::agents::folders_answer(Some(&roots)), roots })
}

/// Failures of a reveal, which runs off the UI thread; the window shows them on the status line.
type OpenerFailures = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

/// Opens `path` in its default application, or with `reveal` shows it selected in the file
/// manager, through craft-platform's opener (a browser would show an image instead of opening
/// its editor). An open starts the system's opener and doesn't wait for it, so a file no
/// application takes isn't reported. A reveal can wait up to 2 s for the file manager, so it runs
/// on a thread of its own; its failure goes to `failures` and wakes the window.
fn open_path(path: &std::path::Path, reveal: bool, failures: &OpenerFailures, ctx: &egui::Context) -> Result<(), String> {
    // An absolute path never starts with `-`, which the opener would read as an option.
    let absolute = std::path::absolute(path).map_err(|e| format!("couldn't open {}: {e}", path.display()))?;
    if !reveal {
        // `open_external` reaps the opener once it ends; it takes text, so a path that isn't
        // Unicode goes through `open_file`.
        let opened = match absolute.to_str() {
            Some(text) => craft_platform::open::open_external(text),
            None => craft_platform::open::open_file(&absolute),
        };
        return opened.map_err(|e| format!("couldn't open {}: {e}", absolute.display()));
    }
    let (failures, ctx) = (failures.clone(), ctx.clone());
    std::thread::Builder::new()
        .name("reveal".into())
        .spawn(move || {
            if let Err(e) = craft_platform::open::reveal(&absolute) {
                failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(format!("couldn't show {}: {e}", absolute.display()));
                ctx.request_repaint();
            }
        })
        .map(|_| ())
        .map_err(|e| format!("couldn't show {}: {e}", path.display()))
}

/// The window, Dock, taskbar and Alt-Tab icon. macOS gets Apple's icon grid (transparent margin);
/// elsewhere the full tile. Regenerate with `packaging/icons.sh`.
fn app_icon() -> Option<egui::IconData> {
    // The Nightly keeps the artwork on its deeper field, so a dock or window list shows the channel.
    #[cfg(target_os = "macos")]
    let png: &[u8] = include_bytes!("../../../assets/app-icon/designcraft-macos-512.png");
    #[cfg(not(target_os = "macos"))]
    let png: &[u8] = if designcraft_ui_egui::channel::is_nightly() {
        include_bytes!("../../../assets/app-icon/designcraft-nightly.png")
    } else {
        include_bytes!("../../../assets/app-icon/hicolor/256x256/apps/ai.storyteller.designcraft.png")
    };
    eframe::icon_data::from_png_bytes(png).map_err(|e| log::warn!("app icon: {e}")).ok()
}

/// The control port from `--control <port>` or `DESIGNCRAFT_CONTROL_PORT` (`source`); a value that
/// is not a port is logged and ignored instead of silently starting no control channel.
fn control_port_from(source: &str, value: Option<String>) -> Option<u16> {
    let value = value?;
    let port = value.trim().parse().ok();
    if port.is_none() {
        log::warn!("{source}: {value:?} is not a port number; the control channel is off");
    }
    port
}

/// What [`prepare_launch`] decided before any start-up service ran.
struct Launched {
    /// The arguments left for the ordinary parser (files, and `--` already removed).
    args: Vec<std::ffi::OsString>,
    /// This is the Launcher's nightly-v1 build, started with its profile.
    nightly: bool,
    /// The Nightly session record's owner.
    session: nightly_session::Shared,
    /// The previous Nightly session did not end cleanly.
    unclean: bool,
    /// This window could not take the session record (a second Nightly is running).
    session_unavailable: bool,
}

fn desktop_session() -> bool {
    cfg!(windows)
        || cfg!(target_os = "macos")
        || (cfg!(target_os = "linux") && ["DISPLAY", "WAYLAND_DISPLAY"].into_iter().any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty())))
}

/// Whether a refusal may also open a native message box. Standard error always carries the reason;
/// this only adds a box where one renders without the app's event loop. Never on macOS: rfd's alert
/// there needs the AppKit run loop this start has not reached, so a refused nightly launch hung in
/// an invisible modal instead of exiting (GridCraft Mac smoke, 2026-11-26).
fn refusal_dialog(flavor: build_flavor::BuildFlavor, desktop_session: bool, macos: bool) -> bool {
    build_flavor::needs_native_error(flavor, desktop_session) && !macos
}

/// A Nightly launch that is refused before the window: say why where the user looks.
#[allow(clippy::disallowed_types, reason = "native refusal before any window exists")]
fn report_launch_profile_error(error: &str) {
    eprintln!("DesignCraft launch profile: {error}");
    if refusal_dialog(build_flavor::COMPILED, desktop_session(), cfg!(target_os = "macos")) {
        // Before any window exists, so this is not the in-frame dialog clippy.toml forbids.
        let _ = rfd::MessageDialog::new()
            .set_title("DesignCraft Nightly")
            .set_description(error)
            .set_level(rfd::MessageLevel::Error)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

/// Select the immutable launch profile before any start-up service or side effect: the version
/// answer first, then `craft-nightly` startup/fencing (self-isolating direct nightly launches into
/// the canonical profile root and honoring Launcher `--launch-profile`/`--profile-root` flags),
/// the Windows identity, channel selection, and the session record.
fn prepare_launch() -> Option<Launched> {
    let argv: Vec<_> = std::env::args_os().skip(1).collect();
    // Plain `--version`/`-V` on Nightly: answered before root resolution, process identity, or any
    // window, even in minimal environments without a home directory.
    if build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1 && build_flavor::version_query(&argv) {
        use std::io::Write as _;
        let line = build_flavor::version_line(build_flavor::COMPILED, build_flavor::STABLE_VERSION_LINE, build_flavor::VERSION);
        let _ = writeln!(std::io::stdout(), "{line}");
        return None;
    }
    let spec = launch_profile::spec();
    let launch = craft_nightly::prepare_launch(build_flavor::COMPILED, &spec, argv, &craft_nightly::StartupOptions::new()).unwrap_or_else(|error| {
        report_launch_profile_error(&error.to_string());
        std::process::exit(2)
    });
    if launch.is_version_query() {
        use std::io::Write as _;
        let line = build_flavor::version_line(build_flavor::COMPILED, build_flavor::STABLE_VERSION_LINE, build_flavor::VERSION);
        let _ = writeln!(std::io::stdout(), "{line}");
        return None;
    }
    let nightly = launch.profile.is_nightly();
    if nightly && let Err(error) = process_identity::initialize(true, designcraft_ui_egui::channel::NIGHTLY_APP_ID) {
        report_launch_profile_error(&error.to_string());
        std::process::exit(2);
    }
    let channel = if nightly { designcraft_ui_egui::channel::Channel::NightlyV1 } else { designcraft_ui_egui::channel::Channel::Stable };
    if let Err(error) = designcraft_ui_egui::channel::select(channel, build_flavor::VERSION, option_env!("DESIGNCRAFT_NIGHTLY_COMMIT")) {
        report_launch_profile_error(&error);
        std::process::exit(2);
    }
    let mut session = nightly_session::shared();
    let mut unclean = false;
    let mut session_unavailable = false;
    if nightly {
        match nightly_session::Session::begin_with_health(
            craft_nightly::current_root(),
            build_flavor::VERSION,
            option_env!("DESIGNCRAFT_NIGHTLY_COMMIT"),
        ) {
            Ok((watch, unavailable)) => {
                unclean = watch.as_ref().is_some_and(nightly_session::Session::previous_unclean);
                session_unavailable = unavailable;
                session = nightly_session::shared_with(watch);
            }
            Err(error) => {
                // Standard error only: this runs before the log file exists.
                eprintln!("designcraft: Nightly session state is unavailable: {error}");
                session_unavailable = true;
            }
        }
    }
    Some(Launched { args: launch.passthrough_args, nightly, session, unclean, session_unavailable })
}

/// The ordinary command line, once the launch profile was selected.
#[derive(Default)]
struct AppCommand {
    /// `--control <port>` (Stable only).
    control_port: Option<u16>,
    /// `--sample` (Stable only).
    sample: bool,
    /// A Stable `--version`/`-V`, answered before anything starts.
    version: bool,
    /// Documents to open, in the order they were named.
    files: Vec<String>,
    /// The graphics backends a restart asked to skip ([`gpu::SKIP_ARG`]).
    skip: Vec<String>,
}

/// Read the arguments left after `craft-nightly` strips any launcher protocol header and `--`
/// separator. A direct Nightly launch may still start with a user-supplied `--`, which is dropped
/// once so it is never opened as a document. Stable keeps its control, sample and version options
/// and drops a user's own separator, so a literal `--` is never opened as a document.
fn app_command(args: impl IntoIterator<Item = std::ffi::OsString>, nightly: bool) -> AppCommand {
    let mut command = AppCommand::default();
    let mut args = args.into_iter().peekable();
    if nightly && args.peek().is_some_and(|a| a == "--") {
        args.next();
    }
    while let Some(a) = args.next() {
        let text = a.to_string_lossy().into_owned();
        match text.as_str() {
            "--" if !nightly => {
                command.files.extend(args.map(|rest| rest.to_string_lossy().into_owned()));
                break;
            }
            "--control" if !nightly => command.control_port = control_port_from("--control", args.next().map(|v| v.to_string_lossy().into_owned())),
            "--sample" if !nightly => command.sample = true,
            "--version" | "-V" if !nightly => {
                command.version = true;
                break;
            }
            _ => match gpu::skip_arg(&text) {
                Some(list) => command.skip = list,
                None => command.files.push(text),
            },
        }
    }
    command
}

fn main() -> std::process::ExitCode {
    let Some(launch) = prepare_launch() else { return std::process::ExitCode::SUCCESS };
    // Windows: the update helper is a copy of this program started with `--finish-update`. A
    // Nightly copy is installed and updated by the Launcher, so it never runs the updater.
    #[cfg(windows)]
    if !launch.nightly
        && let Some(result) = craft_update::self_update::finish(&designcraft_ui_egui::UPDATE_APP, &std::env::args_os().skip(1).collect::<Vec<_>>())
    {
        std::process::exit(i32::from(result.is_err()));
    }
    // First, so every start-up record (and the engine's panic hook, installed with the first
    // Session) is captured; see `logging`.
    let logger = logging::install();
    // A Nightly launch is handed files only; its control channel, sample document and graphics
    // restart options are not part of the Launcher's protocol.
    let command = app_command(launch.args, launch.nightly);
    if command.version {
        println!("{}", build_flavor::version_line(build_flavor::COMPILED, build_flavor::STABLE_VERSION_LINE, build_flavor::VERSION));
        return std::process::ExitCode::SUCCESS;
    }
    // A Nightly start never takes the Stable control channel, even from the environment.
    let control_port = command.control_port.or_else(|| {
        if launch.nightly { None } else { control_port_from("DESIGNCRAFT_CONTROL_PORT", std::env::var("DESIGNCRAFT_CONTROL_PORT").ok()) }
    });
    let AppCommand { sample, files, skip, .. } = command;
    // A portable.txt whose DesignCraftData folder cannot be written: the platform folders are used
    // instead (see `profile`), and the user is told, in the log and in the status bar.
    let portable_note = profile::unwritable_portable_dir().map(|dir| {
        log::warn!("portable mode is off: {} cannot be written; settings and recovery use the usual folders", dir.display());
        format!("Portable mode is off: {} cannot be written, so settings are kept in the usual place.", dir.display())
    });
    // The log file lives under the settings directory; opened after the arguments, so `--version`
    // leaves no file behind. Records logged until now are written to it first.
    if let (Some(logger), Some(dir)) = (logger, profile::config_dir()) {
        match logger.attach_dir(&dir.join("logs")) {
            Ok(path) => log::info!("{} {}, log file {}", designcraft_ui_egui::channel::name(), build_flavor::VERSION, path.display()),
            // Standard error only by now (`attach_dir` gave up on the file); unlike `eprintln!`, never panics.
            Err(e) => log::warn!("no log file: {e}"),
        }
    }
    designcraft_engine::cmd::spelling::use_settings_dictionaries(profile::config_dir());
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(designcraft_ui_egui::channel::name())
            .with_inner_size(window::DEFAULT_SIZE)
            .with_min_inner_size(window::MIN_SIZE)
            .with_decorations(!cfg!(target_os = "windows"))
            .with_drag_and_drop(true)
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        // DesignCraft's own FontDb supplies script-specific system fallbacks; egui's system-font
        // provider would put its discovery ahead of that order and change line metrics.
        system_font_fallback: false,
        ..Default::default()
    };
    options.viewport = options.viewport.with_app_id(designcraft_ui_egui::channel::current().app_id());
    if let Some(icon) = app_icon() {
        options.viewport = options.viewport.with_icon(icon);
    }
    // The adapter's largest texture side and buffer instead of eframe's 8192 and wgpu's 256 MiB, so a
    // window across several monitors keeps its surface and a large frame its vertex buffer (see `gpu_limits`).
    gpu_limits::request_adapter_sizes(&mut options);
    // The graphics backend, decided before the window exists: a driver that faults takes the
    // process down before any Rust code can catch it (see `gpu::backend`).
    let fallback = gpu::backend::Fallback::begin(
        if no_prefs() { None } else { profile::config_dir().map(|d| d.join(gpu::backend::FILE)) },
        env!("CARGO_PKG_VERSION"),
        &gpu::backend::skipped_backends(&skip),
    );
    let instance_backends = fallback.as_ref().map(gpu::backend::Fallback::backends);
    let startup = std::sync::Arc::new(gpu::Startup::new(fallback, skip.clone()));
    // The adapter: the GPU that drives the (primary) display unless `WGPU_POWER_PREF` chooses a
    // kind; a GPU without a monitor reset its driver and took every monitor down. Logged first:
    // the first question in every black-window report.
    let power_env = eframe::wgpu::PowerPreference::from_env();
    let power = gpu::power_preference(power_env);
    let displays = gpu::preferred_displays(power_env);
    let chosen_gpu = !gpu::automatic(power_env);
    if chosen_gpu {
        log::info!("graphics processor chosen by WGPU_POWER_PREF ({power:?}): which GPU drives the display isn't considered");
    } else {
        let listed: Vec<String> = displays.iter().map(ToString::to_string).collect();
        log::info!("display GPUs (PCI vendor:device): {}", if listed.is_empty() { "unknown".to_string() } else { listed.join(", ") });
    }
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup {
        if let Some(backends) = instance_backends {
            create.instance_descriptor.backends = backends;
        }
        create.instance_descriptor.flags = gpu::instance_flags();
        // Only adapters that can show the window, in the order `gpu` gives.
        create.native_adapter_selector = Some(gpu::selector(power, displays, startup.clone()));
    }
    gpu::watch_panics();
    gpu::watch_first_frame(startup.clone());
    // winit has no file drag-and-drop on Wayland (only on X11), so dropping images from the file
    // manager showed a "no" cursor. Run through XWayland when it's there; DESIGNCRAFT_WAYLAND=1
    // keeps the native Wayland backend. The cursor faces read the same answer (`windowing::x11`).
    #[cfg(all(unix, not(target_os = "macos")))]
    if designcraft_ui_egui::windowing::x11() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        }));
    }
    // AppKit Dock Quit otherwise terminates before egui can cancel the close. Route it through
    // ordinary CloseRequested events, preserving the same transactional Save/Don't Save flow.
    #[cfg(target_os = "macos")]
    {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_close_requested_on_terminate(true);
        }));
    }
    // Registered before the event loop starts, so it catches the Finder event that launched the app
    // as well as later ones. Lives until the event loop returns; the app creator only borrows it.
    #[cfg(target_os = "macos")]
    let apple_events = apple_events::AppleEvents::install();
    #[cfg(target_os = "macos")]
    let events = &apple_events;
    let created = startup.clone();
    let window_dir = if no_prefs() { None } else { profile::config_dir() };
    // What the app creator needs, copied out of `launch` so the closure does not borrow it.
    let nightly = launch.nightly;
    let session_unavailable = launch.session_unavailable;
    let app_session = launch.session.clone();
    // The same record, for a start that created no window (the creator closure owns the Arc).
    let exit_session = launch.session.clone();
    // Whether the previous Nightly session's notice reaches a window: always when one is shown,
    // and the same answer for the exit paths below.
    let unclean_notice_shown = launch.unclean;
    // A panic that ends the window (egui-wgpu's own) is caught here: never a crash.
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        eframe::run_native(
            designcraft_ui_egui::channel::name(),
            options,
            Box::new(move |cc| {
                let mut restarted = None;
                let mut device = None;
                if let Some(rs) = &cc.wgpu_render_state {
                    device = Some(rs.device.clone());
                    // What a bug report needs to know about the graphics driver.
                    let info = rs.adapter.get_info();
                    log::info!(
                        "graphics: {} on {:?} ({:?}; driver {} {}; power preference {power:?})",
                        info.name,
                        info.backend,
                        info.device_type,
                        info.driver,
                        info.driver_info
                    );
                    let limits = rs.device.limits();
                    log::info!(
                        "graphics: largest texture side {}, largest buffer {} MiB",
                        limits.max_texture_dimension_2d,
                        limits.max_buffer_size >> 20
                    );
                    created.started_with(info.backend);
                    created.created(&cc.egui_ctx);
                    if !skip.is_empty() {
                        // A processor chosen by `WGPU_POWER_PREF` can be the one that can't show the window.
                        let hint = if chosen_gpu { " (without WGPU_POWER_PREF it uses the one that drives your display)" } else { "" };
                        restarted = Some(format!(
                            "The graphics processor tried first couldn't show the window, so DesignCraft started again on {} ({:?}, {:?}){hint}.",
                            info.name.trim(),
                            info.backend,
                            info.device_type
                        ));
                    }
                }
                // Put the window back where it was (still hidden); the first launch keeps the default.
                let saved_window = window_dir.as_deref().and_then(window::load);
                let opened = cc.winit_window().and_then(|w| window::restore(w, saved_window));
                let mut session = Session::new();
                // Crash recovery: reopen what a previous run left unsaved, then keep it current.
                session.recovery_dir = profile::recovery_dir();
                let recovered = session.execute("file.recovery.open", &serde_json::json!({})).ok();
                let opener_failures = OpenerFailures::default();
                let mut app = DesignApp::new(session, services(&cc.egui_ctx, &opener_failures));
                // The window's frame, which the framework's title bar follows: set once, before the runtime is installed.
                app.integrated_titlebar = cfg!(target_os = "macos");
                app.custom_titlebar = cfg!(target_os = "windows");
                // The craft UI framework's runtime, before the context's first pass (it refuses to install
                // inside one): the whole interface is the framework's.
                app.install_native_framework(&cc.egui_ctx, cc);
                if nightly {
                    // Installed and updated by the Launcher: never check the stable feed from here.
                    app.set_updates_managed(Some("ArtCraft Launcher"));
                } else {
                    app.set_startup_update_check(true);
                }
                if let Some(line) = restarted.or_else(|| created.status_line()) {
                    app.status(line);
                }
                // Recovered documents matter more than the graphics note; both are in the log.
                if let Some(n) = recovered.as_ref().and_then(|r| r["opened"].as_array()).map(Vec::len).filter(|n| *n > 0) {
                    app.status(format!("Recovered {n} unsaved document{} from the last session.", if n == 1 { "" } else { "s" }));
                }
                load_prefs(&mut app);
                // Before the files below open, so their open follows the saved colour policies and Ask toggles.
                app.apply_saved_color_settings();
                // Named presets live in files beside the preferences; the legacy lists in prefs.json move there once.
                // Without saved preferences or a config folder they stay in the session's in-memory place.
                if !no_prefs()
                    && let Some(dir) = profile::config_dir()
                {
                    app.session.set_preset_place(designcraft_engine::presets::Place::Folder(Some(dir)));
                    designcraft_engine::presets::migrate_legacy(&mut app.session);
                }
                // The theme the Craft apps share; without saved preferences it stays in memory.
                if !no_prefs() {
                    app.appearance = designcraft_ui_egui::appearance::Appearance::open(&cc.egui_ctx);
                }
                // After `load_prefs`, which replaces the UI state and with it the status line.
                if let Some(note) = portable_note {
                    app.status(note);
                }
                // Last, so the interruption is the line the user reads. Showing it is also what
                // lets this session clear the record instead of passing it on.
                if unclean_notice_shown {
                    app.status("DesignCraft Nightly did not close cleanly last time. Recovered documents are listed below.");
                } else if session_unavailable && nightly {
                    log::warn!("another DesignCraft Nightly holds this profile's session record");
                }
                // The custom title bar's undecorated window must stay borderless, or its caption
                // and border offset the content and the pointer on some Windows systems (#1295).
                app.services.window_frame = window_frame::service(cc, app.custom_titlebar);
                if let Some(port) = control_port {
                    let rx = control_server::start(port, cc.egui_ctx.clone());
                    app = app.with_control(rx);
                }
                // Agents in the open window: while the person lets agents in (Preferences › AI
                // Agents › Let AI agents use this window; with the `AI-MCP` flag, the ArtCraft Launcher's
                // switch), the window serves agents and publishes where. Not in a Nightly session,
                // which the launcher doesn't list. With `--control` the launch
                // options manage the connection for the whole run instead.
                if !nightly {
                    app = app.with_agents(agents(&cc.egui_ctx, control_port));
                }
                if sample {
                    let _ = app.run("file.newSample", serde_json::json!({}));
                }
                for f in files {
                    if let Err(e) = app.open_file("file.open", serde_json::json!({"path": f})) {
                        log::warn!("{f}: {e}");
                    }
                }
                // The first frame is due from now (`gpu::watch_first_frame`).
                created.ready();
                Ok(Box::new(App {
                    app,
                    #[cfg(target_os = "macos")]
                    menu: None,
                    startup: created,
                    #[cfg(target_os = "macos")]
                    apple_events: events.connect(&cc.egui_ctx),
                    frames: 0,
                    log_errors_after_startup: device,
                    window: window::Tracker::new(opened, saved_window, window_dir),
                    session: app_session,
                    unclean_notice_shown,
                    opener_failures,
                }))
            }),
        )
    }))
    .map_err(|payload| designcraft_engine::guard::panic_message(payload.as_ref()));
    // The window's end, or a graphics failure that starts the app again. A failure is logged:
    // standard error and the log file, since a Windows start has no console to show it.
    // Documents that arrived after the last frame, for a start again to open too.
    #[cfg(target_os = "macos")]
    startup.opening(apple_events.queued());
    // Normally `on_exit` already finished it; a graphics failure or a start without a window
    // reaches this path instead, and the second call does nothing.
    nightly_session::finish_once(&exit_session, unclean_notice_shown);
    match gpu::finish(run, &startup) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            log::error!("DesignCraft stopped: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_unreadable_ui_json_is_kept_beside_it() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("designcraft-ui-prefs-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("ui.json");
        super::keep_unreadable_prefs(&path, b"{\"docking\": {\"root\": {\"FutureLayout\": {}}}}");
        super::keep_unreadable_prefs(&path, b"not json");
        let first = std::fs::read(dir.join("ui.unreadable.json")).unwrap();
        let second = std::fs::read(dir.join("ui.unreadable-2.json")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(first.starts_with(b"{\"docking\""), "the first copy is not replaced");
        assert_eq!(second, b"not json");
        assert!(!super::KEEP_UI_PREFS.load(std::sync::atomic::Ordering::Relaxed), "ui.json can be saved once a copy is kept");
    }

    #[test]
    fn the_launcher_separator_is_never_a_file_and_never_hides_a_named_document() {
        let nightly = super::app_command(["--", "--version", "a.dc", "--control", "7979", "--sample"].map(std::ffi::OsString::from), true);
        assert_eq!(nightly.files, ["--version", "a.dc", "--control", "7979", "--sample"]);
        assert!(!nightly.version, "a flag after the separator is a document");
        assert_eq!(nightly.control_port, None);
        assert!(!nightly.sample);

        let direct = super::app_command(["a.dc", "b.idml"].map(std::ffi::OsString::from), true);
        assert_eq!(direct.files, ["a.dc", "b.idml"]);
    }

    #[test]
    fn a_graphics_restart_after_the_separator_keeps_its_skip_list() {
        let nightly = super::app_command(["--", "a.dc", "--gpu-skip=vulkan,gl"].map(std::ffi::OsString::from), true);
        assert_eq!(nightly.files, ["a.dc"]);
        assert_eq!(nightly.skip, ["vulkan", "gl"]);

        let direct = super::app_command(["a.dc", "--gpu-skip=vulkan,gl"].map(std::ffi::OsString::from), true);
        assert_eq!(direct.files, ["a.dc"]);
        assert_eq!(direct.skip, ["vulkan", "gl"]);
    }

    #[test]
    fn stable_keeps_its_options_and_drops_a_user_separator() {
        let stable = super::app_command(["--control", "7979", "--sample", "--", "--version"].map(std::ffi::OsString::from), false);
        assert_eq!(stable.control_port, Some(7979));
        assert!(stable.sample);
        assert_eq!(stable.files, ["--version"]);
        assert!(!stable.version, "a flag after the separator is a document");
        let version = super::app_command([std::ffi::OsString::from("--version")], false);
        assert!(version.version);
        assert!(version.files.is_empty());
    }

    #[test]
    fn control_port_values_that_are_not_ports_are_ignored() {
        assert_eq!(super::control_port_from("--control", Some("7979".into())), Some(7979));
        assert_eq!(super::control_port_from("--control", Some(" 7979 ".into())), Some(7979));
        assert_eq!(super::control_port_from("--control", None), None);
        for bad in ["", "abc", "-1", "65536", "99999999999999999999"] {
            assert_eq!(super::control_port_from("--control", Some(bad.into())), None, "{bad:?}");
        }
    }
}

#[cfg(all(test, unix))]
mod atomic_writer_tests {
    #[test]
    fn desktop_write_preserves_an_existing_reader_and_private_symlink_target() {
        use std::io::Read;
        use std::os::unix::fs::{PermissionsExt, symlink};
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("designcraft-desktop-atomic-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let fixture = Fixture(dir);
        let target = fixture.0.join(format!("{}.png", "a".repeat(243)));
        let old = b"previous private export";
        std::fs::write(&target, old).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        let alias = fixture.0.join("linked.png");
        symlink(target.file_name().unwrap(), &alias).unwrap();
        let mut reader = std::fs::File::open(&target).unwrap();
        let mut write = super::services(&egui::Context::default(), &Default::default()).write.unwrap();
        write(alias.to_str().unwrap(), b"complete new export").unwrap();
        let mut observed = Vec::new();
        reader.read_to_end(&mut observed).unwrap();
        assert!(observed == old, "desktop export changed bytes under an existing reader");
        assert_eq!(std::fs::read(&target).unwrap(), b"complete new export");
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(std::fs::symlink_metadata(alias).unwrap().file_type().is_symlink());
    }
}

#[cfg(test)]
mod exit_recovery_tests {
    use super::*;
    use serde_json::json;

    fn dirty_app(label: &str) -> (DesignApp, std::path::PathBuf) {
        let mut app = DesignApp::new(Session::new(), Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [20, 20, 120, 120]})).unwrap();
        let uid = app.session.active().unwrap().uid;
        let dir = std::env::temp_dir().join(format!("designcraft-exit-{label}-{}-{uid}", std::process::id()));
        assert!(!dir.exists());
        app.session.recovery_dir = Some(dir.clone());
        (app, dir)
    }

    fn close_frame(app: &mut DesignApp, ctx: &egui::Context, close: bool) {
        let mut raw = egui::RawInput::default();
        if close {
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        }
        let mut out = ctx.run_ui(raw, |ui| app.logic(ui.ctx()));
        out.textures_delta.clear();
    }

    #[test]
    fn exit_recovery_preserves_latest_dirty_document_without_mutating_it() {
        let (mut app, dir) = dirty_app("latest");
        app.run("file.recovery.save", json!({})).unwrap();
        app.run("frame.create", json!({"rect": [200, 200, 300, 300]})).unwrap();
        let d = app.session.active().unwrap();
        let (uid, revision, saved_revision, doc, selection, undo, redo) =
            (d.uid, d.revision, d.saved_revision, d.doc.clone(), d.selection.items.clone(), d.history.undo.len(), d.history.redo.len());
        preserve_documents_on_exit(&mut app).unwrap();
        let current = app.session.active().unwrap();
        assert_eq!(
            (current.uid, current.revision, current.saved_revision, &current.selection.items, current.history.undo.len(), current.history.redo.len()),
            (uid, revision, saved_revision, &selection, undo, redo)
        );
        assert!(std::sync::Arc::ptr_eq(&current.doc, &doc));
        assert!(current.is_dirty());
        let recovered = designcraft_engine::cmd::from_bytes(&std::fs::read(dir.join(format!("{uid}.designcraft"))).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&recovered).unwrap(), serde_json::to_value(doc.as_ref()).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exit_recovery_removes_stale_data_after_undo_to_saved_state() {
        let (mut app, dir) = dirty_app("clean");
        let uid = app.session.active().unwrap().uid;
        app.run("file.recovery.save", json!({})).unwrap();
        let entry = dir.join(format!("{uid}.designcraft"));
        assert!(entry.exists());
        app.run("edit.undo", json!({})).unwrap();
        assert!(!app.session.active().unwrap().is_dirty());
        let doc = app.session.active().unwrap().doc.clone();
        preserve_documents_on_exit(&mut app).unwrap();
        assert!(!entry.exists(), "clean exit must not resurrect the pre-Undo edits");
        assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &doc));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exit_recovery_reports_unavailable_or_failed_storage_without_changing_documents() {
        let (mut app, dir) = dirty_app("failure");
        let doc = app.session.active().unwrap().doc.clone();
        app.session.recovery_dir = None;
        assert!(preserve_documents_on_exit(&mut app).unwrap_err().contains("unavailable"));
        std::fs::create_dir(&dir).unwrap();
        let blocked = dir.join("not-a-directory");
        std::fs::write(&blocked, b"preserve this file").unwrap();
        app.session.recovery_dir = Some(blocked.clone());
        assert!(preserve_documents_on_exit(&mut app).is_err());
        assert_eq!(std::fs::read(&blocked).unwrap(), b"preserve this file");
        assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &doc));
        assert!(app.session.active().unwrap().is_dirty());
        assert_eq!(app.session.documents().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exit_recovery_respects_complete_incomplete_stale_and_new_document_quit_plans() {
        for case in ["complete", "incomplete", "stale", "new"] {
            let (mut app, dir) = dirty_app(case);
            if case == "incomplete" {
                app.run("file.new", json!({})).unwrap();
                app.run("frame.create", json!({"rect": [20, 20, 120, 120]})).unwrap();
            }
            app.run("file.recovery.save", json!({})).unwrap();
            let first_uid = app.session.documents()[0].uid;
            let ctx = egui::Context::default();
            close_frame(&mut app, &ctx, true);
            app.ui.dialog.as_mut().unwrap().fields.insert("discard".into(), json!(true));
            designcraft_ui_egui::dialogs::confirm(&mut app).unwrap();
            close_frame(&mut app, &ctx, false);
            if case == "stale" {
                app.run("frame.create", json!({"rect": [200, 200, 300, 300]})).unwrap();
            } else if case == "new" {
                app.run("file.new", json!({})).unwrap();
                app.run("frame.create", json!({"rect": [20, 20, 120, 120]})).unwrap();
            }
            let active = app.session.active().unwrap().uid;
            let before: Vec<_> = app
                .session
                .documents()
                .iter()
                .map(|d| (d.uid, d.revision, d.doc.clone(), d.selection.items.clone(), d.history.undo.len(), d.history.redo.len()))
                .collect();
            preserve_documents_on_exit(&mut app).unwrap();
            if case == "complete" {
                assert!(app.session.documents().is_empty());
                assert!(!dir.join(format!("{first_uid}.designcraft")).exists(), "accepted Don't Save must not be recovered");
            } else {
                assert_eq!(app.session.documents().len(), before.len(), "{case}");
                assert_eq!(app.session.active().unwrap().uid, active, "{case}");
                for (d, (uid, revision, doc, selection, undo, redo)) in app.session.documents().iter().zip(before) {
                    assert_eq!(
                        (d.uid, d.revision, &d.selection.items, d.history.undo.len(), d.history.redo.len()),
                        (uid, revision, &selection, undo, redo),
                        "{case}"
                    );
                    assert!(std::sync::Arc::ptr_eq(&d.doc, &doc), "{case}");
                    let recovered = designcraft_engine::cmd::from_bytes(&std::fs::read(dir.join(format!("{uid}.designcraft"))).unwrap()).unwrap();
                    assert_eq!(serde_json::to_value(&recovered).unwrap(), serde_json::to_value(doc.as_ref()).unwrap(), "{case}");
                }
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[cfg(test)]
mod refusal_dialog_tests {
    use super::refusal_dialog;
    use crate::build_flavor::BuildFlavor;

    #[test]
    fn a_refusal_never_blocks_on_a_modal_before_the_event_loop_on_macos() {
        assert!(refusal_dialog(BuildFlavor::NightlyV1, true, false), "a desktop refusal still shows the box where one renders");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, true, true), "macOS has no run loop yet: the modal would hang");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, false, false), "a headless session has no box");
        assert!(!refusal_dialog(BuildFlavor::Stable, true, false), "only a nightly refusal explains itself in a box");
    }
}
