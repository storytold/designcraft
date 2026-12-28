//! Pages panel: parents at the top, document spreads with live thumbnails below.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use designcraft_color::cms::{self, ColorSettings, active_settings};
use designcraft_doc::{Document, PageId, PageSide, SpreadId, SpreadRef};
use designcraft_render::{RenderOptions, Rendered};
use egui::Color32;
use serde_json::json;

use crate::DesignApp;

/// What a thumbnail shows: a document page (by its stable id, so a move, insert or delete keeps
/// the picture with the page) or a whole parent spread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ThumbOf {
    Page(PageId),
    Parent(SpreadId),
}

/// (document uid, page or parent, thumbnail height).
type ThumbKey = (u64, ThumbOf, u32);

/// The newest thumbnail of each page and parent, with the document revision it shows.
static THUMBS: Mutex<Option<HashMap<ThumbKey, Thumb>>> = Mutex::new(None);

/// A rendered thumbnail: the document revision, when it drew images still decoding in the
/// background the image generation and time (s) it was rendered at, its texture, and what it was
/// drawn from. `None` records a spread that can't be drawn, so it isn't retried every frame.
type Thumb = (u64, Option<(u64, f64)>, Option<egui::TextureHandle>, Source);

/// Thumbnails the background worker is drawing ([`begin`] reserves a slot).
#[cfg(not(target_arch = "wasm32"))]
static PENDING: Mutex<Option<HashSet<ThumbKey>>> = Mutex::new(None);

/// Thumbnails drawn at once; the rest wait for later frames, so scrolling never queues a whole
/// document.
#[cfg(not(target_arch = "wasm32"))]
const MAX_IN_FLIGHT: usize = 4;

/// The document and compositions a thumbnail was drawn from. Moving the caret or selecting gives
/// the document a new revision without changing either, and an edit on one page leaves the
/// others as they were: those thumbnails are still current. They are not kept alive for this.
/// Last, the colour settings it was drawn in, `None` when they changed while it was drawn: they
/// follow the document shown, which may no longer be the thumbnail's.
type Source = (Weak<Document>, Weak<designcraft_compose::Cache>, Option<ColorSettings>);

/// Draw a thumbnail of `doc` composed in `cache` with `draw`, and record what it was drawn from.
fn sourced(doc: &Arc<Document>, cache: &Arc<designcraft_compose::Cache>, draw: impl FnOnce() -> Option<Drawn>) -> (Source, Option<Drawn>) {
    let (generation, colors) = (cms::generation(), active_settings());
    let drawn = draw();
    let colors = (generation == cms::generation() && colors == active_settings()).then_some(colors);
    ((Arc::downgrade(doc), Arc::downgrade(cache), colors), drawn)
}

/// Whether a thumbnail of `of` drawn from `drawn` still shows `doc` composed in `cache`, colour
/// settings aside.
///
/// It does when the document is the same `Arc` in the same cache (a caret move or selection), or
/// when the changes between the drawn document and `doc` are known (see [`changed_spreads`]) and:
/// for a page, none is on the page's spread and the page is still at the same place; for a parent,
/// nothing more is checked, as a change to a parent spread gives no known changes.
///
/// It does not when the document it was drawn from or its cache is gone, when the cache was
/// replaced (reloaded fonts), or when the changes are not known: conditions, stroke styles, inks,
/// document fonts, hyphenation exceptions, endnote options or alpha outlines differ, any story has
/// endnotes or a list continues across stories, or the damage is the whole document (a parent,
/// style, section or footnote change, or text shown from other stories).
fn still_current(drawn: &Source, doc: &Arc<Document>, cache: &Arc<designcraft_compose::Cache>, of: ThumbOf) -> bool {
    let (Some(old), Some(old_cache)) = (drawn.0.upgrade(), drawn.1.upgrade()) else { return false };
    // Reloaded fonts compose the same document in a new cache.
    if !Arc::ptr_eq(&old_cache, cache) {
        return false;
    }
    if Arc::ptr_eq(&old, doc) {
        return true;
    }
    let Some(spreads) = changed_spreads(&old, doc, cache) else { return false };
    match of {
        ThumbOf::Page(id) => {
            let at = |d: &Document| d.pages().find(|(_, _, page)| page.id == id).map(|(abs, si, _)| (abs, si));
            let (Some((abs, si)), Some(was)) = (at(doc), at(&old)) else { return false };
            (abs, si) == was && !spreads.contains(&SpreadRef::Doc(si))
        }
        ThumbOf::Parent(_) => true,
    }
}

/// The changes between two documents composed in a cache, shared by every thumbnail drawn from the
/// older one: (older, newer, cache, the spreads they changed).
type Changes = (Weak<designcraft_doc::Document>, Weak<designcraft_doc::Document>, Weak<designcraft_compose::Cache>, Option<Vec<SpreadRef>>);

thread_local! {
    /// The comparisons with the current document, so each older document is compared with it
    /// once. Thumbnails are compared on the interface thread only; per thread, tests running in
    /// parallel don't evict each other's comparisons.
    static CHANGES: std::cell::RefCell<Vec<Changes>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    /// Documents compared on this thread.
    static THUMB_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The spreads where `doc` differs from `old`, both composed in `cache`, or None when the change
/// can show anywhere: a parent spread changed, or a document-wide input.
fn changed_spreads(
    old: &Arc<designcraft_doc::Document>,
    doc: &Arc<designcraft_doc::Document>,
    cache: &Arc<designcraft_compose::Cache>,
) -> Option<Vec<SpreadRef>> {
    let (o, d, c) = (Arc::downgrade(old), Arc::downgrade(doc), Arc::downgrade(cache));
    let found = CHANGES.with_borrow_mut(|known| {
        let found = known.iter().find(|k| Weak::ptr_eq(&k.0, &o) && Weak::ptr_eq(&k.1, &d) && Weak::ptr_eq(&k.2, &c)).map(|k| k.3.clone());
        if found.is_none() {
            // Comparisons with an earlier current document are not asked for again.
            known.retain(|k| Weak::ptr_eq(&k.1, &d));
        }
        found
    });
    if let Some(spreads) = found {
        return spreads;
    }
    #[cfg(test)]
    THUMB_COMPARISONS.with(|n| n.set(n.get() + 1));
    let spreads = compare(old, doc, cache);
    CHANGES.with_borrow_mut(|known| known.push((o, d, c, spreads.clone())));
    spreads
}

/// [`changed_spreads`], computed.
fn compare(old: &designcraft_doc::Document, doc: &designcraft_doc::Document, cache: &designcraft_compose::Cache) -> Option<Vec<SpreadRef>> {
    // What composition and rendering read but damage doesn't compare: hidden conditions, named
    // stroke styles, inks, document fonts, alpha contours, hyphenation exceptions and endnote options.
    if old.conditions != doc.conditions
        || old.stroke_styles != doc.stroke_styles
        || old.inks != doc.inks
        || old.font_scope != doc.font_scope
        || old.hyphenation_exceptions != doc.hyphenation_exceptions
        || old.endnote_options != doc.endnote_options
        || old.alpha_outlines.len() != doc.alpha_outlines.len()
        || old.alpha_outlines.iter().zip(&doc.alpha_outlines).any(|(a, b)| !Arc::ptr_eq(a, b))
    {
        return None;
    }
    // Endnote numbers and lists that continue across stories follow text on other pages.
    if old.stories.values().chain(doc.stories.values()).any(|s| !s.endnotes.is_empty())
        || doc.settings.lists.iter().any(|l| l.continue_across_stories)
    {
        return None;
    }
    // Any change to a parent spread gives no regions.
    let mut spreads: Vec<SpreadRef> = designcraft_render::damage::damage_with(old, doc, Some(cache))?.into_iter().map(|(r, _)| r).collect();
    spreads.dedup();
    Some(spreads)
}

/// How soon (s) a thumbnail drawn with images still decoding is rendered again once more have
/// finished: a page of photos decoding one after another re-renders a few times, not once each.
const THUMB_IMAGES_SECS: f64 = 0.25;

/// Widest parent thumbnail, in pixels (a spread of many pages stays a small texture).
const MAX_THUMB_W: f64 = 1024.0;

/// Seconds the document stays unchanged before thumbnails of an older revision are drawn again.
const THUMB_QUIET_SECS: f64 = 0.4;

/// Thumbnails of an older revision drawn again in one frame.
const THUMB_REFRESHES_PER_FRAME: usize = 1;

/// When the active document's revision last changed, and how many thumbnails were drawn again in
/// the current frame.
#[derive(Clone, Copy, Debug, Default)]
struct ThumbClock {
    doc: (u64, u64),
    changed_at: f64,
    frame: u64,
    refreshed: usize,
}

#[cfg(test)]
thread_local! {
    /// Thumbnails rendered on this thread.
    static THUMB_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The thumbnail of `of`, `h` points high, or `None` until one is ready. A thumbnail of an older
/// revision stays on screen until the document has been unchanged for [`THUMB_QUIET_SECS`]; after
/// that, at most [`THUMB_REFRESHES_PER_FRAME`] of them are drawn again per frame, on a background
/// thread so the panel never waits for pixels.
fn thumb(app: &DesignApp, ctx: &egui::Context, of: ThumbOf, h: f32) -> Option<egui::TextureHandle> {
    let st = app.session.active()?;
    let key = (st.uid, of, h.round() as u32);
    let clock_id = egui::Id::unique("pages_thumb_clock");
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let mut clock = ctx.data(|d| d.get_temp::<ThumbClock>(clock_id)).unwrap_or_default();
    let changed = clock.doc != (st.uid, st.revision);
    if changed {
        clock = ThumbClock { doc: (st.uid, st.revision), changed_at: now, frame, refreshed: 0 };
    }
    if clock.frame != frame {
        clock.frame = frame;
        clock.refreshed = 0;
    }
    if now < clock.changed_at {
        clock.changed_at = now;
    }
    let mut older = None;
    let mut g = THUMBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let map = g.get_or_insert_with(HashMap::new);
    if changed {
        // Drop the thumbnails of pages and parents the document no longer has.
        let pages: HashSet<PageId> = st.doc.pages().map(|(_, _, page)| page.id).collect();
        map.retain(|k, _| {
            k.0 != st.uid
                || match k.1 {
                    ThumbOf::Page(id) => pages.contains(&id),
                    ThumbOf::Parent(id) => st.doc.parent_index(id).is_some(),
                }
        });
    }
    if let Some((rev, pending, tex, drawn)) = map.get_mut(&key) {
        // Drawn in other colour settings, it is drawn again whatever the document's revision.
        let in_colors = drawn.2.as_ref() == Some(&active_settings());
        if *rev == st.revision && in_colors {
            // Images it drew as decoding have finished since: draw it again, in batches.
            let stale = pending.and_then(|(images, at)| (images != designcraft_render::images::generation()).then_some(at + THUMB_IMAGES_SECS - now));
            match stale {
                Some(wait) if wait <= 0.0 && clock.refreshed < THUMB_REFRESHES_PER_FRAME => {}
                _ => {
                    if let Some(after) = stale.and_then(|w| std::time::Duration::try_from_secs_f64(w.max(0.0)).ok()) {
                        ctx.request_repaint_after(after);
                    }
                    ctx.data_mut(|d| d.insert_temp(clock_id, clock));
                    return tex.clone();
                }
            }
        }
        let wait = THUMB_QUIET_SECS - (now - clock.changed_at);
        // Asked only once it would be drawn again, so the frames of each keystroke compare nothing.
        if wait <= 0.0 && in_colors && *rev != st.revision && still_current(drawn, &st.doc, &app.session.cache, of) {
            // Nothing it shows changed: it is of this revision too, and costs no render.
            *rev = st.revision;
            drawn.0 = Arc::downgrade(&st.doc);
            ctx.data_mut(|d| d.insert_temp(clock_id, clock));
            return tex.clone();
        }
        if wait > 0.0 || clock.refreshed >= THUMB_REFRESHES_PER_FRAME {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.max(0.0)));
            ctx.data_mut(|d| d.insert_temp(clock_id, clock));
            return tex.clone();
        }
        clock.refreshed += 1;
        older = tex.clone();
    }
    drop(g);
    ctx.data_mut(|d| d.insert_temp(clock_id, clock));
    #[cfg(test)]
    THUMB_RENDERS.with(|n| n.set(n.get() + 1));
    let px = (h as f64 * ctx.pixels_per_point() as f64).max(1.0);
    let images = designcraft_render::images::generation();
    // Background: the panel keeps showing the previous revision instead of waiting for pixels.
    #[cfg(not(target_arch = "wasm32"))]
    if !inline() {
        if begin(key) {
            worker::submit(
                ctx,
                worker::Job {
                    key,
                    rev: st.revision,
                    images,
                    at: now,
                    doc: std::sync::Arc::clone(&st.doc),
                    cache: std::sync::Arc::clone(&app.session.cache),
                    px,
                },
            );
        }
        return older;
    }
    let (source, drawn) = sourced(&st.doc, &app.session.cache, || draw_inline(&st.doc, &app.session.cache, key.1, px));
    store(ctx, Finished { key, rev: st.revision, images, at: now, source, drawn });
    THUMBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().and_then(|m| m.get(&key)).and_then(|(_, _, tex, _)| tex.clone())
}

