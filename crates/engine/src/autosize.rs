//! Text frame auto-size (Text Frame Options › Auto-Size): frames grow and shrink to fit their text.
//!
//! [`apply`] runs after every undoable command (so the resize is part of the same undo step). Opening
//! a file leaves non-overset frames at the sizes the file gives them, so substitute fonts do not
//! shrink or shift text that already fits. An auto-size frame whose text is overset on open
//! intentionally grows ([`grow_overset`])—even when a missing font was substituted—so text is never
//! left clipped; if resizing cannot cure the overset, the frame keeps its original size. It
//! measures each auto-size frame whose story, styles or own item changed, with the frame opened to
//! [`MAX_SIDE`], and resizes it in its inner space around its reference point, so that point stays
//! put in spread space whatever the frame's transform.
//!
//! Scope: an unthreaded frame or the last frame of a thread. Vertical (Japanese) frames and type
//! on a path are left as they are.

use std::sync::Arc;

use designcraft_compose::{ComposeOptions, ComposedStory, FrameSpec, frame_specs, wrap};
use designcraft_doc::{AutoSize, Document, Item, ItemId, StoryId};
use designcraft_geom::{Affine, Rect, shapes};

/// Auto-size reference points, row-major from top-left (`TextFrameOptions::auto_size_ref`).
pub const REFERENCES: [&str; 9] =
    ["topLeft", "topCenter", "topRight", "leftCenter", "center", "rightCenter", "bottomLeft", "bottomCenter", "bottomRight"];

/// Largest side an auto-sized frame grows to (points).
pub const MAX_SIDE: f64 = 10_000.0;
/// Size differences below this are not worth a resize (points).
pub(crate) const EPS: f64 = 0.01;
/// Bisection steps for multi-column and proportional fitting.
const STEPS: usize = 24;

/// Resize the auto-size frames of `d` that `before` (the document before the edit) had with other
/// text, styles or geometry; every auto-size frame when `before` is `None`. Returns whether any
/// frame changed.
pub fn apply(d: &mut Document, before: Option<&Document>) -> bool {
    let todo = candidates(d, before);
    fit(d, todo)
}

/// Grow the auto-size frames of a document just read from a file whose text does not fit them.
/// A file written by a converter or a script (or by InDesign with other fonts, including missing
/// fonts substituted on open) can store an auto-size frame smaller than its text needs, and
/// InDesign grows such a frame when it opens the file. Opening still leaves every frame whose text
/// fits at the size the file gives it (see the module comment), so only a frame whose story is
/// overset is fitted, and never narrower or shorter. If resizing cannot cure the overset, the frame
/// keeps its original size, as it does if growing it would hide any of a neighbouring story's
/// text. The reference point, the minimum dimensions and the other options apply as in
/// [`fitted`]. Returns whether any frame grew.
pub fn grow_overset(d: &mut Document) -> bool {
    let todo: Vec<(ItemId, StoryId)> = candidates(d, None)
        .into_iter()
        .filter(|&(fid, sid)| d.story(sid).is_some_and(|st| st.frames.last() == Some(&fid)))
        .filter(|&(_, sid)| is_overset(d, sid))
        .collect();
    let mut changed = false;
    // Growing a frame can change text wrap on neighbouring frames, so the frames are refitted from
    // the same list a few times, as `fit` does.
    for _ in 0..3 {
        let mut grew = false;
        for &(fid, sid) in &todo {
            let Some(item) = d.item(fid) else { continue };
            let Some(tf) = item.text_frame() else { continue };
            let rp = tf.options.auto_size_ref;
            let old_path = item.path.clone();
            // The document before the first resize: kept only if the frame must grow.
            let mut before = None;
            let mut cured = false;
            // The grown frame can reach wrap the stored one didn't: measure again with it.
            for _ in 0..3 {
                let Some(old) = d.item(fid).map(Item::inner_bounds) else { break };
                let Some(r) = fitted(d, fid, sid) else { break };
                let (nw, nh) = (r.width().max(old.width()), r.height().max(old.height()));
                if nw <= old.width() + EPS && nh <= old.height() + EPS {
                    break;
                }
                before.get_or_insert_with(|| d.clone());
                if !resize(d, fid, anchor_rect(old, nw, nh, rp)) {
                    break;
                }
                cured = !is_overset(d, sid);
                if cured {
                    break;
                }
            }
            let Some(before) = before else { continue };
            if cured && neighbours_keep_text(&before, d, fid, sid) {
                grew = true;
            } else if let Some(it) = d.item_mut(fid) {
                it.path = old_path;
            }
        }
        changed |= grew;
        if !grew {
            break;
        }
    }
    changed
}

