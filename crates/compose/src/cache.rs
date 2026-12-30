//! Composition cache shared by the engine, the renderer and exporters.
//!
//! An entry is valid while the inputs it was composed from are the *same allocations*: the story
//! `Arc` (and its revision), the styles `Arc`, the frame items' `Arc`s and the `Arc`s of every
//! wrapping item on the frames' spreads, and the same for every story whose anchored objects wrap
//! its text ([`crate::wrap::neighbours`]). An anchored frame's entry also records where its host
//! story's composition places it. Entries hold clones of those `Arc`s, so the pointers
//! can't be reused by other allocations while the entry lives. The document's Alpha Channel
//! outlines count by serial number, which no other outline shares.
//!
//! When only the story itself differs from an entry's (an edit of its text or formatting), the
//! new composition starts from the entry's and composes the paragraphs the edit can change
//! ([`crate::reuse`]).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use designcraft_doc::numbering::NumberStarts;
use designcraft_doc::{Document, Item, ItemId, ItemLoc, Story, StoryId, Styles};
use designcraft_geom::PathData;

use crate::reuse::{Reuse, Trace};
use crate::vars::RunningIndex;
use crate::{ComposeOptions, ComposedStory};

/// Where a story's frames are shown, which decides what its page-number markers and variables
/// read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShownOn {
    /// In its own frames.
    #[default]
    Own,
    /// As a parent item on this absolute document page.
    Page(usize),
    /// As a base parent's item on this parent spread (index into `parents`): markers show that
    /// parent's prefix.
    Parent(usize),
}

impl From<Option<usize>> for ShownOn {
    fn from(page: Option<usize>) -> Self {
        page.map_or(ShownOn::Own, ShownOn::Page)
    }
}

/// A story, composed for where it is shown, with other stories' anchored objects wrapping it
/// (`true`) or not.
type Key = (StoryId, ShownOn, bool);

/// The hosts and wrap neighbours already resolved while answering one [`Cache::get_on`], by
/// story, whether other stories wrap it, and depth. A story reached from many others (frames of
/// many stories anchored in it, at several levels) is resolved once instead of once per path to
/// it.
type Resolved = HashMap<(StoryId, bool, usize), Arc<ComposedStory>>;

/// The allocations a signature names, held so their addresses can't be reused while it is kept.
type Keep = (Arc<Story>, Arc<Styles>, Vec<Arc<Item>>, Vec<Arc<Story>>);

struct Entry {
    sig: Vec<usize>,
    _keep: Keep,
    out: Arc<ComposedStory>,
    stamp: u64,
    /// For composing the story again after an edit ([`crate::reuse`]).
    trace: Option<Arc<Trace>>,
}

/// The story an entry was composed from, its composition and that composition's trace.
type Before = (Arc<Story>, Arc<ComposedStory>, Arc<Trace>);

