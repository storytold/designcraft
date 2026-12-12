//! Agents in the open window: DesignCraft's side of the ArtCraft Launcher's switch.
//!
//! While the person lets agents use DesignCraft (Preferences › AI Agents › Let AI agents use this window; with
//! the suite's `AI-MCP` flag, the ArtCraft Launcher's *Settings › AI agents* switch instead), the
//! desktop app serves agents on loopback and publishes where in its settings folder
//! (`craft_automation::agents::AgentLink`). Plain `designcraft-cli mcp` reads that file
//! before every tool call ([`live`], over the shared `craft_control::agents::Live`), so an MCP
//! client's configuration holds no port and no token, and the app may start, quit or move to
//! another port while the client stays connected. Adding DesignCraft to MCP clients is the
//! launcher's job (one entry for every Craft app); DesignCraft writes no client configuration.
//!
//! What is DesignCraft's here: its launcher id, its agent settings file ([`SETTINGS_FILE`], which
//! the app writes and the CLI reads), the folders a session is confined to ([`roots_for`]) and
//! the `agent_folders` answer ([`folders_answer`]).

use std::cell::{RefCell, RefMut};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use craft_control::agents::{self as shared, AgentFolders, AgentSettings, Consent, HeadlessFolders, Route, WhenAppClosed};
use designcraft_engine::file_access::{Access, AutomationRoots};
use serde_json::{Value, json};

use crate::backend::{Backend, Remote};
use crate::headless::Headless;

/// The id the ArtCraft Launcher's app list names DesignCraft by (its catalog id).
pub const LAUNCHER_APP_ID: &str = "designcraft";
/// The app's name in messages and its default agent folder (`Documents/ArtCraft/Agents/DesignCraft`).
pub const APP_NAME: &str = "DesignCraft";
/// The desktop app's file name beside the CLI (without `.exe`).
pub const APP_EXE: &str = "designcraft";
/// The agent settings in the settings folder: `{"controlPort", "readRoot", "writeRoot",
/// "whenAppClosed", "allowAgentControl"}` (`craft_control::agents::AgentSettings`) and DesignCraft's
/// own consent ([`CONSENT_KEY`]). The app writes it when they change, so `designcraft-cli mcp`
/// reads the current choice before every tool call.
pub const SETTINGS_FILE: &str = "agents.json";
/// The key of DesignCraft's own consent in [`SETTINGS_FILE`]: without the suite's `AI-MCP` flag,
/// Preferences › AI Agents › Let AI agents use this window lets agents into the open window (off
/// until the person turns it on). With the flag the launcher's switch decides instead.
pub const CONSENT_KEY: &str = "connectAgents";
/// The control method the `agent_folders` tool calls.
pub const FOLDERS_METHOD: &str = "agent.folders";

/// The largest settings file read; the settings are a few short strings.
const MAX_SETTINGS_FILE: u64 = 64 * 1024;

/// The agent settings saved in `dir`; the defaults when nothing is saved or the file can't be
/// read, so neither the app nor the CLI fails over them. One bad value resets only itself.
pub fn read_settings(dir: &Path) -> AgentSettings {
    let Some(saved) = read_saved(dir) else { return AgentSettings::default() };
    let mut settings = AgentSettings::default();
    for (key, value) in saved {
        let mut one = serde_json::to_value(&settings).unwrap_or_default();
        if let Some(o) = one.as_object_mut()
            && o.contains_key(&key)
        {
            o.insert(key, value);
            if let Ok(next) = serde_json::from_value(one) {
                settings = next;
            }
        }
    }
    settings
}

/// DesignCraft's own consent saved in `dir` ([`CONSENT_KEY`]): on only when it is saved as `true`.
/// A missing key, any other value, or a file that can't be read is off; a saved Control Port is
/// configuration, not consent.
pub fn read_consent(dir: &Path) -> bool {
    read_saved(dir).is_some_and(|saved| saved.get(CONSENT_KEY) == Some(&Value::Bool(true)))
}

/// The saved agent settings file as a JSON object; `None` when it is missing, too large or not one.
fn read_saved(dir: &Path) -> Option<serde_json::Map<String, Value>> {
    let file = std::fs::File::open(dir.join(SETTINGS_FILE)).ok()?;
    let mut text = String::new();
    if file.take(MAX_SETTINGS_FILE + 1).read_to_string(&mut text).is_err() || text.len() as u64 > MAX_SETTINGS_FILE {
        return None;
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(saved)) => Some(saved),
        _ => None,
    }
}

