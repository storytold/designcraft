//! Links › Find Missing Links…: craft-browse's relink dialog over the active document's missing graphics, with the app
//! running each action (`RelinkFlow::Host`).
//!
//! One row per missing graphic, its owner the page of its first placement. The dialog files a request and this host
//! answers it:
//! - Search: `search_missing` for that graphic in the typed folder, on a thread of its own; the file it finds is the
//!   candidate.
//! - Locate…: the relink picker, starting where Preferences › File Handling › Default Relink Folder says, then
//!   `links.relink`.
//! - Link: `links.relink` to the selected candidate.
//! - Leave Offline and Leave All Offline: the rows close and nothing changes.
//!
//! A relink sends `findOthers` from the dialog's Relink others check, which starts as and stays the Links panel's
//! "Search for Missing Links in the Chosen Folder" setting. Each relink is one undo step. After it the rows are read
//! again from `links.summary`, so a graphic relinked with the others leaves the table too; when none is left the
//! dialog closes.
//!
//! While the dialog is open `app.ui.dialog` holds a [`DIALOG_ID`] entry, so the canvas, the menus' key dispatch and the
//! control channel treat it as the open modal dialog. Desktop only: the browser can't look for files by name.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use craft_browse::ui::relink::{Candidate, Link, RelinkDialog, RelinkFlow, RelinkOptions, RelinkRequest, RelinkRow, RelinkWords};
use craft_theme::variant::Tone;
use designcraft_engine::cmd::{FILES_PER_ROOT, MissingLink, MissingSearch};
use serde_json::{Value, json};

use crate::DesignApp;
use crate::app::file_dialogs::Bound;
use crate::i18n::tr;

/// The `app.ui.dialog` id while the dialog is open, and the automation key of its controls.
pub(crate) const DIALOG_ID: &str = "findMissingLinks";

/// The open dialog.
pub(crate) struct FindMissing {
    dialog: RelinkDialog<u64>,
    /// The document whose links the rows are.
    uid: u64,
    /// Graphics left offline: they stay missing but leave the table.
    offline: Vec<u64>,
    search: Option<Search>,
    /// The interface language the dialog's words are in.
    lang: String,
    /// Relink others as last seen, so a click on it reaches the Links panel's setting.
    relink_others: bool,
}

/// A Search running on its thread.
struct Search {
    asset: u64,
    /// The graphic recorded a size or a hash, so a file found holds its bytes.
    verified: bool,
    /// Exact name matches only was off: the search matches exact names all the same, and says so.
    exact_names: bool,
    cancel: Arc<AtomicBool>,
    /// What the search found, or why it couldn't search the folder.
    result: mpsc::Receiver<Result<MissingSearch, String>>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// What the user asked for, from the dialog's request.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    Search { asset: u64, folder: String, exact_names: bool },
    Locate { asset: u64 },
    Link { asset: u64, path: PathBuf },
    Offline { asset: u64 },
    OfflineAll,
}

impl Action {
    fn from_request(request: RelinkRequest<u64>) -> Option<Self> {
        Some(match request {
            RelinkRequest::Search { key, folder, exact_names, .. } => Action::Search { asset: key, folder, exact_names },
            RelinkRequest::Locate { key, .. } => Action::Locate { asset: key },
            RelinkRequest::Link { key, path, .. } => Action::Link { asset: key, path },
            RelinkRequest::Offline { key, .. } => Action::Offline { asset: key },
            RelinkRequest::OfflineAll => Action::OfflineAll,
            _ => return None,
        })
    }
}

/// Whether Find Missing Links… can open: on the desktop, over a document whose checked links show a missing graphic.
pub(crate) fn enabled(app: &DesignApp) -> bool {
    cfg!(not(target_arch = "wasm32"))
        && app.session.active().and_then(|st| app.link_problems(st.uid)).is_some_and(|problems| !problems.missing.is_empty())
}

