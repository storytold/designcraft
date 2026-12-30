//! Edit › Edit Original and Edit › Edit With: open a placed graphic's linked file in another
//! application, then pick up the edit when the window is back in front.
//!
//! The engine says which files those are (`links.originalFiles`); starting another application is
//! the host's job, through [`crate::Services::launch`] (the desktop app installs
//! [`system_launch`]; the browser build has none, so the commands are disabled there). The
//! applications Edit With lists come from [`crate::Services::applications`] (macOS Launch
//! Services in the desktop app); without it the submenu holds Other… only, which asks for an
//! application.
//!
//! An edited file is remembered with its size and time. When the window gains focus again, each
//! remembered file of the active document is looked at (metadata only) and a changed one is
//! updated (one `links.update {assets}` for all of them, so the changes are one undo step), as the
//! reference app updates a link edited this way. A save
//! that lands after the window is back in front (an editor that saves when it is switched away
//! from, or in the background) is picked up by the link watch's next check
//! ([`crate::link_watch`]), which calls [`refresh_edited`] whenever it finds a modified link
//! while the window is in front.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::DesignApp;
use crate::app::file_dialogs::{Bound, with_path};
use crate::menus::Item;

/// Edit › Edit Original.
pub const EDIT_ORIGINAL: &str = "links.editOriginal";
/// Edit › Edit With › an application, or Other….
pub const EDIT_WITH: &str = "links.editWith";
/// The Edit › Edit With submenu, whose applications come before Other….
pub const EDIT_WITH_MENU: &str = "Edit/Edit With";

/// Why the commands can't run in this host.
const UNAVAILABLE: &str = "opening files in other applications isn't available here";

/// An application that can open a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppChoice {
    /// As the menu shows it ("Preview").
    pub name: String,
    /// What [`crate::Services::launch`] is given (an `.app` bundle on macOS, a program elsewhere).
    pub path: PathBuf,
}

/// Opens `file` in `app`, or in the system's default application for its type.
pub type LaunchFn = Box<dyn FnMut(&Path, Option<&Path>) -> Result<(), String>>;

/// The applications that can open a file, the default first.
pub type ApplicationsFn = Box<dyn Fn(&Path) -> Vec<AppChoice>>;

/// A file opened for editing, and how it was then.
struct Edited {
    doc: u64,
    asset: u64,
    path: PathBuf,
    stamp: Option<Stamp>,
    /// The stamp an update failed at: the file isn't read again until it changes once more.
    failed: Option<Stamp>,
}

/// A file's size and modification time.
type Stamp = (u64, Option<std::time::SystemTime>);

/// What Edit Original remembers between frames.
#[derive(Default)]
pub(crate) struct State {
    edited: Vec<Edited>,
    /// Whether the window had focus on the last frame (`None` before the host said).
    focused: Option<bool>,
    /// The applications for the file last asked about (Launch Services is asked once per file). Behind a lock so the
    /// menu bar, which reads the app, can fill it.
    apps: std::sync::Mutex<Option<(PathBuf, Vec<AppChoice>)>>,
}

/// Run `links.editOriginal` or `links.editWith`; `None` if `id` is neither.
pub(crate) fn run(app: &mut DesignApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    Some(match id {
        EDIT_ORIGINAL => edit_original(app, p),
        EDIT_WITH => edit_with(app, p),
        _ => return None,
    })
}

/// Whether the commands can run: the host can launch applications and some selected graphic is
/// linked to a file on disk.
pub fn available(app: &DesignApp) -> bool {
    app.services.launch.is_some() && designcraft_engine::cmd::can_edit_original(&app.session)
}

