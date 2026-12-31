//! The DesignCraft engine façade.
//!
//! Every user-visible action is a command with a stable id (`frame.create`, `text.insert`,
//! `layout.pages.insert`…) and JSON parameters. The egui UI, the CLI, the control channel and MCP
//! all go through [`Session::execute`]. Tools (pointer gestures) are hosted here and reduce to
//! commands, so every gesture is journaled and replayable.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod asset_io;
#[cfg(not(target_arch = "wasm32"))]
pub mod atomic;
pub mod autosize;
pub mod button_runtime;
pub mod clipboard;
pub mod cmd;
pub mod colormgmt;
mod deselect;
#[cfg(not(target_arch = "wasm32"))]
mod disk_version;
pub mod dtd;
pub mod file_access;
pub mod flattener;
pub mod guard;
pub mod halftone;
mod history_acct;
pub mod io;
pub mod links;
pub mod math;
pub mod preflight_profile;
pub mod presets;
pub mod profile;
pub mod recovery;
pub mod sample;
pub mod script;
pub mod separations;
mod tooling;
pub mod trapping;

use std::sync::Arc;

use designcraft_compose::Cache;
use designcraft_doc::{Document, LayerId, OutputKind, OutputParams, Selection, SpreadId, StoryId};
use serde_json::Value;

pub use cmd::params::{check_keys, check_params};
pub use cmd::{CommandInfo, CommandSpec, command_specs, find_command};
pub use designcraft_compose as compose;
pub use designcraft_doc as doc;
pub use designcraft_tools as tools;
pub use tooling::{ImeMutation, ImeTextContext, SnapView, UiRequest, ViewInfo, ime_delete_ranges};

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("unknown command `{0}`")]
    UnknownCommand(String),
    #[error("command `{0}` is not available right now: {1}")]
    Disabled(String, String),
    #[error("invalid parameters for `{cmd}`: {msg}")]
    BadParams { cmd: String, msg: String },
    #[error("no active document")]
    NoDocument,
    #[error("{0}")]
    Other(String),
    /// A command panicked; the guard kept the document (a bug: please report it).
    #[error("internal error in `{0}` (the document was kept as it was): {1}")]
    Internal(String, String),
}

impl From<designcraft_doc::DocError> for EngineError {
    fn from(e: designcraft_doc::DocError) -> Self {
        EngineError::Other(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, EngineError>;

#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub label: String,
    pub doc: Arc<Document>,
    pub selection: Selection,
    pub pasteboard_bounds: PasteboardBounds,
}

#[derive(Clone, Debug, Default)]
pub struct History {
    pub undo: Vec<HistoryEntry>,
    pub redo: Vec<HistoryEntry>,
    pub limit: usize,
    /// Name of the oldest row after the undo limit drops it, or after Clear History.
    pub origin: Option<String>,
}

/// How much story data the undo and redo steps of all open documents may keep alive together.
/// An edit copies the whole story it changes, so a step of a book-length story holds megabytes:
/// without this, the step count alone ([`History::limit`]) lets typing hold gigabytes.
pub const HISTORY_BUDGET: usize = 512 << 20;

/// For each step, the story bytes only that step keeps alive: the stories of its document that the
/// next state (the document of the following step, `live` after the last) does not share.
fn step_bytes(steps: &[HistoryEntry], live: &Document) -> Vec<usize> {
    let mut next = live;
    let mut out: Vec<usize> = steps
        .iter()
        .rev()
        .map(|e| {
            let bytes = history_acct::step_size(&e.doc, next);
            next = &e.doc;
            bytes
        })
        .collect();
    out.reverse();
    out
}

#[derive(Clone, Debug)]
pub struct Interaction {
    pub label: String,
    pub doc: Arc<Document>,
    pub selection: Selection,
    pub pasteboard_bounds: PasteboardBounds,
    pub preview: Option<(String, Value)>,
    /// The document's revision when the gesture began: a cancel puts it back.
    pub revision: u64,
    /// A number no other interaction has had, also one begun later with the same label at the
    /// same revision.
    pub id: u64,
    /// A tool's gesture opened it, not a dialog's preview.
    pub tool: bool,
    /// The selection a cancel puts back when it is not `selection`: the one at the press, which a
    /// tool may have changed (selecting what was pressed) before its gesture began.
    pub cancel_selection: Option<Selection>,
}

impl Interaction {
    /// The selection a cancel restores.
    fn cancel_selection(&self) -> &Selection {
        self.cancel_selection.as_ref().unwrap_or(&self.selection)
    }
}

/// Item bounds per spread (spread coordinates) that pasteboards are laid out from.
pub type PasteboardBounds = Arc<std::collections::HashMap<designcraft_doc::SpreadId, designcraft_geom::Rect>>;

#[derive(Clone, Debug)]
pub struct DocState {
    pub doc: Arc<Document>,
    pub selection: Selection,
    pub history: History,
    /// A guarded push is pending for this document. A script may restore just this
    /// history while leaving another document's edits committed.
    history_pushed: bool,
    /// Running byte count of `history` for the session's history budget.
    pub(crate) history_acct: history_acct::HistoryAcct,
    pub path: Option<String>,
    /// Fingerprint of the exact bytes last read or written. Recovery states with
    /// no verified baseline must use Save As rather than trusting the current disk contents.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) disk_version: Option<disk_version::DiskVersion>,
    /// The version of its file that holds `saved_doc`: the one it was read from, looked at before the read, or written
    /// to. A copy or an export written over the file leaves it, since `saved_doc` isn't what they wrote.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) saved_stamp: Option<disk_version::FileStamp>,
    /// Names the document state for caches keyed `(uid, revision)` (see
    /// [`DocState::bump_revision`]).
    pub revision: u64,
    pub saved_revision: u64,
    /// The document as last saved (dirty = the current document is a different allocation).
    pub saved_doc: Arc<Document>,
    pub active_layer: LayerId,
    pub interaction: Option<Interaction>,
    /// Editing parent spreads (Pages panel double-click on a parent).
    pub editing_parents: bool,
    /// View state: the window's view of the document lays out the spreads hidden by Hide Spread
    /// like the others (View › Show Hidden Spreads). Without a window they always are:
    /// [`Session::lays_out_hidden`] answers for both.
    pub lay_out_hidden: bool,
    pub uid: u64,
    /// Changes whenever this document state is recreated, even if [`Self::uid`] is preserved
    /// (File › Revert keeps the uid for recovery but replaces the document).
    pub identity_epoch: u64,
    /// Recovery entries this state actually opened or published, for repeated-open and cleanup.
    /// Bounded, deduplicated checkpoint addresses; never inferred from uid alone.
    pub(crate) recovery_entries: Vec<(std::path::PathBuf, u64)>,
    /// The document revision the checkpoint in each recovery folder holds, so a document nobody
    /// has touched since is not serialized and rewritten on every recovery tick. A revision names
    /// a document state (see [`DocState::bump_revision`]), so an equal revision is equal content.
    pub(crate) recovery_revisions: Vec<recovery::CheckpointRecord>,
    /// The document as each deliberate removal of a primary frame or page left it. Smart Text
    /// Reflow holds back while the primary story's inputs match one of these (several, so that
    /// undoing a later removal keeps an earlier one).
    pub(crate) reflow_holds: Vec<Arc<Document>>,
    /// Unfilled document while data-merge preview is showing a record. Not saved.
    pub preview_stash: Option<Arc<Document>>,
    /// 1-based record currently previewed.
    pub preview_record: Option<u32>,
    /// The button preview (`button.press`): pages, visibility and states it changed. Never saved.
    pub button_runtime: Option<button_runtime::ButtonRuntime>,
    /// The fonts the document brought (`doc.font_scope`), found while it is open.
    pub fonts: Option<Arc<FontScope>>,
    /// What the open found for its linked files, and their background check.
    pub links: cmd::native_links::OpenLinks,
    /// Whether the document is checked while it is edited, and with which preflight profile.
    /// Kept beside the document: no undo step, no unsaved change; a save writes it.
    pub preflight: cmd::preflight::DocPreflight,
    /// Monotonic counter incremented when `edit.undo`/`edit.redo` removes page IDs from `doc`.
    pub page_removal_seq: u64,
    /// Minimum `page_removal_seq` still tracked exactly in [`Self::page_removed_at`] after pruning.
    pub page_removed_floor: u64,
    /// Latest `page_removal_seq` at which each `PageId` was removed by undo/redo.
    pub page_removed_at: Arc<std::collections::HashMap<designcraft_doc::PageId, u64>>,
    /// Item bounds per spread (spread coordinates) the pasteboards are laid out from. A view entry
    /// (switching documents or views) snapshots them anew; committed edits, undo and redo only
    /// shrink or remap and restore them, and a failed script puts the earlier value back. So a
    /// pasteboard enlarges on a view switch, never while objects are dragged in the margins.
    pub pasteboard_bounds: PasteboardBounds,
    /// Incremented whenever [`Self::pasteboard_bounds`] changes, so canvas caches re-render.
    pub pasteboard_revision: u64,
    /// The canvas layouts last computed from this state (see [`Self::canvas_layout_for`]).
    layouts: LayoutCache,
    /// Ephemeral print options travel with a desktop worker's document snapshot.
    #[cfg(windows)]
    staged_print_driver_settings: StagedPrintDriverSettings,
}

#[cfg(windows)]
#[derive(Clone, Default)]
struct StagedPrintDriverSettings(Option<craft_print::DriverSettings>);

#[cfg(windows)]
impl std::fmt::Debug for StagedPrintDriverSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StagedPrintDriverSettings").field("configured", &self.0.is_some()).finish_non_exhaustive()
    }
}

/// The canvas layouts of the document spreads with the hidden ones, of those without them, and of the
/// parent spreads, each with the document and pasteboard extents it was computed from. A layout depends on nothing else, and an entry
/// is used only while both are the same allocations: the `Weak`s keep a freed allocation from
/// coming back at the same address, and stop `Arc::get_mut` and make `Arc::make_mut` move the value
/// to a new allocation, so a document changed in place never matches an old entry.
#[derive(Default)]
struct LayoutCache(std::sync::Mutex<[Option<CachedLayout>; 3]>);

struct CachedLayout {
    doc: std::sync::Weak<Document>,
    pasteboards: std::sync::Weak<std::collections::HashMap<designcraft_doc::SpreadId, designcraft_geom::Rect>>,
    layout: Arc<designcraft_tools::CanvasLayout>,
}