/// Saves `settings` and DesignCraft's own `consent` ([`CONSENT_KEY`]) in `dir` (created when
/// missing), replacing the file in one step so a `designcraft-cli mcp` reading it at the same time
/// sees the old or the new settings, never half.
pub fn write_settings(dir: &Path, settings: &AgentSettings, consent: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut value = serde_json::to_value(settings).map_err(std::io::Error::other)?;
    if let Some(o) = value.as_object_mut() {
        o.insert(CONSENT_KEY.into(), Value::Bool(consent));
    }
    let text = serde_json::to_vec_pretty(&value).map_err(std::io::Error::other)?;
    // The app's own file: written whatever folders an agent request is confined to.
    designcraft_engine::file_access::unconfined(|| designcraft_engine::atomic::write_atomic(&dir.join(SETTINGS_FILE), &text))
}

/// Whether the person lets agents use DesignCraft now, with the settings saved in `dir`: with the
/// suite's `AI-MCP` flag, the launcher's switch; without it, Let AI agents use this window
/// ([`CONSENT_KEY`]).
pub fn allowed_now(dir: &Path) -> bool {
    shared::agents_allowed(shared::mcp_flag(), shared::launcher_allows(LAUNCHER_APP_ID), read_consent(dir))
}

/// What a session with these folders may read and write: the read folder, and the write folder,
/// which may be read too. No folder at all grants nothing ([`AutomationRoots::none`]), never
/// everything. Nothing may be written in the settings folder `settings` (the agent settings
/// there choose these folders), even when a write folder holds it.
pub fn roots_for(folders: &AgentFolders, settings: Option<&Path>) -> Result<Arc<AutomationRoots>, String> {
    let read: Vec<&Path> = folders.read.iter().chain(folders.write.iter()).map(PathBuf::as_path).collect();
    let write: Vec<&Path> = folders.write.iter().map(PathBuf::as_path).collect();
    let roots = AutomationRoots::new(&read, &write)?.unwrap_or_else(AutomationRoots::none);
    guarded(roots, settings)
}

/// `roots`, with nothing writable in the settings folder `settings`; `Err` when that can't be
/// made sure of.
pub fn guarded(roots: Arc<AutomationRoots>, settings: Option<&Path>) -> Result<Arc<AutomationRoots>, String> {
    match settings {
        Some(dir) => AutomationRoots::denying_writes_in(&roots, dir),
        None => Ok(roots),
    }
}

/// The `agent_folders` answer for a session confined to `roots`, or for one that isn't (`None`:
/// started without automation roots, or the person's own `--control` channel), which says so
/// rather than claim it has no folder.
pub fn folders_answer(roots: Option<&AutomationRoots>) -> Value {
    match roots {
        Some(r) => {
            let mut folders = AgentFolders::default();
            // The write folder is also a read root (see `roots_for`): the first read root is the
            // person's read folder.
            folders.read = r.read_folders().next().map(Path::to_path_buf);
            folders.write = r.write_folders().next().map(Path::to_path_buf);
            shared::folders_answer(&folders)
        }
        None => json!({
            "read_folder": null,
            "write_folder": null,
            "unrestricted": true,
            "note": "This session was started without automation roots: its file commands open and save wherever the user can.",
        }),
    }
}

/// Makes a fresh headless session, with the CLI's own options applied.
pub type HeadlessFn = Box<dyn Fn() -> Result<Headless, String> + Send + Sync>;

/// What plain `designcraft-cli mcp` needs to find the window.
pub struct LiveConfig {
    /// The app's settings folder: connection file, token file and agent settings.
    pub config_dir: PathBuf,
    /// Overrides the app's closed-app choice (`--when-closed`).
    pub when_closed: Option<WhenAppClosed>,
    /// Starts the app; `None` when this install can't.
    pub launch: Option<shared::LaunchFn>,
    pub launch_timeout: Duration,
    /// Whether agents may use the app now, with the settings in this folder ([`allowed_now`]);
    /// tests replace it.
    pub allowed: fn(&Path) -> bool,
    /// The default agent folder for an empty folder setting; tests replace it.
    pub default_folder: Option<PathBuf>,
    /// Makes each new headless session.
    pub headless: HeadlessFn,
    /// The command's automation roots (`--automation-read-root`, `--automation-write-root`): a
    /// headless session works inside them, and the window is used only while its agent folders
    /// lie inside them ([`window_inside`]).
    pub roots: Option<Arc<AutomationRoots>>,
}

