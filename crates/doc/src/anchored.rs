//! Anchored objects (Object › Anchored Object): page items that flow with the text.
//!
//! An anchored object is an [`OBJECT_MARK`] character in a story; [`Story::objects`] holds one
//! [`AnchoredObject`] per mark in text order (like footnotes). The item's geometry is kept with
//! its top-left at the origin; composition places it on the line (inline) or on a line of its
//! own above the line it is anchored in (above line).
//!
//! An anchored text frame (also one in an anchored group, a footnote or a table cell) is in its
//! story's thread like a frame on a page: [`Document::fix_anchored_text_frames`] keeps it so
//! after edits that copy or delete text and frames, and [`Document::adopt_anchored`] gives
//! copies brought into a document stories of their own.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::Document;
use crate::ids::{AssetId, ItemId, StoryId};
use crate::item::Item;
use crate::story::Story;

/// How deep anchored text frames (and footnotes and cells) are followed into each other: the
/// nesting [`Document::check`] accepts.
pub(crate) const NESTING: usize = 64;

/// An anchored object's position in the text.
pub const OBJECT_MARK: char = '\u{E00E}';

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnchorAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum AnchorPosition {
    /// Sits on the baseline like a character, raised by `y_offset`.
    Inline {
        #[serde(default)]
        y_offset: f64,
    },
    /// On its own line above the anchor's line.
    AboveLine {
        #[serde(default)]
        align: AnchorAlign,
        #[serde(default)]
        space_before: f64,
        #[serde(default)]
        space_after: f64,
    },
    /// Custom: placed relative to the frame, column, page margins or page edge (or the anchor
    /// marker / line), taking no space in the text. `object_point` is the point on the object and
    /// `ref_point` the point on the reference area that meet (0–8, row-major), plus the offsets.
    Custom {
        #[serde(default)]
        x_relative: AnchorRelative,
        #[serde(default)]
        y_relative: AnchorRelative,
        #[serde(default)]
        x_offset: f64,
        #[serde(default)]
        y_offset: f64,
        #[serde(default)]
        object_point: u8,
        #[serde(default)]
        ref_point: u8,
        /// Keep Within Top/Bottom Column Boundaries.
        #[serde(default)]
        keep_within_column: bool,
        /// Relative to Spine: the settings describe a left-hand page, and on a right-hand page
        /// the reference point, the object point and the X offset mirror horizontally, so an
        /// object in the outside margin stays in the outside margin.
        #[serde(default)]
        spine_relative: bool,
    },
}

/// What a custom anchored object is positioned against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnchorRelative {
    /// The anchor marker (x) / the anchor's line baseline (y).
    #[default]
    Anchor,
    TextFrame,
    ColumnEdge,
    PageMargin,
    PageEdge,
}

impl Default for AnchorPosition {
    fn default() -> Self {
        AnchorPosition::Inline { y_offset: 0.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnchoredObject {
    /// The item, with its bounds' top-left at the origin of its parent space.
    pub item: Item,
    #[serde(default)]
    pub position: AnchorPosition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption_id: Option<ItemId>,
}

impl AnchoredObject {
    /// Wrap `item`, moving it so its bounds start at the origin.
    pub fn new(mut item: Item, position: AnchorPosition) -> Self {
        let b = item.bounds();
        item.xf = designcraft_geom::Affine::translate((-b.x0, -b.y0)) * item.xf;
        AnchoredObject { item, position, caption_id: None }
    }

    /// Width and height.
    pub fn size(&self) -> (f64, f64) {
        let b = self.item.bounds();
        (b.width(), b.height())
    }
}

impl Default for AnchoredObject {
    /// An empty placeholder (an object mark typed or pasted without its object).
    fn default() -> Self {
        let path = designcraft_geom::shapes::rectangle(designcraft_geom::Rect::new(0.0, 0.0, 0.0, 0.0));
        let item = Item::new(crate::ids::ItemId(0), crate::ids::LayerId(0), crate::item::Shape::Rectangle, path);
        AnchoredObject { item, position: AnchorPosition::default(), caption_id: None }
    }
}

impl Story {
    /// Insert an anchored object at `pos`.
    pub fn insert_object(&mut self, pos: usize, obj: AnchoredObject) {
        self.insert_point::<crate::marks::ObjectKind>(pos, obj);
    }

    /// The anchored object whose mark is at byte `pos`.
    pub fn object_at(&self, pos: usize) -> Option<&AnchoredObject> {
        self.point_at::<crate::marks::ObjectKind>(pos)
    }
}

/// Visit the items anchored in `st`, its footnotes, endnotes and table cells (and theirs, so
/// deep), in order: a story's objects (a group before its items), then its notes and its cells.
fn items(st: &Story, depth: usize, f: &mut dyn FnMut(&Item)) {
    for o in &st.objects {
        o.item.walk(&mut |i| f(i));
    }
    if depth >= NESTING {
        return;
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        items(&n.text, depth + 1, f);
    }
    for t in st.tables.values() {
        for c in &t.cells {
            items(&c.text, depth + 1, f);
        }
    }
}

/// [`items`], mutably (copy-on-write only where items are).
fn items_mut(st: &mut Story, depth: usize, f: &mut dyn FnMut(&mut Item)) {
    for o in &mut st.objects {
        walk_mut(&mut Arc::make_mut(o).item, f);
    }
    if depth >= NESTING {
        return;
    }
    for n in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if has_items(&n.text) {
            items_mut(&mut Arc::make_mut(n).text, depth + 1, f);
        }
    }
    for t in st.tables.values_mut() {
        if t.cells.iter().any(|c| has_items(&c.text)) {
            for c in &mut Arc::make_mut(t).cells {
                items_mut(&mut c.text, depth + 1, f);
            }
        }
    }
}

fn walk_mut(it: &mut Item, f: &mut dyn FnMut(&mut Item)) {
    f(it);
    if let Some(children) = it.children_mut() {
        for c in children {
            walk_mut(Arc::make_mut(c), f);
        }
    }
}

/// Does `st` (or a footnote or cell in it) hold anchored objects?
pub(crate) fn has_items(st: &Story) -> bool {
    if !st.objects.is_empty() {
        return true;
    }
    if st.notes.is_empty() && st.endnotes.is_empty() && st.tables.is_empty() {
        return false;
    }
    let mut todo = vec![st];
    while let Some(s) = todo.pop() {
        if !s.objects.is_empty() {
            return true;
        }
        todo.extend(s.notes.iter().chain(&s.endnotes).map(|n| &n.text));
        todo.extend(s.tables.values().flat_map(|t| t.cells.iter().map(|c| &c.text)));
    }
    false
}

/// Caption ids belong to the copied text scope; targets outside the copy must not survive adoption.
fn remap_adopted_captions(st: &mut Story, ids: &HashMap<ItemId, ItemId>, depth: usize) {
    for obj in &mut st.objects {
        let obj = Arc::make_mut(obj);
        obj.caption_id = obj.caption_id.and_then(|id| ids.get(&id).copied());
    }
    if depth >= NESTING {
        return;
    }
    for note in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        remap_adopted_captions(&mut Arc::make_mut(note).text, ids, depth + 1);
    }
    for table in st.tables.values_mut() {
        for cell in &mut Arc::make_mut(table).cells {
            remap_adopted_captions(&mut cell.text, ids, depth + 1);
        }
    }
}

/// Caption links of the anchored objects in `st`'s table cells, at any depth (cells, and the notes
/// and tables inside them), by item id.
pub(crate) fn captions_in_tables(st: &Story) -> HashMap<ItemId, ItemId> {
    fn scope(st: &Story, out: &mut HashMap<ItemId, ItemId>, depth: usize) {
        out.extend(st.objects.iter().filter_map(|o| Some((o.item.id, o.caption_id?))));
        if depth >= NESTING {
            return;
        }
        for note in st.notes.iter().chain(&st.endnotes) {
            scope(&note.text, out, depth + 1);
        }
        for cell in st.tables.values().flat_map(|t| &t.cells) {
            scope(&cell.text, out, depth + 1);
        }
    }
    let mut out = HashMap::new();
    for cell in st.tables.values().flat_map(|t| &t.cells) {
        scope(&cell.text, &mut out, 1);
    }
    out
}

/// Give the anchored objects in the cells of `st`'s tables `ids` (at any depth) that have no
/// caption link the one `links` names for them.
pub(crate) fn restore_captions_in_tables(st: &mut Story, ids: &HashSet<u64>, links: &HashMap<ItemId, ItemId>) {
    fn scope(st: &mut Story, links: &HashMap<ItemId, ItemId>, depth: usize) {
        for obj in &mut st.objects {
            if obj.caption_id.is_none()
                && let Some(&caption) = links.get(&obj.item.id)
            {
                Arc::make_mut(obj).caption_id = Some(caption);
            }
        }
        if depth >= NESTING {
            return;
        }
        for note in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
            scope(&mut Arc::make_mut(note).text, links, depth + 1);
        }
        for table in st.tables.values_mut() {
            for cell in &mut Arc::make_mut(table).cells {
                scope(&mut cell.text, links, depth + 1);
            }
        }
    }
    for (_, table) in st.tables.iter_mut().filter(|(id, _)| ids.contains(id)) {
        for cell in &mut Arc::make_mut(table).cells {
            scope(&mut cell.text, links, 1);
        }
    }
}