fn is_overset(d: &Document, sid: StoryId) -> bool {
    designcraft_compose::compose_story(d, sid, &ComposeOptions::default()).is_overset()
}

/// How far a story's text shows.
struct ShownExtent {
    /// The first overset byte, [`usize::MAX`] if it all fits.
    overset_byte: usize,
    /// Table rows placed: a split table can lose rows while the byte stays at its paragraph.
    table_rows: usize,
}

impl ShownExtent {
    /// Whether this shows all the text and table rows that `before` showed.
    fn shows_at_least(&self, before: &Self) -> bool {
        self.overset_byte >= before.overset_byte && self.table_rows >= before.table_rows
    }
}

fn shown_extent(d: &Document, sid: StoryId) -> ShownExtent {
    let cs = designcraft_compose::compose_story(d, sid, &ComposeOptions::default());
    ShownExtent {
        overset_byte: cs.overset_at.unwrap_or(usize::MAX),
        table_rows: cs.frames.iter().flat_map(|f| &f.tables).map(|t| t.rows.len()).sum(),
    }
}

/// Whether the stories next to frame `fid` of story `sid` still show in `after` all they showed in
/// `before`, the document before the frame was resized.
///
/// Only the overset byte and table rows are compared ([`ShownExtent`]): text clipped inside a
/// fixed-height table cell and footnotes are not measured.
fn neighbours_keep_text(before: &Document, after: &Document, fid: ItemId, sid: StoryId) -> bool {
    affected_stories(before, after, fid, sid).into_iter().all(|other| shown_extent(after, other).shows_at_least(&shown_extent(before, other)))
}

/// The stories other than `sid` that resizing frame `fid` of story `sid`, from `before` to `after`,
/// can reflow. None unless the frame's top-level item holds text wrap or `sid` anchors wrapping
/// objects.
///
/// They are the stories with a frame on the frame's spread, or on a spread where an anchored wrap
/// object of a story on the frame's spread moved, appeared or disappeared. That is one hop, as
/// composition takes anchored wrap: [`designcraft_compose::compose_story`] composes each neighbour
/// without its own neighbours' anchored wrap. So only the wrapping stories on the frame's spread
/// are composed here.
pub(crate) fn affected_stories(before: &Document, after: &Document, fid: ItemId, sid: StoryId) -> Vec<StoryId> {
    let Some(loc) = after.find(fid) else { return Vec::new() };
    let mut wraps = after.story(sid).is_some_and(wrap::has_wrapping_objects);
    if let Some(top) = loc.path.first().and_then(|&i| after.spread(loc.spread)?.items.get(i)) {
        top.walk(&mut |it| wraps |= it.has_wrap());
    }
    if !wraps {
        return Vec::new();
    }
    let has_frame_on = |frames: &[ItemId], spreads: &[_]| frames.iter().any(|&f| after.find(f).is_some_and(|l| spreads.contains(&l.spread)));
    let mut spreads = vec![loc.spread];
    for (&id, _) in after.stories.iter().filter(|(_, st)| wrap::has_wrapping_objects(st) && has_frame_on(&st.frames, &[loc.spread])) {
        let (was, is) = (wrap_placements(before, id), wrap_placements(after, id));
        let moved = was.iter().filter(|p| !is.iter().any(|q| p.same(q))).chain(is.iter().filter(|q| !was.iter().any(|p| p.same(q))));
        for frame_loc in moved.filter_map(|p| after.find(p.frame)) {
            if !spreads.contains(&frame_loc.spread) {
                spreads.push(frame_loc.spread);
            }
        }
    }
    after.stories.iter().filter(|(id, st)| **id != sid && has_frame_on(&st.frames, &spreads)).map(|(&id, _)| id).collect()
}

/// Where a wrapping anchored object is placed: the frame, and its box in that frame's inner space.
struct WrapPlacement {
    frame: ItemId,
    /// Index in the story's objects.
    index: usize,
    rect: Rect,
}

impl WrapPlacement {
    fn same(&self, o: &Self) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() < EPS;
        self.frame == o.frame
            && self.index == o.index
            && near(self.rect.x0, o.rect.x0)
            && near(self.rect.y0, o.rect.y0)
            && near(self.rect.x1, o.rect.x1)
            && near(self.rect.y1, o.rect.y1)
    }
}