thread_local! {
    /// Index builds running on this thread, by cache and which index (`true`: cross-reference
    /// anchor pages). A composition that asks for an index that is still being built gets an empty
    /// one instead of building it again: the running-header index composes every heading source,
    /// and a source can be wrapped by a story anchored in a story that holds a running header, so
    /// asking again would recurse until the stack ran out.
    static BUILDING: std::cell::RefCell<Vec<(*const Cache, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Marks one of [`BUILDING`]'s entries for as long as the build it belongs to runs.
struct Building((*const Cache, bool));

impl Building {
    /// `None` when that index is already being built for that cache on this thread.
    fn start(cache: &Cache, xrefs: bool) -> Option<Building> {
        let key = (cache as *const Cache, xrefs);
        BUILDING.with(|b| {
            let mut b = b.borrow_mut();
            if b.contains(&key) {
                return None;
            }
            b.push(key);
            Some(Building(key))
        })
    }

    /// Is an index being built for `cache` on this thread?
    fn any(cache: &Cache) -> bool {
        BUILDING.with(|b| b.borrow().iter().any(|k| std::ptr::eq(k.0, cache)))
    }
}

impl Drop for Building {
    fn drop(&mut self) {
        BUILDING.with(|b| b.borrow_mut().retain(|k| *k != self.0));
    }
}

/// How many leading values of a [`signature`] identify the story's own allocation and revision;
/// the rest is everything else the composition was made from.
const STORY_SIG: usize = 2;

impl Entry {
    /// What composing for `sig` can take from this entry: set when only the story itself differs
    /// (an edit of its text or formatting) and the entry's composition left a trace.
    fn before(&self, sig: &[usize]) -> Option<Before> {
        let trace = self.trace.as_ref()?;
        (self.sig.len() == sig.len() && self.sig.get(STORY_SIG..) == sig.get(STORY_SIG..))
            .then(|| (self._keep.0.clone(), self.out.clone(), trace.clone()))
    }
}

#[derive(Default)]
pub struct Cache {
    map: Mutex<(HashMap<Key, Entry>, u64)>,
    /// Running-header index with the document signature it was built for.
    running: Mutex<Option<(u64, Arc<RunningIndex>)>>,
    /// Cross-reference anchor pages with the document signature they were built for.
    xrefs: Mutex<Option<(u64, Arc<crate::xref::XrefIndex>)>>,
    /// List, footnote and endnote starts with the signature and spreads they were built for.
    starts: Mutex<Option<StartsEntry>>,
    /// The composition each story (page-independent key) had before its latest recomposition,
    /// with the story revision it was composed from (repaint only the frames an edit changed).
    previous: Mutex<HashMap<StoryId, (Vec<usize>, Arc<ComposedStory>)>>,
    /// Stories with cross-references composed without an index, as the cross-reference index is
    /// built from them, with the signature and inputs they were composed from.
    plain: Mutex<HashMap<StoryId, (Vec<usize>, Keep, Arc<ComposedStory>)>>,
    /// What each story's cross-references show (see [`Cache::xref_part`]), for the document
    /// signature and chapter label it was worked out for.
    xref_parts: Mutex<(u64, String, HashMap<StoryId, usize>)>,
    /// A cache this one reads without writing to: a composition or index found there for the same
    /// inputs is used, and anything composed is kept here only.
    base: Option<Arc<Cache>>,
    /// Text wrap outlines to edit ([`Cache::wrap_edit_path`]), by item and wrap: those of the items
    /// still in the document (outdated ones are dropped when the map is full).
    wrap_paths: Mutex<HashMap<(ItemId, bool), WrapPathEntry>>,
    /// The size `wrap_paths` may reach before the next scan for outdated outlines: twice what the
    /// last scan kept (at least [`MAX_WRAP_PATHS`]), so a selection of many live items doesn't
    /// rescan on every new key.
    wrap_prune_at: AtomicUsize,
    /// The text variables each story shows ([`crate::vars::var_uses`]), with the story allocation
    /// (held weakly, so its address names no other story while the entry lives) and revision they
    /// were read from. Reading them walks the text of every table cell and note, which a cache hit
    /// must not pay for.
    var_uses: Mutex<HashMap<StoryId, VarUses>>,
}

/// A [`Cache::var_uses`] entry: the story it was read from, that story's revision, and the uses.
type VarUses = (Weak<Story>, u64, Arc<[usize]>);

/// A text wrap outline to edit, with what it was made from: the item's allocation (held, so it
/// can't be edited in place or its address reused), its parent's transform and the document's
/// traced outlines.
struct WrapPathEntry {
    item: Arc<Item>,
    parent: [u64; 6],
    outlines: u64,
    path: Option<Arc<PathData>>,
}

/// How many wrap outlines [`Cache::wrap_edit_path`] holds before it drops those of items that are gone or
/// edited. The outlines of the items still there are kept, so a large selection does not recompute them.
const MAX_WRAP_PATHS: usize = 64;

/// The allocation of the item at `loc`.
fn item_arc<'a>(doc: &'a Document, loc: &ItemLoc) -> Option<&'a Arc<Item>> {
    let mut it = doc.spread(loc.spread)?.items.get(*loc.path.first()?)?;
    for &i in &loc.path[1..] {
        it = it.children().get(i)?;
    }
    Some(it)
}

/// A signature's hash, standing in for it in another story's signature.
fn hash_of(sig: &[usize]) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sig.hash(&mut h);
    h.finish() as usize
}

/// Identity of everything a running header can depend on (stories, spreads, layers, styles,
/// variables).
fn doc_signature(doc: &Document) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // These indexes are built from compositions, including any temporary startup font fallback.
    designcraft_fonts::FontDb::global().system_fonts_cataloged().hash(&mut h);
    for (id, st) in &doc.stories {
        (id.0, Arc::as_ptr(st) as usize, st.rev).hash(&mut h);
    }
    for sp in &doc.spreads {
        (Arc::as_ptr(sp) as usize).hash(&mut h);
    }
    // A layer that starts or stops wrapping text can move text to other pages. Layers change in
    // place: the spreads stay the same allocations.
    for l in &doc.layers {
        (l.id.0, l.wraps_text()).hash(&mut h);
    }
    (Arc::as_ptr(&doc.styles) as usize).hash(&mut h);
    doc.title.hash(&mut h);
    format!("{:?}", doc.text_variables).hash(&mut h);
    // Continue Across Stories changes numbers, and with them where text falls.
    format!("{:?}", doc.settings.lists).hash(&mut h);
    sections_hash(doc).hash(&mut h);
    // The compositions the indexes are built from also depend on these (see `signature`).
    let g = &doc.settings.baseline_grid;
    (doc.font_scope, g.relative_to == designcraft_doc::GridRelative::TopMargin, g.start.to_bits(), g.increment.to_bits()).hash(&mut h);
    outlines_hash(doc).hash(&mut h);
    // Hyphenation moves text between lines and pages: the document's exceptions and the lists
    // Compose Using adds.
    doc.hyphenation_exceptions.hash(&mut h);
    hyphenation_word_lists(doc).hash(&mut h);
    h.finish()
}

/// The Alpha Channel outlines text wraps around: a relink traces a new one while the items and
/// stories stay the same.
fn outlines_hash(doc: &Document) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for o in &doc.alpha_outlines {
        o.serial.hash(&mut h);
    }
    h.finish()
}

/// [`Cache::number_starts`]'s entry. Numbering follows the pages frames sit on and the paragraph
/// styles, so it holds the spreads and styles it was built from: while held, they can't be edited
/// in place (`Arc::make_mut` copies them) or freed and their addresses reused (a drag's previews),
/// so `ptr_eq` means unchanged.
struct StartsEntry {
    sig: u64,
    spreads: Vec<Arc<designcraft_doc::Spread>>,
    styles: Arc<Styles>,
    starts: Arc<NumberStarts>,
}