/// Thumbnails are drawn on a background thread. The tests and the web build draw them inline, so
/// a frame stays deterministic (and wasm has no threads); `DESIGNCRAFT_SYNC_RENDER` does the same
/// in a debugging session, like the canvas.
#[cfg(not(target_arch = "wasm32"))]
fn inline() -> bool {
    cfg!(any(test, target_arch = "wasm32")) || std::env::var_os("DESIGNCRAFT_SYNC_RENDER").is_some()
}

/// A drawn thumbnail: its pixels, its texture name, and whether it drew images still decoding.
struct Drawn {
    img: Rendered,
    name: String,
    images_pending: bool,
}

/// Draw thumbnail `of` at `px` device pixels high.
fn draw(r: &mut designcraft_render::Renderer, doc: &Document, cache: &designcraft_compose::Cache, of: ThumbOf, px: f64) -> Option<Drawn> {
    // Thumbnails don't wait for decodes: images still decoding are drawn when they finish. A
    // linked image is drawn from its proxy, so a page of photos isn't decoded at full size.
    let opts = RenderOptions { printing_only: true, defer_images: true, proxies: true, ..Default::default() };
    let (img, name) = match of {
        ThumbOf::Page(id) => {
            // The cache follows the page's id; rendering still needs where it is now.
            let abs = doc.pages().find(|(_, _, page)| page.id == id).map(|(abs, _, _)| abs)?;
            let page = doc.page(abs)?;
            let img = r.render_page(doc, cache, abs, px / page.height.max(1e-6), false, &opts)?;
            (img, format!("thumb{}", id.0))
        }
        ThumbOf::Parent(id) => {
            let i = doc.parent_index(id)?;
            let b = doc.parents.get(i)?.bounds();
            if !(b.width() > 0.0 && b.height() > 0.0) {
                return None;
            }
            let scale = (px / b.height()).min(MAX_THUMB_W / b.width());
            let (w, h) = ((b.width() * scale).round().max(1.0) as u32, (b.height() * scale).round().max(1.0) as u32);
            let view = designcraft_geom::Affine::scale(scale) * designcraft_geom::Affine::translate(-b.origin().to_vec2());
            let o = RenderOptions { background: Some([255, 255, 255, 255]), ..opts };
            let placed = [designcraft_render::Placed { spread: SpreadRef::Parent(i), xf: designcraft_geom::Affine::IDENTITY }];
            (r.render(doc, cache, &placed, (w, h), view, &o), format!("thumbp{}", id.0))
        }
    };
    Some(Drawn { img, name, images_pending: r.images_pending() })
}

thread_local! {
    /// Drawing inline reuses one renderer (its glyph and image caches make the next thumbnail
    /// cheap) rather than building one per thumbnail.
    static INLINE_RENDERER: std::cell::RefCell<Option<designcraft_render::Renderer>> = const { std::cell::RefCell::new(None) };
}

fn draw_inline(doc: &Document, cache: &designcraft_compose::Cache, of: ThumbOf, px: f64) -> Option<Drawn> {
    INLINE_RENDERER.with(|cell| {
        let mut g = cell.borrow_mut();
        let r = g.get_or_insert_with(|| {
            let mut r = designcraft_render::Renderer::new();
            r.threads = 0;
            r
        });
        draw(r, doc, cache, of, px)
    })
}

/// A thumbnail drawn for `key` at document revision `rev` from `source`, with the image generation
/// and time it started from.
struct Finished {
    key: ThumbKey,
    rev: u64,
    images: u64,
    at: f64,
    source: Source,
    drawn: Option<Drawn>,
}

/// Upload a finished thumbnail under its key (or remember that it can't be drawn).
fn store(ctx: &egui::Context, done: Finished) {
    let Finished { key, rev, images, at, source, drawn } = done;
    let (tex, pending) = match drawn {
        Some(Drawn { img, name, images_pending }) => {
            let ci = egui::ColorImage::from_rgba_premultiplied([img.width as usize, img.height as usize], &img.pixels);
            let tex = crate::widgets::load_texture(ctx, format!("{name}_{}", key.2), ci, egui::TextureOptions::LINEAR);
            (Some(tex), images_pending.then_some((images, at)))
        }
        None => (None, None),
    };
    let mut g = THUMBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    g.get_or_insert_with(HashMap::new).insert(key, (rev, pending, tex, source));
}

/// Reserve a background slot for `key`: false when it is already being drawn or the slots are
/// full (a later frame tries again).
#[cfg(not(target_arch = "wasm32"))]
fn begin(key: ThumbKey) -> bool {
    let mut g = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let set = g.get_or_insert_with(HashSet::new);
    set.len() < MAX_IN_FLIGHT && set.insert(key)
}

#[cfg(not(target_arch = "wasm32"))]
fn ended(key: ThumbKey) {
    let mut g = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(set) = g.as_mut() {
        set.remove(&key);
    }
}

/// Background thumbnail rendering: one thread with its own renderer, so the Pages panel never
/// blocks the interface.
#[cfg(not(target_arch = "wasm32"))]
mod worker {
    use std::sync::mpsc::{Receiver, Sender};
    use std::sync::{Arc, Mutex, OnceLock};

    use super::{Document, Drawn, Finished, ThumbKey, draw, ended, sourced, store};

    pub(super) struct Job {
        pub key: ThumbKey,
        pub rev: u64,
        pub images: u64,
        pub at: f64,
        pub doc: Arc<Document>,
        pub cache: Arc<designcraft_compose::Cache>,
        pub px: f64,
    }

    struct Worker {
        jobs: Sender<Job>,
        done: Mutex<Receiver<Finished>>,
    }

    static WORKER: OnceLock<Option<Worker>> = OnceLock::new();

    fn worker(ctx: &egui::Context) -> Option<&'static Worker> {
        WORKER
            .get_or_init(|| {
                let (jobs, job_rx) = std::sync::mpsc::channel::<Job>();
                let (result_tx, result_rx) = std::sync::mpsc::channel::<Finished>();
                let ctx = ctx.clone();
                let spawned = std::thread::Builder::new()
                    .name("designcraft-thumbs".into())
                    .spawn(move || serve(job_rx, result_tx, |r, job| draw(r, &job.doc, &job.cache, job.key.1, job.px), || ctx.request_repaint()));
                if spawned.is_err() {
                    return None;
                }
                Some(Worker { jobs, done: Mutex::new(result_rx) })
            })
            .as_ref()
    }

    /// Draw every queued job and send each result. A panic on one row must not end this loop: its
    /// slot would never be freed, and after four the panel would draw no thumbnail at all again.
    /// The drawing and the wake-up are parameters so a test can drive the real loop.
    pub(super) fn serve(
        job_rx: Receiver<Job>,
        result_tx: Sender<Finished>,
        mut draw: impl FnMut(&mut designcraft_render::Renderer, &Job) -> Option<Drawn>,
        repaint: impl Fn(),
    ) {
        let mut r = designcraft_render::Renderer::new();
        r.threads = 0;
        while let Ok(job) = job_rx.recv() {
            let mut panicked = false;
            let (source, drawn) = sourced(&job.doc, &job.cache, || {
                let (drawn, failed) = contained(|| draw(&mut r, &job));
                panicked = failed;
                drawn
            });
            if panicked {
                // Its caches may be inconsistent after a panic: start clean.
                r = designcraft_render::Renderer::new();
                r.threads = 0;
            }
            if result_tx.send(Finished { key: job.key, rev: job.rev, images: job.images, at: job.at, source, drawn }).is_err() {
                break;
            }
            repaint();
        }
    }

    /// Queue a thumbnail (the caller reserved its slot with [`begin`](super::begin)).
    pub(super) fn submit(ctx: &egui::Context, job: Job) {
        let Some(w) = worker(ctx) else {
            ended(job.key);
            return;
        };
        if let Err(e) = w.jobs.send(job) {
            ended(e.0.key);
        }
    }

    /// A draw that panics (a renderer bug on one document) is contained: the row is left undrawn
    /// with `None`, which frees its slot, and the worker draws the next one.
    pub(super) fn contained<T>(draw: impl FnOnce() -> Option<T>) -> (Option<T>, bool) {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw)) {
            Ok(drawn) => (drawn, false),
            Err(_) => (None, true),
        }
    }

    /// Upload finished thumbnails, on the interface thread.
    pub(super) fn poll(ctx: &egui::Context) {
        if WORKER.get().is_none() {
            return;
        }
        let Some(w) = worker(ctx) else { return };
        let done = w.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while let Ok(finished) = done.try_recv() {
            ended(finished.key);
            store(ctx, finished);
        }
    }
}

/// Thumbnail sizes of the Pages panel (Panel Options › Size), InDesign's six.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IconSize {
    ExtraSmall,
    #[default]
    Small,
    Medium,
    Large,
    ExtraLarge,
    Jumbo,
}

impl IconSize {
    pub const ALL: [IconSize; 6] = [IconSize::ExtraSmall, IconSize::Small, IconSize::Medium, IconSize::Large, IconSize::ExtraLarge, IconSize::Jumbo];

    pub fn label(self) -> &'static str {
        match self {
            IconSize::ExtraSmall => "Extra Small",
            IconSize::Small => "Small",
            IconSize::Medium => "Medium",
            IconSize::Large => "Large",
            IconSize::ExtraLarge => "Extra Large",
            IconSize::Jumbo => "Jumbo",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            IconSize::ExtraSmall => "extraSmall",
            IconSize::Small => "small",
            IconSize::Medium => "medium",
            IconSize::Large => "large",
            IconSize::ExtraLarge => "extraLarge",
            IconSize::Jumbo => "jumbo",
        }
    }

    pub fn from_key(k: &str) -> Option<IconSize> {
        IconSize::ALL.into_iter().find(|s| s.key() == k)
    }

    /// Height of a page thumbnail.
    fn page_h(self) -> f32 {
        [14.0, 24.0, THUMB_H, 55.0, 80.0, 120.0][self as usize]
    }

    /// Height of a parent row.
    fn row_h(self) -> f32 {
        [18.0, ROW_H, 40.0, 56.0, 76.0, 110.0][self as usize]
    }
}

/// How the Pages panel's parts share a change of the panel's height (Panel Options › Resize).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PanelResize {
    Proportional,
    PagesFixed,
    #[default]
    ParentsFixed,
}

impl PanelResize {
    pub const ALL: [PanelResize; 3] = [PanelResize::Proportional, PanelResize::PagesFixed, PanelResize::ParentsFixed];

    pub fn label(self) -> &'static str {
        match self {
            PanelResize::Proportional => "Proportional",
            PanelResize::PagesFixed => "Pages Fixed",
            PanelResize::ParentsFixed => "Parents Fixed",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            PanelResize::Proportional => "proportional",
            PanelResize::PagesFixed => "pagesFixed",
            PanelResize::ParentsFixed => "parentsFixed",
        }
    }

    pub fn from_key(k: &str) -> Option<PanelResize> {
        PanelResize::ALL.into_iter().find(|s| s.key() == k)
    }
}

/// The Pages panel's Panel Options, as InDesign's (kept with the UI settings).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PanelOptions {
    pub page_size: IconSize,
    pub page_thumbnails: bool,
    pub parent_size: IconSize,
    pub parent_thumbnails: bool,
    pub parents_vertical: bool,
    pub pages_on_top: bool,
    pub resize: PanelResize,
}

