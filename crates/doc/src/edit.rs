//! Locating and editing items, threading, and story management.

use std::sync::Arc;

use designcraft_geom::{Affine, Point, Rect, shapes};
use serde::{Deserialize, Serialize};

use crate::ids::{ItemId, LayerId, StoryId};
use crate::item::{Content, Item, Shape, TextFrame, TextFrameOptions};
use crate::page::Spread;
use crate::story::{CharRun, ParaFormat, Story};
use crate::{DocError, Document, Result};

/// Which spread list an item lives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "index")]
pub enum SpreadRef {
    Doc(usize),
    Parent(usize),
}

/// Indices from `spread.items` down through nested groups.
pub type ItemPath = Vec<usize>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemLoc {
    pub spread: SpreadRef,
    pub path: ItemPath,
}

/// A gap between adjacent items (or between an item and the page edge) on a spread.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    /// True for a vertical gap (between left and right neighbours, moving along X);
    /// false for a horizontal gap (between top and bottom neighbours, moving along Y).
    pub vertical: bool,
    /// Leading edge of the gap along its movement axis.
    pub a: f64,
    /// Trailing edge of the gap along its movement axis.
    pub z: f64,
    /// Leading edge of the gap along the perpendicular axis (spread coordinates).
    pub cross_lo: f64,
    /// Trailing edge of the gap along the perpendicular axis (spread coordinates).
    pub cross_hi: f64,
    /// Items ending at `a` that resize when the gap moves.
    pub before: Vec<ItemId>,
    /// Items starting at `z` that resize when the gap moves.
    pub after: Vec<ItemId>,
}

impl Gap {
    /// The highlighted gap rectangle in spread coordinates.
    pub fn rect(&self) -> Rect {
        if self.vertical { Rect::new(self.a, self.cross_lo, self.z, self.cross_hi) } else { Rect::new(self.cross_lo, self.a, self.cross_hi, self.z) }
    }

    /// Joint `(min_delta, max_delta)` range along the gap's axis so every scaled item keeps at
    /// least a 1 pt span (or its current span if already narrower) and aligned edges stay aligned.
    /// Zero-span targets (such as a vertical line on a vertical gap) translate rather than scale
    /// and impose no minimum-size clamp.
    pub fn delta_bounds(&self, doc: &Document) -> (f64, f64) {
        let mut min_delta = f64::NEG_INFINITY;
        for id in &self.before {
            if let Some(it) = doc.item(*id) {
                let b = it.bounds();
                let span = if self.vertical { b.width() } else { b.height() };
                if span <= 1e-9 {
                    continue;
                }
                let limit = if self.vertical { b.x0 + 1.0 - b.x1 } else { b.y0 + 1.0 - b.y1 };
                if limit.is_finite() {
                    min_delta = min_delta.max(limit.min(0.0));
                }
            }
        }
        let mut max_delta = f64::INFINITY;
        for id in &self.after {
            if let Some(it) = doc.item(*id) {
                let b = it.bounds();
                let span = if self.vertical { b.width() } else { b.height() };
                if span <= 1e-9 {
                    continue;
                }
                let limit = if self.vertical { b.x1 - 1.0 - b.x0 } else { b.y1 - 1.0 - b.y0 };
                if limit.is_finite() {
                    max_delta = max_delta.min(limit.max(0.0));
                }
            }
        }
        (min_delta, max_delta)
    }
}

impl ItemLoc {
    /// Top-level index in the spread.
    pub fn top(&self) -> usize {
        self.path[0]
    }
}

fn find_in(items: &[Arc<Item>], id: ItemId, path: &mut ItemPath) -> bool {
    for (i, it) in items.iter().enumerate() {
        path.push(i);
        if it.id == id || find_in(it.children(), id, path) {
            return true;
        }
        path.pop();
    }
    false
}

impl Document {
    pub fn spread(&self, r: SpreadRef) -> Option<&Spread> {
        match r {
            SpreadRef::Doc(i) => self.spreads.get(i).map(|s| &**s),
            SpreadRef::Parent(i) => self.parents.get(i).map(|s| &**s),
        }
    }

    pub fn spread_mut(&mut self, r: SpreadRef) -> Option<&mut Spread> {
        match r {
            SpreadRef::Doc(i) => self.spreads.get_mut(i).map(Arc::make_mut),
            SpreadRef::Parent(i) => self.parents.get_mut(i).map(Arc::make_mut),
        }
    }

    /// Where the rulers of spread `r` start before the zero point moves them, for something at
    /// spread x `x` (a page origin is the page there, or the nearest page): spread coordinates.
    pub fn ruler_base(&self, r: SpreadRef, x: f64) -> Option<Point> {
        let sp = self.spread(r)?;
        let b = sp.bounds();
        Some(match self.settings.ruler_origin {
            crate::RulerOrigin::Spread => Point::new(b.x0, b.y0),
            crate::RulerOrigin::Spine => Point::new(sp.spine_x(), b.y0),
            crate::RulerOrigin::Page => {
                let pg = sp.pages.get(sp.page_at_x(x)?)?;
                Point::new(pg.x, b.y0)
            }
        })
    }

    /// Where the rulers and X/Y fields of spread `r` measure from, for something at spread x
    /// `x`: the ruler origin moved by the document's zero point.
    pub fn ruler_origin(&self, r: SpreadRef, x: f64) -> Option<Point> {
        let o = self.ruler_base(r, x)?;
        let [zx, zy] = self.zero_point();
        Some(Point::new(o.x + zx, o.y + zy))
    }

    /// The horizontal ruler of spread `r` in pieces `(from x, to x, base)`, spread coordinates,
    /// covering every x: one piece, or one per page for a page origin.
    pub fn ruler_pieces(&self, r: SpreadRef) -> Vec<(f64, f64, Point)> {
        let Some(sp) = self.spread(r) else {
            return Vec::new();
        };
        if self.settings.ruler_origin != crate::RulerOrigin::Page || sp.pages.len() < 2 {
            return self.ruler_base(r, 0.0).map(|o| (f64::NEG_INFINITY, f64::INFINITY, o)).into_iter().collect();
        }
        let mut pages: Vec<&crate::Page> = sp.pages.iter().collect();
        pages.sort_by(|a, b| a.x.total_cmp(&b.x));
        let y = sp.bounds().y0;
        pages
            .iter()
            .enumerate()
            .map(|(i, pg)| {
                let from = if i == 0 { f64::NEG_INFINITY } else { pg.x };
                let to = pages.get(i + 1).map_or(f64::INFINITY, |next| next.x);
                (from, to, Point::new(pg.x, y))
            })
            .collect()
    }

    /// The document's zero point, kept on the pasteboard (a file may hold any numbers).
    pub fn zero_point(&self) -> [f64; 2] {
        self.clamp_zero_point(self.settings.zero_point).unwrap_or([0.0, 0.0])
    }

    /// `p` (a zero point) kept on the pasteboard around the largest spread, the area the canvas
    /// shows; `None` when it isn't a finite point.
    pub fn clamp_zero_point(&self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let (w, h) = self
            .spreads
            .iter()
            .chain(&self.parents)
            .map(|sp| sp.bounds())
            .fold((0.0_f64, 0.0_f64), |(w, h), b| (w.max(b.width()), h.max(b.height())));
        let finite = |v: f64| if v.is_finite() { v.max(0.0) } else { 0.0 };
        let (px, py) = (finite(self.settings.pasteboard.0), finite(self.settings.pasteboard.1));
        // From any ruler origin (a spine or a page can be at the spread's right edge).
        let side = px.max(w);
        Some([x.clamp(-(w + side), w + side), y.clamp(-py, h + py)])
    }

    /// All spread refs: document spreads then parents.
    pub fn spread_refs(&self) -> impl Iterator<Item = SpreadRef> {
        (0..self.spreads.len()).map(SpreadRef::Doc).chain((0..self.parents.len()).map(SpreadRef::Parent))
    }

    pub fn find(&self, id: ItemId) -> Option<ItemLoc> {
        for r in self.spread_refs() {
            let mut path = Vec::new();
            for (i, it) in self.spread(r)?.items.iter().enumerate() {
                path.push(i);
                if it.id == id || find_in(it.children(), id, &mut path) {
                    return Some(ItemLoc { spread: r, path });
                }
                path.pop();
            }
        }
        None
    }

    pub fn item_at(&self, loc: &ItemLoc) -> Option<&Item> {
        let sp = self.spread(loc.spread)?;
        let mut it: &Item = sp.items.get(*loc.path.first()?)?;
        for &i in &loc.path[1..] {
            it = it.children().get(i)?;
        }
        Some(it)
    }

    pub fn item(&self, id: ItemId) -> Option<&Item> {
        self.item_at(&self.find(id)?)
    }

    /// Items embedded in stories (including footnotes and table cells), with their
    /// owning top-level story. Does not follow text-frame references between stories.
    pub fn anchored_items(&self) -> Vec<(StoryId, &Item)> {
        let mut out = Vec::new();
        let mut stories: Vec<_> = self.stories.iter().map(|(id, story)| (*id, story.as_ref())).collect();
        while let Some((owner, story)) = stories.pop() {
            stories.extend(story.notes.iter().chain(&story.endnotes).map(|n| (owner, &n.text)));
            stories.extend(story.tables.values().flat_map(|t| t.cells.iter().map(|c| (owner, &c.text))));
            let mut items: Vec<&Item> = story.objects.iter().map(|o| &o.item).collect();
            while let Some(item) = items.pop() {
                out.push((owner, item));
                items.extend(item.children().iter().map(AsRef::as_ref));
            }
        }
        out
    }

    /// An embedded item is not a spread selection location (`find`).
    pub fn anchored_item(&self, id: ItemId) -> Option<&Item> {
        self.anchored_items().into_iter().find_map(|(_, item)| (item.id == id).then_some(item))
    }

    pub fn item_mut_at(&mut self, loc: &ItemLoc) -> Option<&mut Item> {
        let sp = self.spread_mut(loc.spread)?;
        let mut it: &mut Item = Arc::make_mut(sp.items.get_mut(*loc.path.first()?)?);
        for &i in &loc.path[1..] {
            it = Arc::make_mut(it.children_mut()?.get_mut(i)?);
        }
        Some(it)
    }

    pub fn item_mut(&mut self, id: ItemId) -> Option<&mut Item> {
        let loc = self.find(id)?;
        self.item_mut_at(&loc)
    }