/// The compose-signature input for the word lists hyphenation reads besides the document's own
/// exceptions: which lists compose (Compose Using) and, when the user dictionaries take part,
/// their exception entries (not their added, removed or ignored words, which hyphenation ignores).
/// Changing either recomposes the story.
fn hyphenation_word_lists(doc: &Document) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let using = doc.settings.compose_using;
    using.hash(&mut h);
    if using != designcraft_doc::ComposeUsing::Document {
        for d in &doc.dictionaries.dictionaries {
            if !d.exceptions.is_empty() {
                d.language.hash(&mut h);
                d.exceptions.hash(&mut h);
            }
        }
    }
    h.finish() as usize
}

/// Where each list that continues across stories and that `sid` numbers starts in it, hashed.
fn list_signature(starts: &NumberStarts, sid: StoryId) -> impl Iterator<Item = usize> + '_ {
    starts.lists_in(sid).map(|l| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        l.hash(&mut h);
        h.finish() as usize
    })
}

/// A neighbour's document-wide numbering (its lists, footnotes and endnotes), which sets how
/// long its text is and so where its wrapping objects sit.
fn numbering_signature(starts: &NumberStarts, story: &Story) -> Vec<usize> {
    let mut sig = vec![usize::MAX - 2];
    if !story.notes.is_empty() {
        sig.push(starts.footnote(story.id) as usize);
    }
    if !story.endnotes.is_empty() {
        sig.push(starts.endnote(story.id) as usize);
    }
    sig.extend(list_signature(starts, story.id));
    sig
}

/// Document-level state a story's text variables depend on.
fn vars_signature(doc: &Document) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{:?}", doc.text_variables).hash(&mut h);
    doc.title.hash(&mut h);
    h.finish() as usize
}

/// Everything page names and section markers are made from.
fn sections_hash(doc: &Document) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    doc.sections.len().hash(&mut h);
    for s in &doc.sections {
        (s.start, s.start_number, s.style as u8, &s.prefix, &s.marker, s.include_prefix).hash(&mut h);
    }
    h.finish()
}

impl Cache {
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty cache that also uses what `base` holds for the same inputs, and never changes
    /// `base`. A reader of an older state of the document composes that state here instead of
    /// replacing the compositions of the current state in `base`.
    pub fn over(base: Arc<Cache>) -> Self {
        Cache { base: Some(base), ..Self::default() }
    }

    /// The cache given to [`Cache::over`].
    pub fn base(&self) -> Option<&Arc<Cache>> {
        self.base.as_ref()
    }

    /// [`crate::wrap_edit_path`] for item `id` (`content`: its placed graphic's wrap), kept while
    /// the item, its parent's transform and the document's traced outlines stay the same: the
    /// canvas draws it on every repaint and the tools look for its points on every pointer move.
    pub fn wrap_edit_path(&self, doc: &Document, id: ItemId, content: bool) -> Option<Arc<PathData>> {
        let loc = doc.find(id)?;
        let item = item_arc(doc, &loc)?;
        let parent_xf = doc.parent_xf(&loc);
        let parent = parent_xf.as_coeffs().map(f64::to_bits);
        let outlines = outlines_hash(doc);
        let key = (id, content);
        {
            let g = self.wrap_paths.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(e) = g.get(&key)
                && Arc::ptr_eq(&e.item, item)
                && e.parent == parent
                && e.outlines == outlines
            {
                return e.path.clone();
            }
        }
        let path = crate::wrap_edit_path(doc, item, parent_xf, content).map(Arc::new);
        let mut g = self.wrap_paths.lock().unwrap_or_else(PoisonError::into_inner);
        if g.len() >= MAX_WRAP_PATHS.max(self.wrap_prune_at.load(Ordering::Relaxed)) && !g.contains_key(&key) {
            // Drop the outlines of items that are gone or edited since; those of the items still
            // there stay, however many are selected.
            g.retain(|(id, _), e| doc.find(*id).and_then(|l| item_arc(doc, &l)).is_some_and(|it| Arc::ptr_eq(it, &e.item)));
            self.wrap_prune_at.store(g.len().saturating_mul(2), Ordering::Relaxed);
        }
        g.insert(key, WrapPathEntry { item: Arc::clone(item), parent, outlines, path: path.clone() });
        path
    }

    /// The composed story, from cache or freshly composed. `page` is the absolute page a
    /// parent-page item is shown on (its page number markers and variables are that page's), or
    /// `None` for a story's own frames. Pages are identified by index, not name: names repeat when
    /// sections restart their numbering.
    pub fn get(&self, doc: &Document, sid: StoryId, page: Option<usize>) -> Arc<ComposedStory> {
        self.get_on(doc, sid, page.into())
    }

    /// [`Cache::get`] for any [`ShownOn`].
    pub fn get_on(&self, doc: &Document, sid: StoryId, on: ShownOn) -> Arc<ComposedStory> {
        self.get_with(doc, sid, on, true, 0, &mut Resolved::new())
    }

    /// [`Cache::get_with`] for a host or a wrap neighbour (shown in its own frames), once per
    /// traversal.
    fn resolve(&self, doc: &Document, sid: StoryId, cross: bool, depth: usize, resolved: &mut Resolved) -> Arc<ComposedStory> {
        if let Some(c) = resolved.get(&(sid, cross, depth)) {
            return c.clone();
        }
        let c = self.get_with(doc, sid, ShownOn::Own, cross, depth, resolved);
        resolved.insert((sid, cross, depth), c.clone());
        c
    }

