//! Thumbnails of pages and parent spreads: the cache and the background worker that draws them.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use designcraft_color::cms::{self, ColorSettings, active_settings};
use designcraft_doc::{Document, PageId, SpreadId, SpreadRef};
use designcraft_engine::DocState;
use designcraft_render::{RenderOptions, Rendered};

use crate::DesignApp;

/// What a thumbnail shows: a document page (by its stable id, so a move, insert or delete keeps
/// the picture with the page) or a whole parent spread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ThumbOf {
    Page(PageId),
    Parent(SpreadId),
}

/// (document uid, page or parent, thumbnail height).
pub(super) type ThumbKey = (u64, ThumbOf, u32);

/// The newest thumbnail of each page and parent, with the document revision it shows.
pub(super) static THUMBS: Mutex<Option<HashMap<ThumbKey, Thumb>>> = Mutex::new(None);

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
pub(super) const MAX_IN_FLIGHT: usize = 4;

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
type Changes = (Weak<Document>, Weak<Document>, Weak<designcraft_compose::Cache>, Option<Vec<SpreadRef>>);

thread_local! {
    /// The comparisons with the current document, so each older document is compared with it
    /// once. Thumbnails are compared on the interface thread only; per thread, tests running in
    /// parallel don't evict each other's comparisons.
    static CHANGES: std::cell::RefCell<Vec<Changes>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    /// Documents compared on this thread.
    pub(super) static THUMB_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The spreads where `doc` differs from `old`, both composed in `cache`, or None when the change
/// can show anywhere: a parent spread changed, or a document-wide input.
fn changed_spreads(old: &Arc<Document>, doc: &Arc<Document>, cache: &Arc<designcraft_compose::Cache>) -> Option<Vec<SpreadRef>> {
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
fn compare(old: &Document, doc: &Document, cache: &designcraft_compose::Cache) -> Option<Vec<SpreadRef>> {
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
pub(super) const THUMB_QUIET_SECS: f64 = 0.4;

/// Thumbnails of an older revision drawn again in one frame.
pub(super) const THUMB_REFRESHES_PER_FRAME: usize = 1;

/// The document state thumbnails show: the one an open interaction (a drag, a dialog's preview, an
/// input method's marked text) began at, and the document itself when none is open.
///
/// Cancelling an interaction puts back the revision it began at, so a thumbnail drawn from one of
/// its previews would have replaced the one that is right again. Thumbnails are never drawn from a
/// preview, so it makes no difference how the preview ends, or that a drawing started during it
/// finishes later.
struct Committed {
    uid: u64,
    revision: u64,
    doc: Arc<Document>,
}

impl Committed {
    fn of(st: &DocState) -> Committed {
        let (revision, doc) = st.interaction.as_ref().map_or((st.revision, &st.doc), |it| (it.revision, &it.doc));
        Committed { uid: st.uid, revision, doc: Arc::clone(doc) }
    }
}

/// When the active document's revision (a preview's included) last changed, and how many thumbnails
/// were drawn again in the current frame.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ThumbClock {
    pub(super) doc: (u64, u64),
    changed_at: f64,
    frame: u64,
    refreshed: usize,
}

#[cfg(test)]
thread_local! {
    /// Thumbnails rendered on this thread.
    pub(super) static THUMB_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The thumbnail of `of`, `h` points high, or `None` until one is ready. A thumbnail of an older
/// revision stays on screen until the document has been unchanged for [`THUMB_QUIET_SECS`]; after
/// that, at most [`THUMB_REFRESHES_PER_FRAME`] of them are drawn again per frame, on a background
/// thread so the panel never waits for pixels. A preview shows once it is committed ([`Committed`]).
pub(super) fn thumb(app: &DesignApp, ctx: &egui::Context, of: ThumbOf, h: f32) -> Option<egui::TextureHandle> {
    let live = app.session.active()?;
    let st = Committed::of(live);
    let key = (st.uid, of, h.round() as u32);
    let clock_id = egui::Id::unique("pages_thumb_clock");
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let mut clock = ctx.data(|d| d.get_temp::<ThumbClock>(clock_id)).unwrap_or_default();
    // Each preview starts the wait again: no older thumbnail is drawn again while the pointer drags.
    let changed = clock.doc != (live.uid, live.revision);
    if changed {
        clock = ThumbClock { doc: (live.uid, live.revision), changed_at: now, frame, refreshed: 0 };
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
                worker::Job { key, rev: st.revision, images, at: now, doc: Arc::clone(&st.doc), cache: Arc::clone(&app.session.cache), px },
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
pub(super) fn inline() -> bool {
    cfg!(any(test, target_arch = "wasm32")) || std::env::var_os("DESIGNCRAFT_SYNC_RENDER").is_some()
}

/// A drawn thumbnail: its pixels, its texture name, and whether it drew images still decoding.
pub(super) struct Drawn {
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
pub(super) struct Finished {
    key: ThumbKey,
    pub(super) rev: u64,
    images: u64,
    at: f64,
    source: Source,
    pub(super) drawn: Option<Drawn>,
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
pub(super) fn begin(key: ThumbKey) -> bool {
    let mut g = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let set = g.get_or_insert_with(HashSet::new);
    set.len() < MAX_IN_FLIGHT && set.insert(key)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn ended(key: ThumbKey) {
    let mut g = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(set) = g.as_mut() {
        set.remove(&key);
    }
}

/// Background thumbnail rendering: one thread with its own renderer, so the Pages panel never
/// blocks the interface.
#[cfg(not(target_arch = "wasm32"))]
pub(super) mod worker {
    use std::sync::mpsc::{Receiver, Sender};
    use std::sync::{Arc, Mutex, OnceLock};

    use super::{Document, Drawn, Finished, ThumbKey, draw, ended, sourced, store};

    pub(in crate::panels::pages) struct Job {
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
    pub(in crate::panels::pages) fn serve(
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
    pub(in crate::panels::pages) fn contained<T>(draw: impl FnOnce() -> Option<T>) -> (Option<T>, bool) {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw)) {
            Ok(drawn) => (drawn, false),
            Err(_) => (None, true),
        }
    }

    /// Upload finished thumbnails, on the interface thread.
    pub(in crate::panels::pages) fn poll(ctx: &egui::Context) {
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