    /// The top-level item (group root) containing `id`.
    pub fn top_level_of(&self, id: ItemId) -> Option<ItemId> {
        let loc = self.find(id)?;
        Some(self.spread(loc.spread)?.items[loc.top()].id)
    }

    /// Spread-space transform of the parent group chain of the item at `loc` (identity at top level).
    pub fn parent_xf(&self, loc: &ItemLoc) -> designcraft_geom::Affine {
        let mut xf = designcraft_geom::Affine::IDENTITY;
        let ancestors = &loc.path[..loc.path.len().saturating_sub(1)];
        if let (Some(sp), Some((&first, rest))) = (self.spread(loc.spread), ancestors.split_first())
            && let Some(top) = sp.items.get(first)
        {
            xf *= top.xf;
            let mut items = top.children();
            for &i in rest {
                let Some(it) = items.get(i) else { break };
                xf *= it.xf;
                items = it.children();
            }
        }
        xf
    }

    /// Insert an item into a spread at `index` (None = front).
    pub fn insert_item(&mut self, r: SpreadRef, item: Item, index: Option<usize>) -> Result<ItemId> {
        let id = item.id;
        let sp = self.spread_mut(r).ok_or_else(|| DocError::Invalid(format!("no spread {r:?}")))?;
        match index {
            None => sp.items.push(Arc::new(item)),
            Some(i) => {
                let i = i.min(sp.items.len());
                sp.items.insert(i, Arc::new(item));
            }
        }
        Ok(id)
    }

    /// Remove an item (and its descendants) from its spread or group, leaving text frames in
    /// their stories' threads. Anchoring a text frame needs its story to stay threaded to it
    /// after the frame is no longer a spread item. A state of a multi-state object takes its
    /// state name with it, and the shown state stays on the same child where that child is left.
    pub fn take_item(&mut self, id: ItemId) -> Result<Arc<Item>> {
        let loc = self.find(id).ok_or(DocError::NoItem(id))?;
        let sp = self.spread_mut(loc.spread).ok_or(DocError::NoItem(id))?;
        if loc.path.len() == 1 {
            return Ok(sp.items.remove(loc.path[0]));
        }
        let mut it: &mut Item = Arc::make_mut(&mut sp.items[loc.path[0]]);
        for &i in &loc.path[1..loc.path.len() - 1] {
            it = Arc::make_mut(&mut it.children_mut().ok_or(DocError::NoItem(id))?[i]);
        }
        let last = *loc.path.last().ok_or(DocError::NoItem(id))?;
        let taken = it.children_mut().ok_or(DocError::NoItem(id))?.remove(last);
        if last < it.states.len() {
            it.states.remove(last);
            if it.active_state > last || it.active_state >= it.states.len() {
                it.active_state = it.active_state.saturating_sub(1);
            }
        }
        Ok(taken)
    }

    /// Remove an item (and its descendants) from the document. Text frames leave their threads;
    /// stories that lose their last frame are deleted.
    pub fn remove_item(&mut self, id: ItemId) -> Result<Arc<Item>> {
        let removed = self.take_item(id)?;
        let mut frames = Vec::new();
        removed.walk(&mut |i| {
            if let Some(t) = i.text_frame() {
                frames.push((i.id, t.story));
            }
        });
        for (fid, sid) in frames {
            let empty = {
                let st = self.story_mut(sid).ok_or(DocError::NoStory(sid))?;
                st.frames.retain(|f| *f != fid);
                st.frames.is_empty()
            };
            if empty {
                self.stories.remove(&sid);
            }
        }
        Ok(removed)
    }

    /// The column direction a new story starts with: right to left in a document whose binding is
    /// right to left (Document Setup), else left to right. Stories already made keep theirs.
    pub fn new_story_direction(&self) -> crate::TextDirection {
        if self.settings.right_to_left_binding { crate::TextDirection::RightToLeft } else { crate::TextDirection::LeftToRight }
    }