impl LayoutCache {
    /// Parent spreads are never hidden, so they have one layout.
    fn slot(parents: bool, hidden: bool) -> usize {
        match (parents, hidden) {
            (false, true) => 0,
            (false, false) => 1,
            (true, _) => 2,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, [Option<CachedLayout>; 3]> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Clone for LayoutCache {
    fn clone(&self) -> Self {
        let entries = self.lock();
        let copy = |e: &Option<CachedLayout>| {
            e.as_ref().map(|c| CachedLayout { doc: c.doc.clone(), pasteboards: c.pasteboards.clone(), layout: Arc::clone(&c.layout) })
        };
        LayoutCache(std::sync::Mutex::new(entries.each_ref().map(copy)))
    }
}

impl std::fmt::Debug for LayoutCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutCache").finish_non_exhaustive()
    }
}

/// Union of top-level item bounds with each spread's page bounds for spreads that have items
/// reaching past their pages (spread coordinates).
fn snapshot_pasteboards(doc: &Document) -> std::collections::HashMap<designcraft_doc::SpreadId, designcraft_geom::Rect> {
    let mut map = std::collections::HashMap::new();
    for sp in doc.spreads.iter().chain(&doc.parents) {
        if let Some(b) = designcraft_tools::layout::spread_item_bounds(sp) {
            let base = sp.bounds();
            let u = b.union(base);
            if u != base {
                map.insert(sp.id, u);
            }
        }
    }
    map
}

/// A document's font scope ([`designcraft_fonts::FontDb::load_document_fonts`]): its fonts are
/// found until the document's state (with every copy of it) is gone — closed, reverted, or its
/// session ended.
#[derive(Debug)]
pub struct FontScope(pub u32);

/// A graphic loaded in the place cursor (`place.load`, File › Place with no frame to fill).
#[derive(Clone, Copy, Debug)]
pub struct LoadedGraphic {
    pub asset: designcraft_doc::AssetId,
    /// Natural size in points: the Image Import Options › Crop to box for a PDF page (the asset's
    /// `pdf_box`).
    pub size: (f64, f64),
}

impl Drop for FontScope {
    fn drop(&mut self) {
        designcraft_fonts::FontDb::global().close_scope(self.0);
    }
}

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static NEXT_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// The next [`designcraft_doc::UserDictionaries::generation`]: unique across sessions, so a
/// composition cached for one set of user dictionaries is never taken for another.
static NEXT_DICTIONARY_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_revision() -> u64 {
    NEXT_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

static NEXT_INTERACTION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn next_interaction() -> u64 {
    NEXT_INTERACTION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl DocState {
    /// Initialize saved/live document identity, revision, epoch, active default layer, empty history with limit 1,000 and the initial path.
    pub fn new(mut doc: Document, path: Option<String>) -> Self {
        // Alpha Channel contour outlines aren't saved: trace them for the document as opened.
        crate::cmd::alpha_wrap::sync(&mut doc);
        let active_layer = doc.working_layer();
        let pasteboard_bounds = Arc::new(snapshot_pasteboards(&doc));
        let preflight = cmd::preflight::DocPreflight::of(&doc);
        let doc = Arc::new(doc);
        let revision = next_revision();
        let identity_epoch = NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        DocState {
            saved_doc: doc.clone(),
            doc,
            selection: Selection::default(),
            history: History { limit: 1000, ..Default::default() },
            history_pushed: false,
            history_acct: Default::default(),
            path,
            #[cfg(not(target_arch = "wasm32"))]
            disk_version: None,
            #[cfg(not(target_arch = "wasm32"))]
            saved_stamp: None,
            revision,
            saved_revision: revision,
            active_layer,
            interaction: None,
            editing_parents: false,
            lay_out_hidden: false,
            uid: identity_epoch,
            identity_epoch,
            recovery_entries: Vec::new(),
            recovery_revisions: Vec::new(),
            reflow_holds: Vec::new(),
            preview_stash: None,
            preview_record: None,
            button_runtime: None,
            fonts: None,
            links: Default::default(),
            preflight,
            page_removal_seq: 0,
            page_removed_floor: 0,
            page_removed_at: Arc::new(std::collections::HashMap::new()),
            pasteboard_bounds,
            pasteboard_revision: 0,
            layouts: LayoutCache::default(),
            #[cfg(windows)]
            staged_print_driver_settings: Default::default(),
        }
    }

    /// Canvas layout for the currently shown spreads (document or parent) in a window, using the
    /// snapshotted pasteboard extents. [`Session::layout`] is right without a window too.
    pub fn canvas_layout(&self) -> Arc<designcraft_tools::CanvasLayout> {
        self.canvas_layout_for(self.editing_parents)
    }

    /// Canvas layout for either parent spreads (`parents == true`) or document spreads.
    pub fn canvas_layout_for(&self, parents: bool) -> Arc<designcraft_tools::CanvasLayout> {
        self.canvas_layout_with(parents, self.lay_out_hidden)
    }

    /// Whether spread `r` is laid out, given whether hidden ones are ([`Session::lays_out_hidden`]):
    /// what a command picks objects from when it isn't told which.
    pub fn lays_out(&self, r: designcraft_doc::SpreadRef, hidden: bool) -> bool {
        hidden || matches!(r, designcraft_doc::SpreadRef::Parent(_)) || self.doc.spread(r).is_none_or(|sp| !sp.hidden)
    }

    /// Canvas layout of the document spreads that aren't hidden: the ones Presentation shows.
    pub fn canvas_layout_visible(&self) -> Arc<designcraft_tools::CanvasLayout> {
        self.canvas_layout_with(false, false)
    }

    /// Canvas layout for parent or document spreads, with the hidden document spreads or without.
    /// Computed once per document and pasteboard state: the canvas, rulers and panels ask for it
    /// many times a frame, and laying out every spread of a long document each time showed in the
    /// frame time.
    pub fn canvas_layout_with(&self, parents: bool, hidden: bool) -> Arc<designcraft_tools::CanvasLayout> {
        let mut entries = self.layouts.lock();
        let entry = &mut entries[LayoutCache::slot(parents, hidden)];
        if let Some(c) = entry
            && std::ptr::eq(c.doc.as_ptr(), Arc::as_ptr(&self.doc))
            && std::ptr::eq(c.pasteboards.as_ptr(), Arc::as_ptr(&self.pasteboard_bounds))
        {
            return Arc::clone(&c.layout);
        }
        let layout = Arc::new(designcraft_tools::CanvasLayout::with_extents(&self.doc, parents, Some(&self.pasteboard_bounds), hidden));
        *entry =
            Some(CachedLayout { doc: Arc::downgrade(&self.doc), pasteboards: Arc::downgrade(&self.pasteboard_bounds), layout: Arc::clone(&layout) });
        layout
    }

    /// Recompute each spread's pasteboard extent from the document's committed items (called when
    /// switching views and coming back so partly hidden margin objects become fully shown, and
    /// removed ones let the pasteboard return to its base size). Never snapshots an uncommitted
    /// interaction preview.
    pub fn refresh_pasteboards(&mut self) -> bool {
        let committed = self.interaction.as_ref().map_or(&*self.doc, |it| &*it.doc);
        let next = snapshot_pasteboards(committed);
        if *self.pasteboard_bounds == next {
            return false;
        }
        self.pasteboard_bounds = Arc::new(next);
        self.pasteboard_revision = self.pasteboard_revision.wrapping_add(1);
        true
    }

    /// [`Self::refresh_pasteboards`], giving the pasteboard bounds from before when they changed.
    pub fn refresh_pasteboards_shifting(&mut self) -> Option<PasteboardBounds> {
        let before = self.pasteboard_bounds.clone();
        self.refresh_pasteboards().then_some(before)
    }

    /// Shrink any previously enlarged pasteboard back toward the spread's current items after an
    /// object is moved back or deleted, without ever enlarging while staying in the same view.
    pub fn shrink_pasteboards(&mut self) -> bool {
        self.shrink_pasteboards_from(&self.pasteboard_bounds.clone())
    }

    /// Restore pasteboard extents across undo/redo or interaction cancellation: preserves any
    /// extent that was already expanded in the current state or in `saved`, then shrinks to fit
    /// the restored document's current items.
    pub fn restore_pasteboards(&mut self, saved: &std::collections::HashMap<designcraft_doc::SpreadId, designcraft_geom::Rect>) -> bool {
        if self.pasteboard_bounds.is_empty() && saved.is_empty() {
            return false;
        }
        let mut merged = (*self.pasteboard_bounds).clone();
        for (&id, &rect) in saved {
            merged.entry(id).and_modify(|u| *u = u.union(rect)).or_insert(rect);
        }
        self.shrink_pasteboards_from(&merged)
    }

    /// Transfer expanded pasteboard extents across repagination (`SpreadId` replacements) using
    /// surviving `PageId`s so edits like bleed-only Document Setup keep expanded pasteboards intact.
    pub fn remap_pasteboards(&mut self, prev_doc: &Document) {
        if self.pasteboard_bounds.is_empty() {
            return;
        }
        let current_ids: std::collections::HashSet<designcraft_doc::SpreadId> = self.doc.spreads.iter().map(|s| s.id).collect();
        if prev_doc.spreads.iter().all(|s| !self.pasteboard_bounds.contains_key(&s.id) || current_ids.contains(&s.id)) {
            return;
        }
        let mut page_to_new: std::collections::HashMap<designcraft_doc::PageId, (designcraft_doc::SpreadId, f64)> = std::collections::HashMap::new();
        for sp in &self.doc.spreads {
            for pg in &sp.pages {
                page_to_new.insert(pg.id, (sp.id, pg.x));
            }
        }
        let mut next = (*self.pasteboard_bounds).clone();
        for old_sp in &prev_doc.spreads {
            let Some(&old_rect) = self.pasteboard_bounds.get(&old_sp.id) else { continue };
            if current_ids.contains(&old_sp.id) {
                continue;
            }
            next.remove(&old_sp.id);
            for old_pg in &old_sp.pages {
                let Some(&(new_id, new_x)) = page_to_new.get(&old_pg.id) else { continue };
                let dx = new_x - old_pg.x;
                let shifted = if dx.is_finite() { old_rect + designcraft_geom::Vec2::new(dx, 0.0) } else { old_rect };
                next.entry(new_id).and_modify(|u| *u = u.union(shifted)).or_insert(shifted);
            }
        }
        if *self.pasteboard_bounds != next {
            self.pasteboard_bounds = Arc::new(next);
            self.pasteboard_revision = self.pasteboard_revision.wrapping_add(1);
        }
    }

    fn shrink_pasteboards_from(&mut self, base_extents: &std::collections::HashMap<designcraft_doc::SpreadId, designcraft_geom::Rect>) -> bool {
        if base_extents.is_empty() && self.pasteboard_bounds.is_empty() {
            return false;
        }
        let mut next = std::collections::HashMap::new();
        for sp in self.doc.spreads.iter().chain(&self.doc.parents) {
            let Some(&old) = base_extents.get(&sp.id) else { continue };
            let Some(cur) = designcraft_tools::layout::spread_item_bounds(sp) else { continue };
            let base = sp.bounds();
            let old_u = old.union(base);
            let cur_u = cur.union(base);
            let shrunk = designcraft_geom::Rect::new(old_u.x0.max(cur_u.x0), old_u.y0.max(cur_u.y0), old_u.x1.min(cur_u.x1), old_u.y1.min(cur_u.y1));
            if shrunk != base && shrunk.x0 <= shrunk.x1 && shrunk.y0 <= shrunk.y1 {
                next.insert(sp.id, shrunk);
            }
        }
        if *self.pasteboard_bounds == next {
            return false;
        }
        self.pasteboard_bounds = Arc::new(next);
        self.pasteboard_revision = self.pasteboard_revision.wrapping_add(1);
        true
    }

    /// Clone all document state except undo/redo history so [`Session::guarded`] avoids copying up
    /// to 1,000 history entries on every command.
    pub(crate) fn clone_without_history(&self) -> Self {
        DocState {
            doc: self.doc.clone(),
            selection: self.selection.clone(),
            history: History { limit: self.history.limit, ..Default::default() },
            history_pushed: self.history_pushed,
            history_acct: Default::default(),
            path: self.path.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            disk_version: self.disk_version.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            saved_stamp: self.saved_stamp,
            revision: self.revision,
            saved_revision: self.saved_revision,
            saved_doc: self.saved_doc.clone(),
            active_layer: self.active_layer,
            interaction: self.interaction.clone(),
            editing_parents: self.editing_parents,
            lay_out_hidden: self.lay_out_hidden,
            uid: self.uid,
            identity_epoch: self.identity_epoch,
            recovery_entries: self.recovery_entries.clone(),
            recovery_revisions: self.recovery_revisions.clone(),
            reflow_holds: self.reflow_holds.clone(),
            preview_stash: self.preview_stash.clone(),
            preview_record: self.preview_record,
            button_runtime: self.button_runtime.clone(),
            fonts: self.fonts.clone(),
            links: self.links.clone(),
            preflight: self.preflight.clone(),
            page_removal_seq: self.page_removal_seq,
            page_removed_floor: self.page_removed_floor,
            page_removed_at: Arc::clone(&self.page_removed_at),
            pasteboard_bounds: Arc::clone(&self.pasteboard_bounds),
            pasteboard_revision: self.pasteboard_revision,
            layouts: self.layouts.clone(),
            #[cfg(windows)]
            staged_print_driver_settings: self.staged_print_driver_settings.clone(),
        }
    }
    /// The stories of the text selection, selected cells, and selected text frames, in target order without duplicates.
    pub fn selected_story_ids(&self) -> Vec<StoryId> {
        let mut stories: Vec<StoryId> = self.selection.text.map(|t| t.story).into_iter().chain(self.selection.cells.map(|c| c.story)).collect();
        stories.dedup();
        for id in &self.selection.items {
            if let Some(tf) = self.doc.item(*id).and_then(|i| i.text_frame())
                && !stories.contains(&tf.story)
            {
                stories.push(tf.story);
            }
        }
        stories
    }

    /// Records any `PageId`s present in `old_doc` that were dropped from `self.doc` by undo/redo so
    /// cached UI selections do not carry over if a subsequent command reuses those IDs before UI
    /// reconciliation runs.
    pub fn record_removed_pages(&mut self, old_doc: &Document) {
        const MAX_PAGE_REMOVED_ENTRIES: usize = 1024;
        let live: std::collections::HashSet<designcraft_doc::PageId> = self.doc.pages().map(|(_, _, p)| p.id).collect();
        let removed: Vec<_> = old_doc.pages().filter_map(|(_, _, p)| (!live.contains(&p.id)).then_some(p.id)).collect();
        if !removed.is_empty() {
            self.page_removal_seq = self.page_removal_seq.saturating_add(1);
            let seq = self.page_removal_seq;
            let map = Arc::make_mut(&mut self.page_removed_at);
            for id in removed {
                map.insert(id, seq);
            }
            if map.len() > MAX_PAGE_REMOVED_ENTRIES {
                map.retain(|_, &mut s| s == seq);
                self.page_removed_floor = self.page_removed_floor.max(seq.saturating_sub(1));
                if map.len() > MAX_PAGE_REMOVED_ENTRIES {
                    map.clear();
                    self.page_removed_floor = seq;
                }
                if map.capacity() > MAX_PAGE_REMOVED_ENTRIES * 2 {
                    map.shrink_to(MAX_PAGE_REMOVED_ENTRIES);
                }
            }
        }
    }

    /// The document changed: it gets a revision no document state had before. A cancelled
    /// gesture puts back the revision it began at, so the numbers its previews used are never
    /// handed out again (a cache entry for one would show the cancelled preview).
    pub fn bump_revision(&mut self) {
        self.revision = next_revision();
    }
    pub fn is_dirty(&self) -> bool {
        !Arc::ptr_eq(&self.doc, &self.saved_doc)
    }
    pub fn title(&self) -> String {
        self.path
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.doc.title.clone())
    }
}

/// Preferences that the engine needs (UI keeps its own).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    pub show_hidden_characters: bool,
    pub typographers_quotes: bool,
    /// Polygon Settings (double-click the Polygon tool): number of sides, star inset (0–1).
    pub polygon_sides: u32,
    pub star_inset: f64,
    /// Scaling objects scales their stroke weights (Preferences › General › When Scaling).
    pub scale_strokes: bool,
    /// X/Y/W/H in the Control and Properties panels measure the stroke's outer edge.
    pub dimensions_include_stroke: bool,
    /// Preferences › General › Transformations are Totals: rotation, shear and scale of nested
    /// objects (a graphic in a frame, objects in groups) are measured on the pasteboard rather
    /// than relative to their container.
    pub transformations_are_totals: bool,
    /// Preferences › General › Page Numbering View: Absolute (1, 2, 3… from the first page) instead
    /// of section numbering (the page names, e.g. "iv", "A-3").
    pub absolute_page_numbers: bool,
    /// Preferences › Composition › Highlight: H&J violations, custom tracking/kerning, substituted
    /// fonts (screen only).
    pub highlight_hj: bool,
    pub highlight_keeps: bool,
    pub highlight_custom_tracking: bool,
    pub highlight_substituted_fonts: bool,
    /// Preferences › Appearance of Black › Printing / Exporting: 100% K as rich (pure) black in
    /// RGB output (PNG) instead of the accurate dark grey.
    pub rich_black_output: bool,
    /// Font menu favourites (family names).
    pub favorite_fonts: Vec<String>,
    /// Fonts picked in the font menus, most recent first (shown at the menus' top).
    pub recent_fonts: Vec<String>,
    /// Preferences › Type › Show Font Names in English: the font menus show CJK families by their
    /// English names instead of their native ones. Documents store the English name either way.
    pub show_font_names_in_english: bool,
    /// Preferences › Type › Show CJK Features: the menu items, dialogs and panel fields that only
    /// Japanese, Chinese and Korean typesetting uses. `None` follows the interface language. It
    /// hides interface only: layout, file formats and commands work either way.
    pub cjk_features: Option<bool>,
    /// Preferences › Type › Show Right-to-Left Features: the controls a right-to-left document is
    /// set up with (paragraph direction, binding and table direction). `None` follows the
    /// interface language. It hides interface only: layout, file formats and commands work either way.
    pub rtl_features: Option<bool>,
    /// Preferences › Type › Smart Text Reflow: pages follow the primary text frame's story
    /// (added while it oversets, empty ones at the end removed). After a primary frame or a page
    /// is removed, the story stays as it is until one of its layout inputs changes.
    pub smart_text_reflow: bool,
    /// Preferences › Autocorrect: typing a space or punctuation after a listed word replaces it.
    pub autocorrect: bool,
    /// Misspelled word → correction (lowercase; the correction follows the typed capitalisation).
    pub autocorrect_list: Vec<(String, String)>,
    /// Preferences › Track Changes › Show: added text highlighted on screen.
    pub show_added_text: bool,
    /// Preferences › Notes: note anchors shown in layout view.
    pub show_note_anchors: bool,
    /// Preferences › File Handling: minutes between document recovery saves.
    pub recovery_minutes: f64,
    /// Document presets as builds before the preset store kept them, by name (`title`).
    /// [`presets::migrate_legacy`] copies them into the store once (the store records that it
    /// did); nothing writes them since, and they stay so an older build still finds its presets.
    pub document_presets: Vec<designcraft_doc::build::NewDocument>,
    /// Export presets as builds before the preset store kept them; as `document_presets`.
    pub export_presets: Vec<cmd::export_batch::ExportPreset>,
    /// Preferences › File Handling › Create Links When Placing Text and Spreadsheet Files: placed text files are
    /// linked (Links panel) unless `file.place` says otherwise.
    pub link_text_files: bool,
    /// Preferences › File Handling › Relink Preserves Image Dimensions: a relinked graphic keeps
    /// the old one's box (fitted inside it with a uniform scale) instead of its scale percentage.
    pub relink_preserves_dimensions: bool,
    /// Preferences › File Handling › Default Relink Folder: where the relink file pickers start.
    pub relink_folder: RelinkFolder,
    /// Preferences › File Handling › Find Missing Links When Opening.
    pub find_missing_links: FindMissingLinks,
    /// Preferences › File Handling › Check Links When Opening Documents: missing and modified
    /// links are reported when a document opens.
    pub check_links_on_open: bool,
    /// File › Open Recent: documents opened or saved, most recent first.
    pub recent_files: Vec<String>,
    /// Preferences › File Handling › Number of Recent Items to Display (0 keeps no list).
    pub recent_files_max: u32,
    /// Preferences › File Handling › Save documents as: the format Save suggests for a new
    /// document, and, as IDML, an opened `.idml` file is saved back to itself.
    pub save_format: SaveFormat,
    /// Preferences › Units & Increments set with no document open: what new documents start
    /// with, as InDesign's application defaults. A document keeps its own once made.
    pub default_units: DefaultUnits,
    /// Preferences › Clipboard Handling › When Pasting from Other Applications: whether another
    /// application's formatted text, tables and HTML pasted at an insertion point keep their
    /// formatting or paste as the clipboard's plain text. Objects pasted on the page and
    /// DesignCraft's own copies are unaffected.
    #[serde(rename = "clipboardPaste")]
    pub paste_from_other_apps: PasteFrom,
    /// The rest of Preferences set with no document open (grids, guide colours, pasteboard,
    /// Advanced Type, Appearance of Black, glyph fallback): what new documents start with, in
    /// `document.preferences` keys (`cmd::prefs::DOCUMENT_DEFAULT_KEYS`) and value shapes. Only
    /// keys that differ from the factory settings are kept.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty", deserialize_with = "object_or_empty")]
    pub document_defaults: serde_json::Map<String, serde_json::Value>,
    /// Preflight Options. The working profile is the default preset of kind `preflight`.
    #[serde(deserialize_with = "readable_or_default")]
    pub preflight: cmd::preflight::PreflightPrefs,
}

/// A group of options, each at its default when it can't be read: options a newer version wrote lose only themselves, not
/// the whole of `prefs.json`. `prefs.set` refuses what this would drop.
fn readable_or_default<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned + Default>(d: D) -> std::result::Result<T, D::Error> {
    let v = <serde_json::Value as serde::Deserialize>::deserialize(d)?;
    Ok(designcraft_doc::preflight::readable_fields(v))
}

/// A JSON object as it is, anything else as an empty map: a `documentDefaults` in `prefs.json` that isn't an object
/// loses only itself (`Prefs::sanitize` drops bad entries inside one).
fn object_or_empty<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<serde_json::Map<String, serde_json::Value>, D::Error> {
    Ok(match <serde_json::Value as serde::Deserialize>::deserialize(d)? {
        serde_json::Value::Object(m) => m,
        _ => serde_json::Map::new(),
    })
}

/// Units & Increments for new documents (Preferences with no document open), in the keys
/// `document.preferences` uses.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DefaultUnits {
    pub horizontal_units: designcraft_geom::Unit,
    pub vertical_units: designcraft_geom::Unit,
    pub ruler_origin: designcraft_doc::RulerOrigin,
    /// Cursor Key, in points.
    pub keyboard_increment: f64,
    /// Kerning/Tracking, in 1/1000 em.
    pub kerning_increment: f64,
}