impl Default for PanelOptions {
    fn default() -> Self {
        PanelOptions {
            page_size: IconSize::Medium,
            page_thumbnails: true,
            parent_size: IconSize::Small,
            parent_thumbnails: true,
            parents_vertical: true,
            pages_on_top: false,
            resize: PanelResize::ParentsFixed,
        }
    }
}

/// What is being dragged in the Pages panel.
#[derive(Clone, Debug, PartialEq)]
enum PageDrag {
    /// Document pages (sorted, deduplicated 0-based absolute indices).
    Pages(Vec<usize>),
    /// A parent (`None` = [None]) and the page indices that were selected when the drag started.
    Parent { parent: Option<SpreadId>, pages: Vec<usize> },
}

/// The footer: page count and buttons, always at the panel's bottom.
const FOOTER_H: f32 = 28.0;
/// The draggable rule between the parents and the pages.
const DIVIDER_H: f32 = 9.0;
/// Parent rows shown at first; the divider shows more.
const PARENTS_DEFAULT_ROWS: f32 = 4.5;
/// Selected-page tint (multiplied over the thumbnail).
const SELECTED_TINT: Color32 = Color32::from_rgb(0x88, 0xc7, 0xfb);
/// Page-number badge of the selected page.
const BADGE: Color32 = Color32::from_rgb(0x2f, 0x73, 0xe0);
/// Thumbnail height (InDesign: about 28×37 pt for Letter).
const THUMB_H: f32 = 37.0;
/// Parent rows.
const ROW_H: f32 = 29.0;
/// The New Parent row under the parents.
const NEW_PARENT_H: f32 = 20.0;
/// An alternate layout's column: its header's height and the narrowest column.
const LAYOUT_HEADER_H: f32 = 34.0;
const LAYOUT_COL_MIN: f32 = 96.0;

/// A spread's label under its thumbnails, as InDesign's: one name for a single page, "2–3" for
/// pages numbered on in one section (an en dash), and the names apart ("2, 1", "8, A") when a section starts
/// inside the spread.
/// The names read left to right as the thumbnails are drawn, so a spread bound right to left
/// lists its second page first.
pub(crate) fn spread_label(app: &DesignApp, doc: &designcraft_doc::Document, first: usize, n: usize) -> String {
    let mut order: Vec<usize> = (first..first + n).collect();
    // In the order the thumbnails are drawn: by each page's x (a right-to-left pair shows its second page on the left).
    if let Some(sp) = doc.page_loc(first).and_then(|(si, _)| doc.spreads.get(si)) {
        let x = |abs: usize| sp.pages.get(abs.saturating_sub(first)).map_or(0.0, |p| p.x);
        order.sort_by(|&a, &b| x(a).total_cmp(&x(b)));
    }
    let names: Vec<String> = order.into_iter().map(|abs| app.session.page_label(abs)).collect();
    let starts = |abs: usize| abs == 0 || doc.sections.iter().any(|s| s.start == abs);
    match (names.first(), names.last()) {
        (Some(a), Some(b)) if names.len() > 1 => {
            if !app.session.prefs.absolute_page_numbers && (first + 1..first + n).any(starts) {
                names.join(", ")
            } else {
                format!("{a}\u{2013}{b}")
            }
        }
        (Some(a), _) => a.clone(),
        _ => String::new(),
    }
}

/// A row of the Pages panel's parents list: [None] (`parent` = `None`) or a parent.
struct ParentRow {
    label: String,
    prefix: Option<String>,
    /// Index in `doc.parents` and id.
    parent: Option<(usize, SpreadId)>,
    /// Page outlines (left, width) and the icon's width, for an icon 1 high.
    pages: Vec<(f32, f32)>,
    unit_w: f32,
}

impl ParentRow {
    /// A parent's row, from the spread's own pages; blank pages of `aspect` when it has no size.
    fn new(i: usize, sp: &designcraft_doc::Spread, aspect: f32) -> ParentRow {
        let b = sp.bounds();
        let (pages, unit_w) = if b.width() > 0.0 && b.height() > 0.0 && b.width().is_finite() && b.height().is_finite() {
            let k = 1.0 / b.height();
            (sp.pages.iter().map(|p| (((p.x - b.x0) * k) as f32, (p.width * k) as f32)).collect(), (b.width() * k) as f32)
        } else {
            let n = sp.pages.len().max(1);
            ((0..n).map(|k| (aspect * k as f32, aspect)).collect(), aspect * n as f32)
        };
        ParentRow {
            label: sp.parent.as_ref().map(|i| i.label()).unwrap_or_default(),
            prefix: sp.parent.as_ref().map(|i| i.prefix.clone()),
            parent: Some((i, sp.id)),
            pages,
            unit_w,
        }
    }

    fn none(aspect: f32) -> ParentRow {
        ParentRow { label: "[None]".into(), prefix: None, parent: None, pages: vec![(0.0, aspect)], unit_w: aspect }
    }
}

/// What the Pages panel shows this frame and how its parts share the room.
struct Plan {
    uid: u64,
    editing_parents: bool,
    /// The [None] row, then each parent.
    rows: Vec<ParentRow>,
    opts: PanelOptions,
    /// A parent's row and the height of its icon.
    row_h: f32,
    icon_h: f32,
    parent_thumbnails: bool,
    /// How far the divider can move, and the heights the parents and the pages get.
    parents_min: f32,
    parents_max: f32,
    parents_h: f32,
    space: f32,
    pages_h: f32,
    /// The current page and its spread.
    cur: usize,
    cur_spread: Option<usize>,
    /// Document pages currently selected in the Pages panel (0-based absolute indices).
    selected_pages: Vec<usize>,
    /// The parent (index in `doc.parents`) the canvas shows while parents are edited.
    cur_parent: Option<usize>,
    /// Outside Edit Parents, the parent clicked in the list (the panel menu acts on it).
    selected_parent: Option<SpreadId>,
    tallest: f64,
    /// A page thumbnail's height.
    th: f32,
    thumbnails: bool,
    layouts: Vec<designcraft_doc::LayoutRange>,
    columns: bool,
}

/// The width of a parent's tile when the parents lie side by side (Show Vertically off): its icon and the prefix.
fn tile_width(icon_h: f32, unit_w: f32) -> f32 {
    (icon_h * unit_w + 16.0).max(44.0)
}

impl Plan {
    fn new(app: &DesignApp, ui: &egui::Ui, doc: &designcraft_doc::Document, uid: u64, editing_parents: bool) -> Plan {
        let aspect = (doc.settings.page_width / doc.settings.page_height.max(1.0)) as f32;
        // While parents are edited, the row of the parent the canvas shows is selected.
        let cur_parent = if editing_parents {
            let layout = app
                .session
                .active()
                .map_or_else(|| std::sync::Arc::new(designcraft_tools::CanvasLayout::new(doc, true)), |st| st.canvas_layout_for(true));
            crate::canvas::current_slot(app, &layout).and_then(|i| layout.slots.get(i)).and_then(|s| match s.spread {
                SpreadRef::Parent(i) => Some(i),
                SpreadRef::Doc(_) => None,
            })
        } else {
            None
        };
        let selected_parent = selected_parent(app).filter(|id| !editing_parents && doc.parent_index(*id).is_some());
        let mut rows = vec![ParentRow::none(aspect)];
        rows.extend(doc.parents.iter().enumerate().map(|(i, p)| ParentRow::new(i, p, aspect)));
        // As in InDesign: parents and pages each scroll on their own (parents on top unless Panel
        // Options says pages), a divider between them resizes them, the footer stays at the bottom.
        let opts = app.ui.pages_panel.clone();
        let total = {
            let h = ui.available_height();
            if h.is_finite() && h < 4000.0 { h } else { 480.0 }
        }
        .max(160.0);
        let row_h = opts.parent_size.row_h();
        let icon_h = row_h - 5.0;
        // Extra Small has no room for a thumbnail; Show Thumbnails off draws blank pages.
        let parent_thumbnails = opts.parent_thumbnails && opts.parent_size != IconSize::ExtraSmall;
        let natural = if opts.parents_vertical {
            rows.len() as f32 * row_h
        } else {
            let width = (ui.available_width() - 4.0).max(1.0);
            let (mut lines, mut x) = (1.0_f32, 0.0_f32);
            for row in &rows {
                let w = tile_width(icon_h, row.unit_w) + 6.0;
                if x > 0.0 && x + w > width {
                    lines += 1.0;
                    x = 0.0;
                }
                x += w;
            }
            lines * (icon_h + 22.0)
        } + NEW_PARENT_H;
        let space = (total - FOOTER_H - DIVIDER_H).max(2.0 * ROW_H);
        let parents_max = (space - 2.0 * ROW_H).max(ROW_H);
        // A row taller than the room left (large icons in a short panel) gets that room.
        let parents_min = row_h.min(natural).min(parents_max);
        // The divider's place as last dragged, and how a change of the panel's height is shared.
        let parents_h = match app.ui.pages_parents_height {
            None => natural.min(PARENTS_DEFAULT_ROWS * ROW_H),
            Some([h, at]) => match opts.resize {
                PanelResize::ParentsFixed => h,
                PanelResize::PagesFixed => h + (space - at),
                PanelResize::Proportional => h * space / at.max(1.0),
            },
        }
        .clamp(parents_min, parents_max)
        .min(natural);
        let pages_h = (space - parents_h).max(ROW_H);
        let cur = crate::canvas::current_page(app).unwrap_or(0);
        let cur_spread = doc.page_loc(cur).map(|l| l.0);
        let selected_pages = selected_pages(app, doc, cur, editing_parents);
        let tallest = doc.spreads.iter().flat_map(|sp| sp.pages.iter().map(|p| p.height)).fold(doc.settings.page_height, f64::max).max(1.0);
        let th = opts.page_size.page_h();
        // Extra Small has no room for a thumbnail; Show Thumbnails off draws blank pages.
        let thumbnails = opts.page_thumbnails && opts.page_size != IconSize::ExtraSmall;
        let layouts = doc.layouts();
        let columns = layouts.len() > 1;
        Plan {
            uid,
            editing_parents,
            rows,
            opts,
            row_h,
            icon_h,
            parent_thumbnails,
            parents_min,
            parents_max,
            parents_h,
            space,
            pages_h,
            cur,
            cur_spread,
            selected_pages,
            cur_parent,
            selected_parent,
            tallest,
            th,
            thumbnails,
            layouts,
            columns,
        }
    }

    /// One scale for the whole document (pages of their own size show in proportion): the document's page size at the
    /// panel's size, unless a taller page would pass 1.8 times it.
    fn scale(&self, doc: &designcraft_doc::Document) -> f32 {
        (self.th / doc.settings.page_height.max(1.0) as f32).min(1.8 * self.th / self.tallest as f32)
    }
}

fn page_id_at(doc: &designcraft_doc::Document, abs: usize) -> Option<designcraft_doc::PageId> {
    doc.page(abs).map(|p| p.id)
}

fn page_index_of(doc: &designcraft_doc::Document, id: designcraft_doc::PageId) -> Option<usize> {
    doc.pages().find(|(_, _, p)| p.id == id).map(|(abs, _, _)| abs)
}

fn page_survives(st: &designcraft_engine::DocState, removal_seq: u64, id: designcraft_doc::PageId) -> bool {
    removal_seq >= st.page_removed_floor && st.page_removed_at.get(&id).is_none_or(|&seq| seq <= removal_seq)
}

/// Drops stale selection entries once the active document, identity epoch, or selected page IDs leave the live document.
pub(crate) fn reconcile_selection(app: &mut DesignApp) {
    let Some(st) = app.session.active() else {
        app.ui.pages_selection = None;
        return;
    };
    let Some(sel) = app.ui.pages_selection.as_mut() else {
        return;
    };
    if sel.uid != st.uid || sel.identity_epoch != st.identity_epoch {
        app.ui.pages_selection = None;
        return;
    }
    if sel.pages.is_empty() {
        sel.anchor = None;
        sel.removal_seq = st.page_removal_seq;
        sel.checked_revision = st.revision;
        return;
    }
    if sel.checked_revision == st.revision && sel.removal_seq == st.page_removal_seq {
        return;
    }
    let live: std::collections::HashSet<designcraft_doc::PageId> = st.doc.pages().map(|(_, _, p)| p.id).collect();
    let seq = sel.removal_seq;
    sel.pages.retain(|id| live.contains(id) && page_survives(st, seq, *id));
    if sel.anchor.is_some_and(|id| !live.contains(&id) || !page_survives(st, seq, id)) {
        sel.anchor = None;
    }
    if sel.pages.is_empty() {
        app.ui.pages_selection = None;
    } else {
        sel.removal_seq = st.page_removal_seq;
        sel.checked_revision = st.revision;
    }
}