impl LiveConfig {
    /// The settings in `config_dir`, the launcher's switch, the default agent folder.
    pub fn new(config_dir: PathBuf, headless: HeadlessFn) -> Self {
        Self {
            config_dir,
            when_closed: None,
            launch: None,
            launch_timeout: shared::LAUNCH_TIMEOUT,
            allowed: allowed_now,
            default_folder: shared::default_folder(APP_NAME),
            headless,
            roots: None,
        }
    }
}

/// A route's backend, whichever call used it last (the server runs one call at a time).
type Shared = Rc<RefCell<Box<dyn Backend>>>;

/// Plain `designcraft-cli mcp`: every call goes to the open window while the person lets agents
/// use it, otherwise to a headless session; a closed app follows the closed-app choice. The lookup
/// is the shared `craft_control::agents::Live`; a session that went headless stays headless.
pub struct Live {
    live: shared::Live<Shared, Shared>,
    /// The command's roots and what the window's folders are checked against ([`window_inside`]).
    roots: Option<Arc<AutomationRoots>>,
    config_dir: PathBuf,
    default_folder: Option<PathBuf>,
    /// Makes the headless session inside the roots for a window whose folders aren't.
    outside: Box<dyn Fn() -> Result<Shared, String>>,
    /// That session once made: it stays, so documents don't move under the agent.
    kept: RefCell<Option<Shared>>,
}

/// `None` when the window's agent folders, saved in `dir` (`default` for an empty setting), lie
/// inside `roots`: the window may read its read folder and read and write its write folder, so
/// the roots must grant the same. Otherwise why not.
pub fn window_inside(roots: &AutomationRoots, dir: &Path, default: Option<&Path>) -> Option<String> {
    let folders = read_settings(dir).folders_with(default);
    let checks = folders.read.iter().map(|f| (f, Access::Read)).chain(folders.write.iter().flat_map(|f| [(f, Access::Read), (f, Access::Write)]));
    for (folder, access) in checks {
        if let Err(e) = roots.check(folder, access) {
            return Some(format!("the {APP_NAME} window's agent folder {} isn't inside the automation roots ({e})", folder.display()));
        }
    }
    None
}

/// Builds plain `mcp`'s backend from `cfg`.
pub fn live(cfg: LiveConfig) -> Live {
    let LiveConfig { config_dir, when_closed, launch, launch_timeout, allowed, default_folder, headless, roots } = cfg;
    let headless = Arc::new(headless);
    let consent = move |dir: &Path| Consent::new(allowed(dir), read_settings(dir));
    let connect = |w: &shared::Window| -> Result<Shared, String> {
        // Signs in now, so a listener that can't prove it holds the token is never used.
        let remote = Remote::agents(w.port, w.token.clone()).map_err(|e| e.to_string())?;
        Ok(Rc::new(RefCell::new(Box::new(remote) as Box<dyn Backend>)))
    };
    let settings_dir = config_dir.clone();
    // A session inside the command's roots (which the caller keeps out of the settings folder).
    let in_roots = {
        let (headless, roots) = (Arc::clone(&headless), roots.clone());
        move || -> Result<Shared, String> {
            let session = headless()?.with_automation_roots(roots.clone()).without_window();
            Ok(Rc::new(RefCell::new(Box::new(session) as Box<dyn Backend>)))
        }
    };
    let outside = in_roots.clone();
    let has_roots = roots.is_some();
    // Without the command's roots, the folders are the app's agent folders, or none.
    let make_headless = move |folders: &HeadlessFolders| -> Result<Shared, String> {
        if has_roots {
            return in_roots();
        }
        let read: Vec<&Path> = folders.read.iter().map(PathBuf::as_path).collect();
        let write: Vec<&Path> = folders.write.iter().map(PathBuf::as_path).collect();
        let roots = match AutomationRoots::new(&read, &write)? {
            Some(roots) => roots,
            // No folder at all. With agents let in, that is an agent folder that couldn't be made:
            // nothing may be opened or saved.
            None if allowed(&settings_dir) && read_settings(&settings_dir).allow_agent_control => AutomationRoots::none(),
            // Agents not let in (any more) and no automation roots: nothing to keep the session to,
            // so it isn't served (rule 18).
            None => {
                return Err(format!(
                    "agents may not use {APP_NAME} now, and this session has no --automation-read-root and --automation-write-root to keep to"
                ));
            }
        };
        let roots = guarded(roots, Some(&settings_dir))?;
        let session = headless()?.with_automation_roots(Some(roots)).without_window();
        Ok(Rc::new(RefCell::new(Box::new(session) as Box<dyn Backend>)))
    };
    let mut shared_cfg = shared::LiveConfig::new(APP_NAME, config_dir.clone(), consent, connect, make_headless);
    shared_cfg.when_closed = when_closed;
    shared_cfg.launch = launch;
    shared_cfg.launch_timeout = launch_timeout;
    shared_cfg.default_folder = default_folder.clone();
    Live { live: shared::Live::new(shared_cfg), roots, config_dir, default_folder, outside: Box::new(outside), kept: RefCell::new(None) }
}