    /// Where the host story places anchored text frame `fid`, one of story `sid`'s frames; `None` for
    /// a frame on a spread.
    pub fn placement(&self, doc: &Document, sid: StoryId, fid: designcraft_doc::ItemId) -> Option<crate::Placement> {
        let mut resolved = Resolved::new();
        let placed = crate::placed::placements(doc, sid, &mut |host| self.resolve(doc, host, true, 1, &mut resolved));
        placed.into_iter().find_map(|(id, p)| (id == fid).then_some(p))
    }

    /// [`Cache::get_on`], wrapped by other stories' anchored objects only when `cross` is set, for
    /// a story `depth` hosts down from the story asked for.
    fn get_with(&self, doc: &Document, sid: StoryId, on: ShownOn, cross: bool, depth: usize, resolved: &mut Resolved) -> Arc<ComposedStory> {
        let Some(story) = doc.stories.get(&sid) else { return Arc::new(ComposedStory { story: sid, ..Default::default() }) };
        let neighbours = if cross { crate::wrap::neighbours(doc, sid) } else { Vec::new() };
        let Signature { mut sig, keep_items, keep_stories, starts } = composition_signature(
            doc,
            sid,
            story,
            on,
            &neighbours,
            &Sources {
                var_uses: &|sid, st| self.var_uses(sid, st),
                number_starts: &|| self.number_starts(doc),
                xref_part: &|| self.xref_part(doc, sid, story),
                running_part: &|| self.running_index(doc).fingerprint() as usize,
            },
        );
        // Anchored frames compose where their host story places them, so the host is composed
        // first and the placements are part of the signature.
        let placed = if depth < crate::placed::MAX_DEPTH {
            crate::placed::placements(doc, sid, &mut |host| self.resolve(doc, host, true, depth + 1, resolved))
        } else {
            Vec::new()
        };
        for (id, p) in &placed {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (id, p.spread, p.xf.as_coeffs().map(f64::to_bits)).hash(&mut h);
            // The placed spread's pages give the frame its page, side and page rect.
            for pg in doc.spread(p.spread).map_or(&[][..], |sp| &sp.pages[..]) {
                let m = &pg.margins;
                (pg.side as u8, [pg.x, pg.width, pg.height, m.top, m.bottom, m.inside, m.outside].map(f64::to_bits)).hash(&mut h);
            }
            sig.push(h.finish() as usize);
        }
        let key = (sid, on, !neighbours.is_empty());
        let before = {
            let mut g = self.map.lock().unwrap_or_else(PoisonError::into_inner);
            g.1 += 1;
            let stamp = g.1;
            match g.0.get_mut(&key) {
                Some(e) if e.sig == sig => {
                    e.stamp = stamp;
                    return e.out.clone();
                }
                Some(e) => e.before(&sig),
                None => None,
            }
        };
        if let Some(base) = &self.base {
            let g = base.map.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(e) = g.0.get(&key)
                && e.sig == sig
            {
                return e.out.clone();
            }
        }
        let (page_name, page) = shown_page(doc, on);
        let section_marker = page.map(|p| crate::section_marker(doc, p));
        let uses = self.var_uses(sid, story);
        let with_vars = !uses.is_empty();
        let running = crate::vars::uses_running(doc, &uses);
        let with_xrefs = crate::xref::has_xrefs(story);
        // Parent-page items are composed per page: markers show its name, variables need its index.
        let page = page.filter(|_| with_vars);
        let running = running.then(|| self.running_index(doc));
        let others: Vec<Arc<ComposedStory>> = neighbours.iter().map(|n| self.neighbour(doc, *n, depth, resolved)).collect();
        let (out, trace) = crate::wrap::compose_among_traced(
            doc,
            sid,
            &ComposeOptions {
                page_name,
                section_marker,
                page,
                running,
                label: None,
                label_style: None,
                xrefs: with_xrefs.then(|| self.xref_index(doc)),
                placed,
                starts,
                cell: false,
                list_starts: None,
                table_depth: 0,
            },
            &others.iter().map(|o| &**o).collect::<Vec<_>>(),
            before.as_ref().map(|(story, composed, trace)| Reuse { story, composed, trace }),
        );
        let (out, trace) = (Arc::new(out), trace.map(Arc::new));
        // A composition made while an index is being built can hold an empty running value or
        // unresolved cross-references (the index is not finished): keep it out of the cache, so the
        // composition made with the finished index replaces it.
        if Building::any(self) {
            return out;
        }
        let mut g = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = g.1;
        if g.0.len() > 4096 {
            g.0.retain(|_, e| stamp - e.stamp < 64);
        }
        let replaced =
            g.0.insert(key, Entry { sig, _keep: (story.clone(), doc.styles.clone(), keep_items, keep_stories), out: out.clone(), stamp, trace });
        drop(g);
        // Only the composition that is shown (not one made for another story's wrap).
        if key.1 == ShownOn::Own
            && cross
            && let Some(old) = replaced
        {
            self.previous.lock().unwrap_or_else(PoisonError::into_inner).insert(sid, (old.sig, old.out));
        }
        out
    }