/// `links.findMissingDialog`: opens the dialog over the active document's missing graphics.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open(app: &mut DesignApp) -> Result<Value, String> {
    let Some(uid) = app.session.active().map(|st| st.uid) else { return Err("links.findMissingDialog: no document is open".into()) };
    let rows = missing_rows(app, &[])?;
    if rows.is_empty() {
        app.ui.status = tr(&app.ui.language, "No linked graphic is missing.").to_owned();
        return Ok(json!({"missing": 0}));
    }
    crate::dialogs::cancel(app);
    let lang = app.ui.language.clone();
    let relink_others = app.ui.relink_search_folder;
    let mut options = RelinkOptions::default().flow(RelinkFlow::Host).relink_others(relink_others);
    if let Some(folder) = app.relink_start_folder(rows.first().map(|row| row.link.key)) {
        options = options.folder(folder);
    }
    options.document = app.session.active().and_then(|st| st.path.as_deref()).map(PathBuf::from);
    let count = rows.len();
    let files = Arc::new(craft_docpath::links::SystemLinkFiles);
    let dialog = RelinkDialog::new(rows, files, options).automation_key(DIALOG_ID).words(words(&lang));
    app.find_missing = Some(Box::new(FindMissing { dialog, uid, offline: Vec::new(), search: None, lang, relink_others }));
    app.ui.dialog = Some(crate::dialogs::Dialog::new(DIALOG_ID, json!({})));
    Ok(json!({"missing": count}))
}

/// `links.findMissingDialog` in a browser: there is no folder to search.
#[cfg(target_arch = "wasm32")]
pub(crate) fn open(_: &mut DesignApp) -> Result<Value, String> {
    Err("links.findMissingDialog: the web version can't search folders; use Relink to Folder…".into())
}

/// The dialog's words in `lang`: the library's, titled and worded for missing graphics.
fn words(lang: &str) -> RelinkWords {
    let mut words = (*crate::framework_host::words(lang).set::<RelinkWords>()).clone();
    words.title = tr(lang, "Find Missing Links").to_owned().into();
    words.message = tr(lang, "Find the moved files, or leave the graphics missing.").to_owned().into();
    words.owner = tr(lang, "Page").to_owned().into();
    words
}

/// A row per graphic `links.summary` lists as missing, except those left `offline`, in the summary's order.
fn missing_rows(app: &mut DesignApp, offline: &[u64]) -> Result<Vec<RelinkRow<u64>>, String> {
    let summary = app.session.execute("links.summary", &json!({})).map_err(|e| e.to_string())?;
    let Some(st) = app.session.active() else { return Ok(Vec::new()) };
    let lang = app.ui.language.as_str();
    let document = st.path.as_deref().map(std::path::Path::new);
    // The page of each graphic's first placement, read from the document alone.
    let listed = designcraft_engine::cmd::preview_document_links(&st.doc, &app.session.cache, document);
    let page_of = |asset: u64| {
        let row = listed.iter().find(|r| r["asset"].as_u64() == Some(asset))?;
        row["uses"].as_array()?.iter().find_map(|u| u["page"].as_str().map(str::to_owned))
    };
    let status = tr(lang, "Missing");
    let rows = summary["missing"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let asset = m["asset"].as_u64()?;
            if offline.contains(&asset) {
                return None;
            }
            let stored = st.doc.assets.get(&designcraft_doc::AssetId(asset)).and_then(|a| a.link.clone()).unwrap_or_default();
            let name = m["name"].as_str().unwrap_or_default().to_owned();
            let owner = page_of(asset).map(|page| tr(lang, "Page {n}").replace("{n}", &page)).unwrap_or_default();
            let link = Link { key: asset, name, stored, identity: None, page: None, embedded: false };
            Some(RelinkRow::new(link, owner, status).status_tone(Tone::Bad))
        })
        .collect();
    Ok(rows)
}

/// Reads the rows again after an action; closes the dialog when none is left.
fn refresh(app: &mut DesignApp) {
    let Some(offline) = app.find_missing.as_ref().map(|host| host.offline.clone()) else { return };
    match missing_rows(app, &offline) {
        Ok(rows) if rows.is_empty() => close(app),
        Ok(rows) => {
            if let Some(host) = app.find_missing.as_mut() {
                host.dialog.set_rows(rows);
            }
        }
        Err(e) => message(app, e),
    }
}

/// Shows `text` under the candidates (why the last action failed); an empty one clears it.
fn message(app: &mut DesignApp, text: impl Into<String>) {
    if let Some(host) = app.find_missing.as_mut() {
        host.dialog.set_message(text);
    }
}

/// Closes the dialog; a running search is told to stop.
pub(crate) fn close(app: &mut DesignApp) {
    app.find_missing = None;
    if app.ui.dialog.as_ref().is_some_and(|d| d.id == DIALOG_ID) {
        app.ui.dialog = None;
    }
}