/// Explicit document-page selection for the active document:
/// - `Some(vec![])` when explicitly cleared (toggling off the last selected page or picking a parent),
/// - `Some(indices)` (sorted, deduplicated) when at least one selected page still exists,
/// - `None` when there is no selection for this document or every selected page was deleted.
pub(crate) fn explicit_selection(app: &DesignApp, doc: &designcraft_doc::Document) -> Option<Vec<usize>> {
    let st = app.session.active()?;
    let sel = app.ui.pages_selection.as_ref().filter(|s| s.uid == st.uid && s.identity_epoch == st.identity_epoch)?;
    if sel.pages.is_empty() {
        return Some(Vec::new());
    }
    let wanted: std::collections::HashSet<designcraft_doc::PageId> =
        sel.pages.iter().copied().filter(|&id| page_survives(st, sel.removal_seq, id)).collect();
    if wanted.is_empty() {
        return None;
    }
    let indices: Vec<usize> = doc.pages().filter_map(|(abs, _, p)| wanted.contains(&p.id).then_some(abs)).collect();
    if indices.is_empty() { None } else { Some(indices) }
}

/// Selected 0-based page indices in the Pages panel; falls back to `[cur]` when no explicit
/// selection is active (unless editing parents).
pub(super) fn selected_pages(app: &DesignApp, doc: &designcraft_doc::Document, cur: usize, editing_parents: bool) -> Vec<usize> {
    if let Some(indices) = explicit_selection(app, doc) {
        return indices;
    }
    if !editing_parents && cur < doc.page_count() { vec![cur] } else { Vec::new() }
}

fn live_selection_ids(
    app: &DesignApp,
    doc: &designcraft_doc::Document,
    st: &designcraft_engine::DocState,
    cur: usize,
    editing_parents: bool,
) -> Vec<designcraft_doc::PageId> {
    if let Some(sel) = app.ui.pages_selection.as_ref().filter(|s| s.uid == st.uid && s.identity_epoch == st.identity_epoch) {
        if sel.pages.is_empty() {
            return Vec::new();
        }
        let wanted: std::collections::HashSet<designcraft_doc::PageId> =
            sel.pages.iter().copied().filter(|&id| page_survives(st, sel.removal_seq, id)).collect();
        if !wanted.is_empty() {
            let live: Vec<_> = doc.pages().filter_map(|(_, _, p)| wanted.contains(&p.id).then_some(p.id)).collect();
            if !live.is_empty() {
                return live;
            }
        }
    }
    if !editing_parents { page_id_at(doc, cur).into_iter().collect() } else { Vec::new() }
}

fn resolve_anchor(
    app: &DesignApp,
    doc: &designcraft_doc::Document,
    st: &designcraft_engine::DocState,
    cur: usize,
    editing_parents: bool,
) -> Option<usize> {
    if let Some(sel) = app.ui.pages_selection.as_ref().filter(|s| s.uid == st.uid && s.identity_epoch == st.identity_epoch) {
        if sel.pages.is_empty() {
            return None;
        }
        if let Some(idx) = sel.anchor.filter(|&id| page_survives(st, sel.removal_seq, id)).and_then(|id| page_index_of(doc, id)) {
            return Some(idx);
        }
        let wanted: std::collections::HashSet<designcraft_doc::PageId> =
            sel.pages.iter().copied().filter(|&id| page_survives(st, sel.removal_seq, id)).collect();
        if !wanted.is_empty() && doc.pages().any(|(_, _, p)| wanted.contains(&p.id)) {
            return None;
        }
    }
    (!editing_parents && cur < doc.page_count()).then_some(cur)
}

pub(super) fn select_single_page(app: &mut DesignApp, doc: &designcraft_doc::Document, abs: usize) {
    let Some((uid, identity_epoch, removal_seq, checked_revision)) =
        app.session.active().map(|st| (st.uid, st.identity_epoch, st.page_removal_seq, st.revision))
    else {
        return;
    };
    let Some(id) = page_id_at(doc, abs) else { return };
    app.ui.pages_selection =
        Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages: vec![id], anchor: Some(id) });
}

pub(super) fn select_page_range(app: &mut DesignApp, doc: &designcraft_doc::Document, cur: usize, abs: usize, additive: bool, editing_parents: bool) {
    let Some(clicked_id) = page_id_at(doc, abs) else { return };
    let (uid, identity_epoch, removal_seq, checked_revision, pages, anchor) = {
        let Some(st) = app.session.active() else { return };
        let anchor_abs = resolve_anchor(app, doc, st, cur, editing_parents).unwrap_or(abs);
        let (lo, hi) = (anchor_abs.min(abs), anchor_abs.max(abs));
        let range_ids: Vec<_> = (lo..=hi).filter_map(|i| page_id_at(doc, i)).collect();
        let pages = if additive {
            let mut out = live_selection_ids(app, doc, st, cur, editing_parents);
            let mut seen: std::collections::HashSet<designcraft_doc::PageId> = out.iter().copied().collect();
            for id in range_ids {
                if seen.insert(id) {
                    out.push(id);
                }
            }
            out
        } else {
            range_ids
        };
        let anchor = page_id_at(doc, anchor_abs).or(Some(clicked_id));
        (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, pages, anchor)
    };
    app.ui.pages_selection = Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages, anchor });
}

pub(super) fn toggle_page_selection(app: &mut DesignApp, doc: &designcraft_doc::Document, cur: usize, abs: usize, editing_parents: bool) {
    let Some(id) = page_id_at(doc, abs) else { return };
    let (uid, identity_epoch, removal_seq, checked_revision, pages, anchor) = {
        let Some(st) = app.session.active() else { return };
        let mut pages = live_selection_ids(app, doc, st, cur, editing_parents);
        match pages.iter().position(|held| *held == id) {
            Some(pos) => {
                pages.remove(pos);
            }
            None => {
                pages.push(id);
            }
        }
        let anchor = if pages.is_empty() { None } else { Some(id) };
        (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, pages, anchor)
    };
    app.ui.pages_selection = Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages, anchor });
}

pub(super) fn select_spread_pages(
    app: &mut DesignApp,
    doc: &designcraft_doc::Document,
    (first, len): (usize, usize),
    (shift, cmd): (bool, bool),
    (cur, editing_parents): (usize, bool),
) {
    if len == 0 {
        return;
    }
    let last = first.saturating_add(len).saturating_sub(1);
    let (uid, identity_epoch, removal_seq, checked_revision, pages, anchor) = {
        let Some(st) = app.session.active() else { return };
        if shift {
            let anchor_abs = resolve_anchor(app, doc, st, cur, editing_parents).unwrap_or(first);
            let (lo, hi) = (anchor_abs.min(first), anchor_abs.max(last));
            let range_ids: Vec<_> = (lo..=hi).filter_map(|i| page_id_at(doc, i)).collect();
            let pages = if cmd {
                let mut out = live_selection_ids(app, doc, st, cur, editing_parents);
                for id in range_ids {
                    if !out.contains(&id) {
                        out.push(id);
                    }
                }
                out
            } else {
                range_ids
            };
            let anchor = page_id_at(doc, anchor_abs);
            (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, pages, anchor)
        } else {
            let spread_ids: Vec<_> = (first..=last).filter_map(|i| page_id_at(doc, i)).collect();
            if cmd {
                let mut out = live_selection_ids(app, doc, st, cur, editing_parents);
                let all_in = !spread_ids.is_empty() && spread_ids.iter().all(|id| out.contains(id));
                if all_in {
                    out.retain(|id| !spread_ids.contains(id));
                } else {
                    for id in &spread_ids {
                        if !out.contains(id) {
                            out.push(*id);
                        }
                    }
                }
                let anchor = if out.is_empty() { None } else { spread_ids.first().copied() };
                (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, out, anchor)
            } else {
                let anchor = spread_ids.first().copied();
                (st.uid, st.identity_epoch, st.page_removal_seq, st.revision, spread_ids, anchor)
            }
        }
    };
    app.ui.pages_selection = Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages, anchor });
}

/// Whether moving `pages` to slot `insert_at` (`0..=page_count`) leaves the page order unchanged.
pub(super) fn is_noop_move(pages: &[usize], insert_at: usize) -> bool {
    let mut sorted = pages.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let (Some(&first), Some(&last)) = (sorted.first(), sorted.last()) else {
        return true;
    };
    let contiguous = last.saturating_sub(first).saturating_add(1) == sorted.len();
    contiguous && insert_at >= first && insert_at <= last.saturating_add(1)
}

/// A resolved drop in the Pages panel: either reordering/copying page(s) to an insertion slot
/// (`0..=page_count`), or applying a parent to a target page.
enum PageDrop {
    Reorder { pages: Vec<usize>, insert_at: usize, copy: bool },
    ApplyParent { parent: Option<SpreadId>, pages: Vec<usize>, target: usize },
}

/// Applies a resolved drop: pages reorder to `insert_at` (Alt copies a page that is a spread of its own there, in one
/// undo step; non-copyable Alt-drags are rejected by the drop targets), parents apply.
fn apply_drop(app: &mut DesignApp, doc: &designcraft_doc::Document, drop: Option<PageDrop>) {
    match drop {
        Some(PageDrop::Reorder { pages, insert_at, copy }) => match pages.as_slice() {
            [from] => {
                let from = *from;
                let copy_si = copy
                    .then(|| doc.page_loc(from).and_then(|(si, _)| (doc.spreads.get(si).is_some_and(|s| s.pages.len() == 1)).then_some(si)))
                    .flatten();
                if let Some(si) = copy_si {
                    if insert_at == doc.page_count() {
                        let _ = app.run("layout.pages.duplicateSpread", json!({"spread": si, "atEnd": true}));
                    } else if doc.supports_multi_page_move() {
                        let _ = app.run("layout.pages.duplicateSpread", json!({"spread": si, "to": insert_at}));
                    }
                } else if !copy && doc.supports_multi_page_move() && !is_noop_move(&pages, insert_at) {
                    let to = insert_at.saturating_sub(usize::from(from < insert_at));
                    let _ = app.run("layout.pages.move", json!({"from": from, "to": to}));
                }
            }
            [] => {}
            _ if !copy && doc.supports_multi_page_move() && !is_noop_move(&pages, insert_at) => {
                let _ = app.run("layout.pages.move", json!({"pages": pages, "before": insert_at}));
            }
            _ => {}
        },
        Some(PageDrop::ApplyParent { parent, pages, target }) => {
            let target_pages = if pages.len() > 1 && pages.contains(&target) { pages } else { vec![target] };
            let _ = app.run("layout.pages.applyParent", json!({"pages": target_pages, "parent": parent.map(|id| id.0)}));
        }
        None => {}
    }
}

pub fn show(app: &mut DesignApp, ui: &mut egui::Ui) {
    reconcile_selection(app);
    let Some(st) = app.session.active() else { return };
    // Thumbnails the background thread finished since the last frame.
    #[cfg(not(target_arch = "wasm32"))]
    if !inline() {
        worker::poll(ui.ctx());
    }
    let doc = st.doc.clone();
    let plan = Plan::new(app, ui, &doc, st.uid, st.editing_parents);
    framework::show(app, ui, &doc, &plan);
}

/// The panel menu's page commands, acting on the selected pages (or the current page; Delete stays disabled when selection was explicitly cleared).
pub fn panel_menu(app: &mut DesignApp, ui: &mut egui::Ui) {
    reconcile_selection(app);
    let Some(st) = app.session.active() else { return };
    let doc = st.doc.clone();
    let cur = crate::canvas::current_page(app).unwrap_or(0);
    let explicit = explicit_selection(app, &doc);
    let explicit_empty = explicit.as_ref().is_some_and(Vec::is_empty);
    let selected = explicit.unwrap_or_else(|| if !st.editing_parents && cur < doc.page_count() { vec![cur] } else { Vec::new() });
    let lead = selected.first().copied().unwrap_or(cur);
    let Some((si, _)) = doc.page_loc(lead).or_else(|| doc.page_loc(cur)) else { return };
    let layouts = doc.layouts();
    // The dock's menu button opens a framework menu: its rows are `MenuItem`s.
    framework::panel_menu(app, ui, (&doc, &layouts), &selected, (lead, si), !explicit_empty);
}