    /// What a story's composition is made from, at least as strict as the composition cache's
    /// key: where two documents give equal values the cache would treat the story's inputs as
    /// the same. Not the other way round for a story with cross-references or running headers:
    /// the cache keys those by what they show, which takes the indexes, and this by the whole
    /// document. This neither composes nor changes cache state; a document retains the
    /// allocations whose identities appear in the value, so keep it only along with the document.
    pub fn inputs_of(doc: &Document, sid: StoryId) -> Option<Vec<usize>> {
        let story = doc.stories.get(&sid)?;
        let neighbours = crate::wrap::neighbours(doc, sid);
        let numbering = Cache::new();
        let sources = Sources {
            var_uses: &|_, st| crate::vars::var_uses(st).into(),
            number_starts: &|| numbering.number_starts(doc),
            xref_part: &|| doc_signature(doc) as usize,
            running_part: &|| doc_signature(doc) as usize,
        };
        Some(composition_signature(doc, sid, story, ShownOn::Own, &neighbours, &sources).sig)
    }

    /// The cached composition of `sid` made from exactly this version of `doc` (the current
    /// entry or the one it replaced), without composing anything.
    pub fn composed_for(&self, doc: &Document, sid: StoryId) -> Option<Arc<ComposedStory>> {
        let story = doc.stories.get(&sid)?;
        let (sig, _) = signature(doc, story);
        // Only the geometry/story part of the signature (variables etc. add to it).
        let matches = |s: &[usize]| s.len() >= sig.len() && s[..sig.len()] == sig[..];
        {
            let g = self.map.lock().unwrap_or_else(PoisonError::into_inner);
            for cross in [true, false] {
                if let Some(e) = g.0.get(&(sid, ShownOn::Own, cross))
                    && matches(&e.sig)
                {
                    return Some(e.out.clone());
                }
            }
        }
        let g = self.previous.lock().unwrap_or_else(PoisonError::into_inner);
        g.get(&sid).filter(|(s, _)| matches(s)).map(|(_, c)| c.clone())
    }

    /// Frames whose composed content differs between two compositions of a story.
    pub fn changed_frames(a: &ComposedStory, b: &ComposedStory) -> Vec<designcraft_doc::ItemId> {
        let same_line = |x: &crate::Line, y: &crate::Line| {
            x.range == y.range
                && (x.baseline - y.baseline).abs() < 1e-9
                && (x.x0 - y.x0).abs() < 1e-9
                && (x.end_x - y.end_x).abs() < 1e-9
                && x.glyphs.len() == y.glyphs.len()
                && x.glyphs
                    .iter()
                    .zip(&y.glyphs)
                    .all(|(g, h)| g.face == h.face && g.gid == h.gid && g.style == h.style && (g.x - h.x).abs() < 1e-9 && (g.y - h.y).abs() < 1e-9)
        };
        let mut out = Vec::new();
        for fb in &b.frames {
            let same = a.frame(fb.frame).is_some_and(|fa| {
                fa.lines.len() == fb.lines.len()
                    && fa.lines.iter().zip(&fb.lines).all(|(x, y)| same_line(x, y))
                    && fa.decos == fb.decos
                    && fa.tables.is_empty()
                    && fb.tables.is_empty()
                    && fa.notes.is_empty()
                    && fb.notes.is_empty()
                    && fa.objects.is_empty()
                    && fb.objects.is_empty()
            }) && a.styles == b.styles;
            if !same {
                out.push(fb.frame);
            }
        }
        for fa in &a.frames {
            if b.frame(fa.frame).is_none() {
                out.push(fa.frame);
            }
        }
        out
    }

    /// Story `sid` composed for the wrap of its anchored objects in other stories: without other
    /// stories' anchored objects (no cycles), and outside the cache when it needs the document-wide
    /// indexes (they compose every story).
    fn neighbour(&self, doc: &Document, sid: StoryId, depth: usize, resolved: &mut Resolved) -> Arc<ComposedStory> {
        let indexed = doc.stories.get(&sid).is_some_and(|st| crate::xref::has_xrefs(st) || crate::vars::uses_running(doc, &self.var_uses(sid, st)));
        if indexed {
            Arc::new(crate::wrap::compose_among(doc, sid, &ComposeOptions::default(), &[]))
        } else {
            self.resolve(doc, sid, false, depth, resolved)
        }
    }

    /// The text variables story `sid` (`story`) shows, read again only when the story changed.
    fn var_uses(&self, sid: StoryId, story: &Arc<Story>) -> Arc<[usize]> {
        let read = |cache: &Cache| {
            let g = cache.var_uses.lock().unwrap_or_else(PoisonError::into_inner);
            g.get(&sid).filter(|(of, rev, _)| std::ptr::eq(of.as_ptr(), Arc::as_ptr(story)) && *rev == story.rev).map(|(.., uses)| uses.clone())
        };
        if let Some(uses) = read(self).or_else(|| self.base.as_deref().and_then(read)) {
            return uses;
        }
        let uses: Arc<[usize]> = crate::vars::var_uses(story).into();
        let mut g = self.var_uses.lock().unwrap_or_else(PoisonError::into_inner);
        // One entry per story id; ids of stories no longer in any document go with the rest here.
        if g.len() > 4096 {
            g.clear();
        }
        g.insert(sid, (Arc::downgrade(story), story.rev, uses.clone()));
        uses
    }

    pub fn clear(&self) {
        self.map.lock().unwrap_or_else(PoisonError::into_inner).0.clear();
        self.var_uses.lock().unwrap_or_else(PoisonError::into_inner).clear();
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = None;
        *self.xrefs.lock().unwrap_or_else(PoisonError::into_inner) = None;
        *self.starts.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.plain.lock().unwrap_or_else(PoisonError::into_inner).clear();
        *self.xref_parts.lock().unwrap_or_else(PoisonError::into_inner) = Default::default();
    }