/// The params the engine reads: the Links panel's `asset`, or `ids`.
fn target(p: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for k in ["asset", "ids"] {
        if let Some(v) = p.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    Value::Object(out)
}

fn originals(app: &DesignApp, p: &Value) -> Result<Vec<designcraft_engine::cmd::LinkOriginal>, String> {
    designcraft_engine::cmd::link_originals(&app.session, &target(p)).map_err(|e| e.to_string())
}

fn edit_original(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let files = originals(app, p)?;
    open_all(app, &files, None)
}

/// Opens each file (in `with`, or its default application) and remembers each one as soon as it
/// is open, so a later file that fails to open doesn't lose the update of those opened before it.
fn open_all(app: &mut DesignApp, files: &[designcraft_engine::cmd::LinkOriginal], with: Option<&Path>) -> Result<Value, String> {
    if app.services.launch.is_none() {
        return Err(unavailable(app));
    }
    let mut opened: Vec<String> = Vec::new();
    for f in files {
        if let Err(e) = open_one(app, f, with) {
            // Say which files were opened already: they stay remembered and are updated when saved.
            return Err(if opened.is_empty() {
                e
            } else {
                crate::i18n::tr(&app.ui.language, "{error} Opened before it: {files}").replace("{error}", &e).replace("{files}", &opened.join(", "))
            });
        }
        remember(app, std::slice::from_ref(f));
        opened.push(f.path.to_string_lossy().to_string());
    }
    Ok(json!({ "opened": opened }))
}

/// Opens one file; the error is the message to show.
fn open_one(app: &mut DesignApp, f: &designcraft_engine::cmd::LinkOriginal, with: Option<&Path>) -> Result<(), String> {
    let lang = app.ui.language.clone();
    #[cfg(not(any(target_arch = "wasm32", target_os = "macos", target_os = "windows")))]
    if with.is_none() {
        check_not_executable(&f.path, &lang)?;
    }
    let launch = app.services.launch.as_mut().ok_or_else(|| crate::i18n::tr(&lang, UNAVAILABLE).to_string())?;
    launch(&f.path, with)
        .map_err(|e| crate::i18n::tr(&lang, "couldn't open {file}: {error}").replace("{file}", &f.path.display().to_string()).replace("{error}", &e))
}

/// Why the commands can't run in this host, in the app's language.
fn unavailable(app: &DesignApp) -> String {
    crate::i18n::tr(&app.ui.language, UNAVAILABLE).to_string()
}

fn edit_with(app: &mut DesignApp, p: &Value) -> Result<Value, String> {
    let files = originals(app, p)?;
    if p.get("list").and_then(Value::as_bool) == Some(true) {
        let Some(first) = files.first() else { return Ok(json!([])) };
        let apps = applications_for(app, &first.path);
        return Ok(Value::Array(apps.iter().map(|a| json!({"name": a.name, "path": a.path.to_string_lossy()})).collect()));
    }
    if app.services.launch.is_none() {
        return Err(unavailable(app));
    }
    match p.get("app") {
        Some(v) => {
            let with = v.as_str().filter(|s| !s.trim().is_empty()).ok_or("links.editWith: `app` must be the path of an application")?;
            let with = Path::new(with);
            #[cfg(not(target_arch = "wasm32"))]
            check_application(with).map_err(|e| format!("links.editWith: {e}"))?;
            open_all(app, &files, Some(with))
        }
        // Other…: choose the application, then open the files in it.
        None => {
            let mut p = p.clone();
            // The graphics are the ones chosen now, not those selected when the dialog answers.
            if p.get("asset").is_none_or(Value::is_null) && p.get("ids").is_none() {
                let ids: Vec<u64> = app.session.active().map(|d| d.selection.items.iter().map(|i| i.0).collect()).unwrap_or_default();
                if !p.is_object() {
                    p = json!({});
                }
                p["ids"] = json!(ids);
            }
            app.ask_open("application", Bound::Document, move |app, path| edit_with(app, &with_path(&p, "app", path)))
        }
    }
}

/// Whether `app` is something `links.editWith` may start: the absolute path of an application
/// bundle (`.app`) on macOS, of an `.exe` on Windows, or of an executable regular file elsewhere.
/// A control client names it, so anything else (a script, a document, a relative name the
/// launcher would look up) is refused: the command opens files in applications and runs nothing
/// else.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn check_application(app: &Path) -> Result<(), String> {
    if !app.is_absolute() {
        return Err(format!("{}: not an absolute path to an application", app.display()));
    }
    if designcraft_engine::io::is_application(app) { Ok(()) } else { Err(format!("{} isn't an application", app.display())) }
}

/// Refuses a file marked executable: the Linux opener (`xdg-open`) may run such a file whatever
/// its name says, and a linked file's permissions come with the document's folder, not from the
/// user. Opening it in a chosen application (Edit With) only hands it over as an argument. The
/// message is in `lang`.
#[cfg(not(any(target_arch = "wasm32", target_os = "macos", target_os = "windows")))]
pub(crate) fn check_not_executable(file: &Path, lang: &str) -> Result<(), String> {
    if designcraft_engine::io::is_executable(file) {
        Err(crate::i18n::tr(lang, "{file} is marked executable, so it isn't opened: use Edit With to choose an application")
            .replace("{file}", &file.display().to_string()))
    } else {
        Ok(())
    }
}

/// The applications that can open `file`, asked of the host once per file.
fn applications_for(app: &DesignApp, file: &Path) -> Vec<AppChoice> {
    let mut cached = app.edit_original.apps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, apps)) = &*cached
        && at == file
    {
        return apps.clone();
    }
    let apps = app.services.applications.as_ref().map(|f| f(file)).unwrap_or_default();
    *cached = Some((file.to_path_buf(), apps.clone()));
    apps
}

/// Edit › Edit With's applications for the selection (`links.editWith {app}`), then a separator;
/// nothing when there are none.
pub fn edit_with_items(app: &DesignApp) -> Vec<Item> {
    edit_with_items_for(app, &Value::Null)
}