/// Preserve fragment identity before insertion loses the boundary between original and copy.
/// Only targets included in this fragment may remain linked to its graphics.
pub(crate) fn prepare_anchored_fragment(dst: &Story, src: &Story) -> Option<Story> {
    if !has_items(src) {
        return None;
    }
    let mut occupied = HashSet::new();
    items(dst, 0, &mut |item| {
        occupied.insert(item.id);
    });
    let mut ids = HashMap::new();
    items(src, 0, &mut |item| {
        ids.insert(item.id, item.id);
    });
    let mut used = occupied.clone();
    used.extend(ids.keys().copied());
    let mut next = crate::ids::next_local_id(used.iter().map(|id| id.0));
    // Traversal order, rather than hash iteration, keeps the resulting ids deterministic.
    items(src, 0, &mut |item| {
        if occupied.contains(&item.id) && ids.get(&item.id) == Some(&item.id) {
            while used.contains(&ItemId(next)) {
                next = next.checked_add(1).unwrap_or(1);
            }
            ids.insert(item.id, ItemId(next));
            used.insert(ItemId(next));
        }
    });
    let mut fragment = src.clone();
    items_mut(&mut fragment, 0, &mut |item| {
        if let Some(id) = ids.get(&item.id) {
            item.id = *id;
        }
    });
    remap_adopted_captions(&mut fragment, &ids, 0);
    Some(fragment)
}

/// Repair each text scope separately: insertion already separated copied fragments' ids.
fn repair_scope_ids(st: &mut Story, seen: &mut HashSet<ItemId>, next: &mut u64, depth: usize) -> usize {
    let mut copies = HashMap::new();
    let mut ambiguous = HashSet::new();
    let mut changed = 0;
    for obj in &mut st.objects {
        walk_mut(&mut Arc::make_mut(obj).item, &mut |item| {
            let old = item.id;
            if !seen.insert(old) {
                *next = next.saturating_add(1);
                item.id = ItemId(*next);
                seen.insert(item.id);
                changed += 1;
            }
            if copies.insert(old, item.id).is_some() {
                ambiguous.insert(old);
            }
        });
    }
    // Malformed raw payloads have no fragment provenance: never guess an ambiguous target.
    for obj in &mut st.objects {
        let caption = obj.caption_id.filter(|id| !ambiguous.contains(id)).and_then(|id| copies.get(&id).copied());
        if obj.caption_id != caption {
            Arc::make_mut(obj).caption_id = caption;
        }
    }
    if depth >= NESTING {
        return changed;
    }
    for note in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        changed += repair_scope_ids(&mut Arc::make_mut(note).text, seen, next, depth + 1);
    }
    for table in st.tables.values_mut() {
        for cell in &mut Arc::make_mut(table).cells {
            changed += repair_scope_ids(&mut cell.text, seen, next, depth + 1);
        }
    }
    changed
}

/// Find the owning text scope, preserving cache invalidation through all containing stories.
fn anchored_scope_mut(st: &mut Story, id: ItemId, depth: usize) -> Option<&mut Story> {
    st.rev = st.rev.wrapping_add(1);
    if st.objects.iter().any(|obj| obj.item.id == id) {
        return Some(st);
    }
    if depth >= NESTING {
        return None;
    }
    for note in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if let Some(scope) = anchored_scope_mut(&mut Arc::make_mut(note).text, id, depth + 1) {
            return Some(scope);
        }
    }
    for table in st.tables.values_mut() {
        for cell in &mut Arc::make_mut(table).cells {
            if let Some(scope) = anchored_scope_mut(&mut cell.text, id, depth + 1) {
                return Some(scope);
            }
        }
    }
    None
}

impl Document {
    /// Does any story (its footnotes and table cells included) hold anchored objects?
    pub fn has_anchored_items(&self) -> bool {
        self.stories.has_anchored_items()
    }

    /// Owning text of a direct anchored object, including notes, endnotes and table cells.
    /// Group descendants are not independent text anchors.
    pub fn anchored_scope_mut(&mut self, id: ItemId) -> Option<&mut Story> {
        let owner = self.anchored_items().into_iter().find_map(|(owner, item)| (item.id == id).then_some(owner))?;
        anchored_scope_mut(self.story_mut(owner)?, id, 0)
    }