    /// What the cross-references in `story` show: their destinations' values and pages. A story
    /// whose cross-references show the same as before composes the same, so an edit elsewhere
    /// that moves none of its destinations leaves its composition in the cache.
    fn xref_part(&self, doc: &Document, sid: StoryId, story: &Story) -> usize {
        let dsig = doc_signature(doc);
        let chapter = doc.chapter_label();
        // While the index is being built a composition gets an empty one: not kept.
        let building = Building::any(self);
        if !building {
            let g = self.xref_parts.lock().unwrap_or_else(PoisonError::into_inner);
            if g.0 == dsig
                && g.1 == chapter
                && let Some(v) = g.2.get(&sid)
            {
                return *v;
            }
        }
        let index = self.xref_index(doc);
        let v = self.xref_values_part(doc, story, Some(&index));
        if !building {
            let mut g = self.xref_parts.lock().unwrap_or_else(PoisonError::into_inner);
            if g.0 != dsig || g.1 != chapter {
                *g = (dsig, chapter, HashMap::new());
            }
            g.2.insert(sid, v);
        }
        v
    }

    /// The values of the destinations of every cross-reference in `story`, hashed; with `index`
    /// their pages too. Without one it covers what a composition without an index shows of them.
    fn xref_values_part(&self, doc: &Document, story: &Story, index: Option<&crate::xref::XrefIndex>) -> usize {
        use std::hash::{Hash, Hasher};
        let mut targets = Vec::new();
        crate::xref::targets(story, &mut targets);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // The destinations' stories and the numbering that continues across stories, once for all.
        let found = designcraft_doc::generated::XrefTargets::new(doc);
        let starts = std::cell::OnceCell::new();
        for t in targets {
            let values = found.values(t, &|| &**starts.get_or_init(|| self.number_starts(doc)));
            (t, format!("{values:?}"), index.and_then(|i| i.page(t))).hash(&mut h);
        }
        h.finish() as usize
    }

    /// A story with cross-references composed without an index, as [`crate::xref::XrefIndex`]
    /// builds from it. The key holds its destinations' values, which that composition shows (only
    /// their pages need the index). `None` where the composition takes in other stories' layout
    /// (a wrap neighbour, a host that places one of its frames, running headers), which the key
    /// doesn't cover.
    fn plain(&self, doc: &Document, sid: StoryId) -> Option<Arc<ComposedStory>> {
        let story = doc.stories.get(&sid)?;
        if crate::vars::has_running(doc, story)
            || story.frames.iter().any(|f| doc.find(*f).is_none())
            || !crate::wrap::neighbours(doc, sid).is_empty()
        {
            return None;
        }
        let sources = Sources {
            var_uses: &|sid, st| self.var_uses(sid, st),
            number_starts: &|| self.number_starts(doc),
            xref_part: &|| self.xref_values_part(doc, story, None),
            running_part: &|| usize::MAX - 8,
        };
        let Signature { sig, keep_items, keep_stories, .. } = composition_signature(doc, sid, story, ShownOn::Own, &[], &sources);
        if let Some((s, _, out)) = self.plain.lock().unwrap_or_else(PoisonError::into_inner).get(&sid)
            && *s == sig
        {
            return Some(out.clone());
        }
        let out = Arc::new(crate::compose_story(doc, sid, &Default::default()));
        self.plain
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(sid, (sig, (story.clone(), doc.styles.clone(), keep_items, keep_stories), out.clone()));
        Some(out)
    }

    /// Anchor pages for cross-references (rebuilt when the document changes). An empty index while
    /// this one is being built: a composition it needs asked for it again.
    pub fn xref_index(&self, doc: &Document) -> Arc<crate::xref::XrefIndex> {
        let sig = doc_signature(doc);
        if let Some((s, r)) = &*self.xrefs.lock().unwrap_or_else(PoisonError::into_inner)
            && *s == sig
        {
            return r.clone();
        }
        if let Some(base) = &self.base
            && let Some((s, r)) = &*base.xrefs.lock().unwrap_or_else(PoisonError::into_inner)
            && *s == sig
        {
            return r.clone();
        }
        let Some(_building) = Building::start(self, true) else { return Arc::new(crate::xref::XrefIndex::default()) };
        // The stories this build took an index-free composition for: the others' go, so a story
        // that was deleted, or lost its cross-references or anchors, is not held from here on.
        let used = std::cell::RefCell::new(HashSet::new());
        let plain = |sid| {
            let cs = self.plain(doc, sid);
            if cs.is_some() {
                used.borrow_mut().insert(sid);
            }
            cs
        };
        let r = Arc::new(crate::xref::XrefIndex::build_with(doc, &|sid| self.get(doc, sid, None), &plain));
        self.plain.lock().unwrap_or_else(PoisonError::into_inner).retain(|sid, _| used.borrow().contains(sid));
        *self.xrefs.lock().unwrap_or_else(PoisonError::into_inner) = Some((sig, r.clone()));
        r
    }