    /// Create a text frame with a new (or given) story at `rect` on spread `r`.
    pub fn add_text_frame(&mut self, r: SpreadRef, rect: Rect, layer: LayerId, text: &str, para: ParaFormat) -> Result<(ItemId, StoryId)> {
        let id = ItemId(self.alloc());
        let sid = StoryId(self.alloc());
        let mut story = Story::with_text(sid, text, para);
        story.direction = self.new_story_direction();
        story.frames.push(id);
        self.stories.insert(sid, Arc::new(story));
        let mut item = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(rect));
        item.object_style = self.styles.default_text_frame.clone();
        item.content = Content::Text(TextFrame { story: sid, options: TextFrameOptions::default() });
        // Applied once the frame holds its text, so the style's Text Frame General Options apply too.
        if let Some(os) = self.styles.object_style(&self.styles.default_text_frame) {
            os.apply_to(&mut item);
        }
        self.insert_item(r, item, None)?;
        Ok((id, sid))
    }

    /// Thread `from` → `to`: `to` joins `from`'s story right after `from` (between `from` and the
    /// frame that followed it, if any). If `to` held its own text, that text is appended to the
    /// story (as new paragraphs) and its old story is removed; frames that followed `to` come
    /// along, frames before it keep an empty story of their own. An empty (unassigned) `from` or
    /// `to` becomes a text frame. `from`'s story keeps its id.
    pub fn thread(&mut self, from: ItemId, to: ItemId) -> Result<()> {
        if from == to {
            return Err(DocError::Invalid("cannot thread a frame to itself".into()));
        }
        self.check_thread_links(from, to, false)?;
        let ts = self.frame_story(to)?;
        let fs = match self.frame_story(from)? {
            Some(s) => s,
            None => self.give_empty_story(from)?,
        };
        if ts == Some(fs) {
            return Err(DocError::Invalid("frames are already in the same story".into()));
        }
        let Some(ts) = ts else {
            let st = self.story_mut(fs).ok_or(DocError::NoStory(fs))?;
            let at = st.frames.iter().position(|f| *f == from).map_or(st.frames.len(), |p| p + 1);
            st.frames.insert(at, to);
            st.rev = st.rev.wrapping_add(1);
            let it = self.item_mut(to).ok_or(DocError::NoItem(to))?;
            it.content = Content::Text(TextFrame { story: fs, options: TextFrameOptions::default() });
            return Ok(());
        };
        let mut other = Arc::unwrap_or_clone(self.stories.remove(&ts).ok_or(DocError::NoStory(ts))?);
        // Frames of the other story from `to` on follow along; frames before it are left as an empty new story.
        let pos_to = other.frames.iter().position(|f| *f == to).unwrap_or(0);
        let after = other.frames.split_off(pos_to);
        let before = std::mem::take(&mut other.frames);
        let (vertical, direction, optical_margin, frame_grid) = (other.vertical, other.direction, other.optical_margin, other.frame_grid);
        let offset;
        {
            let st = self.story_mut(fs).ok_or(DocError::NoStory(fs))?;
            offset = if st.text.is_empty() { 0 } else { st.text.len().saturating_add(1) };
            // The story keeps its own direction and options, even when it was empty and takes the
            // other's text.
            let own = (st.vertical, st.direction, st.optical_margin, st.frame_grid);
            st.append_story(other);
            (st.vertical, st.direction, st.optical_margin, st.frame_grid) = own;
            let at = st.frames.iter().position(|f| *f == from).map_or(st.frames.len(), |p| p + 1);
            for (k, f) in after.iter().enumerate() {
                st.frames.insert(at + k, *f);
            }
            st.rev = st.rev.wrapping_add(1);
        }
        self.remap_thread_story_refs(ts, fs, offset);
        for f in &after {
            if let Some(t) = self.item_mut(*f).and_then(Item::text_frame_mut) {
                t.story = fs;
            }
        }
        if !before.is_empty() {
            let nid = StoryId(self.alloc());
            let mut ns = Story::new(nid);
            ns.frames = before.clone();
            ns.vertical = vertical;
            ns.direction = direction;
            ns.optical_margin = optical_margin;
            ns.frame_grid = frame_grid;
            for f in &before {
                if let Some(t) = self.item_mut(*f).and_then(Item::text_frame_mut) {
                    t.story = nid;
                }
            }
            self.stories.insert(nid, Arc::new(ns));
        }
        Ok(())
    }

    /// [`Document::thread`], except that an empty `from` alone in its story, threaded in front of
    /// the first frame of `to`'s story, joins that story: the story with the text keeps its id
    /// (and whatever refers to it).
    pub fn thread_keeping_story(&mut self, from: ItemId, to: ItemId) -> Result<()> {
        let fs = self.frame_story(from)?;
        let from_empty = fs.is_none_or(|fs| self.story(fs).is_some_and(|s| s.text.is_empty() && s.frames == [from]));
        let ts = self.frame_story(to)?;
        let to_first = ts.and_then(|ts| self.story(ts)).is_some_and(|s| s.frames.first() == Some(&to));
        let (Some(ts), true, true) = (ts, from_empty, to_first && from != to) else {
            return self.thread(from, to);
        };
        self.check_thread_links(from, to, true)?;
        if let Some(fs) = fs {
            self.stories.remove(&fs);
            self.remap_thread_story_refs(fs, ts, 0);
        }
        let st = self.story_mut(ts).ok_or(DocError::NoStory(ts))?;
        st.frames.insert(0, from);
        st.rev = st.rev.wrapping_add(1);
        let it = self.item_mut(from).ok_or(DocError::NoItem(from))?;
        match it.text_frame_mut() {
            Some(t) => t.story = ts,
            None => it.content = Content::Text(TextFrame { story: ts, options: TextFrameOptions::default() }),
        }
        Ok(())
    }

    /// Story-external text addresses move with the incoming text when threading merges stories.
    /// Linked children follow the surviving whole story, including for an empty removed parent;
    /// their copied content stays unchanged until an explicit Update Link.
    fn remap_thread_story_refs(&mut self, from: StoryId, to: StoryId, offset: usize) {
        // The child's old snapshot is not a snapshot of the newly merged parent. Force it
        // out of date even when the old and surviving revision numbers happen to coincide.
        let stale_rev = self.story(to).map_or(0, |st| st.rev.wrapping_sub(1));
        for st in self.stories.values_mut() {
            if st.link.is_some_and(|(parent, _)| parent == from) {
                Arc::make_mut(st).link = Some((to, stale_rev));
            }
        }
        for link in &mut self.hyperlinks {
            if let crate::HyperlinkSource::Text { story, start, end } = &mut link.source
                && *story == from
            {
                *story = to;
                *start = start.saturating_add(offset);
                *end = end.saturating_add(offset);
            }
        }
        for placeholder in &mut self.data_merge.placeholders {
            if let crate::PlaceholderAnchor::Text { story, start, end } = &mut placeholder.anchor
                && *story == from
            {
                *story = to;
                *start = start.saturating_add(offset);
                *end = end.saturating_add(offset);
            }
        }
        if self.settings.primary_story == Some(from) {
            self.settings.primary_story = Some(to);
        }
    }

    /// A linked child is replaced wholesale on update. Only empty, unlinked frame
    /// extensions can join it without losing a link or newly appended body text.
    fn check_thread_links(&self, from: ItemId, to: ItemId, keep_to: bool) -> Result<()> {
        let fs = self.frame_story(from)?;
        let ts = self.frame_story(to)?;
        let first = fs.and_then(|id| self.story(id));
        let second = ts.and_then(|id| self.story(id));
        let incompatible = if keep_to {
            first.is_some_and(|st| st.link.is_some()) || second.is_some_and(|st| st.link.is_some_and(|(parent, _)| Some(parent) == fs))
        } else {
            second.is_some_and(|st| st.link.is_some())
                || first.is_some_and(|st| {
                    st.link.is_some()
                        && second.is_some_and(|incoming| !incoming.text.is_empty() || st.link.is_some_and(|(parent, _)| parent == incoming.id))
                })
        };
        // Removing any ancestor of the survivor would redirect a link back into its own chain.
        let (removed, survivor) = if keep_to { (fs, second) } else { (ts, first) };
        let mut parent = survivor.and_then(|st| st.link);
        let mut absorbs_ancestor = false;
        // Bound the walk even when an existing document already contains a link cycle.
        for _ in 0..self.stories.len() {
            let Some((id, _)) = parent else { break };
            if Some(id) == removed {
                absorbs_ancestor = true;
                break;
            }
            parent = self.story(id).and_then(|st| st.link);
        }
        if incompatible || absorbs_ancestor {
            return Err(DocError::Invalid("unlink the linked story before merging its text".into()));
        }
        Ok(())
    }

    /// Can a user thread `from` → `to`? Both are text frames or empty frames (a line only with
    /// text on it), on
    /// document spreads or on the same parent spread, not in one story already, and no frame
    /// threads into `to` yet. [`Document::thread`] itself is less strict (import and autoflow).
    pub fn check_thread(&self, from: ItemId, to: ItemId) -> Result<()> {
        if from == to {
            return Err(DocError::Invalid("cannot thread a frame to itself".into()));
        }
        for id in [from, to] {
            let it = self.item(id).ok_or(DocError::NoItem(id))?;
            let path_text = it.text_frame().is_some_and(|t| t.options.path.is_some());
            if !matches!(it.content, Content::Text(_) | Content::Unassigned) || (it.shape == Shape::GraphicLine && !path_text) {
                return Err(DocError::Invalid(format!("{id} is not a text frame or an empty frame")));
            }
            if it.locked || self.layer(it.layer).is_some_and(|l| l.locked) {
                return Err(DocError::Invalid(format!("{id} is locked or on a locked layer")));
            }
        }
        let (Some(fl), Some(tl)) = (self.find(from), self.find(to)) else {
            return Err(DocError::NoItem(to));
        };
        let same_place = match (fl.spread, tl.spread) {
            (SpreadRef::Doc(_), SpreadRef::Doc(_)) => true,
            (a, b) => a == b,
        };
        if !same_place {
            return Err(DocError::Invalid("frames on a parent spread thread only to frames on the same parent".into()));
        }
        let story = |id: ItemId| self.item(id).and_then(|i| i.text_frame()).map(|t| t.story);
        if story(from).is_some() && story(from) == story(to) {
            return Err(DocError::Invalid("the frames are already in the same thread".into()));
        }
        // Generated text is rebuilt from its source data. Merging body text into it would
        // silently discard that text on the next update (endnotes update after every edit).
        let generated =
            |sid| self.endnote_story == Some(sid) || self.toc_of_story(sid).is_some() || self.index.as_ref().is_some_and(|i| i.story == sid);
        let (fs, ts) = (story(from), story(to));
        if fs.is_some_and(generated) && ts.and_then(|sid| self.story(sid)).is_some_and(|st| !st.text.is_empty()) {
            return Err(DocError::Invalid("cannot merge body text into a generated story".into()));
        }
        if ts.is_some_and(generated) && fs.and_then(|sid| self.story(sid)).is_some_and(|st| !st.text.is_empty() || st.frames != [from]) {
            return Err(DocError::Invalid("a generated story can only take a new empty first frame".into()));
        }
        let keep_to = fs.is_none_or(|sid| self.story(sid).is_some_and(|st| st.text.is_empty() && st.frames == [from]))
            && ts.and_then(|sid| self.story(sid)).is_some_and(|st| st.frames.first() == Some(&to));
        self.check_thread_links(from, to, keep_to)?;
        if self.prev_frame(to).is_some() {
            return Err(DocError::Invalid(format!("text already flows into {to} from another frame: break that thread first")));
        }
        Ok(())
    }

    /// The story of a frame that can take part in a thread: `Some` for a text frame, `None` for
    /// an empty (unassigned) frame.
    fn frame_story(&self, id: ItemId) -> Result<Option<StoryId>> {
        match &self.item(id).ok_or(DocError::NoItem(id))?.content {
            Content::Text(t) => Ok(Some(t.story)),
            Content::Unassigned => Ok(None),
            _ => Err(DocError::Invalid("can only thread text frames or empty frames".into())),
        }
    }

    /// Make an empty frame a text frame with a new empty story.
    fn give_empty_story(&mut self, id: ItemId) -> Result<StoryId> {
        let sid = StoryId(self.alloc());
        let mut st = Story::new(sid);
        st.direction = self.new_story_direction();
        st.frames.push(id);
        let it = self.item_mut(id).ok_or(DocError::NoItem(id))?;
        it.content = Content::Text(TextFrame { story: sid, options: TextFrameOptions::default() });
        self.stories.insert(sid, Arc::new(st));
        Ok(sid)
    }

    /// Break the thread after `frame`: the following frames become a new empty story (the text
    /// stays with the first part and may become overset).
    pub fn unthread_after(&mut self, frame: ItemId) -> Result<()> {
        let sid = self.item(frame).and_then(|i| i.text_frame()).map(|t| t.story).ok_or(DocError::NoItem(frame))?;
        let (tail, vertical, direction, optical_margin, frame_grid) = {
            let st = self.story_mut(sid).ok_or(DocError::NoStory(sid))?;
            let p = st.frames.iter().position(|f| *f == frame).ok_or(DocError::NoItem(frame))?;
            let tail = st.frames.split_off(p + 1);
            st.rev = st.rev.wrapping_add(1);
            (tail, st.vertical, st.direction, st.optical_margin, st.frame_grid)
        };
        if tail.is_empty() {
            return Ok(());
        }
        let nid = StoryId(self.alloc());
        let mut ns = Story::new(nid);
        ns.frames = tail.clone();
        ns.vertical = vertical;
        ns.direction = direction;
        ns.optical_margin = optical_margin;
        ns.frame_grid = frame_grid;
        self.stories.insert(nid, Arc::new(ns));
        for f in tail {
            if let Some(t) = self.item_mut(f).and_then(Item::text_frame_mut) {
                t.story = nid;
            }
        }
        Ok(())
    }

    /// Take `frame` out of its thread: the frames before and after it join up and keep the text,
    /// `frame` stays on the page with a new empty story.
    pub fn remove_from_thread(&mut self, frame: ItemId) -> Result<()> {
        let sid = self.item(frame).and_then(|i| i.text_frame()).map(|t| t.story).ok_or(DocError::NoItem(frame))?;
        let (vertical, direction, optical_margin, frame_grid) = {
            let st = self.story_mut(sid).ok_or(DocError::NoStory(sid))?;
            if st.frames.len() < 2 {
                return Err(DocError::Invalid(format!("frame {frame} is not threaded to another frame")));
            }
            st.frames.retain(|f| *f != frame);
            st.rev = st.rev.wrapping_add(1);
            (st.vertical, st.direction, st.optical_margin, st.frame_grid)
        };
        let nid = StoryId(self.alloc());
        let mut ns = Story::new(nid);
        ns.frames = vec![frame];
        ns.vertical = vertical;
        ns.direction = direction;
        ns.optical_margin = optical_margin;
        ns.frame_grid = frame_grid;
        self.stories.insert(nid, Arc::new(ns));
        let t = self.item_mut(frame).and_then(Item::text_frame_mut).ok_or(DocError::NoItem(frame))?;
        t.story = nid;
        Ok(())
    }

    /// Next / previous frame in a thread.
    pub fn next_frame(&self, frame: ItemId) -> Option<ItemId> {
        let st = self.story(self.item(frame)?.text_frame()?.story)?;
        let p = st.frames.iter().position(|f| *f == frame)?;
        st.frames.get(p + 1).copied()
    }
    pub fn prev_frame(&self, frame: ItemId) -> Option<ItemId> {
        let st = self.story(self.item(frame)?.text_frame()?.story)?;
        let p = st.frames.iter().position(|f| *f == frame)?;
        p.checked_sub(1).map(|i| st.frames[i])
    }

    /// Does this text frame set its text vertically (its story is vertical; type on a path stays
    /// along the path)?
    pub fn frame_vertical(&self, item: &Item) -> bool {
        item.text_frame().is_some_and(|t| t.options.path.is_none() && self.story(t.story).is_some_and(|s| s.vertical))
    }

    /// Text space → item inner space for a frame's composed text (identity except for vertical
    /// frames).
    pub fn text_local(&self, item: &Item) -> Affine {
        if self.frame_vertical(item) { crate::item::vertical_text_xf(item.text_area()) } else { Affine::IDENTITY }
    }

    /// Text space → spread-parent space for a frame's composed text (the item transform, with the
    /// quarter turn of a vertical frame).
    pub fn text_xf(&self, item: &Item) -> Affine {
        item.xf * self.text_local(item)
    }

    /// Hit test: the frontmost visible, unlocked-layer item on spread `si` containing `p` (spread space).
    /// Which parts of an item count is [`item_hit`]'s rule.
    pub fn hit_item(&self, si: usize, p: Point, tol: f64) -> Option<ItemId> {
        self.hit_items(si, p, tol).next()
    }

    /// Every top-level item under `p` on document spread `si`, frontmost first; the items
    /// [`Self::hit_item`] could pick (see [`Self::hit_stack`]).
    pub fn hit_items(&self, si: usize, p: Point, tol: f64) -> impl Iterator<Item = ItemId> + '_ {
        self.hit_stack(SpreadRef::Doc(si), p, tol)
    }

    /// Every top-level item under `p` on spread `sr` (spread space), frontmost first as drawn: by
    /// layer, then stacking order. Hidden items and items on hidden or locked layers are skipped,
    /// and on parent spreads locked items too. The stack for putting something into an object
    /// (typing, threading, placing, dropping), where an empty closed shape counts by its area; the
    /// Selection tool reads [`Self::pick_stack`].
    pub fn hit_stack(&self, sr: SpreadRef, p: Point, tol: f64) -> impl Iterator<Item = ItemId> + '_ {
        self.stack(sr, move |it| hit_by(it, p, tol, Hit::Content))
    }

    /// The items a selection click at `p` on spread `sr` can pick, frontmost first: the stack a
    /// click takes the first of and a Cmd-click steps through. Like [`Self::hit_stack`], but an
    /// empty unfilled shape with no content type is picked only near its outline (see
    /// [`item_pick`]), so a click inside one reaches the objects behind it. An object in
    /// `selected`, or holding one, counts by its area as in [`Self::hit_stack`]: a selected
    /// object is dragged from anywhere inside it.
    pub fn pick_stack<'a>(&'a self, sr: SpreadRef, p: Point, tol: f64, selected: &'a [ItemId]) -> impl Iterator<Item = ItemId> + 'a {
        // Only an object under the pointer that the outline test misses is searched for a
        // selected member, so a large selection costs nothing on hover.
        let holds_selected = move |it: &Item| {
            let mut found = false;
            it.walk(&mut |c| found |= selected.contains(&c.id));
            found
        };
        self.stack(sr, move |it| {
            let (select, content) = hit_modes(it, p, tol);
            select || content && holds_selected(it)
        })
    }

    fn stack<'a>(&'a self, sr: SpreadRef, hit: impl Fn(&Item) -> bool + 'a) -> impl Iterator<Item = ItemId> + 'a {
        let parent = matches!(sr, SpreadRef::Parent(_));
        let mut items: Vec<&Arc<Item>> = self.spread(sr).map(|sp| sp.items.iter().collect()).unwrap_or_default();
        items.sort_by_key(|i| self.layer_rank(i.layer));
        items
            .into_iter()
            .rev()
            .filter(move |it| !it.hidden && !(parent && it.locked) && !self.layer(it.layer).is_some_and(|l| !l.visible || l.locked) && hit(it))
            .map(|it| it.id)
    }

    /// Hit test on a parent spread (master page): like [`Self::hit_item`], but also skips locked
    /// items. Items on hidden or locked layers can't be picked there either. The first of
    /// [`Self::hit_stack`].
    pub fn hit_parent_item(&self, sr: SpreadRef, p: Point, tol: f64) -> Option<ItemId> {
        self.hit_stack(sr, p, tol).next()
    }

    /// The gap at `p` (spread space) on spread `sr`: between left and right neighbours (vertical
    /// gap moving along X), or above and below (horizontal gap moving along Y), extending along
    /// the entire unobstructed row or column.
    pub fn find_gap(&self, sr: SpreadRef, p: Point) -> Option<Gap> {
        self.find_gap_in(sr, p, false)
    }

    /// Like [`Self::find_gap`], with `adjacent_only` restricting the gap to items directly beside
    /// `p` instead of extending along the full unobstructed row or column (Gap tool + Shift).
    pub fn find_gap_in(&self, sr: SpreadRef, p: Point, adjacent_only: bool) -> Option<Gap> {
        if !p.x.is_finite() || !p.y.is_finite() {
            return None;
        }
        let sp = self.spread(sr)?;
        let page = sp.page_at_x(p.x).and_then(|i| sp.pages.get(i)).map(|pg| pg.bounds());
        let on_page = page.is_some_and(|pg| pg.x0 <= p.x && p.x <= pg.x1 && pg.y0 <= p.y && p.y <= pg.y1);
        let mut items: Vec<(ItemId, Rect, bool, (usize, usize))> = sp
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| !it.hidden && self.layer(it.layer).is_none_or(|l| l.visible))
            .map(|(idx, it)| {
                let editable = !it.locked && self.layer(it.layer).is_none_or(|l| !l.locked);
                (it.id, it.bounds(), editable, (self.layer_rank(it.layer), idx))
            })
            .filter(|(_, b, _, _)| b.x0.is_finite() && b.y0.is_finite() && b.x1.is_finite() && b.y1.is_finite())
            .collect();
        // Visible locked items containing `p` that sit behind an enclosed or overlapping editable
        // item act as backgrounds rather than solid blockers.
        if items.iter().any(|(_, b, editable, _)| !*editable && b.contains(p)) {
            let encloses = |outer: &Rect, inner: &Rect| outer.x0 <= inner.x0 && inner.x1 <= outer.x1 && outer.y0 <= inner.y0 && inner.y1 <= outer.y1;
            let overlaps = |a: &Rect, b: &Rect| a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
            let editable_boxes: Vec<(Rect, (usize, usize))> = items.iter().filter(|(_, _, ed, _)| *ed).map(|(_, b, _, z)| (*b, *z)).collect();
            items.retain(|(_, b, editable, z)| {
                *editable || !b.contains(p) || !editable_boxes.iter().any(|(eb, ez)| *z < *ez && (encloses(b, eb) || overlaps(b, eb)))
            });
        }
        if items.iter().any(|(_, b, _, _)| b.contains(p)) {
            return None;
        }
        const EDGE_TOL: f64 = 0.5;
        const CORRIDOR_EPS: f64 = 1e-3;
        // Between left and right neighbours (a vertical gap), or above and below (horizontal).
        let side = |vertical: bool| {
            let (pos, cross) = if vertical { (p.x, p.y) } else { (p.y, p.x) };
            let (lo, hi) = match page.filter(|_| on_page) {
                Some(pg) if vertical => (pg.x0, pg.x1),
                Some(pg) => (pg.y0, pg.y1),
                None => (f64::NEG_INFINITY, f64::INFINITY),
            };
            let end = |b: &Rect| if vertical { b.x1 } else { b.y1 };
            let start = |b: &Rect| if vertical { b.x0 } else { b.y0 };
            let c_lo = |b: &Rect| if vertical { b.y0 } else { b.x0 };
            let c_hi = |b: &Rect| if vertical { b.y1 } else { b.x1 };
            let across = |b: &Rect| c_lo(b) <= cross && cross <= c_hi(b);
            let a = items.iter().filter(|(_, b, _, _)| across(b) && end(b) <= pos).map(|(_, b, _, _)| end(b)).fold(lo, f64::max);
            let z = items.iter().filter(|(_, b, _, _)| across(b) && start(b) >= pos).map(|(_, b, _, _)| start(b)).fold(hi, f64::min);
            if !a.is_finite() || !z.is_finite() || z <= a {
                return None;
            }
            // Keep `before` and `after` disjoint even for hairline gaps narrower than 2 * EDGE_TOL.
            let tol = EDGE_TOL.min((z - a) * 0.25).max(1e-6);
            if !items.iter().any(|(_, b, editable, _)| *editable && across(b) && ((end(b) - a).abs() < tol || (start(b) - z).abs() < tol)) {
                return None;
            }
            let (mut corridor_lo, mut corridor_hi) = (f64::NEG_INFINITY, f64::INFINITY);
            if !adjacent_only {
                for &(_, b, _, _) in &items {
                    if start(&b) < z - tol && end(&b) > a + tol {
                        if c_hi(&b) <= cross {
                            corridor_lo = corridor_lo.max(c_hi(&b));
                        } else if c_lo(&b) >= cross {
                            corridor_hi = corridor_hi.min(c_lo(&b));
                        } else {
                            corridor_lo = corridor_lo.max(cross);
                            corridor_hi = corridor_hi.min(cross);
                        }
                    }
                }
            }
            let in_span = |b: &Rect| {
                if adjacent_only { across(b) } else { c_hi(b) > corridor_lo + CORRIDOR_EPS && c_lo(b) < corridor_hi - CORRIDOR_EPS }
            };
            let mut before = Vec::new();
            let mut after = Vec::new();
            let (mut cross_lo, mut cross_hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for &(id, b, editable, _) in &items {
                if !editable || !in_span(&b) {
                    continue;
                }
                let is_before = (end(&b) - a).abs() < tol;
                let is_after = (start(&b) - z).abs() < tol;
                if is_before {
                    before.push(id);
                }
                if is_after {
                    after.push(id);
                }
                if is_before || is_after {
                    cross_lo = cross_lo.min(c_lo(&b));
                    cross_hi = cross_hi.max(c_hi(&b));
                }
            }
            if before.is_empty() && after.is_empty() {
                return None;
            }
            if !adjacent_only {
                cross_lo = cross_lo.max(corridor_lo);
                cross_hi = cross_hi.min(corridor_hi);
            }
            if !cross_lo.is_finite() || !cross_hi.is_finite() || cross_lo > cross_hi {
                cross_lo = cross;
                cross_hi = cross;
            }
            Some(Gap { vertical, a, z, cross_lo, cross_hi, before, after })
        };
        match (side(true), side(false)) {
            (Some(v), Some(h)) => Some(if v.z - v.a <= h.z - h.a { v } else { h }),
            (v, h) => v.or(h),
        }
    }

    /// The first item on a document or parent spread whose geometry isn't finite
    /// ([`Item::geometry_is_finite`]).
    pub fn non_finite_item(&self) -> Option<ItemId> {
        let mut found = None;
        for sp in self.spreads.iter().chain(&self.parents) {
            for it in &sp.items {
                it.walk(&mut |i| {
                    if found.is_none() && !i.geometry_is_finite() {
                        found = Some(i.id);
                    }
                });
            }
        }
        found
    }

    /// Every item on document and parent spreads, in groups, and among the objects anchored in
    /// stories, including the stories in table cells and in notes: walks that must cover every
    /// placement use this, not [`Document::all_items`].
    pub fn placed_items(&self) -> Vec<&Item> {
        let mut v = Vec::new();
        for sp in self.spreads.iter().chain(&self.parents) {
            for it in &sp.items {
                placed_item(it, 0, &mut v);
            }
        }
        for st in self.stories.values() {
            placed_story_items(st, 0, &mut v);
        }
        v
    }

    /// The graphics of table cells, in every story and in the stories nested in cells and notes.
    /// [`Document::placed_items`] does not reach these: a graphic cell is no item.
    pub fn cell_graphics(&self) -> Vec<&crate::Graphic> {
        let mut v = Vec::new();
        for st in self.stories.values() {
            cell_story_graphics(st, 0, &mut v);
        }
        v
    }

    /// Applies `f` to every placed item `hit` selects, wherever it sits: on document or parent
    /// spreads, in groups, and anchored in a story (also inside table cells and notes).
    /// Returns how many items `f` saw.
    pub fn update_placed_items(&mut self, hit: impl Fn(&Item) -> bool, mut f: impl FnMut(&mut Item)) -> usize {
        let mut n = 0;
        for sp in self.spreads.iter_mut().chain(self.parents.iter_mut()) {
            if !sp.items.iter().any(|it| has_hit(it, &hit)) {
                continue;
            }
            for it in Arc::make_mut(sp).items.iter_mut() {
                if has_hit(it, &hit) {
                    update_placed_item(Arc::make_mut(it), 0, &hit, &mut f, &mut n);
                }
            }
        }
        for st in self.stories.values_mut() {
            if story_has_hit(st, 0, &hit) {
                update_story_items(Arc::make_mut(st), 0, &hit, &mut f, &mut n);
            }
        }
        n
    }

    /// Every item id (pre-order) on document spreads.
    pub fn all_items(&self) -> Vec<ItemId> {
        let mut v = Vec::new();
        for sp in &self.spreads {
            for it in &sp.items {
                it.walk(&mut |i| v.push(i.id));
            }
        }
        v
    }

    /// Calls `f` on every item `hit` selects: on document and parent spreads, inside groups and
    /// among anchored objects. Only the branches holding a hit are copied (copy-on-write). Returns
    /// how many items `f` saw.
    pub fn update_items(&mut self, hit: impl Fn(&Item) -> bool, mut f: impl FnMut(&mut Item)) -> usize {
        const MAX_GROUP_DEPTH: usize = 64;
        fn any(it: &Item, hit: &impl Fn(&Item) -> bool) -> bool {
            let mut found = false;
            it.walk(&mut |i| found |= hit(i));
            found
        }
        fn update(it: &mut Item, hit: &impl Fn(&Item) -> bool, f: &mut impl FnMut(&mut Item), n: &mut usize, depth: usize) {
            if hit(it) {
                f(it);
                *n += 1;
            }
            if depth >= MAX_GROUP_DEPTH {
                return;
            }
            if let Some(children) = it.children_mut() {
                for c in children.iter_mut().filter(|c| any(c, hit)) {
                    update(Arc::make_mut(c), hit, f, n, depth + 1);
                }
            }
        }
        let mut n = 0;
        for sp in self.spreads.iter_mut().chain(self.parents.iter_mut()) {
            if !sp.items.iter().any(|i| any(i, &hit)) {
                continue;
            }
            for it in Arc::make_mut(sp).items.iter_mut().filter(|i| any(i, &hit)) {
                update(Arc::make_mut(it), &hit, &mut f, &mut n, 0);
            }
        }
        for st in self.stories.values_mut() {
            if !st.objects.iter().any(|o| any(&o.item, &hit)) {
                continue;
            }
            for o in Arc::make_mut(st).objects.iter_mut().filter(|o| any(&o.item, &hit)) {
                update(&mut Arc::make_mut(o).item, &hit, &mut f, &mut n, 0);
            }
        }
        n
    }

    /// Plain story text with frame/story stats (for agents).
    pub fn story_summary(&self, sid: StoryId) -> Option<serde_json::Value> {
        let st = self.story(sid)?;
        Some(serde_json::json!({
            "id": sid.0,
            "length": st.text.len(),
            "direction": st.direction,
            "paragraphs": st.paras.len(),
            "frames": st.frames.iter().map(|f| f.0).collect::<Vec<_>>(),
            "vertical": st.vertical,
            "text": st.text,
        }))
    }

    /// Replace a story's text and formatting wholesale (agents / import).
    pub fn set_story_text(&mut self, sid: StoryId, text: &str) -> Result<()> {
        let st = self.story_mut(sid).ok_or(DocError::NoStory(sid))?;
        let para = st.paras.first().cloned().map(|p| ParaFormat { table: None, caption_of: None, ..p }).unwrap_or_default();
        let fmt = st.chars.first().map(|r| r.format.clone()).unwrap_or_default();
        let n = text.matches('\n').count() + 1;
        st.text = text.to_string();
        st.paras = vec![para; n];
        st.chars = vec![CharRun { len: text.len(), format: fmt }];
        st.tables.clear();
        st.notes.clear();
        st.endnotes.clear();
        st.anchors.clear();
        st.xrefs.clear();
        st.index_refs.clear();
        st.objects.clear();
        st.editorial.clear();
        st.fix_points();
        st.rev = st.rev.wrapping_add(1);
        self.prune_story_text_ranges(sid);
        Ok(())
    }

    /// Prune text-anchored hyperlinks and placeholders for `story` (e.g. after wholesale story replacement).
    pub fn prune_story_text_ranges(&mut self, story: StoryId) {
        self.hyperlinks.retain(|h| match &h.source {
            crate::HyperlinkSource::Text { story: sid, .. } => *sid != story,
            _ => true,
        });
        self.data_merge.placeholders.retain(|ph| match &ph.anchor {
            crate::PlaceholderAnchor::Text { story: sid, .. } => *sid != story,
            _ => true,
        });
    }

    /// Remaps text range `s..e` when `del_range` is replaced by `ins_len` bytes.
    /// Returns `None` if the range is inverted (`s > e`) or emptied by the edit (`s < e && s_new >= e_new`).
    pub fn remap_range(del_range: std::ops::Range<usize>, ins_len: usize, s: usize, e: usize) -> Option<(usize, usize)> {
        if s > e {
            return None;
        }
        let (da, db) = (del_range.start, del_range.end);
        let del_before = db.min(s).saturating_sub(da);
        let del_inside = db.min(e).saturating_sub(da.max(s));
        let mut s_new = s.saturating_sub(del_before);
        let mut e_new = e.saturating_sub(del_before).saturating_sub(del_inside);
        if da < s || (da == s && db == s) {
            s_new = s_new.saturating_add(ins_len);
            e_new = e_new.saturating_add(ins_len);
        } else if da < e {
            e_new = e_new.saturating_add(ins_len);
        }
        if s < e && s_new >= e_new { None } else { Some((s_new, e_new)) }
    }

    /// Adjust story-external text references (hyperlinks and data-merge placeholders) after text
    /// in `story` has `del_range` replaced by `ins_len` bytes.
    pub fn adjust_text_ranges(&mut self, story: StoryId, del_range: std::ops::Range<usize>, ins_len: usize) {
        self.hyperlinks.retain_mut(|h| {
            if let crate::HyperlinkSource::Text { story: sid, start, end } = &mut h.source
                && *sid == story
            {
                if let Some((ns, ne)) = Self::remap_range(del_range.clone(), ins_len, *start, *end) {
                    *start = ns;
                    *end = ne;
                    return true;
                }
                return false;
            }
            true
        });

        self.data_merge.placeholders.retain_mut(|ph| {
            if let crate::PlaceholderAnchor::Text { story: sid, start, end } = &mut ph.anchor
                && *sid == story
            {
                if let Some((ns, ne)) = Self::remap_range(del_range.clone(), ins_len, *start, *end) {
                    *start = ns;
                    *end = ne;
                    return true;
                }
                return false;
            }
            true
        });
    }

    /// [`Document::move_text_ranges`] for a [`crate::Story::move_text_reporting`] of `from`:
    /// also shifts the ranges past the paragraph returns the move's delete inserted. A move that
    /// changed nothing (its range is `from`) leaves the ranges as they are.
    pub fn moved_text_ranges(&mut self, story: StoryId, from: std::ops::Range<usize>, moved: &crate::TextMove) {
        if moved.range == from {
            return;
        }
        self.move_text_ranges(story, from.clone(), moved.to);
        let len = from.len();
        // Highest first, so each offset is still where the return went in.
        for &r in moved.returns.iter().rev() {
            let at = if r <= moved.to { r } else { r + len };
            self.adjust_text_ranges(story, at..at, 1);
        }
    }

    /// Shifts text ranges when a block of text in `story` is moved from `from` to `to` (the insertion offset after deletion).
    /// Preserves the existing order of items in `hyperlinks` and `placeholders`.
    pub fn move_text_ranges(&mut self, story: StoryId, from: std::ops::Range<usize>, to: usize) {
        if from.is_empty() {
            return;
        }
        let (da, db) = (from.start, from.end);
        let len = db - da;

        let remap_moved = |s: usize, e: usize| -> Option<(usize, usize)> {
            if s >= da && e <= db {
                Some((to + (s - da), to + (e - da)))
            } else {
                let (s1, e1) = Self::remap_range(da..db, 0, s, e)?;
                Self::remap_range(to..to, len, s1, e1)
            }
        };

        self.hyperlinks.retain_mut(|h| {
            if let crate::HyperlinkSource::Text { story: sid, start, end } = &mut h.source
                && *sid == story
            {
                if let Some((ns, ne)) = remap_moved(*start, *end) {
                    *start = ns;
                    *end = ne;
                    return true;
                }
                return false;
            }
            true
        });

        self.data_merge.placeholders.retain_mut(|ph| {
            if let crate::PlaceholderAnchor::Text { story: sid, start, end } = &mut ph.anchor
                && *sid == story
            {
                if let Some((ns, ne)) = remap_moved(*start, *end) {
                    *start = ns;
                    *end = ne;
                    return true;
                }
                return false;
            }
            true
        });
    }
}