    /// The stories the anchored text frames in `st` show, and the stories shown by the frames
    /// anchored in those: what copied text takes along.
    pub fn anchored_stories(&self, st: &Story) -> BTreeMap<StoryId, Arc<Story>> {
        let mut out = BTreeMap::new();
        let mut todo = Vec::new();
        items(st, 0, &mut |i| todo.extend(i.text_frame().map(|t| (t.story, 1))));
        while let Some((sid, depth)) = todo.pop() {
            if depth > NESTING || out.contains_key(&sid) {
                continue;
            }
            let Some(s) = self.stories.get(&sid) else { continue };
            out.insert(sid, s.clone());
            items(s, 0, &mut |i| todo.extend(i.text_frame().map(|t| (t.story, depth + 1))));
        }
        out
    }

    /// Text copied into this document (from it or another one): give the items anchored in `st`
    /// fresh ids, and each anchored text frame among them a copy of its story from `src` (an
    /// empty story when `src` hasn't it) threaded to the copied frames that show it, copying the
    /// frames anchored in those stories the same way.
    pub fn adopt_anchored(&mut self, st: &mut Story, src: &dyn Fn(StoryId) -> Option<Arc<Story>>) {
        let mut ids = HashMap::new();
        self.adopt(&mut |f| items_mut(st, 0, f), src, None, &mut Vec::new(), &mut HashMap::new(), &mut ids);
        remap_adopted_captions(st, &ids, 0);
    }

    /// [`Document::adopt_anchored`] for text copied from document `src`: the copies of the
    /// stories its anchored text frames show also take the assets they place along from `src`
    /// (or reuse the same file here), since `src`'s asset ids may name other files here.
    pub fn adopt_anchored_from(&mut self, st: &mut Story, src: &Document) {
        let mut ids = HashMap::new();
        self.adopt(&mut |f| items_mut(st, 0, f), &|id| src.stories.get(&id).cloned(), Some(src), &mut Vec::new(), &mut HashMap::new(), &mut ids);
        remap_adopted_captions(st, &ids, 0);
    }

    /// `visit` runs a function on every copied item. `path`: the stories being copied (a frame
    /// showing one of them again gets an empty story, so copies never nest without end).
    /// `assets`: the document the copied stories' assets are in, when it isn't this one.
    /// `copies`: the copy made of each source story in this operation. A story shown by frames in
    /// several copied stories is copied once and threads all their copies, as the original does,
    /// so a graph of shared stories doesn't multiply into exponentially many copies.
    fn adopt(
        &mut self,
        visit: &mut dyn FnMut(&mut dyn FnMut(&mut Item)),
        src: &dyn Fn(StoryId) -> Option<Arc<Story>>,
        assets: Option<&Document>,
        path: &mut Vec<StoryId>,
        copies: &mut HashMap<StoryId, StoryId>,
        ids: &mut HashMap<ItemId, ItemId>,
    ) {
        let mut next = self.id_base();
        let mut frames = Vec::new();
        visit(&mut |i| {
            next = next.saturating_add(1);
            let old = i.id;
            i.id = ItemId(next);
            ids.insert(old, i.id);
            frames.extend(i.text_frame().map(|t| (i.id, t.story)));
        });
        self.next_id = next;
        // The story each copied frame shows: the operation's copy of its story, or an empty one
        // where copying would loop or nest too deep.
        let mut shows: HashMap<ItemId, StoryId> = HashMap::new();
        let mut empty: HashMap<StoryId, StoryId> = HashMap::new();
        for &(fid, old) in &frames {
            let looped = path.contains(&old) || path.len() >= NESTING;
            if let Some(&id) = if looped { empty.get(&old) } else { copies.get(&old) } {
                shows.insert(fid, id);
                continue;
            }
            let id = StoryId(self.alloc());
            shows.insert(fid, id);
            let copy = match src(old) {
                Some(s) if !looped => {
                    copies.insert(old, id);
                    let mut copy = (*s).clone();
                    copy.id = id;
                    copy.frames.clear();
                    if let Some(from) = assets {
                        // The graphics it places, under this document's ids.
                        let mut map = HashMap::new();
                        for a in crate::story_asset_refs(&copy) {
                            let here = self.adopt_asset(from, a).unwrap_or_else(|| AssetId(self.alloc()));
                            if here != a {
                                map.insert(a, here);
                            }
                        }
                        crate::remap_story_assets(&mut copy, &map);
                    }
                    path.push(old);
                    self.adopt(&mut |f| items_mut(&mut copy, 0, f), src, assets, path, copies, ids);
                    remap_adopted_captions(&mut copy, ids, 0);
                    path.pop();
                    copy
                }
                _ => {
                    if looped {
                        empty.insert(old, id);
                    } else {
                        copies.insert(old, id);
                    }
                    Story::new(id)
                }
            };
            self.stories.insert(id, Arc::new(copy));
        }
        visit(&mut |i| {
            if let Some(id) = shows.get(&i.id)
                && let Some(t) = i.text_frame_mut()
            {
                t.story = *id;
            }
        });
        for (fid, _) in frames {
            if let Some(st) = shows.get(&fid).and_then(|id| self.stories.get_mut(id)) {
                Arc::make_mut(st).frames.push(fid);
            }
        }
        for (old, new) in copies.iter() {
            if let (Some(source), Some(copy)) = (src(*old), self.stories.get_mut(new)) {
                let copy = Arc::make_mut(copy);
                let order: HashMap<_, _> = source.frames.iter().enumerate().filter_map(|(i, id)| ids.get(id).map(|new| (*new, i))).collect();
                copy.frames.sort_by_key(|id| order.get(id).copied().unwrap_or(usize::MAX));
            }
        }
    }

    /// Could the edit from `old` to this document have left anchored items for
    /// [`Document::fix_anchored_text_frames`] to repair? Only a story that was added, removed or
    /// changed can: one that holds anchored items whose ids or stories changed, or whose thread
    /// changed (a frame deleted or copied). Typing, formatting and moving frames don't, so the
    /// repair, which walks every story, doesn't run for them. Story by story: unchanged stories
    /// share their allocation.
    pub fn anchored_items_changed_since(&self, old: &Document) -> bool {
        // The anchored items of `st` that the repair looks at: their ids and the stories they show.
        let anchored = |st: &Story| {
            let mut out = Vec::new();
            items(st, 0, &mut |i| out.push((i.id, i.text_frame().map(|t| t.story))));
            out
        };
        let self_has_anchored = self.has_anchored_items();
        self.stories.any_diff(&old.stories, |_, cur, prev| match (cur, prev) {
            (Some(st), Some(before)) => before.frames != st.frames || anchored(before) != anchored(st),
            (Some(st), None) => has_items(st),
            (None, Some(st)) => has_items(st) || self_has_anchored,
            (None, None) => false,
        })
    }