/// Runs what the user asked for. `ctx` repaints when a search's thread ends.
pub(crate) fn act(app: &mut DesignApp, action: Action, ctx: Option<&egui::Context>) {
    match action {
        Action::Search { asset, folder, exact_names } => search(app, asset, folder.trim(), exact_names, ctx),
        Action::Locate { asset } => {
            let start = app.relink_start_folder(Some(asset));
            let asked = app.ask_open_at("relink", Bound::Document, start, move |app, path| {
                app.remember_relink_pick(&path);
                link(app, asset, PathBuf::from(path));
                Ok(Value::Null)
            });
            if let Err(e) = asked {
                message(app, e);
            }
        }
        Action::Link { asset, path } => link(app, asset, path),
        Action::Offline { asset } => {
            if let Some(host) = app.find_missing.as_mut() {
                host.offline.push(asset);
            }
            refresh(app);
        }
        Action::OfflineAll => close(app),
    }
}

/// `links.relink` of `asset` to `path`, with the others when Relink others is on; the status line says what changed.
fn link(app: &mut DesignApp, asset: u64, path: PathBuf) {
    let find_others = app.find_missing.as_ref().map_or(app.ui.relink_search_folder, |host| host.dialog.options().relink_others);
    let params = json!({"asset": asset, "path": path.to_string_lossy(), "findOthers": find_others});
    match app.run("links.relink", params) {
        Ok(result) => {
            let status = relinked_status(&app.ui.language, &result);
            app.status(status);
            message(app, "");
            refresh(app);
            app.show_warnings("Import Warnings", "", &result);
        }
        Err(e) => message(app, e),
    }
}

/// The status line after a relink: the graphic's name, how many others were relinked with it and how many of those
/// are still missing.
pub(crate) fn relinked_status(lang: &str, result: &Value) -> String {
    let name = result["name"].as_str().unwrap_or_default();
    let others = result["others"]["relinked"].as_u64().unwrap_or(0);
    let mut text = if others > 0 {
        tr(lang, "Relinked {name} and {count} other missing links").replace("{name}", name).replace("{count}", &others.to_string())
    } else {
        tr(lang, "Relinked {name}").replace("{name}", name)
    };
    let missing = result["others"]["notFound"].as_array().map_or(0, Vec::len);
    if missing > 0 {
        text.push_str(&tr(lang, "; {missing} still missing").replace("{missing}", &missing.to_string()));
    }
    text
}

/// Search: looks for `asset`'s file in the folder tree `folder` on a thread; the file found becomes the candidate.
fn search(app: &mut DesignApp, asset: u64, folder: &str, exact_names: bool, ctx: Option<&egui::Context>) {
    let lang = app.ui.language.clone();
    let root = PathBuf::from(folder);
    if folder.is_empty() {
        message(app, tr(&lang, "{folder} is not a folder").replace("{folder}", folder));
        return;
    }
    let wanted = app.session.active().and_then(|st| st.doc.assets.get(&designcraft_doc::AssetId(asset))).and_then(|a| {
        Some(MissingLink { asset: a.id, stored: a.link.clone()?, size: a.link_fingerprint.as_ref().map(|f| f.size), hash: a.link_hash.clone() })
    });
    let (Some(wanted), Some(host)) = (wanted, app.find_missing.as_mut()) else { return };
    let verified = wanted.size.is_some() || wanted.hash.is_some();
    let cancel = Arc::new(AtomicBool::new(false));
    let (send, result) = mpsc::channel();
    let (stop, ctx) = (cancel.clone(), ctx.cloned());
    // The automation roots in force here (an agent's queued input) apply on the thread too.
    let roots = designcraft_engine::file_access::current();
    let folder = folder.to_owned();
    let spawned = std::thread::Builder::new().name("find-missing-link".into()).spawn(move || {
        // Looked at here, not on the UI thread: a folder on a share that doesn't answer blocks.
        let found = designcraft_engine::file_access::confine(roots.as_ref(), || {
            if !designcraft_engine::io::is_dir(&root) {
                return Err(tr(&lang, "{folder} is not a folder").replace("{folder}", &folder));
            }
            Ok(designcraft_engine::cmd::search_missing(&[wanted], &[root], FILES_PER_ROOT, &|| stop.load(Ordering::Relaxed)))
        });
        // The dialog closed or searched again: nobody waits for this answer.
        let _ = send.send(found);
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    });
    match spawned {
        // A search started earlier is dropped, which stops it.
        Ok(_) => host.search = Some(Search { asset, verified, exact_names, cancel, result }),
        Err(e) => host.dialog.set_message(e.to_string()),
    }
}