/// Panel Options…, with the panel's current options.
pub fn open_panel_options(app: &mut DesignApp) {
    let o = &app.ui.pages_panel;
    app.ui.dialog = Some(crate::dialogs::Dialog::new(
        "pagesPanelOptions",
        json!({
            "pageSize": o.page_size.key(), "pageThumbnails": o.page_thumbnails,
            "parentSize": o.parent_size.key(), "parentThumbnails": o.parent_thumbnails, "parentsVertical": o.parents_vertical,
            "layout": if o.pages_on_top { "pagesOnTop" } else { "parentsOnTop" }, "resize": o.resize.key(),
        }),
    ));
}

/// The spreads holding layout `l`'s pages (every layout starts a spread of its own).
fn spread_range(doc: &designcraft_doc::Document, l: &designcraft_doc::LayoutRange) -> std::ops::Range<usize> {
    let first = doc.page_loc(l.start).map_or(doc.spreads.len(), |(si, _)| si);
    let end = l.end.checked_sub(1).and_then(|last| doc.page_loc(last)).map_or(first, |(si, _)| si.saturating_add(1));
    first..end.max(first)
}

/// The size of layout `l`'s first page, in points.
fn layout_size(doc: &designcraft_doc::Document, l: &designcraft_doc::LayoutRange) -> (f64, f64) {
    doc.page(l.start).map_or((doc.settings.page_width, doc.settings.page_height), |p| (p.width, p.height))
}

/// The layout (index into `layouts`) holding absolute page `abs`.
pub(crate) fn layout_index(layouts: &[designcraft_doc::LayoutRange], abs: usize) -> usize {
    layouts.iter().rposition(|l| l.start <= abs).unwrap_or(0)
}

/// At most `n` characters of `s`, with an ellipsis when cut.
fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n.saturating_sub(1)).collect::<String>()) }
}

/// Create Alternate Layout…, from layout `k`, at its pages' other orientation.
pub(crate) fn open_create_alternate(app: &mut DesignApp, doc: &designcraft_doc::Document, layouts: &[designcraft_doc::LayoutRange], k: usize) {
    let Some(l) = layouts.get(k) else { return };
    let (w, h) = layout_size(doc, l);
    let (nw, nh) = (h, w);
    let name = format!("{} {}", l.name, if nw > nh { "H" } else { "V" });
    app.ui.dialog = Some(crate::dialogs::Dialog::new("cmd:layout.createAlternate", json!({"name": name, "width": nw, "height": nh, "from": l.name})));
}

/// Alternate Layout Options… for layout `k`: its name and page size.
pub(crate) fn open_layout_options(app: &mut DesignApp, doc: &designcraft_doc::Document, layouts: &[designcraft_doc::LayoutRange], k: usize) {
    let Some(l) = layouts.get(k) else { return };
    let (w, h) = layout_size(doc, l);
    app.ui.dialog = Some(crate::dialogs::Dialog::new(
        "cmd:layout.alternate.options",
        json!({"layout": l.name, "name": l.name, "width": w, "height": h, "sizeWas": [w, h]}),
    ));
}

/// New Parent… dialog: next free prefix, Name, Based on Parent, Number of Pages and Page Size.
pub(crate) fn open_new_parent(app: &mut DesignApp) {
    let Some(st) = app.session.active() else { return };
    let doc = &st.doc;
    let units = doc.settings.horizontal_units;
    let bases: Vec<serde_json::Value> =
        doc.parents.iter().filter_map(|p| p.parent.as_ref().map(|i| json!([p.id.0.to_string(), i.label()]))).collect();
    let pages = if doc.settings.facing_pages { 2 } else { 1 };
    let mut d = crate::dialogs::Dialog::new(
        "newParent",
        json!({
            "prefix": doc.next_parent_prefix(),
            "name": "Parent",
            "basedOn": "",
            "bases": bases,
            "pages": pages,
            "units": units,
        }),
    );
    d.unit = units;
    d.document = Some((st.uid, st.identity_epoch));
    crate::dialogs::set_exact_measure(&mut d, "width", doc.settings.page_width);
    crate::dialogs::set_exact_measure(&mut d, "height", doc.settings.page_height);
    app.ui.dialog = Some(d);
}

/// Parent Options… for parent `id`: prefix, name, Based on Parent, Number of Pages and Page Size.
pub(crate) fn open_parent_options(app: &mut DesignApp, doc: &designcraft_doc::Document, id: SpreadId) {
    let Some(sp) = doc.parent_index(id).and_then(|i| doc.parents.get(i)) else { return };
    let Some(info) = sp.parent.as_ref() else { return };
    let units = doc.settings.horizontal_units;
    let bases: Vec<serde_json::Value> =
        doc.parents.iter().filter(|p| p.id != id).filter_map(|p| p.parent.as_ref().map(|i| json!([p.id.0.to_string(), i.label()]))).collect();
    let pages = sp.pages.len().max(1);
    let uniform_size = sp.pages.first().and_then(|p0| {
        sp.pages.iter().all(|p| (p.width - p0.width).abs() < 0.01 && (p.height - p0.height).abs() < 0.01).then_some((p0.width, p0.height))
    });
    let mut d = crate::dialogs::Dialog::new(
        "parentOptions",
        json!({
            "parent": id.0,
            "prefix": info.prefix,
            "name": info.name,
            "basedOn": info.based_on.map(|b| b.0.to_string()).unwrap_or_default(),
            "bases": bases,
            "pages": pages,
            "pagesShown": pages,
            "units": units,
        }),
    );
    d.unit = units;
    d.document = app.session.active().map(|st| (st.uid, st.identity_epoch));
    if let Some((w, h)) = uniform_size {
        crate::dialogs::set_exact_measure(&mut d, "width", w);
        crate::dialogs::set_exact_measure(&mut d, "height", h);
    } else {
        d.fields.insert("width".into(), json!(""));
        d.fields.insert("height".into(), json!(""));
    }
    if let Some(w) = d.fields.get("width").cloned() {
        d.fields.insert("widthShown".into(), w);
    }
    if let Some(h) = d.fields.get("height").cloned() {
        d.fields.insert("heightShown".into(), h);
    }
    app.ui.dialog = Some(d);
}

/// The parent selected in the parents list, when it belongs to the active document.
pub(crate) fn selected_parent(app: &DesignApp) -> Option<SpreadId> {
    let uid = app.session.active()?.uid;
    app.ui.pages_selected_parent.filter(|(u, _)| *u == uid).map(|(_, id)| id)
}

/// Clear all explicitly selected document pages (recording an empty selection so actions do not fall back to `cur`).
pub(super) fn clear_page_selection(app: &mut DesignApp) {
    if let Some((uid, identity_epoch, removal_seq, checked_revision)) =
        app.session.active().map(|st| (st.uid, st.identity_epoch, st.page_removal_seq, st.revision))
    {
        app.ui.pages_selection =
            Some(crate::state::PagesSelection { uid, identity_epoch, removal_seq, checked_revision, pages: Vec::new(), anchor: None });
    }
}

/// Select parent `id` (None: none) of the active document in the parents list, clearing page selection when picking a named parent.
pub(crate) fn select_parent(app: &mut DesignApp, id: Option<SpreadId>) {
    if let Some(uid) = app.session.active().map(|st| st.uid) {
        app.ui.pages_selected_parent = id.map(|id| (uid, id));
        if id.is_some() {
            clear_page_selection(app);
        }
    } else {
        app.ui.pages_selected_parent = None;
    }
}

/// The parent the panel menu's parent commands act on: the one selected in the list, or the one
/// the canvas shows while parents are edited.
pub(crate) fn target_parent(app: &DesignApp, doc: &designcraft_doc::Document) -> Option<SpreadId> {
    if let Some(id) = selected_parent(app).filter(|id| doc.parent_index(*id).is_some()) {
        return Some(id);
    }
    let st = app.session.active().filter(|st| st.editing_parents)?;
    let layout = st.canvas_layout_for(true);
    let i = crate::canvas::current_slot(app, &layout).and_then(|i| layout.slots.get(i)).and_then(|s| match s.spread {
        SpreadRef::Parent(i) => Some(i),
        SpreadRef::Doc(_) => None,
    })?;
    doc.parents.get(i).map(|p| p.id)
}

/// One parent command: Duplicate Parent Spread, Parent Options… or Delete Parent.
#[derive(Clone, Copy, PartialEq)]
enum ParentAction {
    Duplicate,
    Options,
    Delete,
}

impl ParentAction {
    const ALL: [ParentAction; 3] = [ParentAction::Duplicate, ParentAction::Options, ParentAction::Delete];

    fn label(self) -> &'static str {
        match self {
            ParentAction::Duplicate => "Duplicate Parent Spread",
            ParentAction::Options => "Parent Options…",
            ParentAction::Delete => "Delete Parent",
        }
    }

    fn run(self, app: &mut DesignApp, doc: &designcraft_doc::Document, id: SpreadId) {
        match self {
            ParentAction::Duplicate => {
                if let Ok(r) = app.run("layout.parents.duplicate", json!({"parent": id.0})) {
                    select_parent(app, r.get("id").and_then(serde_json::Value::as_u64).map(SpreadId));
                }
            }
            ParentAction::Options => open_parent_options(app, doc, id),
            ParentAction::Delete => {
                if app.run("layout.parents.delete", json!({"id": id.0})).is_ok() {
                    app.views.clear();
                    if selected_parent(app) == Some(id) {
                        select_parent(app, None);
                    }
                }
            }
        }
    }
}

/// What an entry of a Pages panel menu does.
#[derive(Clone)]
enum Act {
    InsertPages(usize),
    MovePages(Vec<usize>),
    MovePagesToDocument(Vec<usize>),
    DuplicateSpread {
        spreads: Vec<usize>,
        at_end: bool,
    },
    DeletePages(Vec<usize>),
    NewParent,
    Parent(ParentAction, SpreadId),
    ApplyParent(Vec<usize>),
    /// Override All Parent Page Items on these pages; `None`: on those its shortcut takes.
    OverrideParentItems(Option<Vec<usize>>),
    /// A command on a page's parent items: Remove All Local Overrides, Detach All.
    PageCommand {
        id: &'static str,
        page: usize,
    },
    CreateAlternate(usize),
    DuplicateAlternate(usize),
    AlternateOptions(usize),
    ExportLayout(usize),
    DeleteAlternate(usize),
    /// Numbering & Section Options… for the page named: the page the menu was opened on.
    Section(usize),
    Shuffle {
        si: usize,
        allow: bool,
    },
    ToPreviousSpread {
        page: usize,
        si: usize,
    },
    SplitSpread {
        si: usize,
    },
    PanelOptions,
}

impl Act {
    /// Does it. `layouts` are the document's layouts, for the layout commands.
    fn run(self, app: &mut DesignApp, doc: &designcraft_doc::Document, layouts: &[designcraft_doc::LayoutRange]) {
        match self {
            Act::InsertPages(page) => {
                crate::dialogs::open_insert_pages(app, page);
            }
            Act::MovePages(pages) => {
                crate::dialogs::open_move_pages(app, pages);
            }
            Act::MovePagesToDocument(pages) => {
                crate::dialogs::open_move_pages_to_document(app, pages);
            }
            Act::DuplicateSpread { spreads, at_end } => {
                let params = match spreads.as_slice() {
                    [si] if at_end => json!({"spread": si, "atEnd": true}),
                    [si] => json!({"spread": si}),
                    [] => return,
                    _ if at_end => json!({"spreads": spreads, "atEnd": true}),
                    _ => json!({"spreads": spreads}),
                };
                let _ = app.run("layout.pages.duplicateSpread", params);
            }
            Act::DeletePages(pages) => {
                if !pages.is_empty() {
                    let _ = crate::dialogs::delete_pages(app, pages);
                }
            }
            Act::NewParent => {
                crate::menus::activate(app, "layout.parents.new", &serde_json::Value::Null);
            }
            Act::Parent(action, id) => action.run(app, doc, id),
            Act::ApplyParent(pages) => {
                crate::dialogs::open_apply_parent(app, &pages);
            }
            Act::OverrideParentItems(pages) => {
                let params = pages.map_or(serde_json::Value::Null, |pages| json!({"pages": pages}));
                crate::menus::activate(app, "layout.overrideParentItems", &params);
            }
            Act::PageCommand { id, page } => {
                let _ = app.run(id, json!({"page": page}));
            }
            Act::CreateAlternate(k) => open_create_alternate(app, doc, layouts, k),
            Act::DuplicateAlternate(k) => {
                let _ = app.run("layout.alternate.duplicate", json!({"layout": k}));
            }
            Act::AlternateOptions(k) => open_layout_options(app, doc, layouts, k),
            Act::ExportLayout(k) => {
                let name = layouts.get(k).map(|l| l.name.clone());
                crate::export_batch_dialog::open(app, name.map(|n| vec![n]), None);
            }
            Act::DeleteAlternate(k) => {
                if app.run("layout.alternate.delete", json!({"layout": k})).is_ok() {
                    app.views.clear();
                }
            }
            Act::Section(page) => {
                // The dialog opens on the page in view, so the clicked page is brought into view first, leaving Edit Parents
                // as a page click does, as the section marker does.
                if app.session.active().is_some_and(|st| st.editing_parents) {
                    let _ = app.run("layout.parents.edit", json!({"on": false}));
                    if let Some(v) = app.view_mut() {
                        v.fitted = false;
                    }
                }
                crate::canvas::go_to_page(app, page);
                crate::menus::activate(app, "layout.section", &serde_json::Value::Null);
            }
            Act::Shuffle { si, allow } => {
                let _ = app.run("layout.spreadShuffle", json!({"spread": si, "allow": allow}));
            }
            Act::ToPreviousSpread { page, si } => {
                let _ = app.run("layout.pages.toSpread", json!({"page": page + 1, "spread": si.saturating_sub(1)}));
            }
            Act::SplitSpread { si } => {
                let _ = app.run("layout.pages.splitSpread", json!({"spread": si}));
            }
            Act::PanelOptions => open_panel_options(app),
        }
    }
}