/// `designcraft-cli mcp --connect PORT`: the open window that takes agents on `port`, with its
/// settings in `dir`, signed in with its token. Every call runs inside the window's agent folders,
/// which the window keeps them to as it does plain `mcp`'s calls; with the command's `roots`, those
/// folders must also lie inside them. `Err` says why not when no window takes agents on `port`
/// (an app started with `designcraft --control PORT` keeps agents inside no folders) or when the
/// app answering there keeps them inside none.
pub fn connect_window(dir: &Path, port: u16, roots: Option<&AutomationRoots>, default: Option<&Path>) -> Result<Remote, String> {
    let no_folders = format!(
        "an app started with `{APP_EXE} --control {port}` keeps agents inside no folders, so --connect takes the port {APP_NAME} serves agents on (Preferences › AI Agents › Control Port) while agents may use it"
    );
    let window = match shared::find_window(dir, APP_NAME)? {
        Some(w) if w.port == port => w,
        Some(w) => return Err(format!("the {APP_NAME} window takes agents on port {}, not {port}; {no_folders}", w.port)),
        None => return Err(format!("no {APP_NAME} window takes agents now; {no_folders}")),
    };
    if let Some(why) = roots.and_then(|r| window_inside(r, dir, default)) {
        return Err(why);
    }
    let mut remote = Remote::agents(window.port, window.token).map_err(|e| e.to_string())?;
    // The window says which folders it keeps this channel to; one kept to none isn't served.
    let answer = remote.call(FOLDERS_METHOD, json!({}))?;
    if answer.get("unrestricted").and_then(Value::as_bool) == Some(true) {
        return Err(format!("the {APP_NAME} app on port {port} keeps agents inside no folders; {no_folders}"));
    }
    Ok(remote)
}

impl Live {
    /// The backend this call goes to.
    fn route(&self) -> Result<Shared, String> {
        if let Some(kept) = self.kept.borrow().as_ref() {
            return Ok(Rc::clone(kept));
        }
        Ok(match self.live.resolve()? {
            Route::Window(w) => match self.roots.as_deref().and_then(|r| window_inside(r, &self.config_dir, self.default_folder.as_deref())) {
                None => w,
                Some(why) => {
                    eprintln!("designcraft-cli: {why}; working headless inside the roots");
                    let session = (self.outside)()?;
                    *self.kept.borrow_mut() = Some(Rc::clone(&session));
                    session
                }
            },
            Route::Headless(h) => h,
        })
    }
}

fn lock(shared: &Shared) -> RefMut<'_, Box<dyn Backend>> {
    shared.borrow_mut()
}

impl Backend for Live {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let route = self.route()?;
        lock(&route).call(method, params)
    }

    /// The open window may answer the window's tools; a headless route says it has no window.
    fn has_ui(&self) -> bool {
        true
    }

    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let route = self.route()?;
        lock(&route).write_file(path, bytes)
    }

    fn screenshot_inline(&mut self) -> Result<bool, String> {
        let route = self.route()?;
        lock(&route).screenshot_inline()
    }

    fn describe(&self) -> String {
        if let Some(kept) = self.kept.borrow().as_ref() {
            return lock(kept).describe();
        }
        match self.live.current() {
            Some(Route::Window(w)) => lock(&w).describe(),
            Some(Route::Headless(h)) => lock(&h).describe(),
            None => format!("the open {APP_NAME} window while agents may use it, otherwise its closed-app choice, or headless while they may not"),
        }
    }
}