    /// Ids of the items on spreads and parents, and of the items anchored in stories.
    fn live_items(&self) -> HashSet<ItemId> {
        let mut live = HashSet::new();
        for sp in self.spreads.iter().chain(&self.parents) {
            for it in &sp.items {
                it.walk(&mut |i| {
                    live.insert(i.id);
                });
            }
        }
        for st in self.stories.values() {
            items(st, 0, &mut |i| {
                live.insert(i.id);
            });
        }
        live
    }

    /// The stories shown by the text frames on spreads and parents, and by those anchored in stories.
    fn shown_stories(&self) -> HashSet<StoryId> {
        let mut shown = HashSet::new();
        for sp in self.spreads.iter().chain(&self.parents) {
            for it in &sp.items {
                it.walk(&mut |i| shown.extend(i.text_frame().map(|t| t.story)));
            }
        }
        for st in self.stories.values() {
            items(st, 0, &mut |i| shown.extend(i.text_frame().map(|t| t.story)));
        }
        shown
    }

    /// Take the text frames anchored in `gone`, stories just removed from the document, out of
    /// their stories' threads. A story whose last frame went goes too (unless a frame still shows
    /// it), and so on into the frames anchored in that. A frame that is still in the document (its
    /// text was copied elsewhere before the story went) keeps its place in the thread.
    pub(crate) fn leave_anchored_threads(&mut self, mut gone: Vec<Arc<Story>>) {
        // A round that takes no story out of the document is the last, so there are never more
        // rounds than stories.
        while !gone.is_empty() {
            let mut frames = Vec::new();
            for st in gone.drain(..) {
                items(&st, 0, &mut |i| frames.extend(i.text_frame().map(|t| (i.id, t.story))));
            }
            if frames.is_empty() {
                return;
            }
            let (live, shown) = (self.live_items(), self.shown_stories());
            for (fid, sid) in frames {
                if live.contains(&fid) {
                    continue;
                }
                let Some(st) = self.stories.get_mut(&sid) else { continue };
                let st = Arc::make_mut(st);
                st.frames.retain(|f| *f != fid);
                if st.frames.is_empty() && !shown.contains(&sid) {
                    gone.extend(self.stories.remove(&sid));
                }
            }
        }
    }