    /// Where list, footnote and endnote numbering starts in each story (rebuilt when the document
    /// or its numbering options change).
    pub fn number_starts(&self, doc: &Document) -> Arc<NumberStarts> {
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            doc_signature(doc).hash(&mut h);
            format!("{:?}{:?}{:?}", doc.settings.lists, doc.footnote_options, doc.endnote_options).hash(&mut h);
            h.finish()
        };
        if let Some(e) = &*self.starts.lock().unwrap_or_else(PoisonError::into_inner)
            && e.sig == sig
            && Arc::ptr_eq(&e.styles, &doc.styles)
            && e.spreads.len() == doc.spreads.len()
            && e.spreads.iter().zip(&doc.spreads).all(|(a, b)| Arc::ptr_eq(a, b))
        {
            return e.starts.clone();
        }
        let r = Arc::new(doc.number_starts());
        *self.starts.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(StartsEntry { sig, spreads: doc.spreads.clone(), styles: doc.styles.clone(), starts: r.clone() });
        r
    }

    /// The running-header index for `doc` (rebuilt when the document changes). An empty index while
    /// this one is being built: a composition it needs asked for it again.
    pub fn running_index(&self, doc: &Document) -> Arc<RunningIndex> {
        let sig = doc_signature(doc);
        if let Some((s, r)) = &*self.running.lock().unwrap_or_else(PoisonError::into_inner)
            && *s == sig
        {
            return r.clone();
        }
        if let Some(base) = &self.base
            && let Some((s, r)) = &*base.running.lock().unwrap_or_else(PoisonError::into_inner)
            && *s == sig
        {
            return r.clone();
        }
        let Some(_building) = Building::start(self, false) else { return Arc::new(RunningIndex::default()) };
        let r = Arc::new(RunningIndex::build(doc, &|sid| self.get(doc, sid, None)));
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = Some((sig, r.clone()));
        r
    }
}

/// Both halves of `v`'s bits: a 32-bit `usize` (wasm) would drop the high half, where whole
/// numbers keep their differences.
fn bits(v: f64) -> [usize; 2] {
    let b = v.to_bits();
    [(b & 0xffff_ffff) as usize, (b >> 32) as usize]
}

fn signature(doc: &Document, story: &Arc<Story>) -> (Vec<usize>, Vec<Arc<Item>>) {
    // The document's font scope: another document's fonts of the same name set it differently.
    // Sections name the pages under the frames (page-number and section markers).
    let g = &doc.settings.baseline_grid;
    let mut sig = vec![
        Arc::as_ptr(story) as usize,
        story.rev as usize,
        Arc::as_ptr(&doc.styles) as usize,
        sections_hash(doc) as usize,
        doc.font_scope as usize,
        // Capture readiness before composing, not when publishing the entry: a scan finishing
        // in between must not label an earlier fallback composition as catalog-complete.
        usize::from(designcraft_fonts::FontDb::global().system_fonts_cataloged()),
        usize::from(g.relative_to == designcraft_doc::GridRelative::TopMargin),
        outlines_hash(doc) as usize,
    ];
    sig.extend([g.start, g.increment].into_iter().flat_map(bits));
    let mut keep = Vec::new();
    let mut spreads = Vec::new();
    for f in &story.frames {
        let Some(loc) = doc.find(*f) else {
            // Embedded frames live in another story (possibly in a note/cell),
            // so changing their geometry does not change this story's pointer.
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            if let Some(item) = doc.anchored_item(*f) {
                format!("{item:?}").hash(&mut hash);
            }
            sig.push(hash.finish() as usize);
            continue;
        };
        if let Some(sp) = doc.spread(loc.spread) {
            let top = &sp.items[loc.top()];
            sig.push(Arc::as_ptr(top) as usize);
            keep.push(top.clone());
            // Page position matters for page-number markers.
            sig.push(loc.top());
            // The layer the frame is drawn on (its top-level item's) decides whether its anchored
            // objects wrap other stories' text.
            if crate::wrap::has_wrapping_objects(story) {
                sig.push(usize::from(crate::layer_wraps_text(doc, top.layer)));
            }
            if !spreads.contains(&loc.spread) {
                spreads.push(loc.spread);
                // The page under a frame (found by x) gives its grid origin, page rect and side.
                for p in &sp.pages {
                    let m = &p.margins;
                    sig.extend([p.x, p.width, p.height, m.top, m.bottom, m.inside, m.outside].into_iter().flat_map(bits));
                    sig.push(p.side as usize);
                }
                for it in &sp.items {
                    let mut wraps = false;
                    it.walk(&mut |i| wraps |= i.has_wrap());
                    if wraps {
                        sig.push(Arc::as_ptr(it) as usize);
                        // Wrap objects on a hidden layer that suppresses their wrap don't wrap text.
                        sig.push(usize::from(crate::layer_wraps_text(doc, it.layer)));
                        keep.push(it.clone());
                    }
                }
                sig.push(usize::MAX);
            }
        }
    }
    (sig, keep)
}

/// What a story's composition is made from, other than where its anchored frames are placed.
struct Signature {
    sig: Vec<usize>,
    keep_items: Vec<Arc<Item>>,
    keep_stories: Vec<Arc<Story>>,
    /// Numbering that continues across stories, when the story or a neighbour uses it.
    starts: Option<Arc<NumberStarts>>,
}

/// What [`composition_signature`] asks its caller for, each only when the story needs it.
struct Sources<'a> {
    /// The text variables a story shows ([`crate::vars::var_uses`]).
    var_uses: &'a dyn Fn(StoryId, &Arc<Story>) -> Arc<[usize]>,
    /// The document's numbering, when the story or a neighbour continues it.
    number_starts: &'a dyn Fn() -> Arc<NumberStarts>,
    /// What the story's cross-references show, as one value.
    xref_part: &'a dyn Fn() -> usize,
    /// What the story's running headers show, as one value.
    running_part: &'a dyn Fn() -> usize,
}