impl Default for DefaultUnits {
    /// A new document's own settings.
    fn default() -> Self {
        let d = designcraft_doc::DocSettings::default();
        DefaultUnits {
            horizontal_units: designcraft_geom::Unit::Picas,
            vertical_units: designcraft_geom::Unit::Picas,
            ruler_origin: d.ruler_origin,
            keyboard_increment: d.keyboard_increment,
            kerning_increment: d.kerning_increment,
        }
    }
}

impl DefaultUnits {
    /// Gives a new document these defaults. Unless it was made from a preset (whose units are its
    /// own), its vertical ruler follows the preference while it keeps the default horizontal
    /// units (units picked in New Document set both rulers).
    pub fn apply(&self, settings: &mut designcraft_doc::DocSettings, preset: bool) {
        if !preset && settings.horizontal_units == self.horizontal_units {
            settings.vertical_units = self.vertical_units;
        }
        settings.ruler_origin = self.ruler_origin;
        settings.keyboard_increment = self.keyboard_increment;
        settings.kerning_increment = self.kerning_increment;
    }

    /// Refuses increments that aren't finite and positive (at most 1000).
    pub fn check(&self) -> std::result::Result<(), String> {
        for (name, v) in [("keyboardIncrement", self.keyboard_increment), ("kerningIncrement", self.kerning_increment)] {
            if !(v.is_finite() && v > 0.0 && v <= 1000.0) {
                return Err(format!("`defaultUnits.{name}` must be more than 0 and at most 1000"));
            }
        }
        Ok(())
    }
}

/// The most recent files Preferences lets File › Open Recent keep.
pub const MAX_RECENT_FILES: u32 = 100;

impl Prefs {
    /// Move `path` to the front of File › Open Recent (no duplicates, at most `recent_files_max`).
    pub fn note_recent_file(&mut self, path: &str) {
        if path.is_empty() {
            return;
        }
        self.recent_files.retain(|p| p != path);
        self.recent_files.insert(0, path.to_string());
        self.trim_recent_files();
    }