/// The wrapping anchored objects of story `sid` as its neighbours see them: composed without their
/// anchored wrap.
fn wrap_placements(d: &Document, sid: StoryId) -> Vec<WrapPlacement> {
    let Some(story) = d.story(sid) else { return Vec::new() };
    let cs = wrap::compose_specs_among(d, story, &frame_specs(d, sid), &ComposeOptions::default(), &[]);
    let mut out = Vec::new();
    for ft in &cs.frames {
        for o in &ft.objects {
            if story.objects.get(o.index).is_some_and(|obj| obj.item.has_wrap() && !obj.item.hidden) {
                let rect = Rect::new(o.origin.x, o.origin.y, o.origin.x + o.size.0, o.origin.y + o.size.1);
                out.push(WrapPlacement { frame: ft.frame, index: o.index, rect });
            }
        }
    }
    out
}

/// Resize the frames `todo` to fit their text. Measuring is exact, so the second pass only
/// re-checks the frames the first one resized (their own wrap or neighbours may differ); the cap
/// keeps a pathological wrap from oscillating.
pub fn fit(d: &mut Document, mut todo: Vec<(ItemId, StoryId)>) -> bool {
    let mut changed = false;
    for _ in 0..3 {
        if todo.is_empty() {
            break;
        }
        let mut resized = Vec::new();
        for (fid, sid) in todo {
            if let Some(r) = fitted(d, fid, sid)
                && resize(d, fid, r)
            {
                resized.push((fid, sid));
            }
        }
        changed |= !resized.is_empty();
        todo = resized;
    }
    changed
}

/// Auto-size frames (id, story) whose story, styles or item changed since `before` (all of them
/// without it).
pub fn candidates(d: &Document, before: Option<&Document>) -> Vec<(ItemId, StoryId)> {
    fn walk_item(it: &Item, out: &mut Vec<(ItemId, StoryId)>) {
        if let Some(tf) = it.text_frame()
            && tf.options.auto_size != AutoSize::Off
        {
            out.push((it.id, tf.story));
        }
        for child in it.children() {
            walk_item(child, out);
        }
    }
    let mut all = Vec::new();
    for sp in d.spreads.iter().chain(d.parents.iter()) {
        sp.items.for_each_with_flag(designcraft_doc::ItemFlags::AUTO_SIZE, |it| walk_item(it, &mut all));
    }
    if all.is_empty() {
        return all;
    }
    let Some(b) = before else { return all };
    let styles_same = Arc::ptr_eq(&d.styles, &b.styles);
    all.retain(|(fid, sid)| {
        let story_same = match (d.stories.get(sid), b.stories.get(sid)) {
            (Some(x), Some(y)) => Arc::ptr_eq(x, y),
            _ => false,
        };
        // The frame and the frames before it in the thread (they decide where its text starts).
        let same = |id: &ItemId| match (d.item(*id), b.item(*id)) {
            (Some(x), Some(y)) => x == y,
            _ => false,
        };
        let frames_same = same(fid) && d.stories.get(sid).is_some_and(|st| st.frames.iter().all(same));
        !(styles_same && story_same && frames_same)
    });
    all
}

/// What one composition of the frame says: the text height from the area top, the width the
/// longest line needs, and whether all of the story fits.
struct Measure {
    height: f64,
    width: f64,
    fits: bool,
    /// Baselines the lines stand on: a line split by wrap counts once.
    baselines: usize,
    /// The lowest of those baselines: wrap can push the text down.
    lowest: f64,
}