/// An entry of a Pages panel menu.
enum MenuEntry {
    Item {
        label: String,
        enabled: bool,
        check: Option<bool>,
        hint: Option<String>,
        act: Act,
    },
    Sep,
    /// A submenu, which is a row that opens `items`.
    Sub {
        label: String,
        enabled: bool,
        items: Vec<MenuEntry>,
    },
}

impl MenuEntry {
    fn item(label: impl Into<String>, act: Act) -> MenuEntry {
        MenuEntry::Item { label: label.into(), enabled: true, check: None, hint: None, act }
    }

    fn enabled(mut self, on: bool) -> MenuEntry {
        if let MenuEntry::Item { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }
}

/// The entries of the menu on the panel's empty part, as InDesign's: the commands that need no page.
fn empty_entries(lang: &str, selected: &[usize], cur: usize) -> Vec<MenuEntry> {
    let tr = |label: &str| crate::i18n::tr(lang, label).to_owned();
    let move_pages = if selected.is_empty() { vec![cur] } else { selected.to_vec() };
    vec![
        MenuEntry::item(tr("Insert Pages…"), Act::InsertPages(cur)),
        MenuEntry::item(tr("Move Pages…"), Act::MovePages(move_pages)),
        MenuEntry::Sep,
        MenuEntry::item(tr("Panel Options…"), Act::PanelOptions),
    ]
}

/// The entries of the commands on layout `k` of `count`: in its column header's menu and in the panel menu.
fn layout_entries(lang: &str, count: usize, k: usize) -> Vec<MenuEntry> {
    let tr = |label: &str| crate::i18n::tr(lang, label).to_owned();
    vec![
        MenuEntry::item(tr("Create Alternate Layout…"), Act::CreateAlternate(k)),
        MenuEntry::item(tr("Duplicate Alternate Layout"), Act::DuplicateAlternate(k)),
        MenuEntry::item(tr("Alternate Layout Options…"), Act::AlternateOptions(k)),
        MenuEntry::item(tr("Export Layout…"), Act::ExportLayout(k)),
        MenuEntry::item(tr("Delete Alternate Layout"), Act::DeleteAlternate(k)).enabled(count > 1),
    ]
}

/// The parent commands. `target` set: each acts on that parent (named in the entry when `named`); unset: each is a
/// submenu of the parents.
fn parent_entries(lang: &str, doc: &designcraft_doc::Document, target: Option<SpreadId>, named: bool) -> Vec<MenuEntry> {
    let tr = |label: &str| crate::i18n::tr(lang, label).to_owned();
    let label_of = |id: SpreadId| doc.parent_index(id).and_then(|i| doc.parents.get(i)).and_then(|p| p.parent.as_ref()).map(|i| i.label());
    let mut entries = vec![MenuEntry::item(tr("New Parent…"), Act::NewParent)];
    for action in ParentAction::ALL {
        let label = tr(action.label());
        entries.push(match target {
            Some(id) => {
                let shown = match label_of(id) {
                    Some(name) if named => format!("{} “{name}”", label.trim_end_matches('…')) + if label.ends_with('…') { "…" } else { "" },
                    _ => label,
                };
                MenuEntry::item(shown, Act::Parent(action, id))
            }
            None => MenuEntry::Sub {
                label: label.trim_end_matches('…').to_owned(),
                enabled: !doc.parents.is_empty(),
                items: doc
                    .parents
                    .iter()
                    .filter_map(|p| p.parent.as_ref().map(|info| MenuEntry::item(info.label(), Act::Parent(action, p.id))))
                    .collect(),
            },
        });
    }
    entries
}

/// The entries of the menu of page `abs` in spread `si`, in InDesign's order: pages, parents, layouts and numbering,
/// shuffling. `apply_parent_pages` are the 0-based pages Apply Parent to Pages… opens with when they differ from the
/// pages the other entries act on (the panel menu without a Pages panel selection).
fn page_entries(
    app: &DesignApp,
    (doc, layouts): (&designcraft_doc::Document, &[designcraft_doc::LayoutRange]),
    selected: &[usize],
    (abs, si): (usize, usize),
    allow_delete: bool,
    apply_parent_pages: Option<Vec<usize>>,
) -> Vec<MenuEntry> {
    let lang = app.ui.language.as_str();
    let tr = |label: &str| crate::i18n::tr(lang, label).to_owned();
    let multi = selected.len() > 1 && selected.contains(&abs);
    let target_pages = if multi { selected.to_vec() } else { vec![abs] };
    let delete_pages = if allow_delete { target_pages.clone() } else { Vec::new() };
    let pages_in_spread = doc.spreads.get(si).map_or(1, |sp| sp.pages.len());
    let mut target_spreads: Vec<usize> =
        if multi { target_pages.iter().filter_map(|&p| doc.page_loc(p).map(|(s, _)| s)).collect() } else { vec![si] };
    target_spreads.sort_unstable();
    target_spreads.dedup();
    if target_spreads.is_empty() {
        target_spreads.push(si);
    }
    let multi_spreads = target_spreads.len() > 1;
    let mut entries = vec![
        MenuEntry::item(tr("Insert Pages…"), Act::InsertPages(abs)),
        MenuEntry::item(tr("Move Pages…"), Act::MovePages(target_pages.clone())),
        MenuEntry::item(tr("Move Pages to Document…"), Act::MovePagesToDocument(target_pages.clone())).enabled(app.session.documents().len() > 1),
        MenuEntry::item(
            if multi_spreads { tr("Duplicate Spreads") } else { tr("Duplicate Spread") },
            Act::DuplicateSpread { spreads: target_spreads.clone(), at_end: false },
        ),
        MenuEntry::item(
            if multi_spreads { tr("Duplicate Spreads at End of Document") } else { tr("Duplicate Spread at End of Document") },
            Act::DuplicateSpread { spreads: target_spreads, at_end: true },
        ),
        MenuEntry::item(if multi { tr("Delete Pages") } else { tr("Delete Page") }, Act::DeletePages(delete_pages)).enabled(allow_delete),
    ];
    if pages_in_spread > 1 {
        let first = doc.first_page_of_spread(si);
        let spread_pages = if allow_delete { (first..first.saturating_add(pages_in_spread)).collect() } else { Vec::new() };
        entries.push(MenuEntry::item(tr("Delete Spread"), Act::DeletePages(spread_pages)).enabled(allow_delete));
    }
    entries.push(MenuEntry::Sep);
    entries.extend(parent_entries(lang, doc, target_parent(app, doc), true));
    // The panel menu without a selection takes the spread in view, as the shortcut does.
    let override_pages = apply_parent_pages.is_none().then(|| target_pages.clone());
    let apply_parent_pages = apply_parent_pages.unwrap_or_else(|| target_pages.clone());
    entries.push(MenuEntry::item(tr("Apply Parent to Pages…"), Act::ApplyParent(apply_parent_pages)));
    entries.push(MenuEntry::item(tr("Override All Parent Page Items"), Act::OverrideParentItems(override_pages)));
    entries.push(MenuEntry::Sub {
        label: tr("Parent Pages"),
        enabled: true,
        items: [("layout.removeOverrides", "Remove All Local Overrides"), ("layout.detachAll", "Detach All Objects from Parent")]
            .into_iter()
            .map(|(id, label)| MenuEntry::item(tr(label), Act::PageCommand { id, page: abs }))
            .collect(),
    });
    entries.push(MenuEntry::Sep);
    entries.extend(layout_entries(lang, layouts.len(), layout_index(layouts, abs)));
    entries.push(MenuEntry::item(tr("Numbering & Section Options…"), Act::Section(abs)));
    entries.push(MenuEntry::Sep);
    let shuffle = doc.spreads.get(si).is_none_or(|sp| sp.allow_shuffle);
    entries.push(MenuEntry::Item {
        label: tr("Allow Selected Spread to Shuffle"),
        enabled: true,
        check: Some(shuffle),
        hint: None,
        act: Act::Shuffle { si, allow: !shuffle },
    });
    // Not in InDesign's menu (it drags pages into spreads): kept for spreads of up to 10 pages.
    if si > 0 {
        entries.push(MenuEntry::Item {
            label: tr("Add to Previous Spread"),
            enabled: true,
            check: None,
            hint: Some(tr("Spreads of up to 10 pages")),
            act: Act::ToPreviousSpread { page: abs, si },
        });
    }
    if pages_in_spread > 1 {
        // The command refuses a spread with a single-sided page: only facing pages can be split.
        let splittable = doc.spreads.get(si).is_some_and(|sp| sp.pages.iter().all(|p| p.side != PageSide::Single));
        entries.push(MenuEntry::Item {
            label: tr("Split Spread into Single Pages"),
            enabled: splittable,
            check: None,
            hint: Some(tr("Keeps facing pages and each page's side")),
            act: Act::SplitSpread { si },
        });
    }
    entries.push(MenuEntry::Sep);
    entries.push(MenuEntry::item(tr("Panel Options…"), Act::PanelOptions));
    entries
}

mod framework;

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod successor_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod spread_label_tests {
    use serde_json::json;

    use super::*;

    /// Create a facing-page document for section navigation tests.
    fn app() -> DesignApp {
        let mut app = DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"facingPages": true, "pages": 9})).unwrap();
        app
    }

    /// Read the label displayed for each document spread.
    fn labels(app: &DesignApp) -> Vec<String> {
        let doc = app.session.doc().unwrap().doc.clone();
        (0..doc.spreads.len()).map(|si| spread_label(app, &doc, doc.first_page_of_spread(si), doc.spreads[si].pages.len())).collect()
    }

    /// Section boundaries split a spread label instead of implying continuous numbering.
    #[test]
    fn spreads_are_labelled_as_indesign_labels_them() {
        // Chris Nielsen's "Numbering Page Sections": sections starting at 1 on pages 3 and 7,
        // the second in letters, label their spreads "2, 1" and "4, A".
        let mut app = app();
        assert_eq!(labels(&app), ["1", "2–3", "4–5", "6–7", "8–9"]);
        app.run("layout.section", json!({"page": 3, "startNumber": 1})).unwrap();
        app.run("layout.section", json!({"page": 7, "startNumber": 1, "style": "upperLetters"})).unwrap();
        assert_eq!(labels(&app), ["1", "2, 1", "2–3", "4, A", "B–C"]);
        // Absolute numbering: positions, always a range.
        app.session.prefs.absolute_page_numbers = true;
        assert_eq!(labels(&app), ["1", "2–3", "4–5", "6–7", "8–9"]);
    }

    /// Bound right to left, a spread's label follows the document's reading order: the left
    /// page first ("3–2", not "2–3"), and a section inside a spread lists its pages left to
    /// right. Left-to-right labels are unchanged. A spread of more pages, drawn in document
    /// order, lists its names in that order, apart while a section still starts inside it.
    #[test]
    fn rtl_binding_labels_spreads_in_visual_left_to_right_order() {
        let mut app = app();
        assert_eq!(labels(&app), ["1", "2–3", "4–5", "6–7", "8–9"]);
        app.run("layout.documentSetup", json!({"binding": "rightToLeft"})).unwrap();
        assert_eq!(labels(&app), ["1", "3–2", "5–4", "7–6", "9–8"]);
        app.run("layout.section", json!({"page": 3, "startNumber": 1})).unwrap();
        let got = labels(&app);
        assert_eq!(got[1], "1, 2");
        assert_eq!(got[2], "3–2");
        app.run("layout.pages.toSpread", json!({"page": 4, "spread": 1})).unwrap();
        // Three pages, drawn in document order: 2, 3 and 4 are numbered 2, 1 and 2, and the
        // section that starts on page 3 stays inside the spread, so the names stay apart.
        assert_eq!(labels(&app)[1], "2, 1, 2");
    }
}