/// How deep nested stories (a cell's text, a footnote's text, an endnote's text) are followed
/// when every placement is visited. A document nested deeper is left alone.
const MAX_PLACEMENT_DEPTH: usize = 64;

/// The items anchored in `st`, and in the stories nested in its cells and notes, pre-order.
fn placed_story_items<'a>(st: &'a Story, depth: usize, v: &mut Vec<&'a Item>) {
    if depth > MAX_PLACEMENT_DEPTH {
        return;
    }
    for o in &st.objects {
        placed_item(&o.item, 0, v);
    }
    for c in st.tables.values().flat_map(|t| &t.cells) {
        placed_story_items(&c.text, depth + 1, v);
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        placed_story_items(&n.text, depth + 1, v);
    }
}

fn cell_story_graphics<'a>(st: &'a Story, depth: usize, v: &mut Vec<&'a crate::Graphic>) {
    if depth > MAX_PLACEMENT_DEPTH {
        return;
    }
    for c in st.tables.values().flat_map(|t| &t.cells) {
        v.extend(c.graphic.as_ref());
        cell_story_graphics(&c.text, depth + 1, v);
    }
    for n in st.notes.iter().chain(&st.endnotes) {
        cell_story_graphics(&n.text, depth + 1, v);
    }
}

/// Whether `it` or anything in it is selected by `hit`.
fn has_hit(it: &Item, hit: &impl Fn(&Item) -> bool) -> bool {
    fn check(it: &Item, depth: usize, hit: &impl Fn(&Item) -> bool) -> bool {
        hit(it) || (depth < MAX_PLACEMENT_DEPTH && it.children().iter().any(|child| check(child, depth + 1, hit)))
    }
    check(it, 0, hit)
}