/// The frame's new inner bounds, if auto-size applies and they differ from the current ones.
pub fn fitted(d: &Document, fid: ItemId, sid: StoryId) -> Option<Rect> {
    let item = d.item(fid)?;
    let tf = item.text_frame()?;
    let o = &tf.options;
    if o.auto_size == AutoSize::Off || o.path.is_some() || d.frame_vertical(item) {
        return None;
    }
    let story = d.story(sid)?;
    if story.frames.last() != Some(&fid) {
        return None;
    }
    let r = item.inner_bounds();
    let (w, h) = (r.width(), r.height());
    if !(w.is_finite() && h.is_finite() && r.x0.is_finite() && r.y0.is_finite()) {
        return None;
    }
    let inset = o.inset.map(|v| if v.is_finite() { v.clamp(0.0, MAX_SIDE) } else { 0.0 });
    // The text area also loses the part of a visible stroke inside the frame, on each edge.
    let stroke = item.stroke_inside().clamp(0.0, MAX_SIDE);
    let (pad_w, pad_h) = (inset[1] + inset[3] + 2.0 * stroke, inset[0] + inset[2] + 2.0 * stroke);
    let specs = frame_specs(d, sid);
    let idx = specs.iter().position(|s| s.id == fid)?;
    let neighbours = wrap::neighbour_compositions(d, sid);
    let columns = o.columns.max(1);
    let gutter = if o.gutter.is_finite() { o.gutter.clamp(0.0, MAX_SIDE) } else { 0.0 };
    // Compose with the frame's text area set to `aw` × `ah`, with or without text wrap.
    let compose = |aw: f64, ah: f64, wrapped: bool| -> Option<Measure> {
        let mut specs: Vec<FrameSpec> = specs.clone();
        let s = specs.get_mut(idx)?;
        let a = s.area;
        let area = Rect::new(a.x0, a.y0, a.x0 + aw.clamp(0.0, MAX_SIDE), a.y0 + ah.clamp(0.0, MAX_SIDE));
        s.area = area;
        if !wrapped {
            s.opts.ignore_wrap = true;
            s.exclusions.clear();
        }
        let cs: ComposedStory = wrap::compose_specs_among(d, story, &specs, &ComposeOptions::default(), &neighbours);
        let ft = cs.frame(fid)?;
        let width = ft
            .lines
            .iter()
            .map(|l| {
                // The first line's ink holds its drop cap; the lines beside the cap start after it, from the left
                // indent (which may be negative), as composition places them.
                let beside = if l.drop_cap.is_some() { 0.0 } else { l.cap_indent.max(0.0) };
                let col = ft.columns.get(l.column as usize).copied().unwrap_or(area);
                let (lo, hi) = l.glyphs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), g| (lo.min(g.x), hi.max(g.x + g.adv)));
                let ink = if hi >= lo { hi - lo } else { 0.0 };
                // The line slot is the column minus wrap; the paragraph's indents are inside it (a drop cap replaces the first-line indent).
                let (start, end) = story.paras.get(l.para).map_or((0.0, 0.0), |pf| {
                    let (pp, _) = d.styles.resolve_para(pf);
                    let first = if l.first_in_para && l.drop_cap.is_none() { pp.first_line_indent } else { 0.0 };
                    (pp.left_indent + first, pp.right_indent)
                });
                ink + (l.x0 - col.x0).max(0.0) + (col.x1 - l.x1).max(0.0) + (start + beside).max(0.0) + end.max(0.0)
            })
            .fold(0.0, f64::max);
        let width = columns as f64 * width + (columns - 1) as f64 * gutter;
        let height = if ft.lines.is_empty() { 0.0 } else { ft.content_height };
        let mut baselines: Vec<(u64, u64)> = ft.lines.iter().map(|l| (u64::from(l.column), l.baseline.to_bits())).collect();
        baselines.sort_unstable();
        baselines.dedup();
        let lowest = ft.lines.iter().map(|l| l.baseline).fold(0.0, f64::max);
        Some(Measure { height, width, fits: cs.overset_at.is_none(), baselines: baselines.len(), lowest })
    };
    let measure = |aw: f64, ah: f64| compose(aw, ah, true);
    // Height of the text set `aw` wide (a multi-column frame by bisection: its text spreads over the
    // columns).
    let text_height = |aw: f64| -> Option<f64> {
        let tall = measure(aw, MAX_SIDE)?;
        if columns == 1 || !tall.fits {
            return Some(tall.height);
        }
        let (mut lo, mut hi) = (0.0, tall.height);
        for _ in 0..STEPS {
            if hi - lo < EPS {
                break;
            }
            let mid = (lo + hi) / 2.0;
            if measure(aw, mid).is_some_and(|m| m.fits) { hi = mid } else { lo = mid }
        }
        Some(hi)
    };
    // Width of the longest line set without breaks (plus a hair, so it doesn't break when set).
    // It is measured without wrap, whose cut would otherwise count the whole unused column, and
    // widened only if wrap, at that width, breaks the text or pushes it lower than in the widest.
    let unbroken_width = || -> Option<f64> {
        let clear = compose(MAX_SIDE, MAX_SIDE, false)?;
        let width = clear.width + EPS;
        let widest = measure(MAX_SIDE, MAX_SIDE)?;
        if !widest.fits || widest.baselines > clear.baselines {
            return Some(width);
        }
        let sets = |aw: f64| measure(aw, MAX_SIDE).is_some_and(|m| m.fits && m.baselines <= clear.baselines && m.lowest <= widest.lowest + EPS);
        if sets(width) {
            return Some(width);
        }
        let (mut lo, mut hi) = (width, MAX_SIDE);
        for _ in 0..STEPS {
            if hi - lo < EPS {
                break;
            }
            let mid = (lo + hi) / 2.0;
            if sets(mid) { hi = mid } else { lo = mid }
        }
        Some(hi)
    };
    let minimum = |on: bool, v: f64| if on && v.is_finite() { v.clamp(0.0, MAX_SIDE) } else { 0.0 };
    let min_h = minimum(o.auto_size_use_min_height, o.auto_size_min_height);
    let min_w = minimum(o.auto_size_use_min_width, o.auto_size_min_width);
    let nlb = o.auto_size_no_line_breaks;
    let (nw, nh) = match o.auto_size {
        AutoSize::Off => return None,
        AutoSize::HeightOnly => (w, text_height(w - pad_w)? + pad_h),
        AutoSize::WidthOnly => (unbroken_width()? + pad_w, h),
        AutoSize::HeightAndWidth if nlb => {
            let nw = (unbroken_width()? + pad_w).max(min_w);
            (nw, text_height(nw - pad_w)? + pad_h)
        }
        AutoSize::HeightAndWidth => (w, text_height(w - pad_w)? + pad_h),
        AutoSize::HeightAndWidthProportionally => {
            if w < EPS || h < EPS {
                return None;
            }
            let k = if nlb {
                let nw = (unbroken_width()? + pad_w).max(min_w);
                let nh = text_height(nw - pad_w)? + pad_h;
                (nw / w).max(nh / h)
            } else {
                // The smallest scale at which the text fits the scaled frame: the text gets
                // shorter as the frame widens, the frame taller, so one crossing. (Columns are not
                // balanced here: the text height is measured as one column.)
                let fits = |k: f64| measure(w * k - pad_w, MAX_SIDE).is_some_and(|m| m.height + pad_h <= h * k + EPS);
                let (mut lo, mut hi) = (EPS / w.min(h), MAX_SIDE / w.max(h));
                if !fits(hi) {
                    lo = hi;
                }
                for _ in 0..STEPS {
                    if hi - lo < 1e-4 {
                        break;
                    }
                    let mid = (lo + hi) / 2.0;
                    if fits(mid) { hi = mid } else { lo = mid }
                }
                hi.max(min_w / w).max(min_h / h)
            };
            (w * k, h * k)
        }
    };
    let grows_w = !matches!(o.auto_size, AutoSize::HeightOnly);
    let grows_h = !matches!(o.auto_size, AutoSize::WidthOnly);
    let nw = if grows_w { nw.max(min_w).max(pad_w) } else { w };
    let nh = if grows_h { nh.max(min_h).max(pad_h) } else { h };
    if !(nw.is_finite() && nh.is_finite()) {
        return None;
    }
    let (nw, nh) = (nw.clamp(0.0, MAX_SIDE), nh.clamp(0.0, MAX_SIDE));
    if (nw - w).abs() < EPS && (nh - h).abs() < EPS {
        return None;
    }
    Some(anchor_rect(r, nw, nh, o.auto_size_ref))
}