/// [`edit_with_items`] for the graphics `target` names (the Links panel's `{asset}`).
pub(crate) fn edit_with_items_for(app: &DesignApp, target_params: &Value) -> Vec<Item> {
    if app.services.launch.is_none() {
        return Vec::new();
    }
    let Some(first) = originals(app, target_params).ok().and_then(|f| f.into_iter().next()) else { return Vec::new() };
    let mut out: Vec<Item> = applications_for(app, &first.path)
        .into_iter()
        .map(|a| {
            let mut params = target(target_params);
            params["app"] = json!(a.path.to_string_lossy());
            Item::Cmd { label: a.name, id: EDIT_WITH.into(), params, shortcut: None }
        })
        .collect();
    if !out.is_empty() {
        out.push(Item::Sep);
    }
    out
}

/// Draws [`edit_with_items_for`] as menu rows (application names are not translated); the row picked, as the
/// command and params to run.
pub(crate) fn edit_with_rows(app: &DesignApp, ui: &mut egui::Ui, target_params: &Value) -> Option<(String, Value)> {
    use craft_ui::contract::{Props as _, Show as _};
    use craft_ui::display::Divider;
    use craft_ui::menu::MenuItem;
    let mut picked = None;
    for it in edit_with_items_for(app, target_params) {
        match it {
            Item::Cmd { label, id, params, .. } => {
                let tip = params["app"].as_str().unwrap_or_default().to_string();
                if MenuItem::new(crate::menus::row_label(&label)).tooltip(tip).show(ui).ran {
                    picked = Some((id, params));
                }
            }
            Item::Sep => {
                Divider::horizontal().show(ui);
            }
            Item::Sub(..) => {}
        }
    }
    picked
}

/// A file's size and time, without reading it.
fn stamp(path: &Path) -> Option<Stamp> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let m = designcraft_engine::io::metadata(path).ok()?;
        Some((m.len(), m.modified().ok()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        None
    }
}

fn remember(app: &mut DesignApp, files: &[designcraft_engine::cmd::LinkOriginal]) {
    let Some(doc) = app.session.active().map(|d| d.uid) else { return };
    for f in files {
        let stamp = stamp(&f.path);
        let e = Edited { doc, asset: f.asset.0, path: f.path.clone(), stamp, failed: None };
        match app.edit_original.edited.iter_mut().find(|x| x.doc == doc && x.asset == f.asset.0) {
            Some(x) => *x = e,
            None => app.edit_original.edited.push(e),
        }
    }
}

/// Once per frame: when the window gains focus again, update the edited links that changed.
pub(crate) fn on_frame(app: &mut DesignApp, ctx: &egui::Context) {
    focus(app, ctx.input(|i| i.viewport().focused));
}

/// The window's focus this frame, as the host reports it.
fn focus(app: &mut DesignApp, focused: Option<bool>) {
    let was = std::mem::replace(&mut app.edit_original.focused, focused);
    if focused == Some(true) && was == Some(false) && !app.edit_original.edited.is_empty() {
        refresh_edited(app);
    }
}

/// Updates the edited links of the active document whose files changed since they were opened
/// (or last updated) → how many links were updated. Only their metadata is read unless they
/// changed; a file that is gone is left for the Links panel to show as missing.
pub(crate) fn refresh_edited(app: &mut DesignApp) -> u64 {
    let open: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
    app.edit_original.edited.retain(|e| open.contains(&e.doc));
    let Some(active) = app.session.active().map(|d| d.uid) else { return 0 };
    // During a gesture its next preview would undo the update: the link watch asks again after.
    if crate::link_watch::interacting(app) {
        return 0;
    }
    let mut edited = std::mem::take(&mut app.edit_original.edited);
    // Each changed file's asset and the stamp it is updated from.
    let mut changed: Vec<(u64, Option<Stamp>)> = Vec::new();
    for e in edited.iter_mut().filter(|e| e.doc == active) {
        let now = stamp(&e.path);
        if now.is_none() || now == e.stamp || now == e.failed {
            continue;
        }
        // Relinked since it was opened: the file edited is no longer this graphic's, and
        // updating would read the new link instead. Forgotten below.
        if !still_linked(app, e) {
            e.stamp = None;
            e.path = PathBuf::new();
            continue;
        }
        changed.push((e.asset, now));
    }
    edited.retain(|e| !e.path.as_os_str().is_empty());
    // Every file changed since the last look, updated in one undo step. One that can't be read fails them all, so then
    // each is updated on its own: the rest still update, and only the bad one waits for its next change.
    let mut updated = 0;
    let mut update = |app: &mut DesignApp, files: &[(u64, Option<Stamp>)]| -> Result<(), String> {
        let assets: Vec<u64> = files.iter().map(|(asset, _)| *asset).collect();
        let result = app.run("links.update", json!({ "assets": assets }));
        if let Ok(r) = &result {
            updated += r["updated"].as_u64().unwrap_or(0);
        }
        for e in edited.iter_mut().filter(|e| e.doc == active) {
            if let Some((_, now)) = files.iter().find(|(asset, _)| *asset == e.asset) {
                match &result {
                    Ok(_) => (e.stamp, e.failed) = (*now, None),
                    Err(_) => e.failed = *now,
                }
            }
        }
        result.map(|_| ())
    };
    if !changed.is_empty()
        && let Err(err) = update(app, &changed)
    {
        let mut errors = vec![err];
        if changed.len() > 1 {
            errors = changed.iter().filter_map(|file| update(app, std::slice::from_ref(file)).err()).collect();
        }
        if let Some(err) = errors.into_iter().next() {
            app.status(err);
        }
    }
    // Links opened meanwhile (from the update's status, never) come after the ones checked.
    edited.append(&mut app.edit_original.edited);
    app.edit_original.edited = edited;
    updated
}