/// [`Document::update_placed_items`] for one item: only the branches holding a hit are copied.
fn update_placed_item(it: &mut Item, depth: usize, hit: &impl Fn(&Item) -> bool, f: &mut impl FnMut(&mut Item), n: &mut usize) {
    if hit(it) {
        f(it);
        *n += 1;
    }
    if depth >= MAX_PLACEMENT_DEPTH {
        return;
    }
    if let Some(children) = it.children_mut() {
        for c in children.iter_mut().filter(|c| has_hit(c, hit)) {
            update_placed_item(Arc::make_mut(c), depth + 1, hit, f, n);
        }
    }
}

/// [`Document::update_placed_items`] for the placements of one story, and of the stories nested
/// in its cells and notes.
fn update_story_items(st: &mut Story, depth: usize, hit: &impl Fn(&Item) -> bool, f: &mut impl FnMut(&mut Item), n: &mut usize) {
    if depth > MAX_PLACEMENT_DEPTH {
        return;
    }
    for o in st.objects.iter_mut() {
        if has_hit(&o.item, hit) {
            update_placed_item(&mut Arc::make_mut(o).item, 0, hit, f, n);
        }
    }
    for t in st.tables.values_mut().filter(|t| t.cells.iter().any(|c| story_has_hit(&c.text, depth + 1, hit))) {
        for c in &mut Arc::make_mut(t).cells {
            if story_has_hit(&c.text, depth + 1, hit) {
                update_story_items(&mut c.text, depth + 1, hit, f, n);
            }
        }
    }
    for note in st.notes.iter_mut().chain(st.endnotes.iter_mut()) {
        if story_has_hit(&note.text, depth + 1, hit) {
            update_story_items(&mut Arc::make_mut(note).text, depth + 1, hit, f, n);
        }
    }
}

