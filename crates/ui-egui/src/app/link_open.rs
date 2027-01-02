//! What follows a document's opening: the search for its missing links near it
//! (`Prefs::find_missing_links`) and the warning about missing or modified links
//! (`Prefs::check_links_on_open`), each once per opened document. Both wait for the links
//! worker's statuses, so the document shows at once, and the search reads the disk on a thread of
//! its own.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};

use designcraft_engine::FindMissingLinks;
#[cfg(not(target_arch = "wasm32"))]
use designcraft_engine::cmd::{FILES_PER_ROOT, MissingLink, MissingSearch, default_search_roots, search_missing};
use designcraft_engine::file_access::AutomationRoots;
use serde_json::Value;
#[cfg(not(target_arch = "wasm32"))]
use serde_json::json;

use super::DesignApp;

/// A document's missing and modified links, as the links worker last found them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LinkProblems {
    /// Missing linked graphics: asset id and name. Auto-embedded graphics are left out: their
    /// bytes are in the document.
    pub(crate) missing: Vec<(u64, String)>,
    /// Linked files, graphics and text, changed since they were placed.
    pub(crate) modified: Vec<String>,
}

impl LinkProblems {
    /// From link rows as `links.list` gives them; `None` while a status is still `checking`.
    pub(crate) fn from_rows(rows: &[Value]) -> Option<Self> {
        let name = |row: &Value| row["name"].as_str().or(row["path"].as_str()).unwrap_or_default().to_owned();
        let mut problems = Self::default();
        for row in rows {
            match row["status"].as_str() {
                Some("checking") => return None,
                Some("missing") if row["autoEmbedded"] != true => {
                    if let Some(asset) = row["asset"].as_u64() {
                        problems.missing.push((asset, name(row)));
                    }
                }
                Some("modified") => problems.modified.push(name(row)),
                _ => {}
            }
        }
        Some(problems)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.missing.is_empty() && self.modified.is_empty()
    }
}

/// The documents whose links are still to be looked at after opening, and the output dialog the
/// check before output holds.
#[derive(Default)]
pub(crate) struct LinkOpen {
    /// Every open document seen so far, by uid: each is searched and warned about once.
    seen: HashSet<u64>,
    /// Documents waiting for their statuses, their search, or a moment to show the warning.
    pending: HashMap<u64, Pending>,
    /// The output dialog (`pdfExport`, `print`, `printBooklet`, `epubExport`) waiting while `linkCheckOutput`
    /// or `preflightCheckOutput` (`packageDialog` too) asks: confirmed again to continue, shown again to cancel.
    pub(crate) held_output: Option<HeldOutput>,
    /// The automation roots in force where a document was opened (an agent's request or queued
    /// input), by uid, until the next frame notes the document: whoever opened it asked for the
    /// check of its links and the search near it.
    roots: HashMap<u64, Arc<AutomationRoots>>,
}

/// Who asked for something done later: an agent, inside whose automation roots it runs, or the
/// person (`None`).
pub(crate) type Asker = Option<Arc<AutomationRoots>>;

/// Runs `f` for `asker`: an agent's inside its folders, the person's outside any, even while an
/// agent's queued input is being applied.
#[cfg(not(target_arch = "wasm32"))]
fn run_for<T>(asker: &Asker, f: impl FnOnce() -> T) -> T {
    match asker {
        Some(roots) => designcraft_engine::file_access::confine(Some(roots), f),
        None => designcraft_engine::file_access::unconfined(f),
    }
}

/// An output dialog held by a check before output, and who confirmed it.
pub(crate) struct HeldOutput {
    pub(crate) dialog: crate::dialogs::Dialog,
    pub(crate) asker: Asker,
}

/// What a document waits for, and who asked: its rows, its search, its relink and its warning
/// are all theirs. A later request replaces both.
struct Pending {
    step: Step,
    asker: Asker,
}

/// Whether the search near the document runs once its statuses are known.
#[derive(Clone, Copy, PartialEq)]
enum Search {
    /// As `Prefs::find_missing_links` says.
    Pref,
    /// The warning's Search Near Document asked for it.
    Now,
    /// It ran, or won't.
    Done,
}