/// The page-number name a story shown `on` a page reads, and the absolute page for its variables.
fn shown_page(doc: &Document, on: ShownOn) -> (Option<String>, Option<usize>) {
    match on {
        ShownOn::Own => (None, None),
        ShownOn::Page(p) => (Some(doc.page_name(p)), Some(p)),
        ShownOn::Parent(pi) => (doc.parents.get(pi).and_then(|sp| sp.parent.as_ref()).map(|i| i.prefix.clone()), None),
    }
}

/// Every input of a story's composition but where its anchored frames are placed: the cache's key
/// and the engine's comparison ([`Cache::inputs_of`]) share it. Nothing here composes; the cache's
/// own `sources` do, for what a story's cross-references and running headers show (the indexes).
/// `sources` gives what the story takes from the rest of the document.
fn composition_signature(doc: &Document, sid: StoryId, story: &Arc<Story>, on: ShownOn, neighbours: &[StoryId], sources: &Sources) -> Signature {
    let Sources { var_uses, number_starts, xref_part, running_part } = *sources;
    let (mut sig, mut keep_items) = signature(doc, story);
    // Numbering that continues from stories on earlier pages: this story's, and its
    // neighbours' (their numbers move their text, and with it the objects that wrap this one).
    let has_notes = |st: &Story| !st.notes.is_empty() || !st.endnotes.is_empty();
    let starts = (doc.settings.lists.iter().any(|l| l.continue_across_stories)
        || has_notes(story)
        || neighbours.iter().any(|n| doc.stories.get(n).is_some_and(|st| has_notes(st))))
    .then(number_starts);
    let mut keep_stories = Vec::new();
    // A neighbour's signature goes in as its hash, and its items only once each: stories on
    // one spread share its wrapping items, so copying every neighbour's whole signature and
    // items made each entry as large as all of theirs together.
    let mut kept: HashSet<*const Item> = keep_items.iter().map(Arc::as_ptr).collect();
    for n in neighbours {
        if let Some(ns) = doc.stories.get(n) {
            let (s, k) = signature(doc, ns);
            sig.push(usize::MAX - 1);
            sig.push(hash_of(&s));
            if let Some(starts) = &starts {
                sig.push(hash_of(&numbering_signature(starts, ns)));
            }
            if !var_uses(*n, ns).is_empty() {
                sig.extend([doc.page_count(), vars_signature(doc)]);
            }
            keep_items.extend(k.into_iter().filter(|it| kept.insert(Arc::as_ptr(it))));
            keep_stories.push(ns.clone());
        }
    }
    // The key holds the page's index, which a renumbering doesn't change: its name (section
    // start number, style, prefix) is part of the signature.
    let (page_name, page) = shown_page(doc, on);
    let section_marker = page.map(|p| crate::section_marker(doc, p));
    if let Some(name) = &page_name {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (name, &section_marker).hash(&mut h);
        sig.push(h.finish() as usize);
    }
    if story.text.contains(designcraft_doc::story::SECTION_MARKER) {
        // Frames on document pages show their section's marker text.
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        doc.sections.iter().for_each(|s| (s.start, &s.marker).hash(&mut h));
        sig.push(h.finish() as usize);
    }
    let uses = var_uses(sid, story);
    let with_vars = !uses.is_empty();
    let running = crate::vars::uses_running(doc, &uses);
    if with_vars {
        // Variables depend on the page count, title, sections and definitions (and running
        // headers on the whole document).
        sig.extend([doc.page_count(), vars_signature(doc)]);
        if running {
            sig.push(running_part());
        }
    }
    let with_xrefs = crate::xref::has_xrefs(story);
    if with_xrefs {
        // Cross-references show other stories' text and pages: what they show (their
        // destinations' values, paragraph numbers included, and pages), or the whole document
        // where that would need a composition.
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}", doc.xref_formats).hash(&mut h);
        sig.extend([xref_part(), h.finish() as usize]);
    }
    if !story.notes.is_empty() {
        // Footnote numbers continue from earlier stories; layout follows the options.
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}", doc.footnote_options).hash(&mut h);
        let start = starts.as_ref().map_or(doc.footnote_options.start_at, |s| s.footnote(sid));
        sig.extend([start as usize, h.finish() as usize]);
    }
    // Endnote numbers continue from stories on earlier pages.
    if !story.endnotes.is_empty() {
        sig.push(starts.as_ref().map_or(doc.endnote_options.start_at, |s| s.endnote(sid)) as usize);
    }
    // User hyphenation exceptions.
    if !doc.hyphenation_exceptions.is_empty() {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        doc.hyphenation_exceptions.hash(&mut h);
        sig.push(h.finish() as usize);
    }
    sig.push(hyphenation_word_lists(doc));
    // Hidden conditions take their text out of the layout.
    for (i, c) in doc.conditions.iter().enumerate() {
        if !c.visible {
            sig.push(usize::MAX - i);
        }
    }
    // Advanced Type sizes super/subscripts.
    let a = doc.settings.advanced_type;
    sig.extend([a.superscript_size, a.superscript_position, a.subscript_size, a.subscript_position].into_iter().flat_map(bits));
    // Missing glyphs: fallback fonts or the font's box.
    sig.push(usize::from(doc.settings.glyph_fallback));
    // Named lists continue from earlier stories: only the ones this story numbers.
    if let Some(starts) = &starts {
        sig.extend(list_signature(starts, sid));
    }
    Signature { sig, keep_items, keep_stories, starts }
}