fn placed_item<'a>(it: &'a Item, depth: usize, v: &mut Vec<&'a Item>) {
    v.push(it);
    if depth < MAX_PLACEMENT_DEPTH {
        for child in it.children() {
            placed_item(child, depth + 1, v);
        }
    }
}

fn story_has_hit(st: &Story, depth: usize, hit: &impl Fn(&Item) -> bool) -> bool {
    depth <= MAX_PLACEMENT_DEPTH
        && (st.objects.iter().any(|o| has_hit(&o.item, hit))
            || st.tables.values().flat_map(|t| &t.cells).any(|c| story_has_hit(&c.text, depth + 1, hit))
            || st.notes.iter().chain(&st.endnotes).any(|n| story_has_hit(&n.text, depth + 1, hit)))
}

/// What a hit test is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    /// Putting something into the object: an empty closed shape takes text or a graphic anywhere
    /// inside it.
    Content,
    /// Selecting it: an empty unfilled shape with no content type is only lines, so a click
    /// inside one passes through to what lies behind.
    Select,
}

/// Does `p` (in the item's parent space) hit `it`? Filled objects, frames with content, empty
/// graphic frames and closed rectangles, ellipses and polygons are hit by their whole area, as a
/// click that types, threads or places into an empty frame needs; other paths near the outline.
/// A selection click reads [`item_pick`].
pub fn item_hit(it: &Item, p: Point, tol: f64) -> bool {
    hit_by(it, p, tol, Hit::Content)
}

/// Does a selection click at `p` (in the item's parent space) pick `it`? As [`item_hit`], except
/// that a shape with no fill, no content and content type unassigned is picked only near its
/// outline. An empty graphic frame (the placeholder drawn with an X) still counts by its area.
pub fn item_pick(it: &Item, p: Point, tol: f64) -> bool {
    hit_by(it, p, tol, Hit::Select)
}

fn hit_by(it: &Item, p: Point, tol: f64, mode: Hit) -> bool {
    let (select, content) = hit_modes(it, p, tol);
    if mode == Hit::Select { select } else { content }
}

/// What [`hit_by`] answers for [`Hit::Select`] and for [`Hit::Content`], from one outline test.
fn hit_modes(it: &Item, p: Point, tol: f64) -> (bool, bool) {
    // A group is hit through its children. A frame with items pasted into it shows them clipped
    // to its path, so it is hit by its own area: not where a nested image runs past the frame.
    if let Content::Group { items } = &it.content
        && !it.has_nested_items()
    {
        let inner = it.xf.inverse() * p;
        return items.iter().fold((false, false), |(s, c), child| {
            let (cs, cc) = hit_modes(child, inner, tol);
            (s || cs, c || cc)
        });
    }
    let inner = it.xf.inverse() * p;
    let bp = it.path.to_bezpath();
    let area = !it.fill.is_none()
        || matches!(it.content, Content::Text(_) | Content::Graphic(_))
        || it.has_nested_items()
        || it.is_empty_graphic_frame()
        || it.graphic_type && matches!(it.content, Content::Unassigned);
    let closed = it.path.is_closed();
    let area_content = area || closed && it.shape != Shape::Path;
    let inside = area_content && closed && designcraft_geom::hit::fill_contains(&bp, designcraft_geom::FillRule::NonZero, inner);
    if inside && area {
        return (true, true);
    }
    // Type on a path: the letters stand over the path, so a click on them hits it too.
    let reach = if it.text_frame().is_some_and(|t| t.options.path.is_some()) { PATH_TYPE_REACH } else { 0.0 };
    let near = designcraft_geom::hit::stroke_contains(&bp, it.stroke.weight.max(1.0), tol + reach, inner);
    (near, near || inside)
}

/// The frontmost descendant of `it` under `p` that `want` accepts, looking inside nested groups;
/// `it` itself when nothing inside it matches and `want` accepts it. `p` is in the space `it`
/// sits in, as [`item_hit`] takes it.
///
/// Children are tried front to back and a hidden one is skipped, so of several that `want`
/// accepts the answer is the one in front. Objects `want` rejects do not hide the ones behind
/// them: a text frame under a rectangle in the same group is still found.
pub fn hit_descendant(it: &Item, p: Point, tol: f64, want: &dyn Fn(&Item) -> bool) -> Option<ItemId> {
    if !item_hit(it, p, tol) {
        return None;
    }
    let inner = it.xf.inverse() * p;
    let children: Vec<&Arc<Item>> = it.shown_children().collect();
    for c in children.into_iter().rev() {
        if c.hidden {
            continue;
        }
        if let Some(id) = hit_descendant(c, inner, tol, want) {
            return Some(id);
        }
    }
    want(it).then_some(it.id)
}

/// How far from its path type on a path is hit (points): about a cap height of 12–18 pt type,
/// either side (the type may sit on or under the path).
const PATH_TYPE_REACH: f64 = 12.0;
#[cfg(test)]
mod placed_item_tests {
    use super::*;