    /// Gives a new document the defaults set with no document open: the units
    /// (`DefaultUnits::apply`), then each of `document_defaults`. A preset sets page geometry
    /// only, so the document defaults apply to its documents too. An entry the settings refuse
    /// is skipped.
    pub fn apply_new_document(&self, settings: &mut designcraft_doc::DocSettings, preset: bool) {
        self.default_units.apply(settings, preset);
        for (k, v) in &self.document_defaults {
            let entry = serde_json::Map::from_iter([(k.clone(), v.clone())]);
            if let Ok(st) = cmd::prefs::merged_settings(settings, &entry) {
                *settings = st;
            }
        }
    }

    /// Drops the `document_defaults` entries that aren't new-document defaults or that the
    /// settings refuse, so one bad entry in `prefs.json` loses only itself.
    pub fn sanitize(&mut self) {
        let factory = designcraft_doc::DocSettings::default();
        self.document_defaults.retain(|k, v| {
            let entry = serde_json::Map::from_iter([(k.clone(), v.clone())]);
            cmd::prefs::merged_settings(&factory, &entry).is_ok()
        });
    }

    /// Drop the entries beyond `recent_files_max` (capped at `MAX_RECENT_FILES`).
    pub fn trim_recent_files(&mut self) {
        self.recent_files_max = self.recent_files_max.min(MAX_RECENT_FILES);
        self.recent_files.truncate(self.recent_files_max as usize);
    }
}

/// The format a document is saved in (Preferences › File Handling).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveFormat {
    /// DesignCraft's own `.designcraft` package.
    #[default]
    Designcraft,
    /// InDesign Markup (`.idml`), with the images embedded.
    Idml,
}

impl SaveFormat {
    /// The file extension, without its dot.
    pub fn extension(self) -> &'static str {
        match self {
            SaveFormat::Designcraft => "designcraft",
            SaveFormat::Idml => "idml",
        }
    }

    /// The format a file at `path` is written in: IDML for a `.idml` name, else DesignCraft's own.
    pub fn of_path(path: &str) -> SaveFormat {
        let idml = std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("idml"));
        if idml { SaveFormat::Idml } else { SaveFormat::Designcraft }
    }
}

/// How content from other applications pastes (Preferences › Clipboard Handling).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PasteFrom {
    /// Text and Formatting: another application's formatted text, tables and HTML pasted at an
    /// insertion point keep their formatting.
    #[default]
    Formatted,
    /// Text Only: at an insertion point, another application's content pastes as the clipboard's
    /// plain text. Objects pasted on the page are unaffected.
    TextOnly,
}

/// Where the relink file pickers start (Preferences › File Handling › Default Relink Folder).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RelinkFolder {
    /// The folder of the chosen link's stored path when it exists, else the document's folder.
    #[default]
    Original,
    /// The folder of the last relink pick, else as `Original`.
    Recent,
    /// The document's folder, else as `Original`.
    Document,
}

/// What opening a document with missing links does (Preferences › File Handling › Find Missing
/// Links When Opening).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FindMissingLinks {
    /// Search near the document and relink what is found.
    #[default]
    Auto,
    /// Ask before searching.
    Ask,
    /// Don't search.
    Off,
}

/// A starter autocorrect list (common English typing slips).
pub fn default_autocorrect() -> Vec<(String, String)> {
    [
        ("teh", "the"),
        ("adn", "and"),
        ("taht", "that"),
        ("recieve", "receive"),
        ("seperate", "separate"),
        ("occured", "occurred"),
        ("untill", "until"),
        ("wich", "which"),
        ("becuase", "because"),
        ("definately", "definitely"),
        ("thier", "their"),
        ("alot", "a lot"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            document_presets: Vec::new(),
            export_presets: Vec::new(),
            show_hidden_characters: false,
            typographers_quotes: true,
            polygon_sides: 6,
            star_inset: 0.0,
            scale_strokes: true,
            dimensions_include_stroke: true,
            transformations_are_totals: true,
            absolute_page_numbers: false,
            highlight_hj: false,
            highlight_keeps: false,
            highlight_custom_tracking: false,
            highlight_substituted_fonts: true,
            rich_black_output: false,
            favorite_fonts: Vec::new(),
            recent_fonts: Vec::new(),
            show_font_names_in_english: false,
            cjk_features: None,
            rtl_features: None,
            smart_text_reflow: true,
            autocorrect: false,
            autocorrect_list: default_autocorrect(),
            show_added_text: true,
            show_note_anchors: true,
            recovery_minutes: 0.5,
            link_text_files: false,
            relink_preserves_dimensions: true,
            relink_folder: RelinkFolder::Original,
            find_missing_links: FindMissingLinks::Auto,
            check_links_on_open: true,
            recent_files: Vec::new(),
            recent_files_max: 20,
            save_format: SaveFormat::Designcraft,
            default_units: DefaultUnits::default(),
            paste_from_other_apps: PasteFrom::Formatted,
            document_defaults: serde_json::Map::new(),
            preflight: cmd::preflight::PreflightPrefs::default(),
        }
    }
}

/// Journaled commands that change neither the document nor its selection, and leave a preview, a
/// text composition and a gesture as they are: those that run on the button preview
/// (`button_runtime`), and Preflight Book, which checks what the windows show.
fn runs_beside_document(id: &str) -> bool {
    matches!(id, "button.press" | "button.resetPreview" | "book.preflight")
}

/// `s` without case, one character at a time, so the fold of a name's start is the start of its
/// fold: `str::to_lowercase` writes a capital sigma at the end of a word as `ς`, not `σ`.
fn fold_name(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).map(|c| if c == 'ς' { 'σ' } else { c }).collect()
}

/// The longest text [`Session::resolve_destination`] reads, in characters.
pub const MAX_DESTINATION_CHARS: usize = 256;

/// Where a typed page or parent name leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// A document page, by absolute index.
    Page(usize),
    Parent(SpreadId),
}