/// Whether the graphic of `e` still links to the file that was opened for editing. A link that
/// can't be resolved now (the file briefly gone while an editor saves it) still counts: only
/// another file means it was relinked.
fn still_linked(app: &DesignApp, e: &Edited) -> bool {
    match designcraft_engine::cmd::link_originals(&app.session, &json!({ "asset": e.asset })) {
        Ok(files) => files.iter().any(|f| f.asset.0 == e.asset && f.path == e.path),
        Err(_) => true,
    }
}

/// The process that opens `file` in `app` (or its default application) on this platform.
#[cfg(not(target_arch = "wasm32"))]
pub fn launch_command(file: &Path, app: Option<&Path>) -> Result<std::process::Command, String> {
    // A resolved link is absolute, so it can't be read as an option of the opener.
    if !file.is_absolute() {
        return Err("not an absolute path".into());
    }
    #[cfg(target_os = "macos")]
    {
        let mut c = std::process::Command::new("/usr/bin/open");
        if let Some(app) = app {
            c.arg("-a").arg(app);
        }
        c.arg(file);
        Ok(c)
    }
    #[cfg(target_os = "windows")]
    {
        // Explorer opens a file with its default application without a command shell, which
        // would read `&` or `%` in the file name as its own syntax.
        let mut c = std::process::Command::new(app.map_or_else(|| PathBuf::from("explorer.exe"), Path::to_path_buf));
        c.arg(file);
        Ok(c)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if app.is_none() {
            check_not_executable(file, "en")?;
        }
        let mut c = std::process::Command::new(app.map_or_else(|| PathBuf::from("xdg-open"), Path::to_path_buf));
        c.arg(file);
        Ok(c)
    }
}

/// How long [`system_launch`] takes an opener that fails to mean the file didn't open: `open` and `xdg-open` that can't
/// find an application give up within it. A failure after it is the editor's own, once it has run.
#[cfg(not(target_arch = "wasm32"))]
const OPENER_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// Opens `file` in `app`, or in its default application: the desktop host's [`crate::Services::launch`]. The opener is
/// started here, so one that can't start (a missing application) is an error, and waited for on its own thread, so the
/// frame never waits. When it soon gives up there (no application takes the file), `on_failure` gets the detail
/// instead. The errors are the detail the caller puts after "couldn't open …".
#[cfg(not(target_arch = "wasm32"))]
pub fn system_launch(file: &Path, app: Option<&Path>, on_failure: impl FnOnce(String) + Send + 'static) -> Result<(), String> {
    // Explorer's exit status says nothing about success.
    let judged = !cfg!(target_os = "windows") || app.is_some();
    launch(launch_command(file, app)?, move |status| {
        if judged && !status.success() {
            on_failure(format!("the opener exited with {status}"));
        }
    })
}

/// Starts `command` and waits for it on its own thread; `ended` gets the status of one that ends within
/// [`OPENER_GRACE`].
#[cfg(not(target_arch = "wasm32"))]
fn launch(mut command: std::process::Command, ended: impl FnOnce(std::process::ExitStatus) + Send + 'static) -> Result<(), String> {
    use std::process::Stdio;
    // The thread that reaps the opener starts first, so a thread that can't start is an error
    // before anything has been launched, and no child is left without one to wait for it.
    let (to_reaper, from_launch) = std::sync::mpsc::channel::<std::process::Child>();
    std::thread::Builder::new()
        .name("edit-original".into())
        .spawn(move || {
            let Ok(mut child) = from_launch.recv() else { return };
            let start = std::time::Instant::now();
            if let Ok(status) = child.wait()
                && start.elapsed() < OPENER_GRACE
            {
                ended(status);
            }
        })
        .map_err(|e| e.to_string())?;
    let child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let _ = to_reaper.send(child);
    Ok(())
}

#[cfg(test)]
mod tests;