    /// A frame at (100, 100)–(200, 200) holding an image pasted into it that runs 150 pt past it on
    /// every side, as a document from InDesign keeps a cropped photo.
    fn frame_with_nested_image() -> Item {
        let layer = LayerId(1);
        let mut image = Item::new(ItemId(2), layer, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 400.0, 400.0)));
        image.xf = Affine::translate((-150.0, -150.0));
        image.content = Content::Graphic(crate::Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: crate::AssetId(1),
            size: (400.0, 400.0),
            xf: Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        let mut frame = Item::new(ItemId(1), layer, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 100.0)));
        frame.xf = Affine::translate((100.0, 100.0));
        frame.content = Content::Group { items: vec![Arc::new(image)] };
        frame
    }

    /// The frame shows its nested image clipped, so a click where the image runs past the frame
    /// hits nothing: clicking the empty page beside such a photo used to select it, so it could
    /// not be deselected.
    #[test]
    fn a_frame_with_a_nested_image_is_hit_only_inside_the_frame() {
        let frame = frame_with_nested_image();
        assert!(frame.has_nested_items());
        assert!(item_hit(&frame, Point::new(150.0, 150.0), 1.0), "inside the frame");
        assert!(item_hit(&frame, Point::new(100.0, 150.0), 1.0), "on its edge");
        for p in [Point::new(60.0, 60.0), Point::new(300.0, 150.0), Point::new(150.0, 330.0)] {
            assert!(!item_hit(&frame, p, 1.0), "{p:?} is outside the frame, over the cropped image");
        }
        // A group is still hit through its children.
        let mut group = frame.clone();
        group.shape = Shape::Group;
        assert!(item_hit(&group, Point::new(60.0, 60.0), 1.0));
    }

    /// Placing or dropping a graphic fills a frame holding one nested graphic, not one holding
    /// several, or other objects.
    #[test]
    fn a_frame_with_one_nested_graphic_takes_a_graphic() {
        let frame = frame_with_nested_image();
        assert!(frame.takes_graphic());
        let mut several = frame.clone();
        let Content::Group { items } = &mut several.content else { panic!("a nested image") };
        items.push(items[0].clone());
        assert!(!several.takes_graphic(), "one graphic would replace them all");
        let mut other = frame.clone();
        other.content = Content::Group { items: vec![Arc::new(Item::new(ItemId(3), LayerId(1), Shape::Rectangle, Default::default()))] };
        assert!(!other.takes_graphic());
        let mut group = frame;
        group.shape = Shape::Group;
        assert!(!group.takes_graphic(), "a group of images is not a frame");
    }

    /// Verify nested placement edits preserve unrelated copy-on-write branches.
    #[test]
    fn exhaustive_placements_keep_unselected_branches_shared() {
        let mut d = Document::new(&Default::default());
        let layer = d.default_layer();
        let (_, sid) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 80.0, 80.0), layer, "Body", Default::default()).unwrap();
        let id = ItemId(d.alloc());
        let mut item = Item::new(id, layer, Shape::Rectangle, Default::default());
        item.content = Content::Group { items: vec![Arc::new(Item::new(ItemId(d.alloc()), layer, Shape::Rectangle, Default::default()))] };
        let child = item.children()[0].id;
        let mut table = crate::Table::new(1, 1, 1, 0, 0, 20.0);
        table.cells[0].text.insert_object(0, crate::AnchoredObject { item, position: Default::default(), caption_id: None });
        d.story_mut(sid).unwrap().insert_table(0, table);
        let untouched = StoryId(d.alloc());
        d.stories.insert(untouched, Arc::new(Story::new(untouched)));
        let snapshot = d.clone();
        assert!(d.placed_items().iter().any(|i| i.id == child));
        assert_eq!(d.update_placed_items(|i| i.id == child, |i| i.hidden = true), 1);
        assert!(d.placed_items().iter().find(|i| i.id == child).unwrap().hidden);
        assert!(!snapshot.placed_items().iter().find(|i| i.id == child).unwrap().hidden);
        assert!(Arc::ptr_eq(&d.stories[&untouched], &snapshot.stories[&untouched]));
        assert!(Arc::ptr_eq(&d.spreads[0], &snapshot.spreads[0]));
        let unchanged = d.clone();
        let mut calls = 0;
        assert_eq!(d.update_placed_items(|_| false, |_| calls += 1), 0);
        assert_eq!(calls, 0);
        assert!(d.spreads.iter().zip(&unchanged.spreads).all(|(a, b)| Arc::ptr_eq(a, b)));
        assert!(d.parents.iter().zip(&unchanged.parents).all(|(a, b)| Arc::ptr_eq(a, b)));
        assert!(d.stories.iter().all(|(id, st)| Arc::ptr_eq(st, &unchanged.stories[id])));
    }
    /// Verify recursive placement traversal respects its maximum nesting depth.
    #[test]
    fn exhaustive_placements_bound_nested_stories_and_groups() {
        let mut d = Document::new(&Default::default());
        let layer = d.default_layer();
        let target = ItemId(d.alloc());
        let mut item = Item::new(target, layer, Shape::Rectangle, Default::default());
        for _ in 0..MAX_PLACEMENT_DEPTH + 2 {
            let mut group = Item::new(ItemId(d.alloc()), layer, Shape::Rectangle, Default::default());
            group.content = Content::Group { items: vec![Arc::new(item)] };
            item = group;
        }
        d.insert_item(SpreadRef::Doc(0), item, None).unwrap();
        assert!(!d.placed_items().iter().any(|i| i.id == target));
        let mut calls = 0;
        assert_eq!(d.update_placed_items(|i| i.id == target, |_| calls += 1), 0);
        assert_eq!(calls, 0);

        let nested = ItemId(d.alloc());
        let sid = StoryId(d.alloc());
        let mut story = Story::new(sid);
        story.insert_object(
            0,
            crate::AnchoredObject {
                item: Item::new(nested, layer, Shape::Rectangle, Default::default()),
                position: Default::default(),
                caption_id: None,
            },
        );
        for _ in 0..MAX_PLACEMENT_DEPTH + 2 {
            let mut outer = Story::new(sid);
            outer.notes.push(Arc::new(crate::Footnote { id: 1, text: story }));
            story = outer;
        }
        d.stories.insert(sid, Arc::new(story));
        assert!(!d.placed_items().iter().any(|i| i.id == nested));
        assert_eq!(d.update_placed_items(|i| i.id == nested, |_| calls += 1), 0);
        assert_eq!(calls, 0);
    }

    /// A text frame made by any command takes the default text frame style's Text Frame General
    /// Options, as well as its fill and stroke.
    #[test]
    fn a_new_text_frame_takes_the_default_styles_text_frame_options() {
        let mut d = Document::new(&Default::default());
        let layer = d.default_layer();
        let name = d.styles.default_text_frame.clone();
        let os = d.styles_mut().object.iter_mut().find(|o| o.name == name).unwrap();
        os.text_frame = Some(crate::TextFrameOptions { columns: 3, inset: [5.0; 4], ..Default::default() });
        os.fill = Some(crate::Fill { swatch: "[Paper]".into(), ..Default::default() });
        let (id, _) = d.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 80.0, 80.0), layer, "Body", Default::default()).unwrap();
        let it = d.item(id).unwrap();
        let o = &it.text_frame().unwrap().options;
        assert_eq!((o.columns, o.inset, it.fill.swatch.as_str()), (3, [5.0; 4], "[Paper]"));
    }

    #[test]
    fn find_gap_extends_across_unobstructed_columns_and_rows() {
        let mut d = Document::new(&Default::default());
        let layer = d.default_layer();
        let rect = |d: &mut Document, r: Rect| {
            let id = ItemId(d.alloc());
            d.insert_item(SpreadRef::Doc(0), Item::new(id, layer, Shape::Rectangle, shapes::rectangle(r)), None).unwrap();
            id
        };
        // Full-width header above and footer below a 2×2 grid, plus another pair below the footer.
        let _header = rect(&mut d, Rect::new(100.0, 20.0, 320.0, 80.0));
        let a = rect(&mut d, Rect::new(100.0, 100.0, 200.0, 200.0));
        let b = rect(&mut d, Rect::new(220.0, 100.0, 320.0, 200.0));
        let c = rect(&mut d, Rect::new(100.0, 220.0, 200.0, 320.0));
        let e = rect(&mut d, Rect::new(220.0, 220.0, 320.0, 320.0));
        let _footer = rect(&mut d, Rect::new(100.0, 340.0, 320.0, 400.0));
        let _below_l = rect(&mut d, Rect::new(100.0, 420.0, 200.0, 500.0));
        let _below_r = rect(&mut d, Rect::new(220.0, 420.0, 320.0, 500.0));

        // Vertical column gap between row 1 items extends to row 2, but stops at the header/footer.
        let v = d.find_gap(SpreadRef::Doc(0), Point::new(210.0, 150.0)).expect("vertical gap");
        assert!(v.vertical);
        assert_eq!(v.before, vec![a, c]);
        assert_eq!(v.after, vec![b, e]);
        assert_eq!(v.rect(), Rect::new(200.0, 100.0, 220.0, 320.0));

        // Adjacent-only (Shift) restricts to the pair directly beside the pointer.
        let local = d.find_gap_in(SpreadRef::Doc(0), Point::new(210.0, 150.0), true).expect("local gap");
        assert_eq!(local.before, vec![a]);
        assert_eq!(local.after, vec![b]);
        assert_eq!(local.rect(), Rect::new(200.0, 100.0, 220.0, 200.0));
        assert!(local.rect().height() < v.rect().height());

        // Horizontal row gap between col 1 items extends across col 2 as well.
        let h = d.find_gap(SpreadRef::Doc(0), Point::new(150.0, 210.0)).expect("horizontal gap");
        assert!(!h.vertical);
        assert_eq!(h.before, vec![a, b]);
        assert_eq!(h.after, vec![c, e]);
        assert_eq!(h.rect(), Rect::new(100.0, 200.0, 320.0, 220.0));

        // At (210, 210) only the header/footer span x=210; the grid frames clip the highlight to the open alley [200, 220].
        let through = d.find_gap(SpreadRef::Doc(0), Point::new(210.0, 210.0)).expect("alley between header and footer");
        assert!(!through.vertical);
        assert_eq!(through.rect(), Rect::new(200.0, 80.0, 220.0, 340.0));

        // Empty corner outside all rows/columns and empty pasteboard above the page report no gap.
        assert!(d.find_gap(SpreadRef::Doc(0), Point::new(50.0, 10.0)).is_none());
        assert!(d.find_gap(SpreadRef::Doc(0), Point::new(210.0, -10.0)).is_none());

        // Two items on the pasteboard above the page still form a vertical gap between them,
        // while empty space between one pasteboard item and the page edge does not.
        let pb_l = rect(&mut d, Rect::new(100.0, -200.0, 200.0, -100.0));
        let pb_r = rect(&mut d, Rect::new(220.0, -200.0, 320.0, -100.0));
        let pb_gap = d.find_gap(SpreadRef::Doc(0), Point::new(210.0, -150.0)).expect("pasteboard gap");
        assert!(pb_gap.vertical);
        assert_eq!(pb_gap.before, vec![pb_l]);
        assert_eq!(pb_gap.after, vec![pb_r]);
        assert_eq!(pb_gap.rect(), Rect::new(200.0, -200.0, 220.0, -100.0));
        assert!(d.find_gap(SpreadRef::Doc(0), Point::new(50.0, -150.0)).is_none());

        // Without spanning header/footer, a plain 2×2 grid's intersection square has no gap.
        let mut grid = Document::new(&Default::default());
        for r in [
            Rect::new(100.0, 100.0, 200.0, 200.0),
            Rect::new(220.0, 100.0, 320.0, 200.0),
            Rect::new(100.0, 220.0, 200.0, 320.0),
            Rect::new(220.0, 220.0, 320.0, 320.0),
        ] {
            rect(&mut grid, r);
        }
        assert!(grid.find_gap(SpreadRef::Doc(0), Point::new(210.0, 210.0)).is_none());

        // A hairline gap narrower than 2 * EDGE_TOL keeps before and after disjoint.
        let left = rect(&mut d, Rect::new(400.0, 100.0, 450.0, 200.0));
        let right = rect(&mut d, Rect::new(450.4, 100.0, 500.0, 200.0));
        let thin = d.find_gap(SpreadRef::Doc(0), Point::new(450.2, 150.0)).expect("hairline gap");
        assert_eq!(thin.before, vec![left]);
        assert_eq!(thin.after, vec![right]);

        // A narrower one-sided gap against the page edge beats a wider two-sided gap on the other
        // axis, preserving axis selection for both full and adjacent-only queries.
        let mut narrow_margin = Document::new(&Default::default());
        rect(&mut narrow_margin, Rect::new(0.0, 0.0, 50.0, 500.0));
        rect(&mut narrow_margin, Rect::new(400.0, 0.0, 450.0, 500.0));
        let body = rect(&mut narrow_margin, Rect::new(100.0, 20.0, 350.0, 300.0));
        for adjacent_only in [false, true] {
            let g = narrow_margin.find_gap_in(SpreadRef::Doc(0), Point::new(225.0, 10.0), adjacent_only).expect("top margin gap");
            assert!(!g.vertical, "narrower 20pt page-edge gap should beat 350pt two-sided gap (adjacent_only={adjacent_only})");
            assert!(g.before.is_empty());
            assert_eq!(g.after, vec![body]);
        }
    }

    #[test]
    fn find_gap_stops_at_visible_locked_items_without_targeting_them() {
        for layer_lock in [false, true] {
            let mut d = Document::new(&Default::default());
            let base = d.default_layer();
            let header_layer = if layer_lock {
                let mut l = d.layers[0].clone();
                l.id = LayerId(d.alloc());
                l.name = "Locked".into();
                l.locked = true;
                let id = l.id;
                d.layers.push(l);
                id
            } else {
                base
            };
            let rect_on = |d: &mut Document, layer: LayerId, r: Rect, locked: bool| {
                let id = ItemId(d.alloc());
                let mut it = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(r));
                it.locked = locked;
                d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
                id
            };
            // Two aligned groups separated by a visible locked header (item lock or layer lock).
            let u_l = rect_on(&mut d, base, Rect::new(100.0, 100.0, 200.0, 200.0), false);
            let u_r = rect_on(&mut d, base, Rect::new(220.0, 100.0, 320.0, 200.0), false);
            let header = rect_on(&mut d, header_layer, Rect::new(100.0, 220.0, 320.0, 280.0), !layer_lock);
            let l_l = rect_on(&mut d, base, Rect::new(100.0, 300.0, 200.0, 400.0), false);
            let l_r = rect_on(&mut d, base, Rect::new(220.0, 300.0, 320.0, 400.0), false);

            // Vertical gap in the lower group stops at the locked header and leaves the upper group out.
            let v = d.find_gap(SpreadRef::Doc(0), Point::new(210.0, 350.0)).expect("lower vertical gap");
            assert!(v.vertical);
            assert_eq!(v.before, vec![l_l], "layer_lock={layer_lock}");
            assert_eq!(v.after, vec![l_r], "layer_lock={layer_lock}");
            assert_eq!(v.rect(), Rect::new(200.0, 300.0, 220.0, 400.0), "highlight stops at locked header");
            assert!(!v.before.contains(&u_l) && !v.after.contains(&u_r) && !v.before.contains(&header) && !v.after.contains(&header));

            // Horizontal gap between the locked header and lower group stops at the header's edge
            // and never includes the header as a resize target.
            let h = d.find_gap(SpreadRef::Doc(0), Point::new(150.0, 290.0)).expect("gap below locked header");
            assert!(!h.vertical);
            assert!(h.before.is_empty(), "locked header must not become a resize target (layer_lock={layer_lock})");
            assert_eq!(h.after, vec![l_l, l_r], "layer_lock={layer_lock}");
            assert_eq!(h.rect(), Rect::new(100.0, 280.0, 320.0, 300.0), "highlight stops at header bottom");

            // Hovering directly inside the visible locked header reports no gap.
            assert!(d.find_gap(SpreadRef::Doc(0), Point::new(150.0, 250.0)).is_none());

            // Hiding the locked header removes it from corridor blocking.
            if layer_lock {
                d.layers.iter_mut().find(|l| l.id == header_layer).unwrap().visible = false;
            } else {
                d.item_mut(header).unwrap().hidden = true;
            }
            let unblocked = d.find_gap(SpreadRef::Doc(0), Point::new(210.0, 350.0)).expect("unblocked vertical gap");
            assert_eq!(unblocked.before, vec![u_l, l_l], "hidden locked item does not block corridor");
            assert_eq!(unblocked.after, vec![u_r, l_r]);
        }
    }

    #[test]
    fn find_gap_ignores_enclosing_locked_background_for_item_and_layer_locks() {
        for layer_lock in [false, true] {
            let mut d = Document::new(&Default::default());
            let base = d.default_layer();
            let bg_layer = if layer_lock {
                let mut l = d.layers[0].clone();
                l.id = LayerId(d.alloc());
                l.name = "Locked BG".into();
                l.locked = true;
                let id = l.id;
                d.layers.push(l);
                id
            } else {
                base
            };
            let rect_on = |d: &mut Document, layer: LayerId, r: Rect, locked: bool| {
                let id = ItemId(d.alloc());
                let mut it = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(r));
                it.locked = locked;
                d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
                id
            };
            let bg = rect_on(&mut d, bg_layer, Rect::new(0.0, 0.0, 500.0, 500.0), !layer_lock);
            let a = rect_on(&mut d, base, Rect::new(100.0, 100.0, 200.0, 200.0), false);
            let b = rect_on(&mut d, base, Rect::new(220.0, 100.0, 320.0, 200.0), false);
            let c = rect_on(&mut d, base, Rect::new(100.0, 220.0, 200.0, 320.0), false);
            let e = rect_on(&mut d, base, Rect::new(220.0, 220.0, 320.0, 320.0), false);

            let v = d.find_gap(SpreadRef::Doc(0), Point::new(210.0, 150.0)).expect("vertical gap over locked bg");
            assert!(v.vertical);
            assert_eq!(v.before, vec![a, c], "layer_lock={layer_lock}");
            assert_eq!(v.after, vec![b, e], "layer_lock={layer_lock}");
            assert_eq!(v.rect(), Rect::new(200.0, 100.0, 220.0, 320.0), "layer_lock={layer_lock}");
            assert!(!v.before.contains(&bg) && !v.after.contains(&bg));

            let h = d.find_gap(SpreadRef::Doc(0), Point::new(150.0, 210.0)).expect("horizontal gap over locked bg");
            assert!(!h.vertical);
            assert_eq!(h.before, vec![a, b], "layer_lock={layer_lock}");
            assert_eq!(h.after, vec![c, e], "layer_lock={layer_lock}");
            assert_eq!(h.rect(), Rect::new(100.0, 200.0, 320.0, 220.0), "layer_lock={layer_lock}");
            assert!(!h.before.contains(&bg) && !h.after.contains(&bg));

            // Combined: locked background plus a standalone locked header separating upper and lower groups.
            let mut combined = Document::new(&Default::default());
            let base_c = combined.default_layer();
            let lock_layer = if layer_lock {
                let mut l = combined.layers[0].clone();
                l.id = LayerId(combined.alloc());
                l.name = "Locked".into();
                l.locked = true;
                let id = l.id;
                combined.layers.push(l);
                id
            } else {
                base_c
            };
            let bg_c = rect_on(&mut combined, lock_layer, Rect::new(0.0, 0.0, 500.0, 500.0), !layer_lock);
            let _u_l = rect_on(&mut combined, base_c, Rect::new(100.0, 100.0, 200.0, 200.0), false);
            let _u_r = rect_on(&mut combined, base_c, Rect::new(220.0, 100.0, 320.0, 200.0), false);
            let _header = rect_on(&mut combined, lock_layer, Rect::new(100.0, 220.0, 320.0, 280.0), !layer_lock);
            let l_l = rect_on(&mut combined, base_c, Rect::new(100.0, 300.0, 200.0, 400.0), false);
            let l_r = rect_on(&mut combined, base_c, Rect::new(220.0, 300.0, 320.0, 400.0), false);

            let lower = combined.find_gap(SpreadRef::Doc(0), Point::new(210.0, 350.0)).expect("lower gap over locked bg");
            assert_eq!(lower.before, vec![l_l], "layer_lock={layer_lock}");
            assert_eq!(lower.after, vec![l_r], "layer_lock={layer_lock}");
            assert_eq!(lower.rect(), Rect::new(200.0, 300.0, 220.0, 400.0), "stops at locked header");
            assert!(!lower.before.contains(&bg_c) && !lower.after.contains(&bg_c));
            assert!(combined.find_gap(SpreadRef::Doc(0), Point::new(150.0, 250.0)).is_none(), "standalone locked header still rejects");

            // Bleeding editable frames overlapping a behind locked page background still detect the gap.
            let mut bleed = Document::new(&Default::default());
            let base_b = bleed.default_layer();
            let bg_layer_b = if layer_lock {
                let mut l = bleed.layers[0].clone();
                l.id = LayerId(bleed.alloc());
                l.name = "Locked BG".into();
                l.locked = true;
                let id = l.id;
                bleed.layers.push(l);
                id
            } else {
                base_b
            };
            let _bg_b = rect_on(&mut bleed, bg_layer_b, Rect::new(0.0, 0.0, 612.0, 792.0), !layer_lock);
            let bl = rect_on(&mut bleed, base_b, Rect::new(-9.0, 100.0, 200.0, 200.0), false);
            let br = rect_on(&mut bleed, base_b, Rect::new(220.0, 100.0, 621.0, 200.0), false);
            let bg_gap = bleed.find_gap(SpreadRef::Doc(0), Point::new(210.0, 150.0)).expect("bleed gap over locked bg");
            assert!(bg_gap.vertical);
            assert_eq!(bg_gap.before, vec![bl], "layer_lock={layer_lock}");
            assert_eq!(bg_gap.after, vec![br], "layer_lock={layer_lock}");
        }
    }

    #[test]
    fn find_gap_rejects_enclosing_locked_overlay_above_editable_items() {
        for layer_lock in [false, true] {
            let mut d = Document::new(&Default::default());
            let base = d.default_layer();
            let overlay_layer = if layer_lock {
                let mut l = d.layers[0].clone();
                l.id = LayerId(d.alloc());
                l.name = "Locked Overlay".into();
                l.locked = true;
                let id = l.id;
                d.layers.insert(0, l);
                id
            } else {
                base
            };
            let rect_on = |d: &mut Document, layer: LayerId, r: Rect, locked: bool| {
                let id = ItemId(d.alloc());
                let mut it = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(r));
                it.locked = locked;
                d.insert_item(SpreadRef::Doc(0), it, None).unwrap();
                id
            };
            let _a = rect_on(&mut d, base, Rect::new(100.0, 100.0, 200.0, 200.0), false);
            let _b = rect_on(&mut d, base, Rect::new(220.0, 100.0, 320.0, 200.0), false);
            let _overlay = rect_on(&mut d, overlay_layer, Rect::new(0.0, 0.0, 500.0, 500.0), !layer_lock);

            assert!(
                d.find_gap(SpreadRef::Doc(0), Point::new(210.0, 150.0)).is_none(),
                "locked enclosing overlay above editable items must block gap detection (layer_lock={layer_lock})"
            );
        }
    }
}