enum Step {
    /// Waiting for the worker's statuses; `warn`: the warning may still show.
    Settling { search: Search, warn: bool },
    /// The search runs on its own thread; dropping the step stops it before its next file.
    #[cfg(not(target_arch = "wasm32"))]
    Searching { rx: std::sync::mpsc::Receiver<MissingSearch>, _stop: Stop, warn: bool },
    /// The search ended: its hits wait to be relinked on the UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    Found { search: MissingSearch, warn: bool },
}

/// Tells a search to stop when it is dropped: its document closed, or its step ended.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Stop(Arc<AtomicBool>);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl DesignApp {
    /// Once a frame: notes documents opened since the last frame and moves the active one's
    /// search and warning along. The worker checks only the document shown, so another one waits
    /// until it is shown.
    pub(crate) fn poll_link_open(&mut self, ctx: &egui::Context) {
        self.restore_held_output();
        let open: Vec<u64> = self.session.documents().iter().map(|d| d.uid).collect();
        let state = &mut self.link_open;
        state.seen.retain(|uid| open.contains(uid));
        state.pending.retain(|uid, _| open.contains(uid));
        state.roots.retain(|uid, _| open.contains(uid));
        for uid in &open {
            if state.seen.insert(*uid) {
                let asker = state.roots.remove(uid);
                state.pending.insert(*uid, Pending { step: Step::Settling { search: Search::Pref, warn: true }, asker });
            }
        }
        let Some(uid) = self.session.active().map(|d| d.uid) else { return };
        let Some(pending) = self.link_open.pending.get(&uid) else { return };
        let asker = pending.asker.clone();
        self.link_rows(ctx, asker.as_ref());
        self.advance_link_open(uid, ctx);
    }

    /// After a command: a document it opened inside an agent's folders (the automation roots in
    /// force) keeps them for the check of its links and its search near the document. Runs
    /// before the next frame notes the document, so only a document not seen yet takes them.
    pub(crate) fn note_link_open_roots(&mut self) {
        let Some(roots) = designcraft_engine::file_access::current() else { return };
        let Some(uid) = self.session.active().map(|d| d.uid) else { return };
        if !self.link_open.seen.contains(&uid) {
            self.link_open.roots.entry(uid).or_insert(roots);
        }
    }

    /// The warning's Search Near Document: searches for the missing links of document `uid` as
    /// the `auto` preference does, without showing the warning again, for whoever runs it.
    pub(crate) fn search_near_document(&mut self, uid: u64) {
        let asker = designcraft_engine::file_access::current();
        self.link_open.pending.insert(uid, Pending { step: Step::Settling { search: Search::Now, warn: false }, asker });
    }

    /// The missing and modified links of document `uid`, from the rows the canvas and the Links
    /// panel show; asks no file. `None` while a status is still being checked, or while the
    /// worker has no rows for the document as it is now.
    pub(crate) fn link_problems(&self, uid: u64) -> Option<LinkProblems> {
        self.link_problems_within(uid, None)
    }

    /// [`Self::link_problems`] from the rows of a check inside `roots`; `None` also when the
    /// worker's last rows are of a check in others.
    pub(crate) fn link_problems_within(&self, uid: u64, roots: Option<&Arc<AutomationRoots>>) -> Option<LinkProblems> {
        LinkProblems::from_rows(&self.link_rows_of(uid, roots)?)
    }

    fn link_rows_of(&self, uid: u64, roots: Option<&Arc<AutomationRoots>>) -> Option<Arc<Vec<Value>>> {
        let st = self.session.documents().iter().find(|d| d.uid == uid)?;
        // Nothing linked, nothing to wait for: the canvas doesn't ask the worker for such a document.
        if !st.doc.assets.values().any(|a| a.link.is_some()) && !st.doc.stories.values().any(|s| s.file_link.is_some()) {
            return Some(Arc::new(Vec::new()));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.links_worker.shown_rows(crate::links_worker::Key::new(uid, &st.doc, st.path.as_deref()).within(roots))
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = roots;
            let document = st.path.as_deref().map(std::path::Path::new);
            Some(Arc::new(designcraft_engine::cmd::preview_document_links(&st.doc, &self.session.cache, document)))
        }
    }

    /// Asks the links worker for the active document's rows, as the canvas and the Links panel
    /// do: it checks the document's files when they are due, inside `roots`, and what it
    /// verified is remembered.
    pub(crate) fn link_rows(&mut self, ctx: &egui::Context, roots: Option<&Arc<AutomationRoots>>) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(st) = self.session.active() else { return };
            let doc = Arc::clone(&st.doc);
            let snapshot = crate::links_worker::Snapshot {
                key: crate::links_worker::Key::new(st.uid, &doc, st.path.as_deref()),
                doc: Arc::clone(&doc),
                cache: Arc::clone(&self.session.cache),
                document: st.path.as_ref().map(std::path::PathBuf::from),
            };
            let rows = self.links_worker.rows_within(ctx, snapshot, roots);
            if !rows.verified.is_empty() {
                designcraft_engine::cmd::remember_link_files(&mut self.session, &doc, &rows.verified);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (ctx, roots);
    }

    /// Something the warning or a relink must not interrupt: a dialog, a file dialog, a held
    /// output, or a text composition (running a command ends it).
    fn link_open_busy(&self) -> bool {
        self.ui.dialog.is_some() || self.file_dialogs_pending() || self.link_open.held_output.is_some() || self.session.tool_composing()
    }

    fn advance_link_open(&mut self, uid: u64, ctx: &egui::Context) {
        let Some(Pending { step, asker }) = self.link_open.pending.remove(&uid) else { return };
        let next = match step {
            Step::Settling { search, warn } => match self.link_problems_within(uid, asker.as_ref()) {
                None => Some(Step::Settling { search, warn }),
                Some(problems) => {
                    let wanted = match search {
                        Search::Pref => self.session.prefs.find_missing_links == FindMissingLinks::Auto,
                        Search::Now => true,
                        Search::Done => false,
                    };
                    let searching =
                        if wanted && !problems.missing.is_empty() { self.start_link_search(uid, &problems, ctx, warn, &asker) } else { None };
                    searching.or_else(|| self.warn_or_done(uid, &problems, warn))
                }
            },
            #[cfg(not(target_arch = "wasm32"))]
            Step::Searching { rx, _stop, warn } => match rx.try_recv() {
                Ok(search) => Some(Step::Found { search, warn }),
                Err(std::sync::mpsc::TryRecvError::Empty) => Some(Step::Searching { rx, _stop, warn }),
                // The search thread ended without a result (a panic under it): nothing was found.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Step::Settling { search: Search::Done, warn }),
            },
            #[cfg(not(target_arch = "wasm32"))]
            Step::Found { search, warn } => {
                if self.link_open_busy() {
                    ctx.request_repaint_after(std::time::Duration::from_millis(400));
                    Some(Step::Found { search, warn })
                } else {
                    self.relink_found(&search, ctx, &asker);
                    Some(Step::Settling { search: Search::Done, warn })
                }
            }
        };
        if let Some(next) = next {
            #[cfg(not(target_arch = "wasm32"))]
            if matches!(next, Step::Found { .. }) {
                ctx.request_repaint();
            }
            self.link_open.pending.insert(uid, Pending { step: next, asker });
        }
    }

    /// Shows the warning about `problems` when it is due, or keeps the document waiting until
    /// nothing else is in the way. `None`: nothing more to do for it.
    fn warn_or_done(&mut self, uid: u64, problems: &LinkProblems, warn: bool) -> Option<Step> {
        if !warn || problems.is_empty() || !self.session.prefs.check_links_on_open {
            return None;
        }
        if self.link_open_busy() {
            return Some(Step::Settling { search: Search::Done, warn });
        }
        let offer_search = cfg!(not(target_arch = "wasm32"))
            && self.session.prefs.find_missing_links == FindMissingLinks::Ask
            && !problems.missing.is_empty()
            && self.session.documents().iter().any(|d| d.uid == uid && d.path.is_some());
        self.ui.dialog = Some(crate::dialogs::link_forms::warning_dialog(uid, problems, offer_search));
        None
    }

    /// Starts `asker`'s search for the missing graphics of document `uid` near it, on a thread of
    /// its own. `None` when there is nowhere to search (an unsaved document) or no thread could start.
    #[cfg(not(target_arch = "wasm32"))]
    fn start_link_search(&mut self, uid: u64, problems: &LinkProblems, ctx: &egui::Context, warn: bool, asker: &Asker) -> Option<Step> {
        let st = self.session.documents().iter().find(|d| d.uid == uid)?;
        let rows = self.link_rows_of(uid, asker.as_ref())?;
        let document = st.path.as_deref().map(std::path::Path::new);
        // A stored link may be relative to the document: its folder is resolved as the engine's
        // own default roots are.
        let ok_dirs: Vec<std::path::PathBuf> = rows
            .iter()
            .filter(|row| row["asset"].is_u64() && row["status"] == "ok")
            .filter_map(|row| designcraft_engine::io::document_path(row["path"].as_str()?, document).ok()?.parent().map(std::path::Path::to_path_buf))
            .collect();
        let roots = default_search_roots(document, ok_dirs);
        let links: Vec<MissingLink> = problems
            .missing
            .iter()
            .filter_map(|(asset, _)| st.doc.assets.get(&designcraft_doc::AssetId(*asset)))
            .filter_map(|a| {
                Some(MissingLink {
                    asset: a.id,
                    stored: a.link.clone()?,
                    size: a.link_fingerprint.as_ref().map(|f| f.size),
                    hash: a.link_hash.clone(),
                })
            })
            .collect();
        if roots.is_empty() || links.is_empty() {
            return None;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Stop::default();
        let stopped = Arc::clone(&stop.0);
        let ctx = ctx.clone();
        let asker = asker.clone();
        std::thread::Builder::new()
            .name("designcraft-find-links".into())
            .spawn(move || {
                let search = run_for(&asker, || search_missing(&links, &roots, FILES_PER_ROOT, &|| stopped.load(Ordering::Relaxed)));
                if tx.send(search).is_ok() {
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some(Step::Searching { rx, _stop: stop, warn })
    }

    #[cfg(target_arch = "wasm32")]
    fn start_link_search(&mut self, _uid: u64, _problems: &LinkProblems, _ctx: &egui::Context, _warn: bool, _asker: &Asker) -> Option<Step> {
        None
    }

    /// Relinks what `asker`'s search found in the active document, in one undo step, and says how many
    /// in the status line and through the live region (the search ends away from the focus).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn relink_found(&mut self, search: &MissingSearch, ctx: &egui::Context, asker: &Asker) {
        let found: Vec<Value> = search.found.iter().map(|(asset, path)| json!({"asset": asset.0, "path": path.to_string_lossy()})).collect();
        let (count, result) = if found.is_empty() {
            (0, None)
        } else {
            match run_for(asker, || crate::canvas::hidden::unattended(self, |app| app.run("links.findMissing", json!({"found": found})))) {
                Ok(v) => (v["relinked"].as_array().map_or(0, Vec::len), Some(v)),
                Err(e) => {
                    self.status_error("Find Missing Links", e);
                    return;
                }
            }
        };
        let text = crate::i18n::tr(&self.ui.language, "Found {count} missing links near the document").replace("{count}", &count.to_string());
        self.status(text.clone());
        craft_ui_widgets::contract::announce(ctx, text, craft_ui_widgets::contract::Politeness::Polite);
        if let Some(v) = result {
            self.show_warnings("Import Warnings", "", &v);
        }
    }

    /// The output dialog held by `linkCheckOutput` or `preflightCheckOutput` comes back when that dialog was closed
    /// without an answer (Escape); another dialog in its place drops it.
    fn restore_held_output(&mut self) {
        if self.link_open.held_output.is_none()
            || self.ui.dialog.as_ref().is_some_and(|d| [crate::dialogs::link_forms::OUTPUT, crate::preflight_output::ALERT].contains(&d.id.as_str()))
        {
            return;
        }
        let held = self.link_open.held_output.take().map(|held| held.dialog);
        if self.ui.dialog.is_none() {
            self.ui.dialog = held;
        }
    }
}

#[cfg(test)]
#[path = "link_open_tests.rs"]
mod tests;