    /// Keep anchored items valid ([`Document::check`]) after edits that copy or delete text and
    /// frames: an anchored item whose id is taken (text copied in the document) gets a fresh one;
    /// threads lose frames that are gone, and a story whose last frame went goes too (unless a
    /// frame still shows it); an anchored text frame its story doesn't thread is added to the
    /// story when that has no frames left, else gets a copy of it (an empty story when it is
    /// missing). Returns how many items, threads and stories changed.
    pub fn fix_anchored_text_frames(&mut self) -> usize {
        let mut changed = 0;
        // Reserve story-local insertion ids before allocating repair copies. Invalid loaded
        // ids must not poison the allocator (in particular, u64::MAX must not make alloc overflow).
        self.next_id = self.next_id.max(self.live_items().iter().map(|id| id.0).filter(|id| *id <= crate::MAX_NEXT_ID).max().unwrap_or(0));
        // Fresh ids for copies: items on spreads keep theirs, then the first in story order.
        let mut seen = HashSet::new();
        for sp in self.spreads.iter().chain(&self.parents) {
            for it in &sp.items {
                it.walk(&mut |i| {
                    seen.insert(i.id);
                });
            }
        }
        let sids: Vec<StoryId> = self.stories.keys().copied().collect();
        for sid in &sids {
            let Some(st) = self.stories.get(sid) else { continue };
            let mut ids = Vec::new();
            items(st, 0, &mut |i| ids.push(i.id));
            let mut own = HashSet::new();
            if !ids.iter().any(|id| seen.contains(id) || !own.insert(*id)) {
                seen.extend(ids);
                continue;
            }
            let mut next = self.id_base();
            let Some(st) = self.stories.get_mut(sid) else { continue };
            let st = Arc::make_mut(st);
            changed += repair_scope_ids(st, &mut seen, &mut next, 0);
            st.rev = st.rev.wrapping_add(1);
            self.next_id = next;
        }
        // Frames that are gone (deleted with their text or their host's frame) leave their
        // threads; a story left without frames goes with them, and so on into the stories its
        // anchored frames showed.
        let mut live = seen;
        for round in 0..=self.stories.len() {
            if round > 0 {
                live = self.live_items();
            }
            let dangling: Vec<StoryId> =
                self.stories.iter().filter(|(_, st)| st.frames.iter().any(|f| !live.contains(f))).map(|(id, _)| *id).collect();
            if dangling.is_empty() {
                break;
            }
            let shown = self.shown_stories();
            for sid in dangling {
                let Some(st) = self.stories.get_mut(&sid) else { continue };
                let st = Arc::make_mut(st);
                st.frames.retain(|f| live.contains(f));
                changed += 1;
                if st.frames.is_empty() && !shown.contains(&sid) {
                    self.stories.remove(&sid);
                }
            }
        }
        // Anchored text frames their stories don't thread: copies, or frames whose story went.
        let mut frames = Vec::new();
        for (owner, st) in &self.stories {
            items(st, 0, &mut |i| frames.extend(i.text_frame().map(|t| (*owner, i.id, t.story))));
        }
        for (owner, fid, sid) in frames {
            let story = match self.stories.get_mut(&sid) {
                Some(st) if st.frames.contains(&fid) => continue,
                Some(st) if st.frames.is_empty() => {
                    Arc::make_mut(st).frames.push(fid);
                    changed += 1;
                    continue;
                }
                Some(st) => {
                    let mut copy = (**st).clone();
                    let id = StoryId(self.alloc());
                    copy.id = id;
                    // Only the stories the copy reaches, as they are now (copies made for earlier
                    // frames included).
                    let reachable = self.anchored_stories(&copy);
                    let mut ids = HashMap::new();
                    self.adopt(
                        &mut |f| items_mut(&mut copy, 0, f),
                        &|s| reachable.get(&s).cloned(),
                        None,
                        &mut vec![sid],
                        &mut HashMap::new(),
                        &mut ids,
                    );
                    remap_adopted_captions(&mut copy, &ids, 0);
                    copy.frames = vec![fid];
                    self.stories.insert(id, Arc::new(copy));
                    id
                }
                None => {
                    let id = StoryId(self.alloc());
                    let mut st = Story::new(id);
                    st.frames = vec![fid];
                    self.stories.insert(id, Arc::new(st));
                    id
                }
            };
            if let Some(st) = self.stories.get_mut(&owner) {
                let st = Arc::make_mut(st);
                items_mut(st, 0, &mut |i| {
                    if i.id == fid
                        && let Some(t) = i.text_frame_mut()
                    {
                        t.story = story;
                    }
                });
                st.rev = st.rev.wrapping_add(1);
            }
            changed += 1;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use designcraft_geom::Rect;

    use super::*;
    use crate::build::NewDocument;
    use crate::{ParaFormat, SpreadRef};

    /// A document with a text frame (story returned) on its first page.
    fn doc() -> (Document, StoryId) {
        let mut d = Document::new(&NewDocument { pages: 1, ..Default::default() });
        let lid = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(36.0, 36.0, 300.0, 300.0), lid, "Host ", ParaFormat::default()).unwrap();
        (d, sid)
    }

    /// Anchor, at the end of `host`, a text frame showing a new story with `text`.
    fn anchor(d: &mut Document, host: StoryId, text: &str) -> (StoryId, ItemId) {
        let lid = d.default_layer();
        let (fid, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 40.0), lid, text, ParaFormat::default()).unwrap();
        let it = d.item(fid).unwrap().clone();
        d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != fid);
        let h = d.story_mut(host).unwrap();
        let n = h.len();
        h.insert_object(n, AnchoredObject::new(it, AnchorPosition::default()));
        (sid, fid)
    }

    #[test]
    fn a_selected_anchored_text_frame_finds_the_table_of_contents_of_its_story() {
        let (mut d, host) = doc();
        let (toc_story, _) = anchor(&mut d, host, "Contents");
        d.tocs.push(crate::Toc {
            scope: Default::default(),
            idml_include_book_documents: None,
            story: toc_story,
            style: None,
            title: String::new(),
            entries: Vec::new(),
            page_numbers: true,
            title_style: None,
            create_bookmarks: false,
        });
        let sel = |story, index| crate::Selection { anchored: Some(crate::AnchoredSel { story, index, cell: None }), ..Default::default() };
        assert_eq!(d.toc_at(&sel(host, 0)), Some(0));
        assert_eq!(d.toc_at(&sel(host, 1)), None);
        assert_eq!(d.toc_at(&crate::Selection::default()), None);
    }

    #[test]
    fn invalid_fragment_item_ids_cannot_poison_the_document_allocator() {
        let (mut d, sid) = doc();
        let mut object = AnchoredObject::default();
        object.item.id = ItemId(u64::MAX);
        d.story_mut(sid).unwrap().insert_object(0, object);
        d.fix_anchored_text_frames();
        let id = d.alloc();
        assert!(id <= crate::MAX_NEXT_ID);
        assert!(d.check().is_err(), "invalid fragment remains a validation error, never an allocator panic");
    }

    /// Repair duplicate copies independently in body text, footnotes and table-cell scopes.
    #[test]
    fn review2_duplicate_repair_remaps_caption_links_in_their_own_scopes() {
        use crate::{Content, Graphic, Shape, Table};
        let (mut d, sid) = doc();
        let (_, caption) = anchor(&mut d, sid, "Caption");
        let image = ItemId(d.alloc());
        let mut item = Item::new(image, d.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 30.0, 20.0)));
        item.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: AssetId(999),
            size: (30.0, 20.0),
            xf: designcraft_geom::Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        let mut obj = AnchoredObject::new(item, Default::default());
        obj.caption_id = Some(caption);
        d.story_mut(sid).unwrap().insert_object(0, obj);
        d.check().unwrap();
        let source = d.story(sid).unwrap().clone();
        // Include repeated raw copies in the original scope, not just copies in another story.
        for _ in 0..2 {
            let st = d.story_mut(sid).unwrap();
            let end = st.len();
            st.insert_story(end, &source);
        }
        let layer = d.default_layer();
        let (_, target) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 36.0, 600.0, 700.0), layer, "", ParaFormat::default()).unwrap();
        let tid = d.alloc();
        let mut table = Table::new(tid, 1, 1, 0, 0, 200.0);
        table.cells[0].text.insert_story(0, &source);
        let end = table.cells[0].text.len();
        table.cells[0].text.insert_note(end, "", ParaFormat::default());
        Arc::make_mut(&mut table.cells[0].text.notes[0]).text.insert_story(0, &source);
        let st = d.story_mut(target).unwrap();
        st.insert_story(0, &source);
        st.insert_note(st.len(), "", ParaFormat::default());
        Arc::make_mut(&mut st.notes[0]).text.insert_story(0, &source);
        st.insert_table(st.len(), table);
        assert!(d.fix_anchored_text_frames() > 0);
        fn linked(st: &Story) {
            let graphic = st.objects.iter().find(|o| matches!(o.item.content, Content::Graphic(_))).unwrap();
            let caption = st.objects.iter().find(|o| o.item.text_frame().is_some()).unwrap();
            assert_eq!(graphic.caption_id, Some(caption.item.id));
        }
        linked(d.story(sid).unwrap());
        let pairs = &d.story(sid).unwrap().objects;
        assert_eq!(pairs.len(), 6);
        for pair in pairs.as_chunks::<2>().0 {
            assert_eq!(pair[0].caption_id, Some(pair[1].item.id), "each original/copy occurrence keeps its own caption");
        }
        assert_eq!(d.story(sid).unwrap().objects[0].caption_id, Some(caption), "unrelated original link stays unchanged");
        let st = d.story(target).unwrap();
        linked(st);
        linked(&st.notes[0].text);
        let cell = &st.tables[&tid].cells[0];
        linked(&cell.text);
        linked(&cell.text.notes[0].text);
        d.check().unwrap();
        assert_eq!(d.fix_anchored_text_frames(), 0, "repair is idempotent");
    }

    /// A caption aimed at a graphic and a caption claimed twice are different mistakes with different messages.
    #[test]
    fn caption_check_separates_non_text_target_from_duplicate_claim() {
        use crate::{Content, Graphic, Shape};
        let (mut d, sid) = doc();
        anchor(&mut d, sid, "Caption");
        let mut graphics = Vec::new();
        for _ in 0..2 {
            let id = ItemId(d.alloc());
            let mut item = Item::new(id, d.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 30.0, 20.0)));
            item.content = Content::Graphic(Graphic {
                transparency: Default::default(),
                layer_options: None,
                asset: AssetId(999),
                size: (30.0, 20.0),
                xf: designcraft_geom::Affine::IDENTITY,
                clip: None,
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                color: None,
            });
            graphics.push(AnchoredObject::new(item, Default::default()));
        }
        let second = graphics[1].item.id;
        let mut first = graphics[0].clone();
        first.caption_id = Some(second);
        d.story_mut(sid).unwrap().insert_object(0, graphics[1].clone());
        d.story_mut(sid).unwrap().insert_object(0, first);
        let message = match d.check() {
            Err(crate::DocError::Invalid(m)) => m,
            other => panic!("expected an invalid caption, got {other:?}"),
        };
        assert!(message.contains("is not anchored text"), "{message}");

        let (mut d, sid) = doc();
        let (_, text) = anchor(&mut d, sid, "Caption");
        let mut a = graphics[0].clone();
        let mut b = graphics[1].clone();
        a.item.id = ItemId(d.alloc());
        b.item.id = ItemId(d.alloc());
        a.caption_id = Some(text);
        b.caption_id = Some(text);
        d.story_mut(sid).unwrap().insert_object(0, b);
        d.story_mut(sid).unwrap().insert_object(0, a);
        let message = match d.check() {
            Err(crate::DocError::Invalid(m)) => m,
            other => panic!("expected an invalid caption, got {other:?}"),
        };
        assert!(message.contains("claimed by more than one object"), "{message}");
    }

    #[test]
    fn moving_image_or_caption_inside_story_keeps_caption_link() {
        use crate::{Content, Graphic, Shape};
        for move_caption in [false, true] {
            let (mut d, sid) = doc();
            let (_, caption) = anchor(&mut d, sid, "Caption");
            let image = ItemId(d.alloc());
            let mut item =
                Item::new(image, d.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 30.0, 20.0)));
            item.content = Content::Graphic(Graphic {
                layer_options: None,
                asset: AssetId(999),
                size: (30.0, 20.0),
                xf: designcraft_geom::Affine::IDENTITY,
                clip: None,
                auto_fit: Default::default(),
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                transparency: Default::default(),
                color: None,
            });
            let mut obj = AnchoredObject::new(item, Default::default());
            obj.caption_id = Some(caption);
            let st = d.story_mut(sid).unwrap();
            st.insert_object(0, obj);
            let mark = OBJECT_MARK.len_utf8();
            let range = if move_caption { st.len() - mark..st.len() } else { 0..mark };
            let to = if move_caption { 0 } else { st.len() };
            let moved = st.move_text(range.clone(), to);
            assert_ne!(moved, range, "the object mark moved");
            let image_obj = st.objects.iter().find(|o| o.item.id == image).unwrap();
            assert_eq!(image_obj.caption_id, Some(caption));
        }
    }

    #[test]
    fn review4_partial_fragment_before_complete_pair_keeps_caption_identity() {
        for append in [false, true] {
            for linked_partial in [false, true] {
                use crate::{Content, Graphic, Shape};
                let (mut d, sid) = doc();
                let (_, caption) = anchor(&mut d, sid, "Caption");
                let image = ItemId(d.alloc());
                let mut item =
                    Item::new(image, d.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 30.0, 20.0)));
                item.content = Content::Graphic(Graphic {
                    transparency: Default::default(),
                    layer_options: None,
                    asset: AssetId(999),
                    size: (30.0, 20.0),
                    xf: designcraft_geom::Affine::IDENTITY,
                    clip: None,
                    auto_fit: Default::default(),
                    fit_align: 4,
                    crop: [0.0; 4],
                    wrap: Default::default(),
                    fill: Default::default(),
                    color: None,
                });
                let mut obj = AnchoredObject::new(item, Default::default());
                obj.caption_id = Some(caption);
                d.story_mut(sid).unwrap().insert_object(0, obj);
                d.check().unwrap();
                let source = d.story(sid).unwrap().clone();
                let mut partial = source.extract(0..crate::OBJECT_MARK.len_utf8());
                if !linked_partial {
                    Arc::make_mut(&mut partial.objects[0]).caption_id = None;
                }
                let st = d.story_mut(sid).unwrap();
                if append {
                    st.append_story(partial);
                    st.append_story(source.clone());
                } else {
                    st.insert_story(st.len(), &partial);
                    st.insert_story(st.len(), &source);
                }
                d.fix_anchored_text_frames();
                let objects = &d.story(sid).unwrap().objects;
                assert_eq!(objects.len(), 5);
                assert_eq!(objects[0].caption_id, Some(objects[1].item.id));
                assert_eq!(objects[2].caption_id, None, "partial fragment cannot steal another fragment's caption");
                assert_eq!(objects[3].caption_id, Some(objects[4].item.id), "complete fragment keeps its own caption");
                d.check().unwrap();
                assert_eq!(d.fix_anchored_text_frames(), 0);
            }
        }
    }

    /// The stories the anchored text frames show, with their texts.
    fn shown(d: &Document) -> Vec<(StoryId, String)> {
        d.anchored_items().iter().filter_map(|(_, i)| i.text_frame()).map(|t| (t.story, d.story(t.story).unwrap().text.clone())).collect()
    }

    /// Stories shared between layers (two per layer, each anchoring a frame showing each story of
    /// the next layer) are copied once each when their text is copied, and each copy threads the
    /// copied frames that show it, as the original does. Copying them again for every frame that
    /// shows them doubled the work with every layer.
    #[test]
    fn a_graph_of_shared_stories_is_copied_once_per_story() {
        const LAYERS: usize = 12;
        let (mut d, host) = doc();
        let lid = d.default_layer();
        let layers: Vec<[StoryId; 2]> = (0..LAYERS)
            .map(|_| {
                [0, 1].map(|_| {
                    let id = StoryId(d.alloc());
                    d.stories.insert(id, Arc::new(Story::new(id)));
                    id
                })
            })
            .collect();
        // Anchor at the end of `host` a text frame showing `shows`, threaded to it.
        let anchor_showing = |d: &mut Document, host: StoryId, shows: StoryId| {
            let (fid, own) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 40.0), lid, "", ParaFormat::default()).unwrap();
            let mut it = d.item(fid).unwrap().clone();
            d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|i| i.id != fid);
            d.stories.remove(&own);
            it.text_frame_mut().unwrap().story = shows;
            Arc::make_mut(d.stories.get_mut(&shows).unwrap()).frames.push(fid);
            let h = d.story_mut(host).unwrap();
            let n = h.len();
            h.insert_object(n, AnchoredObject::new(it, AnchorPosition::default()));
        };
        for &top in &layers[0] {
            anchor_showing(&mut d, host, top);
        }
        for k in 0..LAYERS - 1 {
            for s in layers[k] {
                for t in layers[k + 1] {
                    anchor_showing(&mut d, s, t);
                }
            }
        }
        let mut copy = d.story(host).unwrap().extract(0..d.story(host).unwrap().len());
        let stories = d.anchored_stories(&copy);
        assert_eq!(stories.len(), 2 * LAYERS);
        let before: HashSet<StoryId> = d.stories.keys().copied().collect();
        d.adopt_anchored(&mut copy, &|id| stories.get(&id).cloned());
        let added: Vec<StoryId> = d.stories.keys().copied().filter(|id| !before.contains(id)).collect();
        assert_eq!(added.len(), 2 * LAYERS, "one copy per story");
        // Below the top layer each copy threads the two copied frames that show it.
        let threads: Vec<usize> = added.iter().map(|id| d.story(*id).unwrap().frames.len()).collect();
        assert_eq!(threads.iter().filter(|&&n| n == 2).count(), 2 * (LAYERS - 1), "{threads:?}");
        assert_eq!(threads.iter().filter(|&&n| n == 1).count(), 2, "{threads:?}");
    }

    /// The repair's trigger: typing in a story with anchored frames (or in theirs) and moving
    /// frames leave nothing to repair; copying text with anchored frames, deleting them with
    /// their text or their host frame, and removing a story they show do.
    #[test]
    fn only_edits_that_copy_or_remove_anchored_items_trigger_the_repair() {
        let (mut d, host) = doc();
        let (inner, _) = anchor(&mut d, host, "Inner ");
        let old = d.clone();
        assert!(!d.anchored_items_changed_since(&old), "nothing changed");
        // Typing in the host and in the anchored frame's story; moving the host frame.
        d.story_mut(host).unwrap().insert(0, "Typed ");
        d.story_mut(inner).unwrap().insert(0, "Typed ");
        let frame = d.story(host).unwrap().frames[0];
        d.item_mut(frame).unwrap().xf = designcraft_geom::Affine::translate((10.0, 0.0));
        assert!(!d.anchored_items_changed_since(&old), "typing and moving");
        d.check().unwrap();
        // Text with the anchored frame copied in the document.
        let mut copied = d.clone();
        let st = copied.story(host).unwrap();
        let slice = st.extract(0..st.len());
        let h = copied.story_mut(host).unwrap();
        let n = h.len();
        h.insert_story(n, &slice);
        assert!(copied.anchored_items_changed_since(&d), "copied");
        // Deleted with its text, or with the story it is anchored in.
        let mut deleted = d.clone();
        let h = deleted.story_mut(host).unwrap();
        let n = h.len();
        h.delete(0..n);
        assert!(deleted.anchored_items_changed_since(&d), "deleted with its text");
        let mut gone = d.clone();
        gone.stories.remove(&host);
        assert!(gone.anchored_items_changed_since(&d), "deleted with its host's story");
        // The story it shows removed: the frame needs one.
        let mut lost = d.clone();
        lost.stories.remove(&inner);
        assert!(lost.anchored_items_changed_since(&d), "its story removed");
        // An ordinary text frame added, or text typed in a document without anchored items.
        let (mut plain, sid) = doc();
        let before = plain.clone();
        plain.story_mut(sid).unwrap().insert(0, "Typed ");
        let lid = plain.default_layer();
        plain.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 100.0, 40.0), lid, "New", ParaFormat::default()).unwrap();
        assert!(!plain.anchored_items_changed_since(&before));
    }

    #[test]
    fn copied_anchored_text_frames_get_stories_of_their_own() {
        let (mut d, host) = doc();
        let (inner, _) = anchor(&mut d, host, "Inner ");
        anchor(&mut d, inner, "Deeper");
        d.check().unwrap();
        assert_eq!(d.fix_anchored_text_frames(), 0);
        // Text copied in the document: the same anchored frames twice.
        let copy = d.story(host).unwrap().extract(0..d.story(host).unwrap().len());
        let h = d.story_mut(host).unwrap();
        let n = h.len();
        h.insert_story(n, &copy);
        assert!(d.check().is_err());
        assert!(d.fix_anchored_text_frames() > 0);
        d.check().unwrap();
        let shown = shown(&d);
        assert_eq!(shown.len(), 4, "{shown:?}");
        assert_eq!(shown.iter().map(|(s, _)| *s).collect::<HashSet<_>>().len(), 4, "a story of its own each");
        assert_eq!(shown.iter().filter(|(_, t)| t == "Deeper").count(), 2, "{shown:?}");
        assert_eq!(shown.iter().filter(|(_, t)| t.starts_with("Inner ")).count(), 2, "{shown:?}");
    }

    /// The repair bumps the revisions of the stories it changes; a revision at its maximum wraps
    /// around instead of overflowing.
    #[test]
    fn the_repair_wraps_story_revisions_at_their_maximum() {
        let (mut d, host) = doc();
        anchor(&mut d, host, "Inner ");
        let copy = d.story(host).unwrap().extract(0..d.story(host).unwrap().len());
        let h = d.story_mut(host).unwrap();
        let n = h.len();
        h.insert_story(n, &copy);
        Arc::make_mut(d.stories.get_mut(&host).unwrap()).rev = u64::MAX;
        assert!(d.fix_anchored_text_frames() > 0);
        d.check().unwrap();
        assert_ne!(d.story(host).unwrap().rev, u64::MAX);
    }

    #[test]
    fn deleted_anchored_text_frames_take_their_stories_along() {
        // With the text they are anchored in.
        let (mut d, host) = doc();
        let (inner, _) = anchor(&mut d, host, "Inner ");
        let (deeper, _) = anchor(&mut d, inner, "Deeper");
        let h = d.story_mut(host).unwrap();
        let n = h.len();
        h.delete(0..n);
        assert!(d.check().is_err());
        d.fix_anchored_text_frames();
        d.check().unwrap();
        assert!(d.story(inner).is_none() && d.story(deeper).is_none());
        // With the frame they are anchored in.
        let (mut d, host) = doc();
        let (inner, _) = anchor(&mut d, host, "Inner ");
        let frame = d.story(host).unwrap().frames[0];
        d.remove_item(frame).unwrap();
        assert!(d.check().is_err());
        d.fix_anchored_text_frames();
        d.check().unwrap();
        assert!(d.story(inner).is_none());
        // An unplaced story stays.
        let (mut d, _) = doc();
        let sid = StoryId(d.alloc());
        d.stories.insert(sid, Arc::new(Story::new(sid)));
        assert_eq!(d.fix_anchored_text_frames(), 0);
        assert!(d.story(sid).is_some());
    }

    /// Giving the frame a text is in other contents takes the text frames anchored in that text out
    /// of their threads, however deep, as the repair does once the frame is deleted. A story that
    /// runs on into another frame stays with that frame.
    #[test]
    fn a_text_frame_given_other_contents_leaves_no_anchored_frame_to_repair() {
        let (mut d, host) = doc();
        let (inner, _) = anchor(&mut d, host, "Inner ");
        let (deeper, _) = anchor(&mut d, inner, "Deeper");
        let (shared, _) = anchor(&mut d, inner, "Runs on");
        let lid = d.default_layer();
        let (page, own) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 36.0, 600.0, 300.0), lid, "", ParaFormat::default()).unwrap();
        d.stories.remove(&own);
        d.item_mut(page).and_then(Item::text_frame_mut).unwrap().story = shared;
        d.story_mut(shared).unwrap().frames.push(page);
        d.check().unwrap();
        let frame = d.story(host).unwrap().frames[0];

        let mut repaired = d.clone();
        repaired.remove_item(frame).unwrap();
        assert!(repaired.fix_anchored_text_frames() > 0);
        d.replace_content(frame, crate::Content::Unassigned).unwrap();
        d.check().unwrap();
        assert_eq!(d.stories, repaired.stories);
        assert_eq!(d.fix_anchored_text_frames(), 0, "nothing is left to repair");
        assert!(d.story(inner).is_none() && d.story(deeper).is_none());
        assert_eq!(d.story(shared).unwrap().frames, vec![page]);
    }

    /// Text copied out of a frame that is then given other contents has the original's anchored
    /// frames, under the same ids: they stay in their stories' threads for the copy.
    #[test]
    fn text_copied_before_its_frame_is_given_other_contents_keeps_its_anchored_text() {
        let (mut d, host) = doc();
        anchor(&mut d, host, "Inner");
        let before = shown(&d);
        let copy = d.story(host).unwrap().extract(0..d.story(host).unwrap().len());
        let lid = d.default_layer();
        let (_, target) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(320.0, 36.0, 600.0, 300.0), lid, "", ParaFormat::default()).unwrap();
        d.story_mut(target).unwrap().insert_story(0, &copy);
        let frame = d.story(host).unwrap().frames[0];
        d.replace_content(frame, crate::Content::Unassigned).unwrap();
        d.check().unwrap();
        assert_eq!(shown(&d), before);
    }

    #[test]
    fn anchored_text_frames_without_their_stories_get_one() {
        // Missing: an empty story of its own.
        let (mut d, host) = doc();
        let (inner, fid) = anchor(&mut d, host, "Inner");
        d.stories.remove(&inner);
        assert!(d.check().is_err());
        d.fix_anchored_text_frames();
        d.check().unwrap();
        let t = d.anchored_item(fid).unwrap().text_frame().unwrap().story;
        assert!(d.story(t).unwrap().text.is_empty());
        // Without frames (its frame was cut and pasted back): threaded to it again.
        let (mut d, host) = doc();
        let (inner, fid) = anchor(&mut d, host, "Inner");
        Arc::make_mut(d.stories.get_mut(&inner).unwrap()).frames.clear();
        d.fix_anchored_text_frames();
        d.check().unwrap();
        assert_eq!(d.story(inner).unwrap().frames, vec![fid]);
    }

    #[test]
    fn an_anchored_text_frame_copied_into_its_own_story_does_not_show_itself() {
        let (mut d, host) = doc();
        let (inner, _) = anchor(&mut d, host, "Inner ");
        let obj = (*d.story(host).unwrap().objects[0]).clone();
        let st = d.story_mut(inner).unwrap();
        let n = st.len();
        st.insert_object(n, obj);
        assert!(d.check().is_err());
        d.fix_anchored_text_frames();
        d.check().unwrap();
    }

    /// Text copied from another document takes along the graphics placed in the stories its
    /// anchored text frames show: the graphic keeps its own file (a.pdf), though its asset id
    /// names another file (b.pdf) in the target document.
    #[test]
    fn adopted_stories_take_their_graphics_along_from_another_document() {
        use crate::{Asset, Content, Graphic, Shape};
        let pdf = |id: AssetId, name: &str| Asset {
            id,
            name: name.into(),
            mime: "application/pdf".into(),
            data: crate::AssetData::embedded(format!("%PDF-1.7 {name}").into_bytes()),
            ..Default::default()
        };
        let (mut a, host) = doc();
        let (inner, _) = anchor(&mut a, host, "Inner ");
        let aid = AssetId(a.alloc());
        a.assets.insert(aid, Arc::new(pdf(aid, "a.pdf")));
        let mut g =
            Item::new(ItemId(a.alloc()), a.default_layer(), Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 20.0)));
        g.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: aid,
            size: (20.0, 20.0),
            xf: designcraft_geom::Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        let st = a.story_mut(inner).unwrap();
        let n = st.len();
        st.insert_object(n, AnchoredObject::new(g, AnchorPosition::default()));
        a.check().unwrap();
        // The target document has b.pdf under the same id (allocated there too).
        let (mut b, target) = doc();
        while b.alloc() < aid.0 {}
        b.assets.insert(aid, Arc::new(pdf(aid, "b.pdf")));
        let src = a.story(host).unwrap();
        let mut slice = src.extract(0..src.len());
        b.adopt_anchored_from(&mut slice, &a);
        let t = b.story_mut(target).unwrap();
        let n = t.len();
        t.insert_story(n, &slice);
        b.check().unwrap();
        let placed: Vec<String> = b
            .anchored_items()
            .iter()
            .filter_map(|(_, i)| i.graphic())
            .map(|g| b.assets.get(&g.asset).map_or_else(|| "missing".to_string(), |a| a.name.clone()))
            .collect();
        assert_eq!(placed, ["a.pdf"], "the copied story's graphic places its own file");
        assert_eq!(b.assets.get(&aid).map(|a| a.name.as_str()), Some("b.pdf"), "the target's own asset is left alone");
    }

    #[test]
    fn adopted_text_brings_copies_of_its_anchored_stories() {
        let (mut a, host) = doc();
        let (inner, _) = anchor(&mut a, host, "Inner ");
        anchor(&mut a, inner, "Deeper");
        // Another document, whose ids are the same as the first one's.
        let (mut b, target) = doc();
        let (other, _) = anchor(&mut b, target, "Other");
        assert!(b.story(inner).is_some(), "ids collide");
        let src = a.story(host).unwrap();
        let mut slice = src.extract(0..src.len());
        let stories = a.anchored_stories(&slice);
        assert_eq!(stories.len(), 2);
        b.adopt_anchored(&mut slice, &|id| stories.get(&id).cloned());
        let t = b.story_mut(target).unwrap();
        let n = t.len();
        t.insert_story(n, &slice);
        b.check().unwrap();
        let mut texts: Vec<String> = shown(&b).into_iter().map(|(_, t)| t).collect();
        texts.sort();
        assert_eq!(texts, ["Deeper", "Inner \u{E00E}", "Other"]);
        assert_eq!(b.story(other).unwrap().text, "Other");
    }
}