pub struct Session {
    docs: Vec<DocState>,
    active: Option<usize>,
    /// A window shows the documents, each as its [`DocState::lay_out_hidden`] says.
    pub windowed: bool,
    /// An undoable command is running: the commands it runs are part of its undo step.
    in_undo_step: bool,
    /// The undo step label the running command asks for in place of its own (a break character
    /// typed in a table cell records a Start Row change, not typing). Only the outermost
    /// command's choice is kept.
    pub(crate) step_label: Option<&'static str>,
    /// Scripts running one inside another, and the steps the outermost may still run
    /// ([`script::MAX_SCRIPT_DEPTH`], [`script::MAX_SCRIPT_STEPS`]).
    pub(crate) script_depth: usize,
    pub(crate) script_steps: usize,
    pub prefs: Prefs,
    /// Where user presets are kept ([`Session::set_preset_place`]).
    pub(crate) preset_place: presets::Place,
    /// Each preset kind's default preset (`preset.setDefault`), as the place keeps them.
    pub(crate) preset_defaults: presets::Defaults,
    /// Bumped by every change to presets, so callers rebuild what they show from the store only
    /// when it changes.
    pub presets_revision: u64,
    /// The user presets read from [`Session::preset_place`], shared by every reader until
    /// `presets_revision` changes.
    pub(crate) preset_cache: presets::Cache,
    pub cache: Arc<Cache>,
    pub(crate) tool: Box<dyn designcraft_tools::Tool>,
    /// UID of the active document when the current tool gesture/state was established.
    pub(crate) tool_doc: Option<u64>,
    /// The selection tool a Cmd-held press borrows for one gesture while another tool stays
    /// chosen (#919). Dropped on release.
    pub(crate) temp_tool: Option<Box<dyn designcraft_tools::Tool>>,
    /// The tool's gesture began while another interaction (a dialog's preview) was open, so its
    /// Begin was refused: its previews, commit and cancel are dropped until it ends.
    /// What the table gesture committed last changed (rows or columns added or removed, the table resized), for the
    /// canvas to announce: set when an interaction commits, from its final preview.
    pub committed_table_gesture: Option<cmd::table::TableGesture>,
    pub(crate) refused_gesture: bool,
    /// The selection tool (`selection` or `directSelection`) chosen last: the one Cmd borrows.
    pub(crate) last_selection_tool: &'static str,
    /// The active document's selection (by its uid) when the pointer last went down, until the
    /// release: a tool gesture that begins during the press cancels back to it.
    pub(crate) press_selection: Option<(u64, Selection)>,
    /// The document (by its uid) the tool's last gesture began in: a tool's Cancel ends the
    /// gesture there, also when another document has become active since.
    pub(crate) gesture_doc: Option<u64>,
    pub journal: Vec<(String, Value)>,
    /// A document read ahead of `file.open` ([`Session::stage_open`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) staged_open: Option<cmd::ReadDocument>,
    pub(crate) find_context: Option<cmd::find::FindContext>,
    pub(crate) object_found: Option<cmd::find::ObjectFound>,
    /// The objects copied last, or, with no copy made here, pasted last from another process's copy.
    pub clipboard: Option<clipboard::ClipSnapshot>,
    /// Where the objects copied last in this session came from; it tells whether `clipboard` holds that copy.
    pub(crate) clip_origin: Option<clipboard::ClipOrigin>,
    /// Crash-recovery folder (the app sets it; saving or closing a document removes its entry).
    pub recovery_dir: Option<std::path::PathBuf>,
    /// This session's number for the background recovery writer, which returns each result to
    /// the session that queued it.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) recovery_owner: recovery::Owner,
    /// Copied text with its formatting (a frameless story slice), its plain text, and what pasting
    /// it needs from its document: a copy holding only the stories its anchored text frames show
    /// (and theirs) and the graphics the text and those stories place.
    pub text_clipboard: Option<clipboard::TextClip>,
    /// The last text copy, when it was exactly one table: other apps get the table as objects.
    pub(crate) copied_table: Option<clipboard::TableCopy>,
    /// The last copy, when it was whole rows or columns of a table (Table › Paste Before/After).
    pub copied_tracks: Option<clipboard::TrackCopy>,
    /// Requests for the UI (dialogs, view changes) produced by tools/commands.
    pub ui_requests: Vec<UiRequest>,
    /// Document uid and the pasteboard bounds it had before a document switch or close refreshed its
    /// pasteboards (the oldest one until the UI takes it): a refresh can push later spreads down,
    /// so the UI uses it to keep each saved view on the same part of the canvas.
    pub view_shifts: Vec<(u64, PasteboardBounds)>,
    /// Graphic loaded in the place cursor.
    pub loaded: Option<LoadedGraphic>,
    /// Remaining graphics, in source-selection order, after `loaded`.
    pub loaded_queue: std::collections::VecDeque<LoadedGraphic>,
    pub(crate) untitled: u32,
    /// Transforms applied to the current selection, oldest first (Transform Again / Sequence
    /// Again), with the selection they were applied to and whether the last one came from a
    /// tool interaction (its previews replace each other).
    pub(crate) transforms: (Vec<(String, Value)>, Vec<designcraft_doc::ItemId>, bool),
    /// The document (by its uid) whose interaction recorded the last of `transforms` while it was
    /// live: only that document's cancel takes it back out.
    pub(crate) transforms_doc: Option<u64>,
    /// Drag and drop text editing: the press landed in the selected text.
    pub(crate) text_drag: bool,
    /// The word, line, paragraph or story the last `text.selectAt` selected: a drag that follows a
    /// double, triple or quadruple click extends from it by whole units (#981).
    pub(crate) text_unit: Option<designcraft_doc::TextSel>,
    /// Character formatting chosen at a bare caret, for the text typed there next.
    pub(crate) typing_format: Option<cmd::text::TypingFormat>,
    /// Where End last put the caret at a soft line break, on the end of the line it was pressed on
    /// (which is also the start of the next line): the caret, and the document revision after the
    /// move. Any other move, selection change or edit makes it stale.
    pub(crate) line_end_caret: Option<(designcraft_doc::TextSel, u64)>,
    /// The focus cell (row, column) of the cell range the last `table.extendSelection` made, with
    /// that range and the document revision after it. Any other selection change makes it stale.
    pub(crate) cell_focus: Option<(designcraft_doc::TableSel, u64, (usize, usize))>,
    /// The open Object Library (File › New / Open Library).
    pub library: Option<cmd::library::Library>,
    /// The open book (File › Open Book).
    pub book: Option<cmd::book::Book>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) pending_book_toc: Option<cmd::book::PendingToc>,
    /// What `book.list` read from each member of the open book, by canonical path; a file is read again only when
    /// its length or modified time changes.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) book_members: std::collections::HashMap<std::path::PathBuf, cmd::book::MemberInfo>,
    /// What `book.list` last said of each member's preflight, made again only for a member that changed.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) book_rows: cmd::book::preflight::Rows,
    /// Content Collector conveyor: collected objects as snippets (name, bytes).
    pub conveyor: Vec<(String, Vec<u8>)>,
    /// New Document's Preview: the preview document's uid and the uid of the document that was
    /// active before it (see [`Session::preview_new_document`]).
    pub(crate) new_document_preview: Option<(u64, Option<u64>)>,
    /// Linked text files and images checked against their files this session (`links.list` is
    /// polled): a file of the recorded size and time isn't read again, and one touched but not
    /// changed is read once.
    pub(crate) link_checks: cmd::LinkListChecks,
    /// Per-nesting-level history rollback logs while [`Session::guarded`] is active.
    pub(crate) guard_history: Vec<guard::GuardFrame>,
    /// What the undo and redo steps of all open documents together may keep alive, in bytes of
    /// story data ([`HISTORY_BUDGET`] unless a test sets another); see [`Session::history_bytes`].
    pub(crate) history_budget: usize,
    /// The budget dropped an undo step since [`Self::take_history_trimmed`] last asked. One flag,
    /// not a count: the UI shows one notice per session and nothing is kept per step.
    history_trimmed: bool,
    /// The background image loads [`Session::refresh_outlines`] last saw
    /// (`designcraft_render::images::generation`).
    outline_images: u64,
    /// A refresh skipped a document with an open interaction; the next call retries.
    outlines_deferred: bool,
    /// Document profiles registered from their assets, and the status lines about missing ones.
    pub(crate) color: colormgmt::ColorState,
    /// The user dictionaries and ignored words every open document uses
    /// ([`Document::dictionaries`]); see [`Session::set_user_dictionaries`].
    user_dictionaries: Arc<designcraft_doc::UserDictionaries>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    /// The name `file.new` gives the next document without a title (New Document shows it).
    pub fn next_untitled_title(&self) -> String {
        format!("Untitled-{}", self.untitled.saturating_add(1))
    }

    pub fn new() -> Self {
        guard::install_panic_hook();
        asset_io::install();
        Session {
            docs: vec![],
            active: None,
            windowed: false,
            in_undo_step: false,
            step_label: None,
            script_depth: 0,
            script_steps: 0,
            prefs: Prefs::default(),
            preset_place: presets::Place::default(),
            preset_defaults: presets::Defaults::new(),
            presets_revision: 0,
            preset_cache: presets::Cache::default(),
            cache: Arc::new(Cache::new()),
            tool: designcraft_tools::create("selection"),
            tool_doc: None,
            temp_tool: None,
            refused_gesture: false,
            committed_table_gesture: None,
            last_selection_tool: "selection",
            press_selection: None,
            gesture_doc: None,
            journal: vec![],
            #[cfg(not(target_arch = "wasm32"))]
            staged_open: None,
            find_context: None,
            object_found: None,
            clipboard: None,
            clip_origin: None,
            recovery_dir: None,
            recovery_owner: recovery::Owner::new(),
            text_clipboard: None,
            copied_table: None,
            copied_tracks: None,
            link_checks: Default::default(),
            guard_history: Vec::new(),
            history_budget: HISTORY_BUDGET,
            history_trimmed: false,
            outline_images: 0,
            outlines_deferred: false,
            color: Default::default(),
            ui_requests: vec![],
            view_shifts: Vec::new(),
            loaded: None,
            loaded_queue: Default::default(),
            transforms: Default::default(),
            transforms_doc: None,
            text_drag: false,
            text_unit: None,
            typing_format: None,
            line_end_caret: None,
            cell_focus: None,
            library: None,
            conveyor: Vec::new(),
            book: None,
            #[cfg(not(target_arch = "wasm32"))]
            pending_book_toc: None,
            #[cfg(not(target_arch = "wasm32"))]
            book_members: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            book_rows: Default::default(),
            untitled: 0,
            new_document_preview: None,
            user_dictionaries: Arc::default(),
        }
    }

    /// The user dictionaries and ignored words every open document uses.
    pub fn user_dictionaries(&self) -> &Arc<designcraft_doc::UserDictionaries> {
        &self.user_dictionaries
    }

    /// Replace the user dictionaries and ignored words the session composes and checks with.
    /// Every open document gets them at once, outside its undo history, and so does every
    /// document opened or created later; text they hyphenate recomposes.
    pub fn set_user_dictionaries(&mut self, mut dictionaries: designcraft_doc::UserDictionaries) {
        dictionaries.generation = NEXT_DICTIONARY_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.user_dictionaries = Arc::new(dictionaries);
        self.sync_user_dictionaries();
    }

    /// Give every open document that lacks them the session's user dictionaries. Not an edit: a
    /// document that was saved stays saved.
    pub(crate) fn sync_user_dictionaries(&mut self) {
        let user = &self.user_dictionaries;
        for st in self.docs.iter_mut() {
            // The document, a data-merge preview's unfilled template (ending the preview puts it
            // back) and an open interaction's snapshot (a preview or cancel puts it back) all get
            // them. Several of these and the saved document may be one document, and stay one:
            // each document replaced is kept here with its replacement until all are done.
            let mut replaced: Vec<(Arc<Document>, Arc<Document>)> = Vec::new();
            let mut replace = |held: &mut Arc<Document>| {
                if held.dictionaries.generation == user.generation {
                    return false;
                }
                let known = replaced.iter().find(|(old, _)| Arc::ptr_eq(old, held)).map(|(_, new)| new.clone());
                let new = known.unwrap_or_else(|| {
                    let mut doc = (**held).clone();
                    doc.dictionaries = user.clone();
                    let new = Arc::new(doc);
                    replaced.push((held.clone(), new.clone()));
                    new
                });
                *held = new;
                true
            };
            let began_here = st.interaction.as_ref().is_some_and(|it| Arc::ptr_eq(&it.doc, &st.doc));
            if let Some(stash) = st.preview_stash.as_mut() {
                replace(stash);
            }
            if replace(&mut st.doc) {
                st.revision = next_revision();
            }
            if let Some(it) = st.interaction.as_mut()
                && replace(&mut it.doc)
            {
                it.revision = if began_here { st.revision } else { next_revision() };
            }
            // A saved document that is none of these is left as it is: it only says that the
            // document has changed since.
            if let Some((_, new)) = replaced.iter().find(|(old, _)| Arc::ptr_eq(old, &st.saved_doc)) {
                st.saved_doc = new.clone();
                st.saved_revision = match &st.interaction {
                    _ if Arc::ptr_eq(new, &st.doc) => st.revision,
                    Some(it) if Arc::ptr_eq(new, &it.doc) => it.revision,
                    _ => next_revision(),
                };
            }
        }
    }

    /// Store `new` as the active document's print settings without an undo step. Undo and redo don't
    /// bring the old ones back: every state that follows the same undoable change of the settings as
    /// the current one ([`designcraft_doc::DocOutput::print_change`]) gets `new` too. The states on the
    /// other side of such a change keep theirs, as does the saved document, which is what the file has.
    pub(crate) fn set_print_settings_outside_history(&mut self, new: Option<OutputParams>) {
        let Some(uid) = self.active().map(|st| st.uid) else { return };
        // A panic after this puts the history back.
        self.guard_save_doc_history(uid);
        let Some(st) = self.active_mut() else { return };
        let change = st.doc.settings.output.print_change;
        // Snapshots that are one document stay one.
        let mut replaced: Vec<(Arc<Document>, Arc<Document>)> = Vec::new();
        let mut replace = |held: &mut Arc<Document>| {
            if held.settings.output.print_change != change {
                return false;
            }
            let known = replaced.iter().find(|(was, _)| Arc::ptr_eq(was, held)).map(|(_, now)| now.clone());
            let now = known.unwrap_or_else(|| {
                let mut doc = (**held).clone();
                doc.settings.output.set(OutputKind::Print, new.clone());
                let now = Arc::new(doc);
                replaced.push((held.clone(), now.clone()));
                now
            });
            *held = now;
            true
        };
        let began_here = st.interaction.as_ref().is_some_and(|it| Arc::ptr_eq(&it.doc, &st.doc));
        if replace(&mut st.doc) {
            st.revision = next_revision();
        }
        if let Some(it) = st.interaction.as_mut()
            && replace(&mut it.doc)
        {
            it.revision = if began_here { st.revision } else { next_revision() };
        }
        if let Some(stash) = st.preview_stash.as_mut() {
            replace(stash);
        }
        for entry in st.history.undo.iter_mut().chain(st.history.redo.iter_mut()) {
            replace(&mut entry.doc);
        }
    }

    pub fn documents(&self) -> &[DocState] {
        &self.docs
    }
    pub fn active_index(&self) -> Option<usize> {
        self.active
    }
    /// A page's label as the UI shows it (Page Numbering View).
    pub fn page_label(&self, abs: usize) -> String {
        match self.active() {
            Some(d) if !self.prefs.absolute_page_numbers => d.doc.page_name(abs),
            _ => (abs + 1).to_string(),
        }
    }

    /// The page a typed page reference means, as one reference of a page range reads: `+n` is
    /// always the n-th page; with section numbering, `Prefix:N`, a page name or a section (its first
    /// page) before a position; with the absolute-numbers preference, positions only.
    pub fn resolve_page(&self, s: &str) -> Option<usize> {
        use designcraft_doc::page_range::{PageNumbering, resolve_page_reference};
        let d = self.active()?;
        let numbering = if self.prefs.absolute_page_numbers { PageNumbering::Absolute } else { PageNumbering::Section };
        resolve_page_reference(Some(&d.doc), s, d.doc.page_count(), numbering).ok().map(|pages| *pages.start())
    }

    /// Where Go to Page goes for what is typed in it: a page as [`Self::resolve_page`] reads it,
    /// else a parent. Without case, a parent's whole label (`B-Chapter`) comes before a parent's
    /// prefix (`B`), and that before the start of a label (`B-Ch`); of several, the first parent
    /// in the document's order. Text over [`MAX_DESTINATION_CHARS`] goes nowhere.
    pub fn resolve_destination(&self, s: &str) -> Option<Destination> {
        let t = s.trim();
        if t.is_empty() || t.chars().nth(MAX_DESTINATION_CHARS).is_some() {
            return None;
        }
        if let Some(abs) = self.resolve_page(t) {
            return Some(Destination::Page(abs));
        }
        let t = fold_name(t);
        let parents: Vec<(SpreadId, String, String)> = self
            .active()?
            .doc
            .parents
            .iter()
            .filter_map(|p| p.parent.as_ref().map(|i| (p.id, fold_name(&i.label()), fold_name(&i.prefix))))
            .collect();
        let by_label = parents.iter().find(|(_, label, _)| *label == t);
        by_label
            .or_else(|| parents.iter().find(|(_, _, prefix)| *prefix == t))
            .or_else(|| parents.iter().find(|(_, label, _)| label.starts_with(&t)))
            .map(|(id, ..)| Destination::Parent(*id))
    }

    pub fn active(&self) -> Option<&DocState> {
        self.active.and_then(|i| self.docs.get(i))
    }
    /// Whether the caret `sel` is where End last put it at a soft line break, still on the line End
    /// was pressed on (nothing has moved or changed since).
    pub fn line_end_held(&self, sel: designcraft_doc::TextSel) -> bool {
        let rev = self.active().map(|st| st.revision);
        self.line_end_caret.is_some_and(|(c, r)| c == sel && Some(r) == rev)
    }
    pub fn active_mut(&mut self) -> Option<&mut DocState> {
        self.active.and_then(|i| self.docs.get_mut(i))
    }
    pub fn doc(&self) -> Result<&DocState> {
        self.active().ok_or(EngineError::NoDocument)
    }
    pub fn doc_mut(&mut self) -> Result<&mut DocState> {
        self.active_mut().ok_or(EngineError::NoDocument)
    }
    /// Release the transient Find/Change domain when its caller starts or closes a search.
    pub fn reset_find_scope(&mut self) {
        self.find_context = None;
    }

    fn discard_stale_find_scope(&mut self) {
        if self.find_context.as_ref().is_some_and(|c| self.active().is_none_or(|st| !c.is_current(st))) {
            self.reset_find_scope();
        }
    }

    /// Hand `file.open` a document [`cmd::read_document`] read: the next `file.open` of its path
    /// opens it instead of reading the file, so the slow read can run on another thread. Any other
    /// `file.open` drops it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn stage_open(&mut self, read: cmd::ReadDocument) {
        self.staged_open = Some(read);
    }

    /// Refresh document `i`'s pasteboards as it becomes the one shown, noting the bounds from
    /// before for [`Self::view_shifts`] when they changed.
    fn refresh_pasteboards_of(&mut self, i: usize) {
        let Some(st) = self.docs.get_mut(i) else { return };
        let uid = st.uid;
        if let Some(before) = st.refresh_pasteboards_shifting()
            && !self.view_shifts.iter().any(|(u, _)| *u == uid)
        {
            self.view_shifts.push((uid, before));
        }
    }

    pub fn set_active(&mut self, i: usize) {
        if i < self.docs.len() && self.active != Some(i) {
            // The composition belongs to the document it shows in.
            if let Err(e) = self.end_composition() {
                log::warn!("ending the IME composition: {e}");
            }
            self.reset_find_scope();
            self.stop_data_preview();
            self.unload_place_cursor();
            self.active = Some(i);
            self.refresh_pasteboards_of(i);
            self.sync_tool_doc();
            self.sync_color();
        }
    }
    /// Run `f` with document `i` active and make the document that was active active again after,
    /// with the find scope it had. For a command's own edits in another document: none of
    /// [`Session::set_active`]'s changes to the session (the IME composition, the place cursor,
    /// the data preview, the find scope, the tool and colour state) are made. A find scope that
    /// `f`'s edits leave behind the document's revision is dropped as usual afterwards.
    pub(crate) fn in_document<T>(&mut self, i: usize, f: impl FnOnce(&mut Session) -> T) -> T {
        let active = self.active.replace(i);
        let find = self.find_context.clone();
        let out = f(self);
        self.active = active;
        self.find_context = find;
        out
    }
    pub fn add_document(&mut self, mut d: DocState) -> usize {
        if let Err(e) = self.end_composition() {
            log::warn!("ending the IME composition: {e}");
        }
        self.reset_find_scope();
        // A built document (a data merge, say) may hold copies of anchored text frames.
        if d.doc.has_anchored_items() {
            let mut doc = (*d.doc).clone();
            if doc.fix_anchored_text_frames() > 0 {
                d.doc = Arc::new(doc);
            }
        }
        self.stop_data_preview();
        self.unload_place_cursor();
        d.preflight.open(&d.doc, &self.prefs.preflight);
        self.docs.push(d);
        self.active = Some(self.docs.len() - 1);
        self.sync_tool_doc();
        self.sync_color();
        self.sync_user_dictionaries();
        self.docs.len() - 1
    }
    /// Put the unfilled template back. Preview is session state and must not be saved.
    pub fn stop_data_preview(&mut self) {
        let Some(st) = self.active_mut() else { return };
        st.preview_record = None;
        let Some(stash) = st.preview_stash.take() else { return };
        st.doc.keep_ids_taken();
        st.doc = stash;
        st.bump_revision();
    }
    pub fn close_document(&mut self, i: usize) {
        if self.active == Some(i) {
            self.stop_data_preview();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let recovery_dir = self.recovery_dir.clone();
            recovery::discard_document(self, i, recovery_dir.as_deref());
        }
        if i < self.docs.len() {
            let prev_uid = self.active().map(|d| d.uid);
            // A background document's closing leaves the active document's place cursor alone.
            if self.active == Some(i) {
                self.unload_place_cursor();
            }
            self.reset_find_scope();
            let removed = self.docs.remove(i);
            let removed_uid = removed.uid;
            self.guard_save_removed_history(removed.uid, removed.history);
            self.active = if self.docs.is_empty() { None } else { Some(i.min(self.docs.len() - 1)) };
            self.view_shifts.retain(|(uid, _)| *uid != removed_uid);
            if let Some(a) = self.active
                && self.docs.get(a).is_some_and(|d| Some(d.uid) != prev_uid)
            {
                self.refresh_pasteboards_of(a);
            }
            self.sync_tool_doc();
            if self.docs.is_empty() {
                // Retire this document generation's cache. In-flight render jobs may still
                // own it, but must not repopulate the idle session's cache after closing.
                self.cache = Arc::new(Cache::new());
            }
            self.sync_color();
        }
    }

    /// Make the active colour context (`cms::active`, which the canvas draws with) that of the
    /// document shown: the working settings with its profiles and intents applied, or the working
    /// settings alone without a document. Profile bytes the document keeps are registered first.
    /// Leaves the context alone when it is already equal, so switching between documents with the
    /// same effective settings rebuilds no colour caches. Runs after every command, and when
    /// documents are added, switched or closed; the window calls it after changing the working
    /// settings itself.
    pub fn sync_color(&mut self) {
        let colour = designcraft_color::cms::generation();
        colormgmt::sync(self);
        // Detect Edges outlines traced under the context it replaced are out of date.
        if designcraft_color::cms::generation() != colour {
            self.refresh_outlines();
        }
    }

    /// The status lines not shown yet about document profiles that aren't available ("Profile
    /// <name> isn't available; using <working name>"), each once per document and session.
    pub fn take_profile_notices(&mut self) -> Vec<String> {
        colormgmt::take_notices(self)
    }

    /// Run a command by id. Edits push one undo step (unless inside an interaction).
    /// Run command `id`. A panic inside it becomes [`EngineError::Internal`] and leaves the
    /// document as it was (see [`guard`]).
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value> {
        let r = self.execute_command(id, params);
        // Undo, redo, Assign Profiles, opening and Color Settings all change the colour context.
        self.sync_color();
        // A document the command opened, built or brought back (Revert, Undo) uses the session's
        // user dictionaries too.
        self.sync_user_dictionaries();
        r
    }

    fn execute_command(&mut self, id: &str, params: &Value) -> Result<Value> {
        let spec = find_command(id);
        if let Some(spec) = spec
            && let cmd::SuccessPasses::IfDocumentChanged(unchanged) = spec.success_passes
        {
            let mut result = None;
            // Only this opt-in's pure probe runs before generic lifecycle work. Keep the
            // ordinary panic boundary. Failed admission/validation and false probes fall
            // through unchanged; they do not return an early error or retain a stale plan.
            self.guarded(id, |s| {
                #[cfg(test)]
                let valid_params = check_params(id, params).is_ok();
                #[cfg(not(test))]
                let valid_params = true;
                if valid_params && s.check_enabled(spec, id, params).is_ok() {
                    result = unchanged(s, params);
                    if result.is_some() {
                        if spec.journal {
                            s.journal.push((id.to_string(), params.clone()));
                        }
                        s.discard_stale_find_scope();
                    }
                }
                Ok(Value::Null)
            })?;
            if let Some(result) = result {
                return Ok(result);
            }
        }
        // A command from outside the IME ends its composition first, keeping the marked text as
        // typed: Undo then takes back that typing, and nothing runs on top of the preview the
        // composition would drop. Queries, recovery saves and the button preview, which changes
        // neither the document nor its selection, leave it alone.
        if self.tool.composing() && id != "file.recovery.save" && !runs_beside_document(id) && spec.is_some_and(|c| c.journal || c.undoable) {
            self.end_composition()?;
        }
        // A command that changes the document or selection settles an active selection-only tool
        // gesture first so its open interaction neither suppresses undo nor lets a later Drag or
        // Escape restore the press-time document over the edit.
        if id != "file.recovery.save"
            && !runs_beside_document(id)
            && let Some(c) = spec
            && (c.journal || c.undoable)
            && self.has_selection_interaction()
            && self.check_enabled(c, id, params).is_ok()
        {
            self.settle_selection_gesture();
        }
        // A command that changes the document while a tool's drag is open (its own arrow-key nudge,
        // a menu command) would run on the drag's preview with no undo step of its own, and
        // Escape would put the drag's snapshot back over it: the drag ends first, as it would on
        // release, and the command is a step of its own.
        if id != "file.recovery.save"
            && self.guard_history.is_empty()
            && let Some(c) = spec
            && c.undoable
            && self.has_tool_gesture()
            && self.check_enabled(c, id, params).is_ok()
        {
            self.settle_tool_gesture()?;
        }
        self.guarded(id, |s| s.execute_unguarded(id, params, spec))
    }

    fn execute_unguarded(&mut self, id: &str, params: &Value, spec: Option<&CommandSpec>) -> Result<Value> {
        let spec = spec.ok_or_else(|| EngineError::UnknownCommand(id.into()))?;
        // The crate's own tests are the audit of the params descriptions (#776): a key a test
        // passes that its command's description doesn't name fails the test.
        #[cfg(test)]
        check_params(id, params)?;
        self.check_enabled(spec, id, params)?;
        // A history state out of range is refused before the preview below ends, so the refusal leaves it showing.
        cmd::history::requested_state(self, id, params)?;
        // Preview is temporary. Save, merge, and every other edit restore the template first.
        // Queries stay read-only so the panel can poll fields during a preview. `data.preview`
        // itself is the one command that fills the live document. The button preview runs on
        // session state beside the document, so it leaves a record preview showing.
        if id != "data.preview" && !runs_beside_document(id) && (spec.undoable || spec.journal) {
            self.stop_data_preview();
        }
        // Preview restoration can replace the document before a Find handler resolves bounds.
        self.discard_stale_find_scope();
        let before = self.active().map(|d| (d.uid, d.doc.clone(), d.selection.clone()));
        let before_pb = self.active().map(|d| d.pasteboard_bounds.clone());
        let before_revision = self.active().map(|d| d.revision);
        let stabilized_toc = cmd::toc::stabilizes(self, id, params);
        let find_before = if matches!(id, "toc.generate" | "toc.update") { self.find_context.clone() } else { None };
        // What an undoable command runs is part of its undo step.
        let nested = self.in_undo_step;
        self.in_undo_step = nested || spec.undoable;
        let outer_label = self.step_label.take();
        let ran = (spec.run)(self, params);
        self.in_undo_step = nested;
        if nested {
            self.step_label = outer_label;
        }
        let r = match ran {
            Ok(r) => r,
            Err(e) => {
                // What it did before it failed can be undone too.
                self.finish_pasteboards(spec, before.as_ref(), nested);
                self.keep_guide_selection_valid(before.as_ref(), id);
                self.record_undo_step(spec, before, before_pb, nested);
                return Err(e);
            }
        };
        // Free Transform works on frames: a command that selected a placed graphic's content
        // (Select Content, selection.set) leaves its frame selected instead, whose handles the
        // tool can drag.
        if self.tool_id() == "freeTransform" && self.active().is_some_and(|st| st.selection.content) {
            self.free_transform_frame();
        }
        // Most commands retain all existing success passes. With the typed opt-in,
        // a genuine handler edit still runs EVERY pass in order,
        // while a true no-op cannot accidentally settle unrelated pending document work.
        let run_success_passes = match spec.success_passes {
            cmd::SuccessPasses::Always => true,
            cmd::SuccessPasses::IfDocumentChanged(_) => {
                !before.as_ref().is_some_and(|(uid, doc, _)| self.active().is_some_and(|st| st.uid == *uid && Arc::ptr_eq(doc, &st.doc)))
            }
        };
        if run_success_passes {
            // Undo, redo or deleting layers can take the active layer away: new objects would land on
            // a layer that isn't there (invisible, not exported). Fall back to the top layer.
            if let Some(st) = self.active_mut()
                && st.doc.layer(st.active_layer).is_none()
            {
                st.active_layer = st.doc.working_layer();
            }
            self.record_transform(id, params);
            // A stabilized Entire Book TOC ran these passes on each candidate already.
            if !stabilized_toc {
                self.layout_after_edit(spec, before.as_ref());
            }
            // Whether an open Book lists the document: without one, no update of every table reaches the Entire Book table.
            let listed = !stabilized_toc
                && matches!(id, "toc.generate" | "toc.update")
                && self.active().is_some_and(|st| cmd::toc::book_toc(&st.doc).is_some())
                && cmd::book::lists_active(self);
            if !stabilized_toc
                && matches!(id, "toc.generate" | "toc.update")
                && let (Some((_, old, selection)), Some(st)) = (before.as_ref(), self.active_mut())
                && let Err(e) = cmd::toc::validate_book_layout(id, old, &st.doc, listed)
            {
                st.doc.keep_ids_taken();
                st.doc = old.clone();
                st.selection = selection.clone();
                if let Some(revision) = before_revision {
                    st.revision = revision;
                }
                if let Some(pb) = before_pb
                    && st.pasteboard_bounds != pb
                {
                    st.pasteboard_bounds = pb;
                    st.pasteboard_revision = st.pasteboard_revision.wrapping_add(1);
                }
                // The rejected edit reset the Find/Change domain; the restored document still has it.
                self.find_context = find_before;
                self.cache.clear();
                return Err(e);
            }
            self.finish_pasteboards(spec, before.as_ref(), nested);
            self.keep_guide_selection_valid(before.as_ref(), id);
            self.record_undo_step(spec, before, before_pb, nested);
        }
        if spec.journal {
            self.journal.push((id.to_string(), params.clone()));
        }
        self.discard_stale_find_scope();
        // Colour settings and loaded profiles change outside any document edit (and an undo
        // brings back outlines traced under older ones): retrace what they changed.
        self.refresh_outlines();
        Ok(r)
    }

    /// Fails with `Disabled` unless the command is enabled or names objects or a table it can act on.
    fn check_enabled(&self, spec: &CommandSpec, id: &str, params: &Value) -> Result<()> {
        if let Err(e) = (spec.enabled)(self) {
            // Explicit story/frame targets do not need a selection. Keep menu enablement
            // selection-based; these handlers validate even malformed non-null targets.
            if matches!(id, "file.exportText" | "type.fillWithPlaceholder")
                && self.active().is_some()
                && ["story", "frame"].iter().any(|key| params.get(*key).is_some_and(|v| !v.is_null()))
            {
                return Ok(());
            }
            // Paste Into's `id` names the frame, so the selection doesn't matter; the handler checks the frame.
            if id == "edit.pasteInto" && self.active().is_some() && params.get("id").is_some_and(|v| !v.is_null()) {
                return Ok(());
            }
            // A table command that takes `story` and `table` acts on the table the call names, so
            // the selection doesn't matter: with nothing selected, the caret outside a table, or
            // selected rows the command can't act on, `{"table": 3}` still runs.
            if cmd::has_doc(self).is_ok()
                && let Some(table) = cmd::named_table(spec, params, id)?
            {
                let story = cmd::table_story(params, id)?;
                let st = self.doc()?;
                if !st.doc.stories.iter().any(|(sid, x)| story.is_none_or(|n| sid.0 == n) && x.find_table(table).is_some()) {
                    return Err(EngineError::Disabled(id.into(), format!("no table {table}")));
                }
                return Ok(());
            }
            // `story` alone names that story's first table.
            if cmd::has_doc(self).is_ok()
                && cmd::takes_table(spec)
                && params.get("table").is_none()
                && let Some(story) = cmd::table_story(params, id)?
            {
                let st = self.doc()?;
                if !st.doc.story(StoryId(story)).is_some_and(|x| x.paras.iter().any(|p| p.table.is_some())) {
                    return Err(EngineError::Disabled(id.into(), format!("no table in story {story}")));
                }
                return Ok(());
            }
            // A command that takes `ids` acts on the objects the call names, so the selection
            // doesn't matter: with a text caret, nothing selected, or a selection the command
            // can't act on, `{"ids": [5]}` still runs.
            let named = if cmd::selection_reason(&e) { cmd::named_targets(spec, params) } else { None };
            let Some(ids) = named else { return Err(EngineError::Disabled(id.into(), e)) };
            let st = self.doc()?;
            // Button commands also act on objects anchored in text; other handlers look up spreads only.
            let anchored = id.starts_with("button.");
            if let Some(gone) = ids.iter().find(|i| st.doc.item(**i).is_none() && !(anchored && st.doc.anchored_item(**i).is_some())) {
                return Err(EngineError::Disabled(id.into(), format!("no object with id {}", gone.0)));
            }
        }
        Ok(())
    }

    /// The same post-edit layout sequence for ordinary edits and isolated Book TOC candidates.
    fn layout_after_edit(&mut self, spec: &CommandSpec, before: Option<&(u64, Arc<Document>, Selection)>) {
        if self.prefs.smart_text_reflow && spec.undoable {
            let old = before.filter(|(uid, _, _)| self.active().is_some_and(|st| st.uid == *uid)).map(|(_, doc, _)| doc.as_ref());
            self.smart_reflow(old);
        }
        // Live captions follow their sources.
        if spec.undoable
            && let Some(st) = self.active_mut()
            && st.interaction.is_none()
            && cmd::captions::has_live(&st.doc)
        {
            let mut d = (*st.doc).clone();
            if cmd::captions::refresh_live(&mut d) {
                cmd::captions::clamp_text_selection(&d, &mut st.selection);
                st.doc = Arc::new(d);
                // A new document state: a recovery checkpoint of the old caption is out of date.
                st.bump_revision();
            }
        }
        self.autosize_changed(spec, before);
    }

    /// Auto-size frames fit the text the command changed, in the same undo step.
    fn autosize_changed(&mut self, spec: &CommandSpec, before: Option<&(u64, Arc<Document>, Selection)>) {
        if spec.undoable
            && let Some(st) = self.active_mut()
        {
            let prev = before.filter(|(uid, _, _)| *uid == st.uid).map(|(_, d, _)| d.as_ref());
            if prev.is_none_or(|p| !std::ptr::eq(p, st.doc.as_ref())) {
                let todo = autosize::candidates(&st.doc, prev);
                if !todo.is_empty() {
                    let mut d = (*st.doc).clone();
                    if autosize::fit(&mut d, todo) {
                        st.doc = Arc::new(d);
                        st.bump_revision();
                    }
                }
            }
        }
    }

    /// Shrink snapshotted pasteboards once an undoable command and its post-edit passes finish, so
    /// intermediate edits cannot discard expansions a later pass (such as auto-size) still needs.
    fn finish_pasteboards(&mut self, spec: &CommandSpec, before: Option<&(u64, Arc<Document>, Selection)>, nested: bool) {
        if spec.undoable
            && !nested
            && let Some((uid, old, _)) = before
            && let Some(st) = self.active_mut()
            && st.uid == *uid
            && st.interaction.is_none()
            && !Arc::ptr_eq(old, &st.doc)
        {
            st.shrink_pasteboards();
        }
    }

    /// Drops selected guides the command `id` made stale, against the document as it will be
    /// recorded: after the passes that run with the command (smart reflow, live captions, autosize).
    fn keep_guide_selection_valid(&mut self, before: Option<&(u64, Arc<Document>, Selection)>, id: &str) {
        if let Some(st) = self.active_mut() {
            let old = before.filter(|(uid, _, _)| *uid == st.uid).map(|(_, d, sel)| (d.as_ref(), sel));
            cmd::guides::keep_selection_valid(st, old, id);
        }
    }

    /// Record undo if the document changed (and we're not previewing an interaction), with the
    /// selection from before the command. A command run by an undoable one leaves the step to it:
    /// one command is one undo step.
    fn record_undo_step(
        &mut self,
        spec: &CommandSpec,
        before: Option<(u64, Arc<Document>, Selection)>,
        before_pb: Option<Arc<std::collections::HashMap<designcraft_doc::SpreadId, designcraft_geom::Rect>>>,
        nested: bool,
    ) {
        let label = if nested { None } else { self.step_label.take() };
        if let (Some((uid, old, selection)), Some(st)) = (before, self.active())
            && st.uid == uid
            && !Arc::ptr_eq(&old, &st.doc)
            && st.interaction.is_none()
            && spec.undoable
            && !nested
        {
            let pasteboard_bounds = before_pb.unwrap_or_else(|| st.pasteboard_bounds.clone());
            let entry = HistoryEntry { label: label.unwrap_or(spec.label).to_string(), doc: old, selection, pasteboard_bounds };
            self.record_undo_entry(entry);
        }
    }

    /// Push one undo entry on the active document and record an O(1) rollback delta if
    /// [`Self::guarded`] is active.
    pub(crate) fn record_undo_entry(&mut self, entry: HistoryEntry) {
        let guarded = !self.guard_history.is_empty();
        let Some(st) = self.active_mut() else { return };
        let uid = st.uid;
        st.acct_validate();
        let live_before = st.acct_live();
        let pushed = push_undo(st, entry);
        st.acct_after_push(!pushed.evicted.is_empty(), live_before);
        // Inside a guarded command the budget waits for the commit: a rollback can give back
        // the step the count limit evicted, but not steps the budget dropped.
        if guarded {
            st.history_pushed = true;
            self.guard_record_push(uid, pushed);
        } else {
            self.enforce_history_budget();
        }
    }

    /// Drop the oldest undo steps until the open documents' history fits [`Self::history_budget`]:
    /// from the document whose undo steps hold the most, and never its newest step. Runs when a
    /// command that recorded a step is committed (the outermost [`Session::guarded`] call
    /// returns, or a step is recorded outside any), so history may exceed the budget transiently
    /// inside one command. Costs O(open documents) while under the budget: the sizes are counted
    /// once, when a step is recorded ([`history_acct`]).
    fn enforce_history_budget(&mut self) {
        let mut total = 0;
        for d in &mut self.docs {
            d.history_pushed = false;
            d.acct_sync();
            total += d.acct_total();
        }
        while total > self.history_budget {
            let docs = &self.docs;
            let Some(i) = (0..docs.len()).filter(|&i| docs[i].history.undo.len() > 1).max_by_key(|&i| docs[i].acct_undo_bytes()) else { break };
            total -= self.docs[i].acct_evict_front();
            self.history_trimmed = true;
        }
    }

    /// Set the history budget, in bytes. For tests that need a budget they can reach.
    #[doc(hidden)]
    pub fn set_history_budget(&mut self, bytes: usize) {
        self.history_budget = bytes;
    }

    /// Whether the history budget dropped an undo step (of any open document, which may not be the
    /// one being edited) since this was last called; asking clears it. The step limit
    /// ([`History::limit`]) does not count: that one only ever drops the edited document's own oldest
    /// step.
    pub fn take_history_trimmed(&mut self) -> bool {
        std::mem::take(&mut self.history_trimmed)
    }

    /// Story bytes the undo and redo steps of all open documents keep alive beyond the documents
    /// themselves (an estimate: [`Story::owned_bytes`] of each story a step no longer shares with
    /// the state after it; documents that share stories are counted once each).
    pub fn history_bytes(&self) -> usize {
        self.docs.iter().map(|d| step_bytes(&d.history.undo, &d.doc).iter().chain(&step_bytes(&d.history.redo, &d.doc)).sum::<usize>()).sum()
    }

    /// Smart Text Reflow for the primary story: add threaded pages while it oversets; remove
    /// trailing pages whose only object is an empty frame of it. After a command removes a
    /// primary frame or a page, do neither until one of the story's layout inputs changes.
    fn smart_reflow(&mut self, before: Option<&Document>) {
        let Some(st) = self.active() else { return };
        if st.interaction.is_some() {
            return;
        }
        let Some(sid) = st.doc.settings.primary_story else { return };
        let Some(story) = st.doc.story(sid) else { return };
        // Removing a page or a primary frame is deliberate, even when the remaining text
        // becomes overset: remember this reduced document.
        let removed = before.filter(|doc| doc.settings.primary_story == Some(sid)).is_some_and(|old| {
            if old.page_count() > st.doc.page_count() {
                return true;
            }
            old.story(sid).filter(|previous| previous.frames != story.frames).is_some_and(|previous| {
                let remaining: std::collections::BTreeSet<_> = story.frames.iter().copied().collect();
                previous.frames.iter().any(|frame| !remaining.contains(frame))
            })
        });
        if removed {
            let held = st.doc.clone();
            // Drop the holds no state shows any more (the document before this command is not in
            // the history yet): a redo branch an edit threw away, steps that fell off the history.
            let reachable: Vec<_> = st
                .history
                .undo
                .iter()
                .chain(&st.history.redo)
                .map(|e| &*e.doc)
                .chain([&*st.doc])
                .chain(before)
                .filter_map(|d| Some((d.settings.primary_story?, Cache::inputs_of(d, d.settings.primary_story?)?)))
                .collect();
            let keep: Vec<bool> = st
                .reflow_holds
                .iter()
                .map(|h| h.settings.primary_story.and_then(|p| Some((p, Cache::inputs_of(h, p)?))).is_some_and(|inputs| reachable.contains(&inputs)))
                .collect();
            if let Some(st) = self.active_mut() {
                let mut keep = keep.into_iter();
                st.reflow_holds.retain(|_| keep.next().unwrap_or(true));
                st.reflow_holds.push(held);
                if st.reflow_holds.len() > st.history.limit.max(1) {
                    st.reflow_holds.remove(0);
                }
            }
            return;
        }
        // Use the renderer's existing dependency policy, including when its cache is cold.
        // No composition or independent document comparison is needed.
        if !st.reflow_holds.is_empty()
            && let Some(current) = Cache::inputs_of(&st.doc, sid)
            && st.reflow_holds.iter().any(|held| held.settings.primary_story == Some(sid) && Cache::inputs_of(held, sid).as_ref() == Some(&current))
        {
            return;
        }
        let cs = self.cache.get(&st.doc, sid, None);
        let overset = cs.overset_at.is_some();
        let empty_tail = story.frames.len() > 1 && story.frames.last().is_some_and(|f| cs.frame(*f).is_none_or(|ft| ft.range.is_empty()));
        if !overset && !empty_tail {
            return;
        }
        let mut d = (*st.doc).clone();
        if overset {
            let _ = cmd::place_text_autoflow(&mut d, sid, 500, "Smart Text Reflow", true);
            // The rest fits on no page: no new revision or undo step for it.
            if d.page_count() == st.doc.page_count() && d.story(sid).is_some_and(|s| s.frames == story.frames) {
                return;
            }
        } else {
            // Drop the last pages while all they hold is empty frames of the story.
            let owners = d.page_owners();
            while let Some(story) = d.story(sid) {
                let Some(&last) = story.frames.last() else { break };
                let Some(page) = owners.page_of_item(&d, last) else { break };
                let cs = designcraft_compose::compose_story(&d, sid, &Default::default());
                let on_page: Vec<_> = d
                    .page_loc(page)
                    .and_then(|(si, pi)| Some((d.spreads.get(si)?, pi)))
                    .map(|(sp, pi)| sp.items.iter().filter(|it| owners.page_on(sp, it) == Some(pi)).map(|it| it.id).collect())
                    .unwrap_or_default();
                let empty = |id: &designcraft_doc::ItemId| story.frames.contains(id) && cs.frame(*id).is_none_or(|ft| ft.range.is_empty());
                if page + 1 != d.page_count() || d.page_count() < 2 || !on_page.iter().all(empty) || on_page.len() >= story.frames.len() {
                    break;
                }
                // It takes the page's frames along, and leaves them when it refuses.
                if d.delete_pages_owned(&owners, &[page]).is_err() {
                    break;
                }
            }
            // No page could go: no new revision for it.
            if d.page_count() == st.doc.page_count() {
                return;
            }
        }
        if let Some(st) = self.active_mut() {
            let prev_doc = st.doc.clone();
            st.doc = Arc::new(d);
            st.remap_pasteboards(&prev_doc);
            st.bump_revision();
        }
    }

    /// Remember a move/rotate/scale/shear/flip for Transform Again.
    fn record_transform(&mut self, id: &str, params: &Value) {
        // A drag that began as a shear (Cmd held) and went on as a resize: the shear it previewed
        // is not what it commits.
        if id == "transform.resize" && self.active().is_some_and(|st| st.interaction.is_some()) {
            let (list, _, was_live) = &mut self.transforms;
            if *was_live && list.last().is_some_and(|l| l.0 == "transform.shear") {
                list.pop();
                *was_live = false;
            }
            return;
        }
        if !matches!(id, "transform.move" | "transform.rotate" | "transform.scale" | "transform.shear" | "transform.flip") {
            return;
        }
        let Some(st) = self.active() else { return };
        let sel = st.selection.items.clone();
        let live = st.interaction.is_some();
        let uid = st.uid;
        let mut p = params.clone();
        if let Some(o) = p.as_object_mut() {
            o.remove("ids");
            o.remove("id");
            // A shear's origin is a point on the spread: Transform Again repeats it about the
            // reference point (`ref`) of whatever it is applied to. `own` stays: a turned
            // frame's shear repeats along each target's own axes.
            if id == "transform.shear" {
                o.remove("origin");
            }
        }
        let (list, on, was_live) = &mut self.transforms;
        if *on != sel {
            list.clear();
            *on = sel;
        } else if *was_live && live && list.last().is_some_and(|l| l.0 == id) {
            list.pop();
        }
        list.push((id.to_string(), p));
        *was_live = live;
        self.transforms_doc = live.then_some(uid);
    }

    pub fn commands(&self) -> Vec<CommandInfo> {
        command_specs().iter().map(|c| c.info(self)).collect()
    }

    /// Bring the contour wrap outlines of every open document up to date where something other
    /// than a document edit changed them: Detect Edges outlines traced under other colour
    /// settings (Color Settings, a loaded profile), and outlines of linked images whose bytes
    /// were loaded after the document was read (for drawing them). Until this runs, text keeps
    /// wrapping around an outline the image no longer has, or around the frame. It changes no
    /// saved content, so a document that was unmodified stays so.
    pub fn refresh_outlines(&mut self) {
        self.outline_images = designcraft_render::images::generation();
        self.outlines_deferred = false;
        let colour = designcraft_color::cms::generation();
        for st in &mut self.docs {
            let stale = st.doc.alpha_outlines.iter().any(|o| o.kind == designcraft_doc::OutlineKind::Edges && o.colour != colour);
            if !stale && !crate::cmd::alpha_wrap::pending(&st.doc) {
                continue;
            }
            // A cancelled interaction restores its snapshot, which would drop the refreshed
            // outline and leave the unchanged document dirty: retry once it has ended.
            if st.interaction.is_some() {
                self.outlines_deferred = true;
                continue;
            }
            let clean = !st.is_dirty();
            let mut doc = (*st.doc).clone();
            crate::cmd::alpha_wrap::sync(&mut doc);
            st.doc = Arc::new(doc);
            if clean {
                st.saved_doc = st.doc.clone();
            }
            st.bump_revision();
        }
    }

    /// [`Session::refresh_outlines`] once a background image load has finished since it last
    /// ran: cheap to call on every frame.
    pub fn refresh_outlines_after_image_loads(&mut self) {
        if self.outlines_deferred || designcraft_render::images::generation() != self.outline_images {
            self.refresh_outlines();
        }
    }

    /// Mutate the active document (copy-on-write) and bump the revision.
    pub fn edit<T>(&mut self, f: impl FnOnce(&mut Document, &mut Selection) -> Result<T>) -> Result<T> {
        let defer_shrink = self.in_undo_step;
        let st = self.doc_mut()?;
        let mut doc = (*st.doc).clone();
        let mut sel = st.selection.clone();
        let anchored = sel.anchored;
        let anchored_id = anchored.and_then(|a| a.object(&doc)).map(|o| o.item.id);
        let r = f(&mut doc, &mut sel)?;
        // An anchored selection names its object by place in the story: an edit that inserts or
        // removes objects before it would leave it naming another. Follow the object instead (a
        // command that chose a new selection keeps its choice).
        if sel.anchored == anchored
            && let Some(a) = anchored
        {
            sel.anchored = anchored_id.and_then(|id| follow_anchored(&doc, a, id));
        }
        crate::cmd::sync_placeholders(&mut doc);
        crate::cmd::flex::sync(&mut doc);
        crate::cmd::alpha_wrap::sync(&mut doc);
        // The generated endnote story first: it replaces its text, anchored frames pasted into it
        // included. Formatting applied to endnote text in the frame goes into the endnotes first.
        doc.keep_endnote_frame_formatting(&st.doc);
        doc.sync_endnote_story();
        // Text and frames copied or deleted: anchored items keep ids and stories of their own. The
        // repair copies and removes stories with their endnotes, so the endnotes follow it.
        if doc.anchored_items_changed_since(&st.doc) && doc.fix_anchored_text_frames() > 0 {
            doc.sync_endnote_story();
        }
        let prev_doc = st.doc.clone();
        st.doc = Arc::new(doc);
        st.selection = sel;
        if st.interaction.is_none() {
            st.remap_pasteboards(&prev_doc);
            if !defer_shrink {
                st.shrink_pasteboards();
            }
        }
        st.bump_revision();
        self.reset_find_scope();
        Ok(r)
    }
}