/// Hands a finished search's file to the dialog as the candidate of the row it was for. Once
/// another row is selected (a click, or a relink that moved the selection), the search is
/// stopped and its answer dropped: it would show, and Link would relink, that row to another
/// graphic's file.
fn poll_search(host: &mut FindMissing) {
    let Some(search) = host.search.as_ref() else { return };
    let selected = host.dialog.selected_row().and_then(|at| host.dialog.rows().get(at)).map(|row| row.link.key);
    if selected != Some(search.asset) {
        host.search = None;
        return;
    }
    let found = match search.result.try_recv() {
        Ok(Ok(found)) => found,
        Ok(Err(e)) => {
            host.search = None;
            host.dialog.set_message(e);
            return;
        }
        Err(mpsc::TryRecvError::Empty) => return,
        Err(mpsc::TryRecvError::Disconnected) => MissingSearch::default(),
    };
    let (asset, verified, exact_names) = (search.asset, search.verified, search.exact_names);
    host.search = None;
    let candidates: Vec<Candidate> = found
        .found
        .into_iter()
        .filter(|(a, _)| a.0 == asset)
        .map(|(_, path)| Candidate { path, ok: true, same_file: verified.then_some(true), problems: Vec::new(), identity: None, score: 1 })
        .collect();
    let selected = (!candidates.is_empty()).then_some(0);
    host.dialog.set_candidates(candidates, selected);
    // `search_missing` only matches exact names, so Exact name matches only turned off changes nothing.
    let mut notes = Vec::new();
    if !exact_names {
        notes.push(tr(&host.lang, "Only exact file names are searched."));
    }
    if found.truncated {
        notes.push(tr(&host.lang, "Only part of the folder was searched: it holds more files than one search reads."));
    }
    if !notes.is_empty() {
        host.dialog.set_message(notes.join(" "));
    }
}

/// One frame of the open dialog, in the framework's modal layer, in the interface's language and direction. Another
/// dialog taking its place, or the document it is about no longer being the active one, closes it.
pub(crate) fn show(app: &mut DesignApp, ctx: &egui::Context) {
    use craft_ui::dialog::{DialogStack, StackDialog};
    use craft_ui_widgets::runtime::env::{Direction, WordsOverride, with_env};

    let Some(mut host) = app.find_missing.take() else { return };
    let wanted = app.ui.dialog.as_ref().is_some_and(|d| d.id == DIALOG_ID);
    if !wanted || app.session.active().map(|st| st.uid) != Some(host.uid) {
        close(app);
        return;
    }
    poll_search(&mut host);
    let lang = app.ui.language.clone();
    if host.lang != lang {
        host.dialog.set_words(words(&lang));
        host.lang = lang.clone();
    }
    let relink_others = host.dialog.options().relink_others;
    if relink_others != host.relink_others {
        host.relink_others = relink_others;
        app.ui.relink_search_folder = relink_others;
    }
    let framework_words = crate::framework_host::words(&lang);
    let direction = if crate::i18n::is_rtl(&lang) { Direction::Rtl } else { Direction::Ltr };
    // This area only supplies a parent: the dialog mounts its own modal layer.
    let shown = egui::Area::new(egui::Id::unique("find_missing_links_host")).order(egui::Order::Foreground).show(ctx, |ui| {
        with_env(
            ui,
            |env| {
                env.direction = Some(direction);
                env.words = Some(WordsOverride::Replace(framework_words));
            },
            |ui| {
                let mut stack = DialogStack::default();
                stack.push(StackDialog::id(&host.dialog), None);
                StackDialog::show(&mut host.dialog, ui, &stack)
            },
        )
    });
    let closed = shown.inner.is_some();
    let request = host.dialog.take_request();
    app.find_missing = Some(host);
    if closed {
        close(app);
        return;
    }
    if let Some(action) = request.and_then(Action::from_request) {
        act(app, action, Some(ctx));
    }
}

#[cfg(test)]
#[path = "find_missing_tests.rs"]
mod tests;