#[cfg(test)]
mod pages_footer_workflow_tests {
    use super::*;
    use craft_ui_widgets::runtime::inspect::{Element, Recorded, record};
    use egui::vec2;
    use egui::{Event, Key, Modifiers, PointerButton, UiBuilder};
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };
    use std::{collections::HashSet, sync::Arc};

    const ACTIONS: [&str; 3] = ["Delete selected pages", "Create new page", "Edit page size"];
    struct Rig {
        app: DesignApp,
        controls: Option<Arc<Recorded>>,
        enabled: bool,
        sizing: bool,
        full_panel: bool,
    }
    type Mark = (Arc<designcraft_doc::Document>, String, (usize, usize));
    fn step(h: &mut Harness<'_, Rig>) {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().app.raw_input_hook(&ctx, &mut raw);
        *h.input_mut() = raw;
        h.step();
    }
    fn idle(h: &mut Harness<'_, Rig>, frames: usize) {
        for _ in 0..frames {
            step(h);
        }
    }
    fn event(h: &mut Harness<'_, Rig>, event: Event) {
        h.input_mut().events.push(event);
        step(h);
    }
    fn key(h: &mut Harness<'_, Rig>, key: Key) {
        for pressed in [true, false] {
            event(h, Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        }
    }
    fn pointer(h: &mut Harness<'_, Rig>, pos: egui::Pos2, pressed: bool) {
        event(h, Event::PointerMoved(pos));
        event(h, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    /// Genuine already-installed native face, using the protected current47 Interactive fixture contract.
    /// This is a strict test precondition; it does not change the production/default font input.
    fn install_arabic_fixture(ctx: &egui::Context, language: &str) {
        #[cfg(target_os = "macos")]
        let family = "Geeza Pro";
        #[cfg(target_os = "windows")]
        let family = "Segoe UI";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let family = "DejaVu Sans";
        // The regular face's style name: DejaVu Sans calls it Book.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let regular = "Regular";
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let regular = "Book";
        let db = designcraft_fonts::FontDb::global();
        assert!(db.has_family(family), "the native Arabic fixture requires the already-installed {family}; do not skip Arabic or substitute tofu");
        let face = db.face(family, regular);
        assert!(face.family.eq_ignore_ascii_case(family), "the named fixture must resolve to {family}, not {}", face.family);
        assert!(
            !face.is_placeholder() && face.covers('\u{0627}') && face.covers('\u{0625}') && face.covers('\u{0637}') && face.covers('\u{0639}'),
            "the real existing face must contain U+0627/U+0625 and both actual failed U+0637/U+0639 glyphs"
        );
        #[cfg(target_os = "macos")]
        assert_eq!(face.index(), 0, "the observed existing Geeza Pro Regular fixture is TTC face0");
        assert!(face.style.eq_ignore_ascii_case(regular), "the genuine fixture requires the requested regular face");
        for key in ACTIONS.into_iter().chain(crate::panels::properties::PAGE_PRESETS.iter().map(|preset| preset.0)).chain(["Custom Page Size…"]) {
            for c in crate::i18n::tr(language, key).chars().filter(|c| designcraft_fonts::is_rtl(*c)) {
                assert!(face.covers(c), "{family} lacks the real glyph U+{:04X} from {key}", u32::from(c));
            }
        }
        let mut definitions = ctx.fonts(|fonts| fonts.definitions().clone());
        let fallback = crate::theme::SystemFont::new("Arab", face.family.clone(), face.data().to_vec(), face.index());
        crate::theme::add_system_fallbacks(&mut definitions, &[fallback], language);
        ctx.set_fonts(definitions);
        eprintln!(
            "Pages footer Arabic fixture: real existing {} {}, face {}, {} font bytes, full original Pages footer Arabic-string glyph coverage checked",
            face.family,
            face.style,
            face.index(),
            face.data().len()
        );
    }

    fn harness(mut app: DesignApp, full_panel: bool) -> Harness<'static, Rig> {
        let ctx = egui::Context::default();
        app.install_framework(&ctx);
        app.raw_input_hook(&ctx, &mut egui::RawInput::default());
        let mut ready = false;
        let mut locale_fonts_ready = false;
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(680.0, 640.0)).build_ui_state(
            move |ui, state: &mut Rig| {
                if !ready {
                    crate::theme::install_fonts(ui.ctx(), &state.app.ui.language);
                    ready = true;
                    return;
                }
                if !locale_fonts_ready {
                    locale_fonts_ready = true;
                    if state.app.ui.language == "ar" {
                        install_arabic_fixture(ui.ctx(), &state.app.ui.language);
                        return;
                    }
                }
                let builder = if state.sizing { UiBuilder::new().sizing_pass() } else { UiBuilder::new() };
                ui.scope_builder(builder, |ui| {
                    ui.add_enabled_ui(state.enabled, |ui| {
                        state.controls = record(ui, egui::Id::unique("pages-footer-workflow"), |ui| {
                            if state.full_panel {
                                show(&mut state.app, ui);
                                return;
                            }
                            let Some(st) = state.app.session.active() else { return };
                            let doc = st.doc.clone();
                            let cur = crate::canvas::current_page(&state.app).unwrap_or(0);
                            framework::footer(&mut state.app, ui, &doc, cur);
                        })
                        .1;
                    })
                });
            },
            Rig { app, controls: None, enabled: true, sizing: false, full_panel },
        );
        h.input_mut().max_texture_side = Some(8192);
        idle(&mut h, 4);
        h
    }
    fn fixture() -> DesignApp {
        let mut session = designcraft_engine::Session::new();
        session.execute("file.new", &json!({"pages":3,"facingPages":true})).unwrap();
        session.execute("layout.pageSize", &json!({"pages":[1],"width":605,"height":805})).unwrap();
        session.execute("layout.pageSize", &json!({"pages":[1],"width":615,"height":815})).unwrap();
        session.execute("edit.undo", &json!({})).unwrap();
        assert!(!session.active().unwrap().history.undo.is_empty());
        assert_eq!(session.active().unwrap().history.redo.len(), 1);
        let mut app = DesignApp::new_for_panel_tests(session, crate::Services::default());
        app.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0)));
        crate::canvas::go_to_page(&mut app, 0);
        assert_eq!(crate::canvas::current_page(&app), Some(0));
        app
    }
    fn mark(h: &Harness<'_, Rig>) -> Mark {
        let st = h.state().app.session.active().unwrap();
        (
            st.doc.clone(),
            format!("{:?}", (st.uid, st.identity_epoch, &st.selection.items, &st.selection.text, &st.selection.cells)),
            (st.history.undo.len(), st.history.redo.len()),
        )
    }
    fn unchanged(h: &Harness<'_, Rig>, before: &Mark) {
        let now = mark(h);
        assert!(Arc::ptr_eq(&now.0, &before.0), "rendering/refused input does not COW the document");
        assert_eq!((now.1, now.2), (before.1.clone(), before.2));
    }
    fn name(h: &Harness<'_, Rig>, caption: &str) -> String {
        crate::i18n::tr(&h.state().app.ui.language, caption).to_owned()
    }
    fn element(h: &Harness<'_, Rig>, caption: &str) -> Element {
        let label = name(h, caption);
        let found: Vec<_> = h
            .state()
            .controls
            .as_ref()
            .unwrap()
            .elements
            .iter()
            .filter(|e| {
                e.component == "IconButton" && e.part.is_none() && e.facts.as_ref().is_some_and(|f| f.name.as_deref() == Some(label.as_str()))
            })
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "one actual named footer IconButton: {label}");
        let field = found.into_iter().next().unwrap();
        assert_eq!(field.facts.as_ref().unwrap().role, format!("{:?}", egui::accesskit::Role::Button));
        let rect = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some(label.as_str())).rect();
        assert!(rect.width() > 0.0 && rect.height() > 0.0 && field.rect.contains(rect.center()), "real AX hit target");
        assert!(field.rect.height() <= FOOTER_H, "footer controls fit the unchanged footer allocation");
        field
    }
    fn pos(h: &Harness<'_, Rig>, caption: &str) -> egui::Pos2 {
        let label = name(h, caption);
        h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some(label.as_str())).rect().center()
    }
    fn click(h: &mut Harness<'_, Rig>, caption: &str) {
        element(h, caption);
        let p = pos(h, caption);
        pointer(h, p, true);
        pointer(h, p, false);
        idle(h, 2);
    }
    fn native_click(h: &mut Harness<'_, Rig>, caption: &str) {
        let label = name(h, caption);
        let p = h.get_by_label(&label).rect().center();
        pointer(h, p, true);
        pointer(h, p, false);
        idle(h, 2);
    }
    fn tab_to(h: &mut Harness<'_, Rig>, caption: &str) {
        let field = element(h, caption);
        let label = name(h, caption);
        let mut seen = HashSet::new();
        loop {
            let focused = {
                let current = element(h, caption);
                assert_eq!(current.id, field.id, "the actual target IconButton remains current");
                assert!(!current.facts.as_ref().unwrap().disabled, "the current IconButton target must be enabled");
                let control = h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some(label.as_str()));
                let access = control.accesskit_node();
                assert!(!access.is_disabled(), "the actual named Button AX member must be enabled");
                access.is_focused()
            };
            if focused {
                return;
            }
            // Native focus can belong to an arena root; cycle identities must be actual AX members.
            let focused_members: Vec<_> = {
                let root = h.queryable_node();
                std::iter::once(root)
                    .chain(root.children_recursive())
                    .filter_map(|node| {
                        let access = node.accesskit_node();
                        access.is_focused().then(|| format!("{:?}", access.id()))
                    })
                    .collect()
            };
            assert!(seen.insert(focused_members.clone()), "natural Tab reaches {label}; repeated AX focus {focused_members:?}");
            key(h, Key::Tab);
        }
    }
    fn journal_one(h: &Harness<'_, Rig>, start: usize, cmd: &str, params: serde_json::Value) {
        assert_eq!(&h.state().app.session.journal[start..], &[(cmd.to_owned(), params)]);
    }
    fn count(h: &Harness<'_, Rig>) -> usize {
        h.state().app.session.active().unwrap().doc.page_count()
    }
    fn sizes(h: &Harness<'_, Rig>) -> Vec<(f64, f64)> {
        h.state().app.session.active().unwrap().doc.spreads.iter().flat_map(|sp| sp.pages.iter().map(|p| (p.width, p.height))).collect()
    }
    fn preset() -> (f64, f64) {
        let p = crate::panels::properties::PAGE_PRESETS.iter().find(|p| p.0 == "A4").unwrap();
        (p.1, p.2)
    }

    #[test]
    fn installed_pages_footer_idle_keeps_model_identity_nonempty_undo_redo_and_three_ids() {
        let mut h = harness(fixture(), false);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        let ids: Vec<_> = ACTIONS.iter().map(|c| element(&h, c).id).collect();
        assert_eq!(ids.iter().copied().collect::<HashSet<_>>().len(), 3);
        idle(&mut h, 8);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        assert_eq!(ids, ACTIONS.iter().map(|c| element(&h, c).id).collect::<Vec<_>>());
    }
    #[test]
    fn installed_pages_footer_create_pointer_has_exact_payload_one_undo_and_real_redo() {
        let mut h = harness(fixture(), false);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        let cur = crate::canvas::current_page(&h.state().app).unwrap();
        click(&mut h, "Create new page");
        journal_one(&h, start, "layout.pages.insert", json!({"after":cur,"count":1}));
        assert_eq!(count(&h), 4);
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
        let after = mark(&h).0;
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0.as_ref(), before.0.as_ref());
        assert_eq!(mark(&h).2, (before.2.0, 1));
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0.as_ref(), after.as_ref());
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
    }
    #[test]
    fn installed_pages_footer_natural_tab_space_and_enter_activate_once() {
        let mut h = harness(fixture(), false);
        for caption in ACTIONS {
            let before = mark(&h);
            tab_to(&mut h, caption);
            unchanged(&h, &before);
        }
        for k in [Key::Space, Key::Enter] {
            tab_to(&mut h, "Create new page");
            let cur = crate::canvas::current_page(&h.state().app).unwrap();
            let old = count(&h);
            let start = h.state().app.session.journal.len();
            key(&mut h, k);
            idle(&mut h, 3);
            journal_one(&h, start, "layout.pages.insert", json!({"after":cur,"count":1}));
            assert_eq!(count(&h), old + 1);
        }
    }
    #[test]
    fn installed_pages_footer_delete_empty_current_page_has_real_undo_redo() {
        let mut h = harness(fixture(), false);
        crate::canvas::go_to_page(&mut h.state_mut().app, 1);
        idle(&mut h, 2);
        assert_eq!(crate::canvas::current_page(&h.state().app), Some(1));
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        click(&mut h, "Delete selected pages");
        journal_one(&h, start, "layout.pages.delete", json!({"pages":[1]}));
        assert_eq!(count(&h), 2);
        assert!(h.state().app.ui.dialog.is_none());
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
        let after = mark(&h).0;
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0.as_ref(), before.0.as_ref());
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0.as_ref(), after.as_ref());
    }
    #[test]
    fn installed_pages_footer_last_page_delete_keeps_real_engine_refusal_and_history() {
        let mut app = fixture();
        app.run("layout.pages.delete", json!({"pages":[1,2]})).unwrap();
        crate::canvas::go_to_page(&mut app, 0);
        let mut h = harness(app, false);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        click(&mut h, "Delete selected pages");
        assert_eq!(count(&h), 1);
        assert_eq!(mark(&h).0.as_ref(), before.0.as_ref());
        assert_eq!((mark(&h).1, mark(&h).2), (before.1.clone(), before.2));
        assert_eq!(h.state().app.session.journal.len(), start);
        let error = h.state_mut().app.run("layout.pages.delete", json!({"pages":[0]})).unwrap_err();
        assert!(error.contains("at least one page"), "{error}");
        assert_eq!(mark(&h).0.as_ref(), before.0.as_ref());
        assert_eq!(mark(&h).2, before.2);
    }

    #[test]
    fn installed_pages_footer_populated_delete_opens_original_warning_without_mutation() {
        let mut app = fixture();
        let item = app.run("frame.create", json!({"rect":[10,10,40,40]})).unwrap()["id"].as_u64().unwrap();
        assert!(app.session.active().unwrap().doc.page_has_items(0));
        let mut h = harness(app, false);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        click(&mut h, "Delete selected pages");
        let dialog = h.state().app.ui.dialog.as_ref().unwrap();
        assert_eq!(dialog.id, "deletePages");
        assert_eq!(dialog.fields.get("pages"), Some(&json!([0])));
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        crate::dialogs::cancel(&mut h.state_mut().app);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert!(h.state().app.ui.dialog.is_none());
        assert!(h.state().app.session.active().unwrap().doc.item(designcraft_doc::ItemId(item)).is_some());
    }
    #[test]
    fn installed_pages_footer_size_popup_uses_current_one_based_page_and_keeps_landscape() {
        let mut app = fixture();
        app.run("layout.pageSize", json!({"pages":[2],"width":900,"height":600})).unwrap();
        crate::canvas::go_to_page(&mut app, 1);
        let mut h = harness(app, false);
        let before = mark(&h);
        let old_sizes = sizes(&h);
        let start = h.state().app.session.journal.len();
        click(&mut h, "Edit page size");
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        native_click(&mut h, "A4");
        let (w, hh) = preset();
        journal_one(&h, start, "layout.pageSize", json!({"pages":[2],"width":hh,"height":w}));
        assert_eq!(sizes(&h), vec![old_sizes[0], (hh, w), old_sizes[2]]);
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0.as_ref(), before.0.as_ref());
        h.state_mut().app.run("edit.redo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(sizes(&h)[1], (hh, w));
    }
    #[test]
    fn installed_pages_footer_size_menu_escape_and_custom_boundary_keep_history() {
        let mut h = harness(fixture(), false);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        tab_to(&mut h, "Edit page size");
        key(&mut h, Key::Enter);
        idle(&mut h, 2);
        assert_eq!(h.get_all_by_label("A4").count(), 1);
        key(&mut h, Key::Escape);
        idle(&mut h, 2);
        assert_eq!(h.query_all_by_label("A4").count(), 0);
        unchanged(&h, &before);
        click(&mut h, "Edit page size");
        native_click(&mut h, "Custom Page Size…");
        let dialog = h.state().app.ui.dialog.as_ref().unwrap();
        assert_eq!(dialog.id, "cmd:layout.pageSize");
        assert_eq!(dialog.fields.get("pages"), Some(&json!([1])));
        assert_eq!(dialog.fields.get("width"), Some(&json!(605.0)));
        assert_eq!(dialog.fields.get("height"), Some(&json!(805.0)));
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
    }
    #[test]
    fn installed_pages_footer_real_thumbnail_drag_duplicates_the_whole_spread_not_an_insert() {
        let mut h = harness(fixture(), true);
        let before = mark(&h);
        let label = format!("Page {}", h.state().app.session.page_label(1));
        let from = h.get_by_label(&label).rect().center();
        let to = pos(&h, "Create new page");
        let start = h.state().app.session.journal.len();
        pointer(&mut h, from, true);
        event(&mut h, Event::PointerMoved(from + vec2(10.0, 0.0)));
        idle(&mut h, 2);
        assert!(
            matches!(
                craft_ui_widgets::runtime::drag::active::<PageDrag>(&h.ctx).as_deref(),
                Some(PageDrag::Pages(pages)) if pages.as_slice() == [1]
            ),
            "actual app thumbnail drag source"
        );
        for n in 1..=5 {
            event(&mut h, Event::PointerMoved(from + (to - from) * (n as f32 / 5.0)));
        }
        pointer(&mut h, to, false);
        idle(&mut h, 3);
        journal_one(&h, start, "layout.pages.duplicateSpread", json!({"spread":1,"atEnd":true}));
        assert_eq!(count(&h), 5);
        assert_eq!(mark(&h).2, (before.2.0 + 1, 0));
        h.state_mut().app.run("edit.undo", json!({})).unwrap();
        idle(&mut h, 2);
        assert_eq!(mark(&h).0.as_ref(), before.0.as_ref());
    }
    #[test]
    fn installed_pages_footer_held_press_retires_on_current_page_or_document_revision_change() {
        let mut h = harness(fixture(), false);
        for navigation in [true, false] {
            let old = element(&h, "Create new page").id;
            let p = pos(&h, "Create new page");
            pointer(&mut h, p, true);
            if navigation {
                crate::canvas::go_to_page(&mut h.state_mut().app, 1);
            } else {
                let next = {
                    let st = h.state().app.session.active().unwrap();
                    let (si, pi) = st.doc.page_loc(1).unwrap();
                    !st.doc.spreads[si].pages[pi].show_parent_overlay
                };
                h.state_mut().app.run("layout.pageOptions", json!({"pages":[2],"showParentOverlay":next})).unwrap();
            }
            idle(&mut h, 2);
            assert_ne!(element(&h, "Create new page").id, old);
            let before = mark(&h);
            let start = h.state().app.session.journal.len();
            pointer(&mut h, p, false);
            idle(&mut h, 2);
            unchanged(&h, &before);
            assert_eq!(h.state().app.session.journal.len(), start);
        }
        let cur = crate::canvas::current_page(&h.state().app).unwrap();
        let start = h.state().app.session.journal.len();
        click(&mut h, "Create new page");
        journal_one(&h, start, "layout.pages.insert", json!({"after":cur,"count":1}));
    }
    #[test]
    fn installed_pages_footer_held_press_cannot_cross_documents_with_the_same_local_page_index() {
        let mut h = harness(fixture(), false);
        let original = mark(&h);
        let old = element(&h, "Create new page").id;
        let p = pos(&h, "Create new page");
        pointer(&mut h, p, true);
        h.state_mut().app.run("file.new", json!({"pages":3,"facingPages":true})).unwrap();
        let dir = tempfile::tempdir().unwrap();
        h.state_mut().app.run("file.saveAs", json!({"path":dir.path().join("Other.designcraft")})).unwrap();
        crate::canvas::go_to_page(&mut h.state_mut().app, 0);
        idle(&mut h, 2);
        assert_eq!(crate::canvas::current_page(&h.state().app), Some(0));
        assert_ne!(element(&h, "Create new page").id, old);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        pointer(&mut h, p, false);
        idle(&mut h, 2);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        h.state_mut().app.run("file.close", json!({})).unwrap();
        idle(&mut h, 2);
        unchanged(&h, &original);
    }
    #[test]
    fn installed_pages_footer_disabled_sizing_and_no_document_cannot_commit() {
        let mut h = harness(fixture(), false);
        let before = mark(&h);
        let start = h.state().app.session.journal.len();
        let p = pos(&h, "Create new page");
        pointer(&mut h, p, true);
        h.state_mut().enabled = false;
        idle(&mut h, 2);
        for caption in ACTIONS {
            assert!(element(&h, caption).facts.as_ref().unwrap().disabled);
            let label = name(&h, caption);
            assert!(h.get_by_label(&label).accesskit_node().is_disabled());
        }
        pointer(&mut h, p, false);
        key(&mut h, Key::Space);
        key(&mut h, Key::Enter);
        unchanged(&h, &before);
        h.state_mut().enabled = true;
        h.state_mut().sizing = true;
        idle(&mut h, 2);
        pointer(&mut h, p, true);
        pointer(&mut h, p, false);
        key(&mut h, Key::Space);
        unchanged(&h, &before);
        assert_eq!(h.state().app.session.journal.len(), start);
        h.state_mut().sizing = false;
        idle(&mut h, 2);
        click(&mut h, "Create new page");
        assert_eq!(count(&h), 4);
        let app = DesignApp::new_for_panel_tests(designcraft_engine::Session::new(), crate::Services::default());
        let mut empty = harness(app, false);
        let start = empty.state().app.session.journal.len();
        assert_eq!(empty.query_all_by_role(egui::accesskit::Role::Button).count(), 0);
        key(&mut empty, Key::Tab);
        key(&mut empty, Key::Space);
        key(&mut empty, Key::Enter);
        idle(&mut empty, 3);
        assert!(empty.state().app.session.active().is_none());
        assert_eq!(empty.state().app.session.journal.len(), start);
        assert!(empty.state_mut().app.run("layout.pages.insert", json!({"after":0,"count":1})).is_err());
        assert!(empty.state().app.session.active().is_none());
    }
    #[test]
    fn installed_pages_footer_german_arabic_names_input_and_real_save_reopen() {
        for language in ["de", "ar"] {
            let mut app = fixture();
            app.ui.language = language.to_owned();
            let mut h = harness(app, false);
            let before = mark(&h);
            let mut ids = HashSet::new();
            for caption in ACTIONS {
                assert!(ids.insert(element(&h, caption).id));
            }
            unchanged(&h, &before);
            tab_to(&mut h, "Create new page");
            key(&mut h, Key::Space);
            idle(&mut h, 2);
            assert_eq!(count(&h), 4);
            click(&mut h, "Edit page size");
            native_click(&mut h, "A4");
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("صفحات & Seiten.designcraft");
            h.state_mut().app.run("file.saveAs", json!({"path":path})).unwrap();
            let expected = sizes(&h);
            let saved = mark(&h).0;
            h.state_mut().app.run("file.open", json!({"path":path})).unwrap();
            idle(&mut h, 3);
            assert_eq!(sizes(&h), expected);
            assert_eq!(count(&h), 4);
            assert_eq!(h.state().app.session.active().unwrap().doc.spreads, saved.spreads);
            assert!(path.is_file());
            for caption in ACTIONS {
                element(&h, caption);
            }
        }
    }
}