/// Where the anchored object `a` named before an edit is now: the object of its story (or cell
/// story) with item `id`, the one nearest its old place when copies share the id (pasted text);
/// `None` when it is gone.
fn follow_anchored(doc: &Document, a: designcraft_doc::AnchoredSel, id: designcraft_doc::ItemId) -> Option<designcraft_doc::AnchoredSel> {
    let objects = &doc.text_story(a.story, a.cell)?.objects;
    if objects.get(a.index).is_some_and(|o| o.item.id == id) {
        return Some(a);
    }
    let index = objects.iter().enumerate().filter(|(_, o)| o.item.id == id).map(|(k, _)| k).min_by_key(|k| k.abs_diff(a.index))?;
    Some(designcraft_doc::AnchoredSel { index, ..a })
}

/// Push `e`, returning what a rollback puts back: the entries the limit dropped (oldest first),
/// the redo stack, and the history's origin from before.
fn push_undo(st: &mut DocState, e: HistoryEntry) -> PushedUndo {
    st.history.undo.push(e);
    let old_redo = std::mem::take(&mut st.history.redo);
    let origin = st.history.origin.clone();
    // A lowered limit can drop several entries at once.
    let drop_n = st.history.undo.len().saturating_sub(st.history.limit.max(1));
    let evicted: Vec<HistoryEntry> = st.history.undo.drain(..drop_n).collect();
    if let Some(last) = evicted.last() {
        st.history.origin = Some(last.label.clone());
    }
    PushedUndo { evicted, old_redo, origin }
}

pub(crate) struct PushedUndo {
    pub evicted: Vec<HistoryEntry>,
    pub old_redo: Vec<HistoryEntry>,
    pub origin: Option<String>,
}

#[cfg(test)]
mod tests;