/// Resize `r` to `nw` × `nh` keeping its `auto_size_ref` point (row-major from top-left) fixed.
fn anchor_rect(r: Rect, nw: f64, nh: f64, auto_size_ref: u8) -> Rect {
    let at = |lo: f64, size: f64, new: f64, k: u8| match k {
        0 => lo,
        1 => lo + (size - new) / 2.0,
        _ => lo + size - new,
    };
    let rp = auto_size_ref.min(8);
    let x0 = at(r.x0, r.width(), nw, rp % 3);
    let y0 = at(r.y0, r.height(), nh, rp / 3);
    Rect::new(x0, y0, x0 + nw, y0 + nh)
}

/// Give frame `fid` the inner bounds `to` (its path scaled into them).
pub(crate) fn resize(d: &mut Document, fid: ItemId, to: Rect) -> bool {
    let Some(it) = d.item_mut(fid) else { return false };
    let r = it.inner_bounds();
    if r.width() < EPS || r.height() < EPS {
        it.path = shapes::rectangle(to);
    } else {
        let xf = Affine::translate((to.x0, to.y0))
            * Affine::scale_non_uniform(to.width() / r.width(), to.height() / r.height())
            * Affine::translate((-r.x0, -r.y0));
        it.path.transform(xf);
    }
    true
}
