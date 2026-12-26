//! Selection tool (V) and Direct Selection tool (A).
//!
//! Click selects the frontmost item (Shift toggles; a click on one of several selected items makes
//! it the key object for Align, a second click drops it), drag moves (Alt duplicates, Shift constrains),
//! the 8 bounding-box handles resize (Shift keeps proportions, Alt from centre, Cmd scales content),
//! empty-canvas drags make a marquee (it selects the ruler guides it crosses when it touches no
//! object), double-clicking a text frame switches to the Type tool and
//! double-clicking a handle fits the frame to its content (corner: both sides, edge: that one).
//! A click on a selected text frame's in or out port loads the text cursor (see [`crate::thread`]).
//!
//! Content (a placed graphic, or items pasted into a frame) moves inside its frame: the Direct
//! Selection tool selects and drags it, the Selection tool drags it by the content grabber (the
//! circle at the frame's centre), and double-clicking a frame toggles between frame and content.
//!
//! A selected rectangle frame shows the live-corner widget: clicking it shows a diamond at each
//! corner; dragging a diamond sets the corner size (Shift: that corner only), Alt-clicking one
//! steps its shape (Shift+Alt: every corner). Escape or clicking empty canvas ends corner editing.
//! A selected placed graphic shows its own bounding box: its handles resize the graphic (Shift keeps
//! its proportions, Alt from its centre) and leave the frame as it is.
//!
//! Escape during a drag puts back what it moved, resized or turned, and the engine puts the
//! selection back to what the press had; an anchored resize, which only drags an outline, just
//! drops the outline.

use designcraft_doc::{Content, Item, ItemId, SpreadRef};
use designcraft_geom::{Affine, Point, Rect, Vec2};
use serde_json::{Value, json};

use crate::corners::{self, LiveFrame};
use crate::thread::Loaded;
use crate::{
    Action, Cursor, Gesture, Mods, Overlay, OverlayRole, PointerEvent, PointerKind, SnapRequest, Tool, ToolContext, ToolKey, rect_json, spread_json,
};

#[derive(Clone, Debug)]
enum Drag {
    None,
    Pending {
        start: Point,
        hit: bool,
        /// The drag moves the selection's content inside its frames.
        content: bool,
    },
    Move {
        start: Point,
        origin_spread: SpreadRef,
        bounds0: Option<Rect>,
        item_bounds0: Vec<(SpreadRef, bool, Rect)>,
        exclude: Vec<ItemId>,
        content: bool,
    },
    Resize {
        handle: usize,
        start: Point,
        from: Rect,
        spread: SpreadRef,
    },
    /// Resizing one turned object along its own axes (see [`turned_box`]): `from` is its box in
    /// its own space, `to_inner` maps spread points there.
    ResizeTurned {
        id: ItemId,
        handle: usize,
        start: Point,
        from: Rect,
        to_inner: Affine,
        spread: SpreadRef,
    },
    /// Resizing a selected placed graphic by its own bounding-box handles (`from`: its bounds on
    /// the spread at pointer down).
    ContentResize {
        id: ItemId,
        handle: usize,
        from: Rect,
        spread: SpreadRef,
    },
    AnchoredContent {
        sel: designcraft_doc::AnchoredSel,
        start: Point,
        canvas_to_frame: Affine,
        scale_frame: Option<Rect>,
    },
    Rotate {
        center: Point,
        start_angle: f64,
        start_rotation: Option<f64>,
    },
    /// Resizing a selected anchored object by a handle: `from` its bounds on `spread` and `local`
    /// its bounds in its own space, at pointer down. As in InDesign, only an outline follows the
    /// pointer (`to`, on the spread, with the pointer and Cmd); the object resizes on release,
    /// when the text places it again.
    AnchoredResize {
        sel: designcraft_doc::AnchoredSel,
        handle: usize,
        from: Rect,
        local: Rect,
        spread: SpreadRef,
        to: Option<(Rect, Point, bool)>,
    },
    /// Moving a custom-positioned anchored object: its X and Y offsets follow the pointer, so it
    /// stays anchored and the text flows around its new place. `moved` is set once the pointer
    /// passes the drag threshold; a plain click leaves it false and commits nothing.
    AnchoredMove {
        sel: designcraft_doc::AnchoredSel,
        frame: ItemId,
        start: Point,
        spread: SpreadRef,
        from: Rect,
        delta: designcraft_geom::Vec2,
    },
    /// Dragging the blue anchor badge onto a text frame to anchor (or re-anchor) at that point.
    AnchorToText {
        item: Option<ItemId>,
        anchored: Option<designcraft_doc::AnchoredSel>,
        start: Point,
        cur: Point,
        target: Option<(designcraft_doc::StoryId, usize, Point)>,
    },
    Marquee {
        start: Point,
        cur: Point,
    },
    /// A press with the loaded text cursor.
    Place {
        start: Point,
        cur: Point,
    },
    /// Dragging live-corner diamond `corner`. `frame` is read at pointer down: during the drag
    /// the document is the previous preview.
    Corner {
        frame: LiveFrame,
        corner: usize,
        start: Point,
    },
    /// Dragging a type-on-a-path bracket along its path (`end`: the end bracket).
    Bracket {
        id: ItemId,
        end: bool,
    },
    Anchor {
        id: u64,
        si: usize,
        ai: usize,
        handle: Option<&'static str>,
        start: Point,
        /// Spread and the anchor's spread position at pointer down.
        /// None when that point could not be read. The live document during a drag is the
        /// previous preview, so the snap must not read the anchor from it again.
        at: Option<(SpreadRef, Point)>,
        /// The other selected anchor points, which move with it: (item, subpath, anchor).
        others: Vec<(u64, usize, usize)>,
        /// The points are on the items' text wrap outlines ([`crate::wrap_anchors`]).
        wrap: bool,
    },
}

/// Half the length of a path-type bracket, in screen pixels.
const BRACKET_PX: f64 = 9.0;

/// A selected type-on-a-path item's path (inner space), its inner → canvas transform and its
/// brackets' arc lengths (start, end).
fn path_type_of(cx: &ToolContext, id: ItemId) -> Option<(designcraft_geom::warp::PathWarp, designcraft_geom::Affine, f64, f64)> {
    let it = cx.doc.item(id)?;
    let pt = it.text_frame()?.options.path.as_ref()?;
    let warp = designcraft_geom::warp::PathWarp::new(&it.path.to_bezpath(), pt.flip);
    let end = pt.end.unwrap_or(warp.length()).min(warp.length());
    Some((warp, cx.item_canvas_xf(id)? * it.xf, pt.start, end))
}

/// The bracket line at arc length `s`: across the path, `BRACKET_PX` either side (canvas).
fn bracket_line(cx: &ToolContext, warp: &designcraft_geom::warp::PathWarp, xf: designcraft_geom::Affine, s: f64) -> Option<(Point, Point)> {
    let (p, a) = warp.at(s)?;
    let c = xf * p;
    let t = xf * (p + designcraft_geom::Vec2::new(a.cos(), a.sin())) - c;
    let n = designcraft_geom::Vec2::new(-t.y, t.x);
    let n = n / n.hypot().max(1e-9) * cx.tol(BRACKET_PX);
    Some((c - n, c + n))
}

/// The bracket of a selected type-on-a-path item under `p` (canvas): (item, whether it is the end
/// bracket).
fn bracket_at(cx: &ToolContext, p: Point) -> Option<(ItemId, bool)> {
    let tol = cx.tol(BRACKET_PX);
    cx.selection.items.iter().find_map(|id| {
        let (warp, xf, start, end) = path_type_of(cx, *id)?;
        if cx.doc.item(*id).is_some_and(|it| it.locked) {
            return None;
        }
        let near = |s: f64| warp.at(s).is_some_and(|(q, _)| (xf * q - p).hypot() <= tol);
        // The end bracket first: with both brackets at one point, it can still be pulled back.
        if near(end) {
            Some((*id, true))
        } else if near(start) {
            Some((*id, false))
        } else {
            None
        }
    })
}

/// Anchor or handle of a selected item under `p` (canvas): (item, subpath, anchor, handle).
pub fn anchor_at(cx: &ToolContext, p: Point) -> Option<(u64, usize, usize, Option<&'static str>)> {
    anchor_at_in(cx, &cx.selection.items, p)
}

/// Whether the Direct Selection tool shows (and lets you drag) a direction handle of anchor `ai`
/// of a sub-path of `n` anchors, as InDesign: both handles of a selected anchor, and on its
/// neighbours the handle that shapes the segment to it (`out`: the outgoing handle). With no
/// anchor selected no handle shows.
pub fn handle_shown(n: usize, closed: bool, ai: usize, out: bool, chosen: impl Fn(usize) -> bool) -> bool {
    if chosen(ai) {
        return true;
    }
    let neighbour = if out {
        if ai + 1 < n { Some(ai + 1) } else { closed.then_some(0) }
    } else if ai > 0 {
        Some(ai - 1)
    } else {
        closed.then(|| n.saturating_sub(1))
    };
    neighbour.is_some_and(chosen)
}

/// [`anchor_at`] over the given items. Of the direction handles, only those [`handle_shown`]
/// shows are found.
pub fn anchor_at_in(cx: &ToolContext, ids: &[designcraft_doc::ItemId], p: Point) -> Option<(u64, usize, usize, Option<&'static str>)> {
    let tol = cx.tol(5.0);
    ids.iter().find_map(|id| {
        let (it, xf) = (cx.doc.item(*id)?, cx.item_canvas_xf(*id)?);
        let (si, ai, h) = path_anchor_at(&it.path, xf * it.xf, p, tol, |si, a| cx.selection.anchors.contains(&(*id, si, a)))?;
        Some((id.0, si, ai, h))
    })
}

/// The anchor of `path` (drawn on the canvas through `m`) within `tol` of canvas point `p`, or a
/// direction handle [`handle_shown`] shows with the anchors `chosen` (subpath, anchor) selected:
/// (subpath, anchor, handle).
pub fn path_anchor_at(
    path: &designcraft_geom::PathData,
    m: Affine,
    p: Point,
    tol: f64,
    chosen: impl Fn(usize, usize) -> bool,
) -> Option<(usize, usize, Option<&'static str>)> {
    for (si, sp) in path.subpaths.iter().enumerate() {
        for (ai, a) in sp.anchors.iter().enumerate() {
            if ((m * a.p) - p).hypot() <= tol {
                return Some((si, ai, None));
            }
            let shown = |out: bool| handle_shown(sp.anchors.len(), sp.closed, ai, out, |a| chosen(si, a));
            if a.has_in() && shown(false) && ((m * a.h_in) - p).hypot() <= tol {
                return Some((si, ai, Some("in")));
            }
            if a.has_out() && shown(true) && ((m * a.h_out) - p).hypot() <= tol {
                return Some((si, ai, Some("out")));
            }
        }
    }
    None
}

/// Spread holding the anchor, and the anchor in that spread's coordinates.
fn anchor_spread_point(cx: &ToolContext, id: u64, si: usize, ai: usize) -> Option<(SpreadRef, Point)> {
    let item_id = ItemId(id);
    let loc = cx.doc.find(item_id)?;
    let it = cx.doc.item(item_id)?;
    let local = it.path.subpaths.get(si)?.anchors.get(ai)?.p;
    Some((loc.spread, (cx.doc.parent_xf(&loc) * it.xf) * local))
}

/// Spread-space correction as a canvas delta. Translation cancels, leaving the linear part of `xf`.
fn spread_delta_to_canvas(xf: Affine, d: Vec2) -> Vec2 {
    (xf * Point::new(d.x, d.y)) - (xf * Point::ORIGIN)
}

/// True intersection of two rectangles, returning `None` when they are disjoint (unlike
/// `kurbo::Rect::intersect`, which clamps disjoint bounds to zero area). Boundary touches and
/// zero-width/zero-height lines inside `b` return `Some`.
fn clip_rect(a: Rect, b: Rect) -> Option<Rect> {
    let (x0, x1) = (a.x0.max(b.x0), a.x1.min(b.x1));
    let (y0, y1) = (a.y0.max(b.y0), a.y1.min(b.y1));
    (x0 <= x1 && y0 <= y1).then_some(Rect::new(x0, y0, x1, y1))
}

/// Starting bounds for a move drag: the content's bounds (with no per-item bounds), or the
/// selection's visible bounds plus each unlocked item's own bounds.
fn move_start_bounds(cx: &ToolContext, content: bool, exclude: &[ItemId]) -> (Option<Rect>, Vec<(SpreadRef, bool, Rect)>) {
    if content { (content_bounds(cx), Vec::new()) } else { (cx.selection_visible_bounds(), moving_item_bounds(cx, exclude)) }
}

/// For each unlocked id in `ids` (in that order): its spread, whether it is a top-level item and
/// its visible bounds in spread coordinates. Found in one walk of the document (a search per id
/// made a big selection quadratic), with the same first match per id as `Document::find`.
fn moving_item_bounds(cx: &ToolContext, ids: &[ItemId]) -> Vec<(SpreadRef, bool, Rect)> {
    let mut want: std::collections::HashSet<ItemId> = ids.iter().copied().collect();
    let mut found: std::collections::HashMap<ItemId, (SpreadRef, bool, Rect)> = std::collections::HashMap::new();
    'spreads: for r in cx.doc.spread_refs() {
        let Some(sp) = cx.doc.spread(r) else { continue };
        for top in &sp.items {
            // Pre-order with an explicit stack: a deep group tree must not exhaust the call stack.
            let mut stack = vec![(std::slice::from_ref(top).iter(), Affine::IDENTITY, true)];
            while let Some((kids, parent, top_level)) = stack.last_mut() {
                let (parent, top_level) = (*parent, *top_level);
                let Some(it) = kids.next() else {
                    stack.pop();
                    continue;
                };
                if want.remove(&it.id)
                    && !it.locked
                    && let Some(b) = crate::layout::item_visible_bounds(it)
                {
                    found.insert(it.id, (r, top_level, parent.transform_rect_bbox(b)));
                }
                if want.is_empty() {
                    break 'spreads;
                }
                if !it.children().is_empty() {
                    stack.push((it.children().iter(), parent * it.xf, false));
                }
            }
        }
        if want.is_empty() {
            break;
        }
    }
    ids.iter().filter_map(|id| found.get(id).copied()).collect()
}

/// The anchor points inside `r` (canvas) of the unlocked, visible paths, groups' members included.
fn anchors_in(cx: &ToolContext, r: Rect) -> Vec<(ItemId, usize, usize)> {
    fn walk_item(cx: &ToolContext, it: &Item, r: Rect, out: &mut Vec<(ItemId, usize, usize)>) {
        let locked = it.locked || cx.doc.layer(it.layer).is_some_and(|l| l.locked || !l.visible);
        if locked || it.hidden {
            return;
        }
        if let Content::Group { items } = &it.content {
            for child in items {
                walk_item(cx, child, r, out);
            }
            return;
        }
        let Some(xf) = cx.item_canvas_xf(it.id) else { return };
        let m = xf * it.xf;
        for (si, ai, a) in it.path.anchors() {
            let q = m * a.p;
            if q.x >= r.x0 && q.x <= r.x1 && q.y >= r.y0 && q.y <= r.y1 {
                out.push((it.id, si, ai));
            }
        }
    }
    let mut out = Vec::new();
    for slot in &cx.layout.slots {
        let Some(clip) = clip_rect(r, slot.pasteboard) else {
            continue;
        };
        if let Some(sp) = cx.doc.spread(slot.spread) {
            for it in &sp.items {
                walk_item(cx, it, clip, &mut out);
            }
        }
    }
    out
}

/// The ruler guides a marquee `r` (canvas) crosses that can be selected, as `guide.select`
/// takes them: none while guides are hidden or locked.
fn guides_crossing(cx: &ToolContext, r: Rect) -> Vec<Value> {
    if !cx.snap.show_guides || cx.snap.guides_locked {
        return vec![];
    }
    let mut out = Vec::new();
    for slot in &cx.layout.slots {
        let Some(sp) = cx.doc.spread(slot.spread) else { continue };
        let pasteboard = slot.xf.inverse().transform_rect_bbox(slot.pasteboard);
        for (pi, pg) in sp.pages.iter().enumerate() {
            for (gi, g) in pg.guides.iter().enumerate() {
                if !g.editable_in(cx.doc) {
                    continue;
                }
                // The line as the canvas draws it: a spread guide crosses its spread's pasteboard,
                // a page guide its page.
                let span = if g.spread { pasteboard } else { pg.bounds() };
                let line = match g.orientation {
                    designcraft_doc::Orientation::Horizontal => Rect::new(span.x0, g.position, span.x1, g.position),
                    designcraft_doc::Orientation::Vertical => Rect::new(g.position, span.y0, g.position, span.y1),
                };
                let Some(b) = clip_rect(slot.xf.transform_rect_bbox(line), slot.pasteboard) else {
                    continue;
                };
                if b.x0 <= r.x1 && b.x1 >= r.x0 && b.y0 <= r.y1 && b.y1 >= r.y0 {
                    out.push(json!({"spread": slot.spread, "page": pi, "index": gi}));
                }
            }
        }
    }
    out
}

/// `selection.set` params selecting `points`: their paths, and those points.
/// `keep` (Shift): the objects already selected stay selected; otherwise only the paths of
/// `points` are.
fn anchor_selection(cx: &ToolContext, points: &[(ItemId, usize, usize)], keep: bool) -> Value {
    let mut ids: Vec<u64> = if keep { cx.selection.items.iter().map(|i| i.0).collect() } else { Vec::new() };
    for (i, _, _) in points {
        if !ids.contains(&i.0) {
            ids.push(i.0);
        }
    }
    let anchors: Vec<Value> = points.iter().map(|(i, s, a)| json!([i.0, s, a])).collect();
    json!({"ids": ids, "anchors": anchors})
}

/// `selection.set` params for a Shift-click that takes `point` away from the selected points
/// (`wrap`: the text wrap outline points).
fn released_point_selection(cx: &ToolContext, wrap: bool, point: Option<(ItemId, usize, usize)>) -> Value {
    let selected = if wrap { &cx.selection.wrap_anchors } else { &cx.selection.anchors };
    let points: Vec<_> = selected.iter().copied().filter(|a| Some(*a) != point).collect();
    if wrap { wrap_anchor_selection(cx, &points, true) } else { anchor_selection(cx, &points, true) }
}

/// `selection.set` params selecting text wrap outline `points` (see [`anchor_selection`]); the
/// selection's content flag stays, so the points stay on the same wraps.
fn wrap_anchor_selection(cx: &ToolContext, points: &[(ItemId, usize, usize)], keep: bool) -> Value {
    let mut ids: Vec<u64> = if keep { cx.selection.items.iter().map(|i| i.0).collect() } else { Vec::new() };
    for (i, _, _) in points {
        if !ids.contains(&i.0) {
            ids.push(i.0);
        }
    }
    let anchors: Vec<Value> = points.iter().map(|(i, s, a)| json!([i.0, s, a])).collect();
    json!({"ids": ids, "content": cx.selection.content, "wrapAnchors": anchors})
}

/// `path.moveAnchors` points for `points` moved `d` on the canvas: each with its own movement in
/// its spread (a rotated spread view turns it).
fn moved_points(cx: &ToolContext, points: impl IntoIterator<Item = (ItemId, usize, usize)>, d: Vec2) -> Vec<Value> {
    points
        .into_iter()
        .map(|(i, s, a)| {
            let v = cx.doc.find(i).map_or(d, |loc| cx.layout.delta_to_spread(loc.spread, d));
            json!([i.0, s, a, v.x, v.y])
        })
        .collect()
}

/// `d` held to the nearest multiple of 45°, as Shift does.
fn constrain_45(d: Vec2) -> Vec2 {
    if d.hypot() < 1e-9 {
        return d;
    }
    let step = std::f64::consts::FRAC_PI_4;
    let a = (d.y.atan2(d.x) / step).round() * step;
    let proj = d.x * a.cos() + d.y * a.sin();
    Vec2::new(proj * a.cos(), proj * a.sin())
}

pub struct SelectionTool {
    direct: bool,
    /// The Free Transform tool (E): the Selection tool's box, whose handles scale what the
    /// objects hold too (as Cmd does with the Selection tool); no text or thread clicks.
    free: bool,
    drag: Drag,
    hover_handle: Option<usize>,
    guides: Vec<Overlay>,
    /// Selected item to toggle if this Shift press never becomes a drag.
    shift_release: Option<u64>,
    /// Selected anchor point to take away if this Shift press never becomes a drag.
    anchor_release: Option<(ItemId, usize, usize)>,
    /// One of several selected items to make (or stop being) the key object for Align if this
    /// press never becomes a drag.
    key_release: Option<u64>,
    /// The object behind to select if this Cmd press on one of several selected items never
    /// becomes a drag (see `next_behind`).
    behind_release: Option<u64>,
    /// The loaded text cursor.
    loaded: Option<Loaded>,
    /// Frame whose live corners are being edited (diamonds shown).
    live: Option<ItemId>,
}

impl SelectionTool {
    pub fn new(direct: bool) -> Self {
        Self {
            direct,
            free: false,
            drag: Drag::None,
            hover_handle: None,
            guides: vec![],
            shift_release: None,
            key_release: None,
            anchor_release: None,
            behind_release: None,
            loaded: None,
            live: None,
        }
    }

    /// Move, scale, rotate or shear a selection with its contents.
    pub fn free_transform() -> Self {
        Self { free: true, ..Self::new(false) }
    }

    /// [`bracket_at`] for this tool. With Direct Selection an anchor under the pointer wins: the
    /// default brackets sit on the path's end anchors.
    fn bracket_at(&self, cx: &ToolContext, p: Point) -> Option<(ItemId, bool)> {
        if self.free || (self.direct && anchor_at(cx, p).is_some()) {
            return None;
        }
        bracket_at(cx, p)
    }

    /// The frame in live-corner editing, while it is still the selection.
    fn live_corners(&self, cx: &ToolContext) -> Option<LiveFrame> {
        let id = self.live?;
        corners::live_frame(cx).filter(|f| f.id == id)
    }

    /// The frame whose live-corner widget is under `p` (not while editing its corners).
    fn widget_at(&self, cx: &ToolContext, p: Point) -> Option<LiveFrame> {
        if self.direct || self.free || self.live_corners(cx).is_some() {
            return None;
        }
        corners::live_frame(cx).filter(|f| (f.widget(cx.zoom) - p).hypot() <= cx.tol(corners::HIT_PX))
    }

    /// The frame and the index of the live-corner diamond under `p`.
    fn diamond_at(&self, cx: &ToolContext, p: Point) -> Option<(LiveFrame, usize)> {
        if self.direct || self.free {
            return None;
        }
        let f = self.live_corners(cx)?;
        let i = f.diamond_at(p, cx.zoom, cx.tol(corners::HIT_PX))?;
        Some((f, i))
    }

    /// Ports and the loaded text cursor. None: not a threading event.
    fn thread_pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Option<Vec<Action>> {
        let p = ev.pos;
        let exec = |c: Option<(&'static str, Value)>| c.map(|(id, params)| Action::Exec(id.into(), params)).into_iter().collect::<Vec<_>>();
        // A double click: sent as such, or the canvas's second press.
        if matches!(ev.kind, PointerKind::Down | PointerKind::DoubleClick)
            && ev.click_count() == 2
            && let Some((frame, out)) = crate::thread::port_at(cx, p)
        {
            self.loaded = None;
            self.drag = Drag::None;
            return Some(exec(crate::thread::unthread_at_port(cx.doc, frame, out)));
        }
        self.loaded = self.loaded.and_then(|l| l.resolve(cx.doc));
        match (ev.kind, self.loaded) {
            (PointerKind::Down | PointerKind::DoubleClick, _) if let Some((frame, out)) = crate::thread::port_at(cx, p) => {
                self.loaded = Some(Loaded::new(frame, out));
                self.drag = Drag::None;
                Some(vec![])
            }
            (PointerKind::Down | PointerKind::DoubleClick, Some(_)) => {
                self.drag = Drag::Place { start: p, cur: p };
                Some(vec![])
            }
            (PointerKind::Drag, Some(_)) => {
                if let Drag::Place { start, .. } = self.drag {
                    self.drag = Drag::Place { start, cur: p };
                }
                Some(vec![])
            }
            (PointerKind::Up, Some(l)) => {
                let Drag::Place { start, .. } = std::mem::replace(&mut self.drag, Drag::None) else { return Some(vec![]) };
                let clicked = l.click(cx, start, p, ev.mods);
                // Alt (semi-autoflow) stays loaded with what is left; an invalid target keeps the load.
                if let Some(c) = &clicked {
                    self.loaded = c.joins.filter(|_| ev.mods.alt && !ev.mods.shift).map(|j| Loaded { advance: Some(j), ..l });
                }
                Some(exec(clicked.map(|c| (c.id, c.params))))
            }
            (PointerKind::Move, Some(_)) => Some(vec![]),
            _ => None,
        }
    }
}

/// The object a Cmd-click at `p` selects: the one under the selected object in the stack under
/// the pointer, or with `in_front` (Option+Cmd-click) the one over it; the frontmost when the
/// selection is not one object in that stack.
fn next_behind(cx: &ToolContext, p: Point, in_front: bool) -> Option<ItemId> {
    let stack = cx.picks(p);
    let selected = match cx.selection.items.as_slice() {
        [id] => Some(cx.doc.top_level_of(*id).unwrap_or(*id)),
        _ => None,
    };
    match selected.and_then(|id| stack.iter().position(|x| *x == id)) {
        Some(i) if in_front => stack.get((i + stack.len() - 1) % stack.len()).copied(),
        Some(i) => stack.get((i + 1) % stack.len()).copied(),
        None => stack.first().copied(),
    }
}

/// Whether a press with the Selection tool steps through the objects behind (see `next_behind`):
/// Cmd (Ctrl on Windows and Linux) without Shift; with Option (Alt) too it steps toward the front.
///
/// The rule for such a press:
/// - What is drawn on the current selection takes it first, as without Cmd: a loaded text cursor
///   and text ports, path-type brackets, content and corner handles, the rotate zone and the
///   resize handles (a Cmd-drag there scales the content).
/// - Anywhere else on an object it steps behind, through the stack a plain click takes the first
///   of ([`ToolContext::picks`]), on document and parent spreads alike, even over the content
///   grabber.
/// - A second press in quick succession, or a double click sent as such, steps again instead of
///   editing text or entering content.
/// - On one of several selected objects a press steps on release, so a Cmd-drag moves them all;
///   a double click sent as such is a whole click and steps at once.
fn steps_behind(direct: bool, ev: &PointerEvent) -> bool {
    !direct && ev.mods.cmd && !ev.mods.shift
}

/// A frame whose content moves on its own: a placed graphic or items pasted into it.
pub fn holds_content(it: &Item) -> bool {
    !it.is_group() && (matches!(it.content, Content::Graphic(_)) || it.has_nested_items())
}

/// Grab radius of the content grabber, in screen pixels.
const GRABBER_PX: f64 = 9.0;

/// Canvas centre of the content grabber of `id` (the middle of its frame), when it has one. Frames
/// too small to drag around the grabber have none.
pub fn grabber_center(cx: &ToolContext, id: ItemId) -> Option<Point> {
    let it = cx.doc.item(id)?;
    if it.locked || !holds_content(it) {
        return None;
    }
    let b = cx.item_canvas_xf(id)?.transform_rect_bbox(it.bounds());
    let min = cx.tol(GRABBER_PX * 4.0);
    (b.width() >= min && b.height() >= min && b.center().x.is_finite() && b.center().y.is_finite()).then(|| b.center())
}

/// Content grabbers on show: the single selected frame's and the hovered frame's.
pub fn grabbers(cx: &ToolContext, hover: Option<Point>) -> Vec<(ItemId, Point)> {
    let mut ids = Vec::new();
    if let [one] = cx.selection.items.as_slice()
        && cx.selection.text.is_none()
    {
        ids.push(*one);
    }
    if let Some((_, id)) = hover.and_then(|p| cx.pick(p)) {
        let id = cx.doc.top_level_of(id).unwrap_or(id);
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids.into_iter().filter_map(|id| grabber_center(cx, id).map(|c| (id, c))).collect()
}

/// The frame whose content grabber is under `p` (canvas).
pub fn grabber_at(cx: &ToolContext, p: Point) -> Option<ItemId> {
    let r = cx.tol(GRABBER_PX);
    grabbers(cx, Some(p)).into_iter().find(|(_, c)| (*c - p).hypot() <= r).map(|(id, _)| id)
}

/// Is `p` on the selected content (a frame double-clicked into, or its grabber pressed)? A press
/// there with the Selection tool moves the content, as in InDesign, where the pointer turns into a
/// hand over it.
fn on_selected_content(cx: &ToolContext, p: Point) -> bool {
    cx.selection.content
        && cx.pick(p).is_some_and(|(_, id)| {
            let id = cx.doc.top_level_of(id).unwrap_or(id);
            cx.selection.contains(id) && cx.doc.item(id).is_some_and(holds_content)
        })
        && content_bounds(cx).is_some_and(|b| b.contains(p))
}

/// Canvas union of the content of the selected frames (an item without content counts whole).
fn content_bounds(cx: &ToolContext) -> Option<Rect> {
    let mut acc: Option<Rect> = None;
    for id in &cx.selection.items {
        let (Some(it), Some(xf)) = (cx.doc.item(*id), cx.item_canvas_xf(*id)) else { continue };
        let b = match &it.content {
            Content::Graphic(g) => (xf * it.xf * g.xf).transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1)),
            _ if it.has_nested_items() => {
                let Some(r) = it.children().iter().map(|c| (xf * it.xf).transform_rect_bbox(c.bounds())).reduce(|a, b| a.union(b)) else { continue };
                r
            }
            _ => {
                let Some(local) = crate::snap::moving_bounds(it) else { continue };
                xf.transform_rect_bbox(local)
            }
        };
        if !(b.x0.is_finite() && b.y0.is_finite() && b.x1.is_finite() && b.y1.is_finite()) {
            continue;
        }
        acc = Some(acc.map_or(b, |have| have.union(b)));
    }
    acc
}

/// Handle positions (canvas) of a rect: 0 TL, 1 T, 2 TR, 3 R, 4 BR, 5 B, 6 BL, 7 L.
pub fn handles(r: Rect) -> [Point; 8] {
    let c = r.center();
    [
        Point::new(r.x0, r.y0),
        Point::new(c.x, r.y0),
        Point::new(r.x1, r.y0),
        Point::new(r.x1, c.y),
        Point::new(r.x1, r.y1),
        Point::new(c.x, r.y1),
        Point::new(r.x0, r.y1),
        Point::new(r.x0, c.y),
    ]
}

/// The selected placed graphic (content selection of one graphic frame) and its bounds on the canvas.
fn selected_graphic(cx: &ToolContext) -> Option<(ItemId, Rect)> {
    let [id] = cx.selection.items.as_slice() else { return None };
    if !cx.selection.content || !matches!(cx.doc.item(*id)?.content, Content::Graphic(_)) {
        return None;
    }
    Some((*id, content_bounds(cx)?))
}

/// Screen-pixel half-size of a bounding-box handle's hit square (the drawn square is 6.5 px).
const HANDLE_HIT_PX: f64 = 6.5;

fn closest_handle(at: [Point; 8], p: Point, tol: f64) -> Option<usize> {
    at.iter()
        .enumerate()
        .filter(|(_, h)| (h.x - p.x).abs() <= tol && (h.y - p.y).abs() <= tol)
        .min_by(|(_, a), (_, b)| {
            let da = (a.x - p.x).powi(2) + (a.y - p.y).powi(2);
            let db = (b.x - p.x).powi(2) + (b.y - p.y).powi(2);
            da.total_cmp(&db)
        })
        .map(|(i, _)| i)
}

/// A handle of the selected placed graphic's bounding box under `p` (0 TL … 7 L).
fn content_handle_at(cx: &ToolContext, p: Point) -> Option<(ItemId, usize)> {
    let (id, b) = selected_graphic(cx)?;
    closest_handle(handles(b), p, cx.tol(HANDLE_HIT_PX)).map(|h| (id, h))
}

/// The selected anchored object (not turned by its frame) and the handle of it under `p`.
fn anchored_move_dx(cx: &ToolContext, sel: designcraft_doc::AnchoredSel, frame: ItemId, dx: f64) -> f64 {
    let spine_rel = sel
        .object(cx.doc)
        .is_some_and(|o| matches!(o.position, designcraft_doc::AnchorPosition::Custom { spine_relative: true, .. }));
    if !spine_rel {
        return dx;
    }
    let is_right = cx
        .doc
        .find(frame)
        .and_then(|loc| {
            let item = cx.doc.item(frame)?;
            let sp = cx.doc.spread(loc.spread)?;
            let center_x = (cx.doc.parent_xf(&loc) * item.xf).transform_rect_bbox(item.bounds()).center().x;
            let pi = match loc.spread {
                SpreadRef::Doc(_) => sp.page_at_x(center_x).unwrap_or(0),
                SpreadRef::Parent(_) => sp.page_at_x(center_x)?,
            };
            sp.pages.get(pi).map(|p| p.side == designcraft_doc::PageSide::Right)
        })
        .unwrap_or(false);
    if is_right { -dx } else { dx }
}

fn anchor_badge_hit(cx: &ToolContext, p: Point) -> Option<(Point, Option<ItemId>, Option<designcraft_doc::AnchoredSel>)> {
    if let Some(pl) = crate::anchored::selected(cx.doc, cx.cache, cx.layout, cx.selection.anchored) {
        let inset = (10.0 / cx.zoom.max(0.01)).min(pl.hit_rect.height() * 0.5);
        let bp = Point::new(pl.hit_rect.x1, pl.hit_rect.y0 + inset);
        if (bp - p).hypot() <= cx.tol(8.0) {
            return Some((bp, None, Some(pl.sel)));
        }
    } else if cx.selection.items.len() == 1 {
        let id = cx.selection.items[0];
        if let Some(loc) = cx.doc.find(id)
            && let Some(item) = cx.doc.item(id)
        {
            let r = cx.layout.xf(loc.spread).transform_rect_bbox(item.bounds());
            let inset = (24.0 / cx.zoom.max(0.01)).min(r.height() * 0.5);
            let bp = Point::new(r.x1, r.y0 + inset);
            if (bp - p).hypot() <= cx.tol(8.0) {
                return Some((bp, Some(id), None));
            }
        }
    }
    None
}

fn text_target_at(cx: &ToolContext, p: Point) -> Option<(designcraft_doc::StoryId, usize, Point)> {
    let (sr, id) = cx.pick(p)?;
    let loc = cx.doc.find(id)?;
    let item = cx.doc.item(id)?;
    if let Content::Text(tf) = &item.content {
        let to_spread = cx.doc.parent_xf(&loc) * cx.doc.text_xf(item);
        let lp = to_spread.inverse() * cx.layout.to_spread(sr, p);
        let cs = cx.cache.get(cx.doc, tf.story, None);
        let (pos, anchor_local) = cs
            .frames
            .iter()
            .enumerate()
            .find(|(_, ft)| ft.frame == id)
            .map(|(fi, ft)| {
                let exact = designcraft_compose::hit(&cs, fi, lp);
                let line = ft.lines.iter().min_by(|a, b| {
                    let ax = (lp.x < a.x0 || lp.x > a.x1) as u8;
                    let bx = (lp.x < b.x0 || lp.x > b.x1) as u8;
                    ax.cmp(&bx).then_with(|| (a.baseline - lp.y).abs().total_cmp(&(b.baseline - lp.y).abs()))
                });
                let pos = exact.or_else(|| line.map(|l| l.range.start)).unwrap_or(ft.range.start);
                let anchor_local = line.map(|l| Point::new(lp.x.clamp(l.x0, l.x1), l.baseline)).unwrap_or(Point::ZERO);
                (pos, anchor_local)
            })
            .unwrap_or((0, Point::ZERO));
        let anchor_canvas = cx.layout.to_canvas(sr, to_spread * anchor_local);
        Some((tf.story, pos, anchor_canvas))
    } else {
        None
    }
}

fn anchored_handle_at(cx: &ToolContext, p: Point) -> Option<(crate::anchored::Placed, usize)> {
    let pl = crate::anchored::selected(cx.doc, cx.cache, cx.layout, cx.selection.anchored).filter(|pl| !pl.turned)?;
    let tol = cx.tol(5.0);
    // A handle in the hidden part of an object in a nested table can't be grabbed. Inflated, as
    // `contains` leaves out the right and bottom edges, where handles sit.
    let shown = pl.hit_rect.inflate(1e-6, 1e-6);
    let h = handles(pl.canvas_rect).iter().position(|h| shown.contains(*h) && (h.x - p.x).abs() <= tol && (h.y - p.y).abs() <= tol)?;
    Some((pl, h))
}

fn anchored_content_is_frontmost(cx: &ToolContext, placed: &crate::anchored::Placed, p: Point) -> bool {
    cx.pick(p).is_none_or(|(_, id)| cx.doc.top_level_of(id).unwrap_or(id) == cx.doc.top_level_of(placed.frame).unwrap_or(placed.frame))
        && crate::anchored::at(cx.doc, cx.cache, cx.layout, p).is_some_and(|front| front.sel == placed.sel && front.frame == placed.frame)
}

fn anchored_select(pl: &crate::anchored::Placed) -> Action {
    Action::Exec("anchored.select".into(), crate::anchored::params(pl.sel))
}

/// The box of `it` in its own space when `m` (its own space to the canvas) turns it off the
/// canvas axes (rotated other than by quarter turns, or skewed), so its bounding box on the canvas
/// is not its own box. Groups keep the canvas box.
pub fn turned_box(it: &Item, m: Affine) -> Option<Rect> {
    let [a, b, c, d, _, _] = m.as_coeffs();
    let scale = (a.abs() + b.abs() + c.abs() + d.abs()).max(1e-12);
    // Both the diagonal and the off-diagonal take part: neither upright nor a quarter turn.
    let off_axes = (a.abs() + d.abs()).min(b.abs() + c.abs()) / scale > 1e-9;
    if it.is_group() || !off_axes || m.determinant().abs() < 1e-12 {
        return None;
    }
    let r = it.inner_bounds();
    (r.width() > 0.0 && r.height() > 0.0 && [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite())).then_some(r)
}

/// The one selected object when it is turned: its id, its box in its own space and the map from
/// there to the canvas. Not with its content selected: the canvas then shows the upright box.
fn selected_turned(cx: &ToolContext) -> Option<(ItemId, Rect, Affine)> {
    if cx.selection.content {
        return None;
    }
    let [id] = cx.selection.items.as_slice() else { return None };
    let it = cx.doc.item(*id)?;
    let m = cx.item_canvas_xf(*id)? * it.xf;
    Some((*id, turned_box(it, m)?, m))
}

/// The selection's handles on the canvas: on a turned object's own box, else on the bounding box.
fn selection_handles(cx: &ToolContext) -> Option<[Point; 8]> {
    if let Some((_, r, m)) = selected_turned(cx) {
        return Some(handles(r).map(|h| m * h));
    }
    Some(handles(cx.selection_bounds()?))
}

fn handle_at(cx: &ToolContext, p: Point) -> Option<usize> {
    // With a placed graphic selected, the handles are the graphic's, not the frame's.
    if selected_graphic(cx).is_some() {
        return None;
    }
    closest_handle(selection_handles(cx)?, p, cx.tol(HANDLE_HIT_PX))
}

/// Whether a press at `p` (canvas) lands on a resize or reshape handle of the selection:
/// anchors/direction handles and placed-graphic handles under Direct Selection, or
/// placed-graphic and bounding-box handles under Selection.
pub fn handle_under(cx: &ToolContext, p: Point, direct: bool) -> bool {
    if direct {
        anchor_at(cx, p).is_some() || content_handle_at(cx, p).is_some() || crate::wrap_anchors::wrap_anchor_at(cx, &cx.selection.items, p).is_some()
    } else {
        content_handle_at(cx, p).is_some() || handle_at(cx, p).is_some()
    }
}

/// Side handles are drawn on the canvas bounding box (a turned object's on its own box); fitting
/// uses the frame's local axes and keeps the opposite local edge/corner (`ref` 0..=8) fixed.
/// Returns `None` when a multi-selection needs different local axes for the same side handle (e.g.
/// an unrotated frame selected alongside a 90°-rotated frame). When all selected items share the
/// same local axis but have differing opposite references, `ref` is omitted so each frame keeps its
/// own default.
fn fitting_params(cx: &ToolContext, handle: usize) -> Option<(&'static str, Option<usize>)> {
    let dir = match handle {
        0 => Point::new(-1.0, -1.0),
        1 => Point::new(0.0, -1.0),
        2 => Point::new(1.0, -1.0),
        3 => Point::new(1.0, 0.0),
        4 => Point::new(1.0, 1.0),
        5 => Point::new(0.0, 1.0),
        6 => Point::new(-1.0, 1.0),
        _ => Point::new(-1.0, 0.0),
    };
    // A turned object's handles sit on its own box: their sides are its own already.
    if selected_turned(cx).is_some() {
        return fitting_item_params(Affine::IDENTITY, handle, dir).map(|(axis, rf)| (axis, Some(rf)));
    }
    let corner = handle.is_multiple_of(2);
    let fallback_axis = if corner {
        "both"
    } else if matches!(handle, 3 | 7) {
        "width"
    } else {
        "height"
    };
    let mut axis: Option<&'static str> = None;
    let mut ref_pt: Option<usize> = None;
    let mut ref_mixed = false;
    let mut seen_degenerate = false;
    let selected = cx.selected_with_canvas_xf();
    let count = selected.len();
    for (it, spread_xf) in selected {
        let Some((ax, rf)) = fitting_item_params(spread_xf * it.xf, handle, dir) else {
            seen_degenerate = true;
            ref_mixed = true;
            continue;
        };
        match axis {
            None => {
                axis = Some(ax);
                ref_pt = Some(rf);
            }
            Some(prev) if prev != ax => return None,
            Some(_) => {
                if ref_pt != Some(rf) {
                    ref_mixed = true;
                }
            }
        }
    }
    if seen_degenerate && !corner && count > 1 {
        return None;
    }
    let axis = axis.unwrap_or(fallback_axis);
    Some((axis, if ref_mixed { None } else { ref_pt }))
}

fn fitting_item_params(xf: designcraft_geom::Affine, handle: usize, dir: Point) -> Option<(&'static str, usize)> {
    let [a, b, c, d, _, _] = xf.as_coeffs();
    let det = a * d - b * c;
    let sx = a.hypot(b);
    if !(det.is_finite() && det.abs() > 1e-12 && sx.is_finite() && sx > 1e-12) {
        return None;
    }
    // Preserve the base side-handle axis rule (local width vs height follows the local X axis
    // orientation) so horizontal shear does not turn a top/bottom handle into a width fit.
    let axis = if handle.is_multiple_of(2) {
        "both"
    } else {
        let canvas_height = matches!(handle, 1 | 5);
        let local_width_is_vertical = b.abs() > a.abs();
        if canvas_height == local_width_is_vertical { "width" } else { "height" }
    };
    // Project the handle direction onto the orthonormal local-X / signed-perpendicular basis so
    // shear and non-uniform scaling keep the opposite local edge/corner anchor intact.
    let ux = (a * dir.x + b * dir.y) / sx;
    let uy = ((-b * dir.x + a * dir.y) / sx) * det.signum();
    if !(ux.is_finite() && uy.is_finite()) {
        return None;
    }
    let anchor = |v: f64| {
        if v < -1e-6 {
            2
        } else if v > 1e-6 {
            0
        } else {
            1
        }
    };
    let (rx, ry) = match axis {
        "width" => (anchor(ux), 1),
        "height" => (1, anchor(uy)),
        _ => (anchor(ux), anchor(uy)),
    };
    Some((axis, ry * 3 + rx))
}

/// Just outside a corner handle of the selection → rotate.
fn rotate_zone(cx: &ToolContext, p: Point) -> Option<Point> {
    let inner = cx.tol(HANDLE_HIT_PX);
    let outer = cx.tol(18.0);
    // A turned object: just outside a corner of its own box.
    if let Some((_, r, m)) = selected_turned(cx) {
        let local = m.inverse() * p;
        let outside = local.x < r.x0 || local.x > r.x1 || local.y < r.y0 || local.y > r.y1;
        let near = [Point::new(r.x0, r.y0), Point::new(r.x1, r.y0), Point::new(r.x1, r.y1), Point::new(r.x0, r.y1)].iter().any(|c| {
            let d = (m * *c - p).hypot();
            d > inner && d <= outer
        });
        return (outside && near).then(|| m * r.center());
    }
    let b = cx.selection_bounds()?;
    for c in [Point::new(b.x0, b.y0), Point::new(b.x1, b.y0), Point::new(b.x1, b.y1), Point::new(b.x0, b.y1)] {
        let d = (c - p).hypot();
        let outside = p.x < b.x0 || p.x > b.x1 || p.y < b.y0 || p.y > b.y1;
        if d > inner && d <= outer && outside {
            return cx.selection_transform_center();
        }
    }
    None
}

/// New rect when dragging `handle` of `from` to `p`.
pub fn resize_rect(from: Rect, handle: usize, p: Point, m: Mods) -> Rect {
    finish_resize(from, handle, resize_edges_rect(from, handle, p), m)
}

/// Edges the pointer sets, before Shift or Alt.
fn resize_edges_rect(from: Rect, handle: usize, p: Point) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (from.x0, from.y0, from.x1, from.y1);
    match handle {
        0 => {
            x0 = p.x;
            y0 = p.y;
        }
        1 => y0 = p.y,
        2 => {
            x1 = p.x;
            y0 = p.y;
        }
        3 => x1 = p.x,
        4 => {
            x1 = p.x;
            y1 = p.y;
        }
        5 => y1 = p.y,
        6 => {
            x0 = p.x;
            y1 = p.y;
        }
        _ => x0 = p.x,
    }
    Rect::new(x0, y0, x1, y1)
}

/// The `transform.shear` a Free Transform side-handle drag from `start` to `p` makes on `from` (spread
/// coordinates): the top and bottom handles slide sideways, the left and right ones up and down,
/// about the opposite edge (or the centre).
fn free_shear(from: Rect, handle: usize, start: Point, p: Point, centre: bool) -> Option<Value> {
    let c = from.center();
    // The edge dragged, the point that stays, and how far the edge has slid.
    // `rf` is the same point as a reference point of the selection, which Transform Again replays.
    let (horizontal, edge, origin, slide, rf) = match handle {
        1 => (true, from.y0, Point::new(c.x, if centre { c.y } else { from.y1 }), p.x - start.x, 7),
        5 => (true, from.y1, Point::new(c.x, if centre { c.y } else { from.y0 }), p.x - start.x, 1),
        3 => (false, from.x1, Point::new(if centre { c.x } else { from.x0 }, c.y), p.y - start.y, 3),
        7 => (false, from.x0, Point::new(if centre { c.x } else { from.x1 }, c.y), p.y - start.y, 5),
        _ => return None,
    };
    let rf = if centre { 4 } else { rf };
    let span = edge - if horizontal { origin.y } else { origin.x };
    if span.abs() < 1e-9 || !slide.is_finite() {
        return None;
    }
    let angle = (slide / span).atan().to_degrees().clamp(-85.0, 85.0);
    Some(json!({"angle": angle, "axis": if horizontal { "horizontal" } else { "vertical" }, "origin": [origin.x, origin.y], "ref": rf}))
}

fn finish_resize(from: Rect, handle: usize, rect: Rect, m: Mods) -> Rect {
    // Alt first: Shift then measures the drag from the centre and keeps it there.
    let rect = if m.alt { apply_alt(from, handle, rect) } else { rect };
    if !(m.shift && from.width() > 1e-9 && from.height() > 1e-9) {
        return rect;
    }
    let s = aspect_scale(from, handle, rect);
    if m.alt { centered_rect(from, from.width() * s, from.height() * s) } else { apply_aspect(from, handle, rect, s) }
}

fn centered_rect(from: Rect, w: f64, h: f64) -> Rect {
    let c = from.center();
    Rect::new(c.x - w / 2.0, c.y - h / 2.0, c.x + w / 2.0, c.y + h / 2.0)
}

fn aspect_scale(from: Rect, handle: usize, rect: Rect) -> f64 {
    let sx = (rect.x1 - rect.x0) / from.width();
    let sy = (rect.y1 - rect.y0) / from.height();
    if matches!(handle, 1 | 5) {
        sy
    } else if matches!(handle, 3 | 7) || sx.abs() > sy.abs() {
        sx
    } else {
        sy
    }
}

/// True when the width, not the height, drives a Shift constraint.
fn drives_x(handle: usize, from: Rect, rect: Rect) -> bool {
    if matches!(handle, 1 | 5) {
        return false;
    }
    if matches!(handle, 3 | 7) {
        return true;
    }
    if from.width() <= 1e-9 || from.height() <= 1e-9 {
        return true;
    }
    let sx = ((rect.x1 - rect.x0) / from.width()).abs();
    let sy = ((rect.y1 - rect.y0) / from.height()).abs();
    sx > sy
}

/// Scales `from` by `s` with the edges opposite the handle fixed. An axis the handle doesn't move stays centred.
fn apply_aspect(from: Rect, handle: usize, rect: Rect, s: f64) -> Rect {
    let (x_edges, y_edges) = resize_edge_flags(handle);
    let span = |edges: [bool; 3], lo: f64, hi: f64, mid: f64, len: f64| match edges {
        [true, _, _] => (hi - len, hi),
        [_, _, true] => (lo, lo + len),
        _ => (mid - len / 2.0, mid + len / 2.0),
    };
    let c = from.center();
    let (x0, x1) = span(x_edges, rect.x0, rect.x1, c.x, from.width() * s);
    let (y0, y1) = span(y_edges, rect.y0, rect.y1, c.y, from.height() * s);
    Rect::new(x0, y0, x1, y1)
}

/// Snap changes the size. Shift then restores the aspect, and Alt places that size on the original center.
///
/// Nudging one edge of an already centered rect walks the center. Mirroring that nudge doubles a length match.
fn finish_snapped_resize(
    from: Rect,
    handle: usize,
    proposed: Rect,
    mods: Mods,
    driver_x: bool,
    (x_edges, y_edges): ([bool; 3], [bool; 3]),
    hit: &crate::Snap,
) -> Rect {
    if !mods.alt {
        let mut to = crate::snap::nudge_edges(proposed, x_edges, y_edges, hit.delta);
        if mods.shift && from.width() > 1e-9 && from.height() > 1e-9 {
            let s = if driver_x { (to.x1 - to.x0) / from.width() } else { (to.y1 - to.y0) / from.height() };
            if s.is_finite() {
                to = apply_aspect(from, handle, to, s);
            }
        }
        return to;
    }
    let mut w = proposed.x1 - proposed.x0;
    let mut h = proposed.y1 - proposed.y0;
    w += centered_size_delta(x_edges, hit.delta.x, hit.length_delta[0]);
    h += centered_size_delta(y_edges, hit.delta.y, hit.length_delta[1]);
    if mods.shift && from.width() > 1e-9 && from.height() > 1e-9 {
        if driver_x {
            let s = w / from.width();
            if s.is_finite() {
                h = from.height() * s;
            }
        } else {
            let s = h / from.height();
            if s.is_finite() {
                w = from.width() * s;
            }
        }
    }
    if !(w.is_finite() && h.is_finite()) {
        return proposed;
    }
    centered_rect(from, w, h)
}

/// Length match: add the difference once. Position match: the flagged edge moves and the other side mirrors.
fn centered_size_delta(edges: [bool; 3], delta: f64, length_delta: Option<f64>) -> f64 {
    if let Some(diff) = length_delta.filter(|d| d.is_finite()) {
        return diff;
    }
    let edge = axis_size_delta(edges, delta);
    if edge.is_finite() { edge * 2.0 } else { 0.0 }
}

/// Signed change in `hi - lo` when one flagged edge moves by `delta`.
fn axis_size_delta(edges: [bool; 3], delta: f64) -> f64 {
    if !delta.is_finite() {
        return 0.0;
    }
    let [low_edge, _, high_edge] = edges;
    if high_edge && !low_edge {
        delta
    } else if low_edge && !high_edge {
        -delta
    } else {
        0.0
    }
}

/// Mirrors the dragged sides around the centre of `from`. Shrinking and crossing the centre follow the pointer.
fn apply_alt(from: Rect, handle: usize, rect: Rect) -> Rect {
    let (x_edges, y_edges) = resize_edge_flags(handle);
    let c = from.center();
    let size = |edges: [bool; 3], lo: f64, hi: f64, mid: f64, len: f64| match edges {
        [true, _, _] => 2.0 * (mid - lo),
        [_, _, true] => 2.0 * (hi - mid),
        _ => len,
    };
    let w = size(x_edges, rect.x0, rect.x1, c.x, from.width());
    let h = size(y_edges, rect.y0, rect.y1, c.y, from.height());
    centered_rect(from, w, h)
}

/// Left/center/right and top/center/bottom for a handle. Centers stay off.
fn resize_edge_flags(handle: usize) -> ([bool; 3], [bool; 3]) {
    let x = match handle {
        0 | 6 | 7 => [true, false, false],
        2..=4 => [false, false, true],
        _ => [false, false, false],
    };
    let y = match handle {
        0..=2 => [true, false, false],
        4..=6 => [false, false, true],
        _ => [false, false, false],
    };
    (x, y)
}

fn axis_length(edges: [bool; 3], size: f64, pad: f64) -> Option<f64> {
    if edges == [false, false, false] {
        return None;
    }
    let len = size.abs() + pad;
    len.is_finite().then_some(len)
}

/// Visible size minus path size, for one selected item. Centered stroke then matches the outer edge.
fn single_stroke_pad(cx: &ToolContext) -> (f64, f64) {
    if cx.selection.items.len() != 1 {
        return (0.0, 0.0);
    }
    let Some(id) = cx.selection.items.first() else { return (0.0, 0.0) };
    let Some(it) = cx.doc.item(*id) else { return (0.0, 0.0) };
    let path = it.bounds();
    let vis = it.visible_bounds();
    (positive_pad(vis.width() - path.width()), positive_pad(vis.height() - path.height()))
}

fn positive_pad(v: f64) -> f64 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

impl SelectionTool {
    fn pointer_down(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        let p = ev.pos;

        self.shift_release = None;
        self.key_release = None;
        self.anchor_release = None;
        self.behind_release = None;
        // Type on a path: a bracket moves where the text starts or ends.
        if !ev.mods.shift
            && let Some((id, end)) = self.bracket_at(cx, p)
        {
            self.drag = Drag::Bracket { id, end };
            return vec![Action::Begin("Move Bracket".into())];
        }
        // The selected objects' own anchors come first, then a selected graphic's handles, then
        // the text wrap outlines' anchors: a box wrap with no offset has its corners on the
        // graphic's handles.
        let hit = if self.direct {
            anchor_at(cx, p).map(|h| (h, false)).or_else(|| {
                crate::wrap_anchors::wrap_anchor_at(cx, &cx.selection.items, p)
                    .filter(|_| self.free || content_handle_at(cx, p).is_none())
                    .map(|h| (h, true))
            })
        } else {
            None
        };
        if let Some(((id, si, ai, handle), wrap)) = hit {
            let at = if wrap { crate::wrap_anchors::wrap_anchor_spread_point(cx, id, si, ai) } else { anchor_spread_point(cx, id, si, ai) };
            let mut out = vec![];
            let mut others = vec![];
            if handle.is_none() {
                // InDesign's anchor point selection: a click selects the point, Shift+click
                // adds it or takes it away, and dragging a selected point moves all of them.
                let me = (ItemId(id), si, ai);
                let selected = if wrap { &cx.selection.wrap_anchors } else { &cx.selection.anchors };
                let mut points = selected.clone();
                let was = points.contains(&me);
                if ev.mods.shift && was {
                    // Kept selected so a Shift-drag can constrain it; a click still takes it
                    // away, on release, as for objects.
                    self.anchor_release = Some(me);
                } else if ev.mods.shift {
                    points.push(me);
                } else if !was {
                    points = vec![me];
                }
                if points != *selected {
                    let params = if wrap { wrap_anchor_selection(cx, &points, ev.mods.shift) } else { anchor_selection(cx, &points, ev.mods.shift) };
                    out.push(Action::Exec("selection.set".into(), params));
                }
                others = points.iter().filter(|a| **a != me).map(|(i, s, a)| (i.0, *s, *a)).collect();
            }
            let label = if handle.is_some() {
                "Move Direction Handle"
            } else if others.is_empty() {
                "Move Anchor"
            } else {
                "Move Anchors"
            };
            self.drag = Drag::Anchor { id, si, ai, handle, start: p, at, others, wrap };
            out.push(Action::Begin(label.into()));
            return out;
        }
        // As in InDesign, the Direct Selection tool pressed on a corner or anchor of an object
        // that isn't selected selects it and moves just that point (Chris Nielsen's "The
        // InDesign Toolbox", 10:10: click outside, then pull a frame's corner).
        if self.direct
            && !ev.mods.shift
            && let Some((_, hit)) = cx.pick(p)
            && !cx.selection.contains(hit)
            && let Some((id, si, ai, None)) = anchor_at_in(cx, &[hit], p)
        {
            let at = anchor_spread_point(cx, id, si, ai);
            self.drag = Drag::Anchor { id, si, ai, handle: None, start: p, at, others: vec![], wrap: false };
            // The point pressed is selected too, so it draws solid like any selected point.
            let points = json!({"ids": [id], "content": false, "anchors": [[id, si, ai]]});
            return vec![Action::Exec("selection.set".into(), points), Action::Begin("Move Anchor".into())];
        }
        // A selected placed graphic's own handles resize it inside its frame (the
        // frame's anchors, under Direct Selection, come first).
        if !self.free
            && let Some((id, h)) = content_handle_at(cx, p)
            && let (Some(loc), Some((_, b))) = (cx.doc.find(id), selected_graphic(cx))
        {
            let turns = cx.layout.slot(loc.spread).map_or(0, |s| s.rotation as usize);
            let handle = (h + 8 - 2 * turns) % 8;
            let from = cx.layout.xf(loc.spread).inverse().transform_rect_bbox(b);
            self.drag = Drag::ContentResize { id, handle, from, spread: loc.spread };
            return vec![Action::Begin("Resize Content".into())];
        }
        // A turned object resizes along its own axes.
        if let Some(h) = handle_at(cx, p).filter(|_| !self.direct)
            && let Some((id, from, _)) = selected_turned(cx)
            && let (Some(loc), Some(it)) = (cx.doc.find(id), cx.doc.item(id))
        {
            let to_inner = (cx.doc.parent_xf(&loc) * it.xf).inverse();
            self.drag = Drag::ResizeTurned { id, handle: h, start: p, from, to_inner, spread: loc.spread };
            return vec![Action::Begin("Resize".into())];
        }
        if let Some(h) = handle_at(cx, p).filter(|_| !self.direct)
            && let (Some(b), Some(first)) = (cx.selection_bounds(), cx.selection.items.first())
            && let Some(loc) = cx.doc.find(*first)
        {
            // On a turned spread the canvas handle is another one of the spread's.
            let turns = cx.layout.slot(loc.spread).map_or(0, |s| s.rotation as usize);
            let handle = (h + 8 - 2 * turns) % 8;
            self.drag = Drag::Resize { handle, start: p, from: cx.layout.xf(loc.spread).inverse().transform_rect_bbox(b), spread: loc.spread };
            return vec![Action::Begin("Resize".into())];
        }
        if let Some((frame, corner)) = self.diamond_at(cx, p) {
            if ev.mods.alt {
                self.drag = Drag::None;
                let opts = frame.cycled(corner, ev.mods.shift);
                return vec![Action::Exec("object.cornerOptions".into(), corners::params(frame.id, &opts))];
            }
            self.drag = Drag::Corner { frame, corner, start: p };
            return vec![Action::Begin("Corner Options".into())];
        }
        if let Some(frame) = self.widget_at(cx, p) {
            self.live = Some(frame.id);
            self.drag = Drag::None;
            return vec![Action::Handled];
        }
        if !self.direct
            && let Some(center) = rotate_zone(cx, p)
        {
            self.drag = Drag::Rotate { center, start_angle: (p - center).atan2(), start_rotation: crate::snap::reference_rotation(cx) };
            return vec![Action::Begin("Rotate".into())];
        }
        // Cmd-click (Ctrl-click on Windows and Linux) selects the next object down under the
        // pointer, wrapping from the bottom one back to the top, so objects hidden behind others
        // can be picked on the canvas; Option+Cmd-click steps up instead. A drag from there moves
        // what it selected.
        if steps_behind(self.direct, ev)
            && let Some(id) = next_behind(cx, p, ev.mods.alt)
        {
            self.drag = Drag::Pending { start: p, hit: true, content: false };
            // On one of several selected objects, step on release, so that a Cmd-drag still
            // moves them all.
            if cx.selection.items.len() > 1 && cx.pick(p).is_some_and(|(_, h)| cx.selection.contains(cx.doc.top_level_of(h).unwrap_or(h))) {
                self.behind_release = Some(id.0);
                return vec![];
            }
            if cx.selection.items == [id] && !cx.selection.content {
                return vec![];
            }
            return vec![Action::Exec("selection.set".into(), json!({"ids": [id.0], "content": false}))];
        }
        // The content grabber: select the frame's content; a drag moves it.
        if !self.direct
            && !self.free
            && !ev.mods.shift
            && let Some(id) = grabber_at(cx, p)
        {
            self.drag = Drag::Pending { start: p, hit: true, content: true };
            if cx.selection.items == [id] && cx.selection.content {
                return vec![];
            }
            return vec![Action::Exec("selection.set".into(), json!({"ids": [id.0], "content": true}))];
        }
        // Cmd+Shift-click a parent item on a page: override it there and select the copy.
        if ev.mods.cmd
            && ev.mods.shift
            && cx.pick(p).is_none()
            && let Some((page, id)) = cx.hit_parent_on_page(p)
        {
            self.drag = Drag::Pending { start: p, hit: true, content: false };
            return vec![Action::Exec("layout.overrideParentItems".into(), json!({"page": page, "ids": [id.0]}))];
        }
        match cx.pick(p) {
            Some((sr, id)) => {
                let id = if self.direct { id } else { cx.doc.top_level_of(id).unwrap_or(id) };
                let mut out = vec![];
                if ev.mods.shift {
                    if cx.selection.contains(id) {
                        // Keep it selected so a Shift-drag can constrain. A click still toggles, on release.
                        self.shift_release = Some(id.0);
                    } else {
                        out.push(Action::Exec("selection.toggle".into(), json!({"id": id.0})));
                    }
                } else if !cx.selection.contains(id)
                    || (self.direct && !cx.selection.content && (cx.selection.items.len() > 1 || cx.doc.item(id).is_some_and(holds_content)))
                {
                    // Direct Selection on a selected frame selects its content (a graphic or pasted-in items),
                    // and on one of several selected objects just that object.
                    out.push(Action::Exec("selection.set".into(), json!({"ids": [id.0], "content": self.direct})));
                } else if !self.direct && cx.selection.items.len() > 1 {
                    // InDesign: a click on one of several selected objects makes it the
                    // key object, on release so that a drag still moves them all.
                    self.key_release = Some(id.0);
                }
                let content = !self.free && (self.direct || on_selected_content(cx, p));
                self.drag = Drag::Pending { start: p, hit: true, content };
                let _ = sr;
                out
            }
            None => {
                self.live = None;
                self.drag = Drag::Pending { start: p, hit: false, content: false };
                if ev.mods.shift { vec![] } else { vec![Action::Exec("selection.set".into(), json!({"ids": []}))] }
            }
        }
    }

    fn pointer_drag_move(&mut self, cx: &ToolContext, ev: &PointerEvent, drag: Drag) -> Vec<Action> {
        let Drag::Move { start, origin_spread, bounds0, item_bounds0, exclude, content } = drag else { return vec![] };
        let p = ev.pos;

        let mut d: Vec2 = p - start;
        let mut screen_x_locked = false;
        let mut screen_y_locked = false;
        if ev.mods.shift {
            if d.x.abs() > d.y.abs() {
                d.y = 0.0;
                screen_y_locked = true;
            } else {
                d.x = 0.0;
                screen_x_locked = true;
            }
        }
        // Snap on the spread under the pointer. Shift uses that spread's view rotation.
        // Content stays in its frame, on the frame's spread.
        let target = if content { origin_spread } else { cx.layout.spread_at(p).map(|(s, _)| s).unwrap_or(origin_spread) };
        // 180 degrees keeps the screen axis. 90 and 270 swap it into the other spread axis.
        let odd_turn = cx.layout.slot(target).is_some_and(|slot| slot.rotation % 2 == 1);
        let spread_x_locked = if odd_turn { screen_y_locked } else { screen_x_locked };
        let spread_y_locked = if odd_turn { screen_x_locked } else { screen_y_locked };
        let x_edges = if spread_x_locked { [false; 3] } else { [true; 3] };
        let y_edges = if spread_y_locked { [false; 3] } else { [true; 3] };
        self.guides.clear();
        // The movement in the origin spread's coordinates (its view may be turned).
        let mut ds = cx.layout.delta_to_spread(origin_spread, d);
        let b0s = bounds0.map(|b| cx.layout.xf(origin_spread).inverse().transform_rect_bbox(b));
        let q0 = b0s.map_or(Point::ORIGIN, |b| Point::new(b.x0, b.y0));
        // Same corner conversion transform.move already uses when the spread changes.
        let mut landed = cx.layout.to_spread(target, cx.layout.to_canvas(origin_spread, q0 + ds));
        let target_pointer = cx.layout.to_spread(target, p);
        let copying = ev.mods.alt && !content;
        let snap_at = |rect: Rect, xe: [bool; 3], ye: [bool; 3]| {
            crate::snap::snap(
                cx,
                SnapRequest {
                    spread: target,
                    gesture: Gesture::Move,
                    rect,
                    x_edges: xe,
                    y_edges: ye,
                    exclude: &exclude,
                    exclude_guides: &[],
                    copying,
                    lengths: [None, None],
                    angle: None,
                    radius: 0.0,
                    pointer: target_pointer,
                },
            )
        };
        // Command suspends snapping. A Shift-locked spread axis is not offered.
        if !ev.mods.cmd
            && cx.snap.any()
            && let Some(b0) = b0s
        {
            let proposed = if target == origin_spread {
                b0 + ds
            } else {
                let shift = landed - q0;
                Rect::new(b0.x0 + shift.x, b0.y0 + shift.y, b0.x1 + shift.x, b0.y1 + shift.y)
            };
            let hit = snap_at(proposed, x_edges, y_edges);
            if target == origin_spread {
                if x_edges != [false, false, false] && hit.delta.x.is_finite() {
                    ds.x += hit.delta.x;
                }
                if y_edges != [false, false, false] && hit.delta.y.is_finite() {
                    ds.y += hit.delta.y;
                }
            } else {
                if x_edges != [false, false, false] && hit.delta.x.is_finite() {
                    landed.x += hit.delta.x;
                }
                if y_edges != [false, false, false] && hit.delta.y.is_finite() {
                    landed.y += hit.delta.y;
                }
            }
            self.guides = hit.guides;
        }
        // Same spread: dx, dy are the origin spread translation. Crossing: the corner
        // conversion, so the reparented item lands on the snapped target point.
        let (mut dx, mut dy) = if target == origin_spread {
            (ds.x, ds.y)
        } else {
            let dt = landed - q0;
            (dt.x, dt.y)
        };
        // Keep at least a small selectable part of each moved object inside its destination spread's
        // pasteboard (horizontal edges, outer vertical edges, or a large object staying on its spread).
        if !content && !item_bounds0.is_empty() {
            let shift = Vec2::new(dx, dy);
            let pairs: Vec<(Rect, Rect, Option<Vec2>)> = item_bounds0
                .iter()
                .filter_map(|&(item_spread, top_level, b0)| {
                    let dest = if target != origin_spread && (ev.mods.alt || top_level) { target } else { item_spread };
                    let slot = cx.layout.slot(dest)?;
                    let pb = slot.xf.inverse().transform_rect_bbox(slot.pasteboard);
                    Some((pb, b0 + shift, (dest == item_spread).then_some(shift)))
                })
                .collect();
            let sc = crate::layout::clamp_items_to_pasteboards(&pairs, !spread_x_locked, !spread_y_locked);
            if sc != Vec2::ZERO {
                dx += sc.x;
                dy += sc.y;
                if !self.guides.is_empty() {
                    let xe = if sc.x != 0.0 { [false; 3] } else { x_edges };
                    let ye = if sc.y != 0.0 { [false; 3] } else { y_edges };
                    if (xe == [false; 3] && ye == [false; 3]) || b0s.is_none() {
                        self.guides.clear();
                    } else if let Some(b0) = b0s {
                        let resnap = snap_at(b0 + Vec2::new(dx, dy), xe, ye);
                        if resnap.delta.x.abs() <= 1e-6 && resnap.delta.y.abs() <= 1e-6 {
                            self.guides = resnap.guides;
                        } else {
                            self.guides.clear();
                        }
                    }
                }
            }
        }
        if content {
            let ids: Vec<u64> = exclude.iter().map(|i| i.0).collect();
            return vec![Action::Preview("transform.move".into(), json!({"dx": dx, "dy": dy, "ids": ids, "content": true}))];
        }
        let mut params = json!({"dx": dx, "dy": dy, "copy": ev.mods.alt});
        if target != origin_spread {
            params = json!({"dx": dx, "dy": dy, "copy": ev.mods.alt, "toSpread": spread_json(target)});
        }
        vec![Action::Preview("transform.move".into(), params)]
    }

    fn pointer_drag(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        let p = ev.pos;
        match self.drag.clone() {
            Drag::Bracket { id, end } => {
                let Some((warp, xf, _, _)) = path_type_of(cx, id) else { return vec![] };
                if xf.determinant().abs() < 1e-12 {
                    return vec![];
                }
                let s = warp.nearest(xf.inverse() * p);
                vec![Action::Preview("type.pathOptions".into(), json!({"id": id.0, if end { "end" } else { "start" }: s}))]
            }
            Drag::Pending { start, hit, content } => {
                if (p - start).hypot() < cx.tol(3.0) {
                    return vec![];
                }
                self.shift_release = None;
                self.key_release = None;
                self.behind_release = None;
                if hit && !cx.selection.items.is_empty() {
                    // Direct Selection on items without content moves (or duplicates) them whole.
                    let content = content && cx.selection.items.iter().any(|i| cx.doc.item(*i).is_some_and(holds_content));
                    let sr = cx.selection.items.first().and_then(|i| cx.doc.find(*i)).map(|l| l.spread).unwrap_or(SpreadRef::Doc(0));
                    let exclude = cx.selection.items.clone();
                    let (bounds0, item_bounds0) = move_start_bounds(cx, content, &exclude);
                    self.drag = Drag::Move { start, origin_spread: sr, bounds0, item_bounds0, exclude: exclude.clone(), content };
                    let mut v = vec![];
                    // Dragging a content selection by its frame moves the frame: select it.
                    if !content && cx.selection.content {
                        let ids: Vec<u64> = exclude.iter().map(|i| i.0).collect();
                        v.push(Action::Exec("selection.set".into(), json!({"ids": ids})));
                    }
                    let label = if content {
                        "Move Content"
                    } else if ev.mods.alt {
                        "Duplicate"
                    } else {
                        "Move"
                    };
                    v.push(Action::Begin(label.into()));
                    v.extend(self.pointer(cx, ev));
                    v
                } else {
                    self.drag = Drag::Marquee { start, cur: p };
                    vec![]
                }
            }
            movement @ Drag::AnchorToText { .. } => {
                let Drag::AnchorToText { item, anchored, start, .. } = movement else { return vec![] };
                let target = text_target_at(cx, p);
                self.drag = Drag::AnchorToText { item, anchored, start, cur: p, target };
                vec![]
            }
            movement @ Drag::AnchoredMove { .. } => {
                let Drag::AnchoredMove { sel, frame, start, spread, from, .. } = movement else { return vec![] };
                let mut d = cx.layout.to_spread(spread, p) - cx.layout.to_spread(spread, start);
                if d.hypot() < 1.0 {
                    return vec![];
                }
                // Shift keeps the move to one axis.
                if ev.mods.shift {
                    if d.x.abs() > d.y.abs() {
                        d.y = 0.0;
                    } else {
                        d.x = 0.0;
                    }
                }
                self.drag = Drag::AnchoredMove { sel, frame, start, spread, from, delta: d };
                vec![]
            }
            movement @ Drag::Move { .. } => self.pointer_drag_move(cx, ev, movement),
            Drag::Resize { handle, start, from, spread } => {
                let pointer = cx.layout.to_spread(spread, p);
                // Free Transform: Cmd during a side handle's drag shears, the opposite edge
                // staying put (Alt: the centre, so both sides move), as in InDesign.
                if self.free && ev.mods.cmd && handle % 2 == 1 {
                    self.guides.clear();
                    // A selection with no extent across the handle cannot shear: it stays as it is
                    // rather than scaling.
                    return match free_shear(from, handle, cx.layout.to_spread(spread, start), pointer, ev.mods.alt) {
                        Some(shear) => vec![Action::Preview("transform.shear".into(), shear)],
                        None => vec![Action::Handled],
                    };
                }
                let raw = resize_edges_rect(from, handle, pointer);
                let mut to = resize_rect(from, handle, pointer, ev.mods);
                // Space while dragging: Live Distribute (several objects keep their size).
                let distribute = ev.mods.space && cx.selection.items.len() > 1;
                self.guides.clear();
                // Command still scales content. It does not skip the snap.
                if !distribute && cx.snap.any() {
                    let (mut x_edges, mut y_edges) = resize_edge_flags(handle);
                    let driver_x = drives_x(handle, from, raw);
                    if ev.mods.shift {
                        if driver_x {
                            y_edges = [false, false, false];
                        } else {
                            x_edges = [false, false, false];
                        }
                    }
                    let exclude = cx.selection.items.clone();
                    let (pad_x, pad_y) = single_stroke_pad(cx);
                    let proposed = to;
                    let mut hit = crate::snap::snap(
                        cx,
                        SnapRequest {
                            spread,
                            gesture: Gesture::Resize,
                            rect: proposed,
                            x_edges,
                            y_edges,
                            exclude: &exclude,
                            exclude_guides: &[],
                            copying: false,
                            lengths: [axis_length(x_edges, proposed.width(), pad_x), axis_length(y_edges, proposed.height(), pad_y)],
                            angle: None,
                            radius: 0.0,
                            pointer,
                        },
                    );
                    to = finish_snapped_resize(from, handle, proposed, ev.mods, driver_x, (x_edges, y_edges), &hit);
                    crate::snap::lay_dimension_guides(&mut hit.guides, cx.layout.xf(spread), proposed, to, x_edges, y_edges, hit.length_delta);
                    self.guides = hit.guides;
                }
                vec![Action::Preview(
                    "transform.resize".into(),
                    json!({"from": rect_json(from), "to": rect_json(to), "content": ev.mods.cmd || self.free, "distribute": distribute}),
                )]
            }
            Drag::ResizeTurned { id, handle, start, from, to_inner, spread } => {
                self.guides.clear();
                // Free Transform: Cmd during a side handle's drag shears along the object's own
                // axes, as for an upright one.
                if self.free && ev.mods.cmd && handle % 2 == 1 {
                    return match free_shear(
                        from,
                        handle,
                        to_inner * cx.layout.to_spread(spread, start),
                        to_inner * cx.layout.to_spread(spread, p),
                        ev.mods.alt,
                    ) {
                        Some(mut shear) => {
                            shear["own"] = json!(true);
                            shear["ids"] = json!([id.0]);
                            vec![Action::Preview("transform.shear".into(), shear)]
                        }
                        None => vec![Action::Handled],
                    };
                }
                let to = resize_rect(from, handle, to_inner * cx.layout.to_spread(spread, p), ev.mods);
                vec![Action::Preview(
                    "transform.resize".into(),
                    json!({"ids": [id.0], "from": rect_json(from), "to": rect_json(to), "own": true, "content": ev.mods.cmd || self.free}),
                )]
            }
            Drag::AnchoredContent { sel, start, canvas_to_frame, scale_frame } => {
                let params = if let Some(frame) = scale_frame {
                    let original = start - frame.center();
                    let delta = p - start;
                    let centre_zone = (frame.width().max(frame.height()) * 0.25).max(1e-6);
                    let scale_change = if original.hypot2() < centre_zone * centre_zone {
                        // Pick the axis from the press point and keep it for the whole drag.
                        // Near the centre, up grows and down shrinks.
                        -delta.y / centre_zone
                    } else {
                        delta.dot(original) / original.hypot2()
                    };
                    let scale = (1.0 + scale_change).clamp(0.01, 100.0);
                    let mut v = crate::anchored::params(sel);
                    v["scale"] = json!(scale);
                    v
                } else {
                    let delta = canvas_to_frame * p - canvas_to_frame * start;
                    let mut v = crate::anchored::params(sel);
                    v["dx"] = json!(delta.x);
                    v["dy"] = json!(delta.y);
                    v
                };
                vec![Action::Preview("anchored.contentTransform".into(), params)]
            }
            Drag::AnchoredResize { sel, handle, from, local, spread, .. } => {
                let to = resize_rect(from, handle, cx.layout.to_spread(spread, p), ev.mods);
                self.drag = Drag::AnchoredResize { sel, handle, from, local, spread, to: Some((to, p, ev.mods.cmd || self.free)) };
                vec![Action::Handled]
            }
            Drag::ContentResize { id, handle, from, spread } => {
                let to = resize_rect(from, handle, cx.layout.to_spread(spread, p), ev.mods);
                vec![Action::Preview("transform.set".into(), json!({"ids": [id.0], "content": true, "bounds": rect_json(to)}))]
            }
            Drag::Marquee { start, .. } => {
                self.drag = Drag::Marquee { start, cur: p };
                vec![]
            }
            Drag::Place { .. } => vec![],
            Drag::Corner { frame, corner, start } => {
                let Some(d) = frame.drag_delta(corner, start, p) else { return vec![] };
                let opts = frame.dragged(corner, frame.size(corner) + d, ev.mods.shift);
                vec![Action::Preview("object.cornerOptions".into(), corners::params(frame.id, &opts))]
            }
            Drag::Rotate { center, start_angle, start_rotation } => {
                let mut a = ((p - center).atan2() - start_angle).to_degrees();
                self.guides.clear();
                if ev.mods.shift {
                    // 45 degree steps. The rotation pass does not run while Shift is held.
                    a = (a / 45.0).round() * 45.0;
                } else if let Some(start) = start_rotation {
                    let raw = -a;
                    if let Some(resulting) = crate::snap::folded_rotation(start + raw) {
                        let spread = cx.selection.items.first().and_then(|id| cx.doc.find(*id)).map(|loc| loc.spread).unwrap_or(SpreadRef::Doc(0));
                        let exclude = cx.selection.items.clone();
                        // The rect is unused by the angle pass. It only has to be finite.
                        let hit = crate::snap::snap(
                            cx,
                            SnapRequest {
                                spread,
                                gesture: Gesture::Rotate,
                                rect: Rect::new(0.0, 0.0, 1.0, 1.0),
                                x_edges: [false, false, false],
                                y_edges: [false, false, false],
                                exclude: &exclude,
                                exclude_guides: &[],
                                copying: false,
                                lengths: [None, None],
                                angle: Some(resulting),
                                radius: (p - center).hypot(),
                                pointer: cx.layout.to_spread(spread, p),
                            },
                        );
                        if let Some(snapped) = hit.angle
                            && let Some(delta) = crate::snap::rotation_command_delta(start, snapped, raw)
                        {
                            a = -delta;
                        }
                        self.guides = hit.guides;
                    }
                }
                // Screen y points down: a positive screen angle is clockwise.
                vec![Action::Preview("transform.rotate".into(), json!({"angle": -a}))]
            }
            Drag::Anchor { id, si, ai, handle, start, at, others, wrap } => {
                let mut d = p - start;
                if d.hypot() >= cx.tol(3.0) {
                    self.anchor_release = None;
                } else if self.anchor_release.is_some() {
                    // A Shift-press on a selected point is still a click: nothing moves yet.
                    return vec![];
                }
                // Shift: horizontal, vertical or at 45°.
                if ev.mods.shift {
                    d = constrain_45(d);
                }
                let mut dx = d.x;
                let mut dy = d.y;
                self.guides.clear();
                // Direction handles do not snap. An anchor excludes the path it is on.
                if handle.is_none()
                    && let Some((spread, origin)) = at
                {
                    let proposed = origin + cx.layout.delta_to_spread(spread, d);
                    let exclude = [ItemId(id)];
                    let hit = crate::snap::snap(
                        cx,
                        SnapRequest {
                            spread,
                            gesture: Gesture::Point,
                            rect: Rect::from_points(proposed, proposed),
                            x_edges: [true, true, true],
                            y_edges: [true, true, true],
                            exclude: &exclude,
                            exclude_guides: &[],
                            copying: false,
                            lengths: [None, None],
                            angle: None,
                            radius: 0.0,
                            pointer: proposed,
                        },
                    );
                    // dx and dy stay in canvas space. Snap.delta is spread space.
                    let mut corr = spread_delta_to_canvas(cx.layout.xf(spread), hit.delta);
                    corr = Vec2::new(if corr.x.is_finite() { corr.x } else { 0.0 }, if corr.y.is_finite() { corr.y } else { 0.0 });
                    // Shift: the snap moves the points along the constrained direction only.
                    if ev.mods.shift && d.hypot() > 1e-9 {
                        let dir = d / d.hypot();
                        corr = dir * corr.dot(dir);
                    }
                    dx += corr.x;
                    dy += corr.y;
                    self.guides = hit.guides;
                }
                // The command moves in spread space: each point by the drag in its own spread.
                let own = at.map_or(Vec2::new(dx, dy), |(spread, _)| cx.layout.delta_to_spread(spread, Vec2::new(dx, dy)));
                let mut params = json!({"id": id, "anchors": [[si, ai]], "dx": own.x, "dy": own.y});
                if let Some(h) = handle {
                    params["handle"] = json!(h);
                } else if !others.is_empty() {
                    let points = std::iter::once((id, si, ai)).chain(others).map(|(i, s, a)| (ItemId(i), s, a));
                    params = json!({"points": moved_points(cx, points, Vec2::new(dx, dy))});
                }
                if wrap {
                    params = crate::wrap_anchors::wrap_params(cx, params);
                }
                vec![Action::Preview("path.moveAnchors".into(), params)]
            }
            Drag::None => vec![],
        }
    }
}

impl Tool for SelectionTool {
    fn id(&self) -> &'static str {
        if self.direct {
            "directSelection"
        } else if self.free {
            "freeTransform"
        } else {
            "selection"
        }
    }

    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        let p = ev.pos;
        // Selecting something else ends live-corner editing.
        if let Some(id) = self.live
            && cx.selection.items != [id]
        {
            self.live = None;
        }
        if !self.direct
            && !self.free
            && matches!(ev.kind, PointerKind::Down)
            && ev.click_count() < 2
            && self.loaded.is_none()
            && let Some((bp, item, anchored)) = anchor_badge_hit(cx, p)
        {
            self.drag = Drag::AnchorToText { item, anchored, start: bp, cur: p, target: None };
            return vec![];
        }
        if !self.direct
            && !self.free
            && let Some(actions) = self.thread_pointer(cx, ev)
        {
            return actions;
        }
        // Alt edits image content from its body; Cmd+Alt scales it. Native handles
        // always keep their frame resize, including Alt from the centre.
        if !self.direct
            && !self.free
            && matches!(ev.kind, PointerKind::Down)
            && ev.click_count() < 2
            && ev.mods.alt
            && self.loaded.is_none()
            && let Some(pl) = crate::anchored::selected(cx.doc, cx.cache, cx.layout, cx.selection.anchored).filter(|pl| !pl.turned)
            && let Some(object) = pl.sel.object(cx.doc)
            && matches!(object.item.content, Content::Graphic(_))
            && pl.hit_rect.contains(p)
            && anchored_handle_at(cx, p).is_none()
            && anchored_content_is_frontmost(cx, &pl, p)
            && let Some(loc) = cx.doc.find(pl.frame)
            && let Some(frame) = cx.doc.item(pl.frame)
        {
            let xf = cx.layout.xf(pl.spread) * cx.doc.parent_xf(&loc) * cx.doc.text_xf(frame);
            if xf.determinant().abs() > 1e-12 {
                let scale_frame = ev.mods.cmd.then_some(pl.canvas_rect);
                self.drag = Drag::AnchoredContent { sel: pl.sel, start: p, canvas_to_frame: xf.inverse(), scale_frame };
                return vec![Action::Begin("Transform Anchored Image Content".into())];
            }
        }
        // Anchored objects (inline graphics and the like): a press on a selected one's handle
        // resizes it, a press on one selects it. Dragging one to move it isn't implemented yet (the
        // drag is ignored), and a double click selects rather than editing the text around them.
        if !self.direct && matches!(ev.kind, PointerKind::Down | PointerKind::DoubleClick) {
            // A handle resizes, with Shift too (proportionally, as other frames).
            if let Some((pl, h)) = anchored_handle_at(cx, p)
                && let Some(o) = pl.sel.object(cx.doc)
            {
                let turns = cx.layout.slot(pl.spread).map_or(0, |s| s.rotation as usize);
                let handle = (h + 8 - 2 * turns) % 8;
                self.drag = Drag::AnchoredResize { sel: pl.sel, handle, from: pl.spread_rect, local: o.item.bounds(), spread: pl.spread, to: None };
                return vec![Action::Handled];
            }
            // Shift-click adds to an item selection, which an anchored object can't join. An item
            // stacked above the object's text frame keeps the click: the object is only picked
            // where its own frame is the top item.
            if !ev.mods.shift
                && handle_at(cx, p).is_none()
                && let Some(pl) = crate::anchored::at(cx.doc, cx.cache, cx.layout, p)
                && cx.pick(p).is_none_or(|(_, id)| {
                    let top = |id| cx.doc.top_level_of(id).unwrap_or(id);
                    top(id) == top(pl.frame)
                })
            {
                self.drag = Drag::None;
                let custom = pl.sel.object(cx.doc).is_some_and(|o| matches!(o.position, designcraft_doc::AnchorPosition::Custom { .. }));
                let select = (cx.selection.anchored != Some(pl.sel)).then(|| anchored_select(&pl));
                if custom {
                    // The press starts a move; a click without movement leaves the selection only.
                    self.drag = Drag::AnchoredMove {
                        sel: pl.sel,
                        frame: pl.frame,
                        start: p,
                        spread: pl.spread,
                        from: cx.layout.xf(pl.spread).inverse().transform_rect_bbox(pl.hit_rect),
                        delta: designcraft_geom::Vec2::ZERO,
                    };
                    return select.into_iter().collect();
                }
                if let Some(a) = select {
                    return vec![a];
                }
                return vec![Action::Handled];
            }
        }
        // The second press of a double click on a selection handle: Fit Frame to Content, along
        // that handle's side (a corner fits both), anchoring the opposite side.
        if !self.direct
            && matches!(ev.kind, PointerKind::Down | PointerKind::DoubleClick)
            && ev.click_count() == 2
            && let Some(h) = handle_at(cx, p)
        {
            self.drag = Drag::None;
            let Some((axis, rf)) = fitting_params(cx, h) else {
                return vec![];
            };
            let params = match rf {
                Some(rf) => json!({"mode": "fitFrameToContent", "axis": axis, "ref": rf}),
                None => json!({"mode": "fitFrameToContent", "axis": axis}),
            };
            return vec![Action::Exec("object.fit".into(), params)];
        }
        let cycling = steps_behind(self.direct, ev);
        // The second press of a double click on a text frame: edit its text.
        if !cycling
            && !self.free
            && matches!(ev.kind, PointerKind::Down | PointerKind::DoubleClick)
            && ev.click_count() == 2
            && let Some(actions) = edit_text_at(cx, p)
        {
            self.drag = Drag::None;
            return actions;
        }
        // The second press of a double click on a frame with content: toggle between the frame and
        // its content. Free Transform has no content handles, so it stays on the frame.
        if !self.direct
            && !cycling
            && !self.free
            && matches!(ev.kind, PointerKind::Down | PointerKind::DoubleClick)
            && ev.click_count() == 2
            && let Some(id) = cx.pick(p).map(|(_, id)| cx.doc.top_level_of(id).unwrap_or(id))
            && cx.doc.item(id).is_some_and(holds_content)
        {
            self.drag = Drag::None;
            let content = !(cx.selection.content && cx.selection.contains(id));
            return vec![Action::Exec("selection.set".into(), json!({"ids": [id.0], "content": content}))];
        }
        match ev.kind {
            PointerKind::Move => {
                self.hover_handle = handle_at(cx, p);
                vec![]
            }
            PointerKind::Down => self.pointer_down(cx, ev),
            PointerKind::Drag => self.pointer_drag(cx, ev),
            PointerKind::Up => {
                self.guides.clear();
                let release = self.shift_release.take();
                let anchor_release = self.anchor_release.take();
                let key = self.key_release.take();
                let behind = self.behind_release.take();
                let d = std::mem::replace(&mut self.drag, Drag::None);
                match d {
                    // A Shift-click on a selected point that never became a drag takes it away.
                    Drag::Anchor { wrap, .. } if anchor_release.is_some() => {
                        vec![Action::Commit, Action::Exec("selection.set".into(), released_point_selection(cx, wrap, anchor_release))]
                    }
                    Drag::AnchoredMove { sel, frame, delta, .. } if delta.hypot() > 0.0 => {
                        let mut params = crate::anchored::params(sel);
                        params["dx"] = json!(anchored_move_dx(cx, sel, frame, delta.x));
                        params["dy"] = json!(delta.y);
                        vec![Action::Exec("anchored.moveBy".into(), params)]
                    }
                    Drag::AnchoredMove { .. } => vec![],
                    Drag::AnchorToText { item, anchored, target: Some((story, pos, _)), .. } => {
                        if let Some(id) = item {
                            vec![Action::Exec(
                                "anchored.insert".into(),
                                json!({ "ids": [id.0], "story": story.0, "pos": pos, "position": "custom", "xRelative": "anchor", "yRelative": "anchor", "refPoint": 0, "preservePosition": true }),
                            )]
                        } else if let Some(sel) = anchored {
                            let mut params = crate::anchored::params(sel);
                            params["targetStory"] = json!(story.0);
                            params["pos"] = json!(pos);
                            params["position"] = json!("custom");
                            params["xRelative"] = json!("anchor");
                            params["yRelative"] = json!("anchor");
                            params["refPoint"] = json!(0);
                            params["preservePosition"] = json!(true);
                            vec![Action::Exec("anchored.reanchor".into(), params)]
                        } else {
                            vec![]
                        }
                    }
                    Drag::AnchorToText { .. } => vec![],
                    Drag::Move { .. }
                    | Drag::AnchoredContent { .. }
                    | Drag::Resize { .. }
                    | Drag::ResizeTurned { .. }
                    | Drag::ContentResize { .. }
                    | Drag::Anchor { .. }
                    | Drag::Rotate { .. }
                    | Drag::Corner { .. }
                    | Drag::Bracket { .. } => {
                        vec![Action::Commit]
                    }
                    // Released: the object takes the outline's size and the text places it again.
                    Drag::AnchoredResize { sel, from, local, to: Some((to, _, cmd)), .. } => {
                        // Spread → the object's own space (its frame may scale it).
                        let (kx, ky) = (local.width() / from.width().max(1e-9), local.height() / from.height().max(1e-9));
                        let to_local = Rect::new(
                            local.x0 + (to.x0 - from.x0) * kx,
                            local.y0 + (to.y0 - from.y0) * ky,
                            local.x0 + (to.x1 - from.x0) * kx,
                            local.y0 + (to.y1 - from.y0) * ky,
                        );
                        let mut params = crate::anchored::params(sel);
                        params["from"] = rect_json(local);
                        params["to"] = rect_json(to_local);
                        params["content"] = json!(cmd);
                        vec![Action::Exec("anchored.resize".into(), params)]
                    }
                    Drag::AnchoredResize { to: None, .. } => vec![],
                    Drag::Pending { .. } => match (release, key) {
                        (Some(id), _) => vec![Action::Exec("selection.toggle".into(), json!({"id": id}))],
                        (None, Some(id)) => vec![Action::Exec("selection.key".into(), json!({"id": id}))],
                        (None, None) => {
                            behind.map(|id| Action::Exec("selection.set".into(), json!({"ids": [id], "content": false}))).into_iter().collect()
                        }
                    },
                    Drag::Marquee { start, cur } => {
                        let r = Rect::from_points(start, cur);
                        // Direct Selection: the anchor points inside the marquee, on every path it
                        // reaches (InDesign's way to select points of several frames at once).
                        if self.direct {
                            let mut points = anchors_in(cx, r);
                            if !points.is_empty() {
                                if ev.mods.shift {
                                    for a in &cx.selection.anchors {
                                        if !points.contains(a) {
                                            points.push(*a);
                                        }
                                    }
                                }
                                return vec![Action::Exec("selection.set".into(), anchor_selection(cx, &points, ev.mods.shift))];
                            }
                        }
                        // Items whose visible portion inside their spread's pasteboard intersects the marquee.
                        let mut ids: Vec<Value> = Vec::new();
                        for slot in &cx.layout.slots {
                            let Some(sp) = cx.doc.spread(slot.spread) else { continue };
                            for it in &sp.items {
                                let orig = slot.xf.transform_rect_bbox(crate::layout::item_visible_bounds(it).unwrap_or_else(|| it.bounds()));
                                let Some(b) = clip_rect(orig, slot.pasteboard) else { continue };
                                let visible_x = orig.x0 == orig.x1 || b.x0 < b.x1;
                                let visible_y = orig.y0 == orig.y1 || b.y0 < b.y1;
                                let locked = it.locked || cx.doc.layer(it.layer).is_some_and(|l| l.locked || !l.visible);
                                if !locked && !it.hidden && visible_x && visible_y && b.x0 < r.x1 && b.x1 > r.x0 && b.y0 < r.y1 && b.y1 > r.y0 {
                                    ids.push(Value::from(it.id.0));
                                }
                            }
                        }
                        let guides = if ids.is_empty() { guides_crossing(cx, r) } else { vec![] };
                        if guides.is_empty() {
                            vec![Action::Exec("selection.set".into(), json!({"ids": ids, "add": ev.mods.shift}))]
                        } else {
                            vec![Action::Exec("guide.select".into(), json!({"guides": guides, "add": ev.mods.shift}))]
                        }
                    }
                    Drag::None | Drag::Place { .. } => vec![],
                }
            }
            // A double click sent as such is a whole click: with Cmd it steps behind, as the
            // canvas's second press does, and at once, since no drag can follow it (on one of
            // several selected objects, too).
            PointerKind::DoubleClick if cycling => {
                let mut out = self.pointer_down(cx, ev);
                if let Some(id) = self.behind_release.take() {
                    self.drag = Drag::None;
                    out.push(Action::Exec("selection.set".into(), json!({"ids": [id], "content": false})));
                }
                out
            }
            PointerKind::DoubleClick => vec![],
        }
    }

    fn key(&mut self, cx: &ToolContext, key: ToolKey, mods: Mods) -> Vec<Action> {
        if key == ToolKey::Escape && self.loaded.take().is_some() {
            // Unload; the selection stays. No interaction runs, so this is no Cancel: the engine
            // would end the last drag's interaction, which may be open in another document.
            self.drag = Drag::None;
            return vec![Action::Handled];
        }
        // Escape while dragging an object, a handle or a point puts it back; the release then
        // commits nothing. Ahead of corner editing, which a corner drag is part of.
        if key == ToolKey::Escape && !matches!(self.drag, Drag::None | Drag::Pending { .. } | Drag::Marquee { .. } | Drag::Place { .. }) {
            let outline_only = matches!(self.drag, Drag::AnchoredResize { .. });
            self.drag = Drag::None;
            self.guides.clear();
            // An anchored resize only moves an outline until release: it began no interaction, so
            // there is nothing to roll back, and a Cancel would end one another caller has open.
            return vec![if outline_only { Action::Handled } else { Action::Cancel }];
        }
        let inc = cx.doc.settings.keyboard_increment * if mods.shift { 10.0 } else { 1.0 };
        if key == ToolKey::Escape && self.live.take().is_some_and(|id| cx.selection.items == [id]) {
            return vec![Action::Handled];
        }
        let direct_points = self.direct && !cx.selection.anchors.is_empty();
        let wrap_points = self.direct && !direct_points && !cx.selection.wrap_anchors.is_empty();
        let mv = |dx: f64, dy: f64| {
            // Direct Selection with anchor points selected: the arrow keys move the points, each
            // the way the arrow points on screen.
            if direct_points {
                let points = moved_points(cx, cx.selection.anchors.iter().copied(), Vec2::new(dx, dy));
                return vec![Action::Exec("path.moveAnchors".into(), json!({"points": points}))];
            }
            if wrap_points {
                let points = moved_points(cx, cx.selection.wrap_anchors.iter().copied(), Vec2::new(dx, dy));
                return vec![Action::Exec("path.moveAnchors".into(), crate::wrap_anchors::wrap_params(cx, json!({"points": points})))];
            }
            vec![Action::Exec("transform.move".into(), json!({"dx": dx, "dy": dy, "copy": mods.alt}))]
        };
        // Selected points: Delete and Backspace delete them, not their paths. Clear deletes the
        // wrap outline points still on their outlines, or the objects when none is.
        if direct_points && matches!(key, ToolKey::Delete | ToolKey::Backspace) {
            return vec![Action::Exec("path.deletePoints".into(), json!({}))];
        }
        if wrap_points && matches!(key, ToolKey::Delete | ToolKey::Backspace) {
            return vec![Action::Exec("edit.clear".into(), json!({}))];
        }
        // A keyboard alternative to Alt-drag for the native anchored graphic selection.
        if mods.alt
            && let Some(sel) = cx.selection.anchored
            && sel.object(cx.doc).is_some_and(|object| matches!(object.item.content, Content::Graphic(_)))
        {
            let delta = match key {
                ToolKey::Left => Some((-inc, 0.0)),
                ToolKey::Right => Some((inc, 0.0)),
                ToolKey::Up => Some((0.0, -inc)),
                ToolKey::Down => Some((0.0, inc)),
                _ => None,
            };
            if let Some((dx, dy)) = delta {
                if matches!(self.drag, Drag::AnchoredContent { .. }) {
                    return vec![Action::Handled];
                }
                let mut params = crate::anchored::params(sel);
                params["dx"] = json!(dx);
                params["dy"] = json!(dy);
                return vec![Action::Exec("anchored.contentTransform".into(), params)];
            }
        }
        // A selected anchored object: Delete and Backspace delete it (with its place in the
        // text), Escape deselects it. The arrows move a custom-positioned one by its offsets; an
        // inline or above-line one flows with the text, so the arrows don't move it.
        if cx.selection.anchored.is_some() && cx.selection.items.is_empty() {
            if let Some(sel) = cx.selection.anchored
                && sel.object(cx.doc).is_some_and(|o| matches!(o.position, designcraft_doc::AnchorPosition::Custom { .. }))
            {
                let delta = match key {
                    ToolKey::Left => Some((-inc, 0.0)),
                    ToolKey::Right => Some((inc, 0.0)),
                    ToolKey::Up => Some((0.0, -inc)),
                    ToolKey::Down => Some((0.0, inc)),
                    _ => None,
                };
                if let Some((dx, dy)) = delta {
                    let frame = crate::anchored::selected(cx.doc, cx.cache, cx.layout, Some(sel)).map(|pl| pl.frame);
                    let dx = frame.map_or(dx, |f| anchored_move_dx(cx, sel, f, dx));
                    let mut params = crate::anchored::params(sel);
                    params["dx"] = json!(dx);
                    params["dy"] = json!(dy);
                    return vec![Action::Exec("anchored.moveBy".into(), params)];
                }
            }
            return match key {
                ToolKey::Delete | ToolKey::Backspace => vec![Action::Exec("edit.clear".into(), json!({}))],
                ToolKey::Escape => vec![Action::Exec("selection.set".into(), json!({"ids": []}))],
                _ => vec![],
            };
        }
        if cx.selection.items.is_empty() {
            // Selected ruler guides: the arrows nudge them, Delete deletes them.
            if cx.selection.guides.is_empty() {
                return vec![];
            }
            let nudge = |dx: f64, dy: f64| vec![Action::Exec("guide.moveBy".into(), json!({"dx": dx, "dy": dy}))];
            return match key {
                ToolKey::Left => nudge(-inc, 0.0),
                ToolKey::Right => nudge(inc, 0.0),
                ToolKey::Up => nudge(0.0, -inc),
                ToolKey::Down => nudge(0.0, inc),
                ToolKey::Delete | ToolKey::Backspace => vec![Action::Exec("edit.clear".into(), json!({}))],
                ToolKey::Escape => vec![Action::Exec("guide.deselect".into(), json!({}))],
                _ => vec![],
            };
        }
        match key {
            ToolKey::Left => mv(-inc, 0.0),
            ToolKey::Right => mv(inc, 0.0),
            ToolKey::Up => mv(0.0, -inc),
            ToolKey::Down => mv(0.0, inc),
            ToolKey::Delete | ToolKey::Backspace => vec![Action::Exec("edit.clear".into(), json!({}))],
            ToolKey::Escape => vec![Action::Exec("selection.set".into(), json!({"ids": []}))],
            _ => vec![],
        }
    }

    fn overlays(&self, cx: &ToolContext) -> Vec<Overlay> {
        let mut out = match &self.drag {
            Drag::Place { start, cur } if crate::thread::is_drag(cx, *start, *cur) => {
                let Some((sr, r, guides)) = crate::thread::drag_frame(cx, *start, *cur) else { return vec![] };
                let r = Rect::from_points(cx.layout.to_canvas(sr, Point::new(r.x0, r.y0)), cx.layout.to_canvas(sr, Point::new(r.x1, r.y1)));
                std::iter::once(Overlay::Marquee(r)).chain(guides).collect()
            }
            Drag::Marquee { start, cur } => vec![Overlay::Marquee(Rect::from_points(*start, *cur))],
            Drag::Move { content: true, exclude, .. } => {
                let mut v: Vec<Overlay> = exclude.iter().map(|id| Overlay::ContentGhost(*id)).collect();
                v.extend(self.guides.iter().cloned());
                v
            }
            Drag::Move { .. } | Drag::Resize { .. } | Drag::ResizeTurned { .. } | Drag::Rotate { .. } | Drag::Anchor { .. } => self.guides.clone(),
            // The whole graphic shows while it's resized, outside the frame too.
            Drag::ContentResize { id, .. } => vec![Overlay::ContentGhost(*id)],
            // The outline the anchored object will take, and its size at the pointer.
            Drag::AnchoredResize { spread, to: Some((to, p, _)), .. } => {
                let r = cx.layout.xf(*spread).transform_rect_bbox(*to);
                vec![
                    Overlay::Path { path: designcraft_geom::Shape::to_path(&r, 0.1), role: OverlayRole::Selection, dashed: false },
                    // In the document's ruler units, as its Control and Properties fields show them.
                    Overlay::Measure {
                        p: *p,
                        text: format!(
                            "W: {}\nH: {}",
                            designcraft_geom::format_measure(to.width(), cx.doc.settings.horizontal_units),
                            designcraft_geom::format_measure(to.height(), cx.doc.settings.vertical_units)
                        ),
                    },
                ]
            }
            Drag::AnchoredMove { spread, from, delta, .. } if delta.hypot() > 0.0 => {
                let moved = Rect::new(from.x0 + delta.x, from.y0 + delta.y, from.x1 + delta.x, from.y1 + delta.y);
                let r = cx.layout.xf(*spread).transform_rect_bbox(moved);
                vec![Overlay::Path { path: designcraft_geom::Shape::to_path(&r, 0.1), role: OverlayRole::Selection, dashed: false }]
            }
            Drag::None | Drag::Bracket { .. } if !self.free => brackets(cx),
            Drag::AnchorToText { start, cur, .. } => {
                vec![Overlay::Line { a: *start, b: *cur, role: OverlayRole::Selection, dashed: true }]
            }
            _ => vec![],
        };
        // The loaded text cursor places text: the frame's corners aren't edited meanwhile.
        if !self.direct && !self.free && self.loaded.and_then(|l| l.resolve(cx.doc)).is_none() {
            if let Some(pl) = crate::anchored::selected(cx.doc, cx.cache, cx.layout, cx.selection.anchored) {
                let inset = (10.0 / cx.zoom.max(0.01)).min(pl.hit_rect.height() * 0.5);
                out.push(Overlay::AnchoredSymbol(Point::new(pl.hit_rect.x1, pl.hit_rect.y0 + inset)));
            } else if cx.selection.items.len() == 1 {
                let id = cx.selection.items[0];
                if let Some(loc) = cx.doc.find(id)
                    && let Some(item) = cx.doc.item(id)
                {
                    let r = cx.layout.xf(loc.spread).transform_rect_bbox(item.bounds());
                    let inset = (24.0 / cx.zoom.max(0.01)).min(r.height() * 0.5);
                    out.push(Overlay::AnchoredBadge(Point::new(r.x1, r.y0 + inset)));
                }
            }
            if let Some(f) = self.live_corners(cx) {
                out.extend(f.diamonds(cx.zoom).into_iter().map(Overlay::LiveCornerDiamond));
            } else if let Some(f) = corners::live_frame(cx) {
                out.push(Overlay::LiveCornerWidget(f.widget(cx.zoom)));
            }
        }
        out
    }

    fn cursor(&self, cx: &ToolContext, p: Point, mods: Mods) -> Cursor {
        if matches!(self.drag, Drag::Move { content: true, .. } | Drag::AnchoredContent { .. } | Drag::AnchoredMove { .. }) {
            return Cursor::HandGrab;
        }
        if matches!(self.drag, Drag::Bracket { .. })
            || (matches!(self.drag, Drag::None) && self.bracket_at(cx, p).is_some() && (self.direct || crate::thread::port_at(cx, p).is_none()))
        {
            return Cursor::PathBracket;
        }
        if let Drag::ContentResize { handle, .. } | Drag::AnchoredResize { handle, .. } = self.drag {
            return handle_cursor(handle);
        }
        if !self.direct
            && matches!(self.drag, Drag::None)
            && let Some((_, h)) = anchored_handle_at(cx, p)
        {
            return handle_cursor(h);
        }
        // Over a selected custom-positioned anchored object the press starts a move.
        if !self.direct
            && matches!(self.drag, Drag::None)
            && let Some(pl) = crate::anchored::selected(cx.doc, cx.cache, cx.layout, cx.selection.anchored)
            && pl.hit_rect.contains(p)
            && pl.sel.object(cx.doc).is_some_and(|o| matches!(o.position, designcraft_doc::AnchorPosition::Custom { .. }))
        {
            return Cursor::Move;
        }
        if matches!(self.drag, Drag::None)
            && !(self.direct && anchor_at(cx, p).is_some())
            && let Some((_, h)) = content_handle_at(cx, p)
        {
            return handle_cursor(h);
        }
        if mods.alt
            && !self.direct
            && !self.free
            && self.loaded.is_none()
            && let Some(pl) = crate::anchored::selected(cx.doc, cx.cache, cx.layout, cx.selection.anchored).filter(|pl| !pl.turned)
            && pl.hit_rect.contains(p)
            && anchored_content_is_frontmost(cx, &pl, p)
            && pl.sel.object(cx.doc).is_some_and(|object| matches!(object.item.content, Content::Graphic(_)))
        {
            return Cursor::Hand;
        }
        if self.direct {
            let over_content = matches!(self.drag, Drag::None)
                && anchor_at(cx, p).is_none()
                && cx.pick(p).is_some_and(|(_, id)| cx.doc.item(id).is_some_and(holds_content));
            return if over_content { Cursor::Hand } else { Cursor::ArrowHollow };
        }
        if let Some(l) = self.loaded.and_then(|l| l.resolve(cx.doc)) {
            return if crate::thread::port_at(cx, p).is_some() { Cursor::LoadedText } else { l.cursor(cx, p) };
        }
        // A press on a port loads the text cursor (see `thread_pointer`), so it shows that, not
        // the rotate cursor of the frame's corner zone.
        if !self.free && matches!(self.drag, Drag::None) && crate::thread::port_at(cx, p).is_some() {
            return Cursor::LoadedText;
        }
        match self.drag {
            Drag::Move { .. } => return Cursor::Move,
            Drag::Resize { handle, .. } => return handle_cursor(handle),
            Drag::ResizeTurned { handle, .. } => return turned_handle_cursor(cx, handle),
            Drag::Rotate { .. } => return Cursor::Rotate,
            Drag::Corner { .. } => return Cursor::Arrow,
            _ => {}
        }
        if let Some(h) = handle_at(cx, p) {
            return turned_handle_cursor(cx, h);
        }
        if self.diamond_at(cx, p).is_some() || self.widget_at(cx, p).is_some() {
            return Cursor::Arrow;
        }
        if rotate_zone(cx, p).is_some() {
            Cursor::Rotate
        } else if !self.free && (grabber_at(cx, p).is_some() || on_selected_content(cx, p)) {
            Cursor::Hand
        } else {
            Cursor::Arrow
        }
    }

    fn busy(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }
}

/// The start and end brackets of the selected type-on-a-path items, in the selection colour: a
/// line across the path with a short tick pointing at the text between them.
fn brackets(cx: &ToolContext) -> Vec<Overlay> {
    let mut out = Vec::new();
    for id in &cx.selection.items {
        let Some((warp, xf, start, end)) = path_type_of(cx, *id) else { continue };
        let role = cx.doc.item(*id).and_then(|it| cx.doc.layer(it.layer)).map_or(OverlayRole::ObjectDefault, |l| OverlayRole::Layer(l.color));
        for (s, towards) in [(start, end.max(start + 1.0)), (end, start.min(end - 1.0))] {
            let Some((a, b)) = bracket_line(cx, &warp, xf, s) else { continue };
            out.push(Overlay::Line { a, b, role, dashed: false });
            // The tick at the outer end points along the path towards the text.
            if let (Some((p0, _)), Some((p1, _))) = (warp.at(s), warp.at(towards)) {
                let dir = xf * p1 - xf * p0;
                let dir = dir / dir.hypot().max(1e-9) * cx.tol(BRACKET_PX * 0.6);
                out.push(Overlay::Line { a: b, b: b + dir, role, dashed: false });
            }
        }
    }
    out
}

fn handle_cursor(h: usize) -> Cursor {
    match h {
        0 | 4 => Cursor::ResizeNwSe,
        2 | 6 => Cursor::ResizeNeSw,
        1 | 5 => Cursor::ResizeV,
        _ => Cursor::ResizeH,
    }
}

/// The resize cursor for handle `h`; on a turned object, the one of the four that lies closest
/// to the direction the handle points on the canvas.
fn turned_handle_cursor(cx: &ToolContext, h: usize) -> Cursor {
    let Some((_, r, m)) = selected_turned(cx) else { return handle_cursor(h) };
    let Some(&at) = handles(r).get(h) else { return handle_cursor(h) };
    let d = m * at - m * r.center();
    // Canvas y runs down: 0° is across, 45° down-right, 90° down, 135° down-left.
    let deg = d.y.atan2(d.x).to_degrees().rem_euclid(180.0);
    match ((deg + 22.5) / 45.0).floor() as u8 % 4 {
        0 => Cursor::ResizeH,
        1 => Cursor::ResizeNwSe,
        2 => Cursor::ResizeV,
        _ => Cursor::ResizeNeSw,
    }
}

/// Switch to the Type tool with the caret at `p` when it is over a text frame.
fn edit_text_at(cx: &ToolContext, p: Point) -> Option<Vec<Action>> {
    let (_, id) = cx.pick(p)?;
    if !cx.doc.item(id).is_some_and(|i| i.is_text_frame()) {
        return None;
    }
    let (_, sp) = cx.layout.spread_at(p).unwrap_or((SpreadRef::Doc(0), p));
    Some(vec![Action::SwitchTool("type".into()), Action::Exec("text.placeCaret".into(), json!({"frame": id.0, "point": [sp.x, sp.y]}))])
}

#[cfg(test)]
mod handle_tests {
    use super::handle_shown;

    /// InDesign's Direct Selection shows a selected anchor's two handles, and on its neighbours
    /// the handle shaping the segment to it; nothing with no anchor selected.
    #[test]
    fn handles_show_around_the_selected_anchors() {
        let shown = |closed: bool, chosen: &[usize]| {
            (0..4)
                .flat_map(|ai| [false, true].map(|out| (ai, out)))
                .filter(|(ai, out)| handle_shown(4, closed, *ai, *out, |a| chosen.contains(&a)))
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(true, &[]), vec![], "no anchor selected");
        assert_eq!(shown(true, &[2]), vec![(1, true), (2, false), (2, true), (3, false)]);
        // Closed, the first anchor's neighbours wrap round.
        assert_eq!(shown(true, &[0]), vec![(0, false), (0, true), (1, false), (3, true)]);
        // Open, the end has no neighbour beyond it.
        assert_eq!(shown(false, &[0]), vec![(0, false), (0, true), (1, false)]);
    }
}

#[cfg(test)]
mod anchored_content_tests {
    use super::*;
    use crate::{CanvasLayout, SnapView};
    use designcraft_compose::Cache;
    use designcraft_doc::{AnchoredSel, Document, Selection, build::NewDocument};
    use designcraft_geom::Unit;
    /// Construct a tool context for anchored graphic interaction tests.
    fn context<'a>(d: &'a Document, s: &'a Selection, c: &'a Cache, l: &'a CanvasLayout, zoom: f64) -> ToolContext<'a> {
        ToolContext {
            doc: d,
            selection: s,
            cache: c,
            layout: l,
            zoom,
            layer: d.default_layer(),
            snap: SnapView::OFF,
            unit: Unit::Points,
            stroke_in_front: false,
            loaded: None,
        }
    }

    /// A real composed graphic inside a story, so tests exercise hit testing
    /// and pointer dispatch instead of only constructing a synthetic drag.
    /// Build a composed story containing a graphic and return its canvas hit point.
    fn anchored_fixture() -> (Document, ItemId, ItemId, Point) {
        use designcraft_doc::{AnchoredObject, AssetId, Graphic, ParaFormat, Shape, SpreadRef};
        use designcraft_geom::shapes;
        let mut d = Document::new(&NewDocument::default());
        let layer = d.default_layer();
        let (host, sid) =
            d.add_text_frame(SpreadRef::Doc(0), Rect::new(72.0, 72.0, 420.0, 450.0), layer, "Text after graphic.", ParaFormat::default()).unwrap();
        let id = ItemId(d.alloc());
        let mut item = Item::new(id, layer, Shape::Rectangle, shapes::rectangle(Rect::new(0.0, 0.0, 60.0, 40.0)));
        item.content = Content::Graphic(Graphic {
            transparency: Default::default(),
            layer_options: None,
            asset: AssetId(1),
            size: (60.0, 40.0),
            xf: Affine::IDENTITY,
            clip: None,
            auto_fit: Default::default(),
            fit_align: 4,
            crop: [0.0; 4],
            wrap: Default::default(),
            fill: Default::default(),
            color: None,
        });
        d.story_mut(sid).unwrap().insert_object(0, AnchoredObject::new(item, Default::default()));
        let c = Cache::new();
        let l = CanvasLayout::new(&d, false);
        let placed = crate::anchored::placed(&d, &c, &l, None).into_iter().find(|placed| placed.sel.story == sid).unwrap();
        (d, host, id, placed.canvas_rect.center())
    }

    #[test]
    fn native_anchored_placements_exclude_spreads_outside_the_active_canvas() {
        let (mut d, host, _, _) = anchored_fixture();
        let item = d.item(host).unwrap().clone();
        d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|item| item.id != host);
        d.insert_item(SpreadRef::Parent(0), item, None).unwrap();
        let cache = Cache::new();
        assert!(crate::anchored::placed(&d, &cache, &CanvasLayout::new(&d, false), None).is_empty());
        assert!(!crate::anchored::placed(&d, &cache, &CanvasLayout::new(&d, true), None).is_empty());
        let item = d.item(host).unwrap().clone();
        d.spread_mut(SpreadRef::Parent(0)).unwrap().items.retain(|item| item.id != host);
        d.insert_item(SpreadRef::Doc(0), item, None).unwrap();
        let cache = Cache::new();
        assert!(crate::anchored::placed(&d, &cache, &CanvasLayout::new(&d, true), None).is_empty());
        assert!(!crate::anchored::placed(&d, &cache, &CanvasLayout::new(&d, false), None).is_empty());
    }

    #[test]
    fn anchors_under_hidden_or_locked_host_groups_have_no_native_hit_target() {
        use std::sync::Arc;
        let (mut d, host, _, _) = anchored_fixture();
        let child = d.item(host).unwrap().clone();
        d.spread_mut(SpreadRef::Doc(0)).unwrap().items.retain(|item| item.id != host);
        let gid = ItemId(d.alloc());
        let mut group = Item::new(gid, d.default_layer(), designcraft_doc::Shape::Rectangle, Default::default());
        group.content = Content::Group { items: vec![Arc::new(child)] };
        d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
        for (hidden, locked) in [(false, false), (true, false), (false, true)] {
            let item = d.item_mut(gid).unwrap();
            item.hidden = hidden;
            item.locked = locked;
            let cache = Cache::new();
            let layout = CanvasLayout::new(&d, false);
            let placed = crate::anchored::placed(&d, &cache, &layout, None);
            assert_eq!(placed.is_empty(), hidden || locked);
        }
    }

    #[test]
    fn alt_press_on_every_anchored_handle_keeps_native_centred_frame_resize() {
        let (d, host, _, _) = anchored_fixture();
        let sid = d.item(host).unwrap().text_frame().unwrap().story;
        let selection = Selection { anchored: Some(AnchoredSel { story: sid, index: 0, cell: None }), ..Default::default() };
        let cache = Cache::new();
        let layout = CanvasLayout::new(&d, false);
        let cx = context(&d, &selection, &cache, &layout, 1.0);
        let placed = crate::anchored::selected(&d, &cache, &layout, selection.anchored).unwrap();
        for shift in [false, true] {
            for cmd in [false, true] {
                let mods = Mods { alt: true, shift, cmd, ..Default::default() };
                for handle in handles(placed.canvas_rect) {
                    let mut tool = SelectionTool::new(false);
                    // Both inside and outside the frame's outline must keep the native handle.
                    for offset in [0.98, 1.02] {
                        let start = placed.canvas_rect.center() + (handle - placed.canvas_rect.center()) * offset;
                        assert_eq!(tool.pointer(&cx, &PointerEvent::new(PointerKind::Down, start.x, start.y).with_mods(mods)), vec![Action::Handled]);
                        let to = placed.canvas_rect.center() + (handle - placed.canvas_rect.center()) * 1.25;
                        assert_eq!(tool.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.x, to.y).with_mods(mods)), vec![Action::Handled]);
                        let actions = tool.pointer(&cx, &PointerEvent::new(PointerKind::Up, to.x, to.y).with_mods(mods));
                        let [Action::Exec(id, params)] = actions.as_slice() else { panic!("{actions:?}") };
                        assert_eq!(id, "anchored.resize");
                        assert_eq!(params["content"], json!(cmd));
                        let rect = |key: &str| {
                            let v = params[key].as_array().unwrap();
                            Rect::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap(), v[3].as_f64().unwrap())
                        };
                        let (from, to) = (rect("from"), rect("to"));
                        assert!((from.center() - to.center()).hypot() < 1e-8);
                        assert!(to.width() > from.width() || to.height() > from.height());
                        if shift {
                            assert!((to.width() / to.height() - from.width() / from.height()).abs() < 1e-8);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn alt_hover_shows_hand_only_over_unobscured_anchored_content() {
        let (mut d, host, _, point) = anchored_fixture();
        let sid = d.item(host).unwrap().text_frame().unwrap().story;
        let selection = Selection { anchored: Some(AnchoredSel { story: sid, index: 0, cell: None }), ..Default::default() };
        let cache = Cache::new();
        let layout = CanvasLayout::new(&d, false);
        let tool = SelectionTool::new(false);
        let mods = Mods { alt: true, ..Default::default() };
        assert_eq!(tool.cursor(&context(&d, &selection, &cache, &layout, 1.0), point, mods), Cursor::Hand);

        let (spread, p) = layout.spread_at(point).unwrap();
        let cover = Rect::new(p.x - 12.0, p.y - 12.0, p.x + 12.0, p.y + 12.0);
        let (cover_id, _) = d.add_text_frame(spread, cover, d.default_layer(), "", Default::default()).unwrap();
        let cx = context(&d, &selection, &cache, &layout, 1.0);
        assert_eq!(cx.hit(point), Some((spread, cover_id)));
        assert_ne!(tool.cursor(&cx, point, mods), Cursor::Hand);
    }

    #[test]
    fn alt_press_targets_front_graphic_when_anchors_overlap() {
        use designcraft_doc::{AnchorPosition, OBJECT_MARK, anchored::AnchorRelative};

        let (mut d, host, _, _) = anchored_fixture();
        let sid = d.item(host).unwrap().text_frame().unwrap().story;
        let front_id = ItemId(d.alloc());
        let story = d.story_mut(sid).unwrap();
        let rear = std::sync::Arc::make_mut(&mut story.objects[0]);
        rear.position = AnchorPosition::Custom {
            x_relative: AnchorRelative::TextFrame,
            y_relative: AnchorRelative::TextFrame,
            x_offset: 20.0,
            y_offset: 20.0,
            object_point: 0,
            ref_point: 0,
            keep_within_column: false,
            spine_relative: false,
        };
        let mut front = rear.clone();
        front.item.id = front_id;
        story.insert_object(OBJECT_MARK.len_utf8(), front);

        let selection = Selection { anchored: Some(AnchoredSel { story: sid, index: 0, cell: None }), ..Default::default() };
        let cache = Cache::new();
        let layout = CanvasLayout::new(&d, false);
        let cx = context(&d, &selection, &cache, &layout, 1.0);
        let rear = crate::anchored::selected(&d, &cache, &layout, selection.anchored).unwrap();
        let point = rear.canvas_rect.center();
        let front = crate::anchored::at(&d, &cache, &layout, point).unwrap();
        assert_eq!(front.sel, AnchoredSel { story: sid, index: 1, cell: None });
        assert_eq!(front.frame, rear.frame);
        let mods = Mods { alt: true, ..Default::default() };
        let mut tool = SelectionTool::new(false);
        assert_ne!(tool.cursor(&cx, point, mods), Cursor::Hand);
        let press = PointerEvent::new(PointerKind::Down, point.x, point.y).with_mods(mods);
        assert_eq!(tool.pointer(&cx, &press), vec![anchored_select(&front)]);
    }

    #[test]
    fn escape_cancels_a_drag_instead_of_deselecting() {
        let (d, id, _, _) = anchored_fixture();
        let selection = Selection { items: vec![id], ..Default::default() };
        let cache = Cache::new();
        let layout = CanvasLayout::new(&d, false);
        let cx = context(&d, &selection, &cache, &layout, 1.0);
        let start = Point::new(10.0, 10.0);
        let from = Rect::new(0.0, 0.0, 20.0, 20.0);
        let spread = SpreadRef::Doc(0);
        let sel = AnchoredSel { story: d.item(id).unwrap().text_frame().unwrap().story, index: 0, cell: None };
        let frame = LiveFrame { id, m: Affine::IDENTITY, pts: [start; 4], corners: Default::default() };
        let drags = [
            Drag::Move { start, origin_spread: spread, bounds0: Some(from), item_bounds0: vec![], exclude: vec![id], content: false },
            Drag::Resize { handle: 0, start, from, spread },
            Drag::ResizeTurned { id, handle: 0, start, from, to_inner: Affine::IDENTITY, spread },
            Drag::ContentResize { id, handle: 0, from, spread },
            Drag::Rotate { center: start, start_angle: 0.0, start_rotation: None },
            Drag::Bracket { id, end: false },
            Drag::Corner { frame, corner: 0, start },
            Drag::Anchor { id: id.0, si: 0, ai: 0, handle: None, start, at: None, others: vec![], wrap: false },
            Drag::AnchoredContent { sel, start, canvas_to_frame: Affine::IDENTITY, scale_frame: None },
            Drag::AnchoredResize { sel, handle: 0, from, local: from, spread, to: Some((from, start, false)) },
        ];
        for drag in drags {
            let mut tool = SelectionTool::new(false);
            // Corner editing must not swallow the key while something is being dragged.
            tool.live = Some(id);
            tool.drag = drag.clone();
            // An anchored resize began no interaction: Escape only drops its outline.
            let expected = if matches!(drag, Drag::AnchoredResize { .. }) { Action::Handled } else { Action::Cancel };
            assert_eq!(tool.key(&cx, ToolKey::Escape, Mods::default()), vec![expected], "{drag:?}");
            assert!(!tool.busy(), "{drag:?}");
            assert_eq!(tool.pointer(&cx, &PointerEvent::new(PointerKind::Up, 30.0, 30.0)), vec![], "{drag:?}");
        }
    }

    #[test]
    fn alt_drag_uses_native_anchored_selection_for_content_move_and_scale() {
        let (d, host, _, _) = anchored_fixture();
        let sid = d.item(host).unwrap().text_frame().unwrap().story;
        let selection = Selection { anchored: Some(AnchoredSel { story: sid, index: 0, cell: None }), ..Default::default() };
        let cache = Cache::new();
        let layout = CanvasLayout::new(&d, false);
        let cx = context(&d, &selection, &cache, &layout, 1.0);
        let placed = crate::anchored::selected(&d, &cache, &layout, selection.anchored).unwrap();
        let mut tool = SelectionTool::new(false);
        let mods = Mods { alt: true, ..Default::default() };
        let start = placed.canvas_rect.center();
        assert!(matches!(tool.pointer(&cx, &PointerEvent::new(PointerKind::Down, start.x, start.y).with_mods(mods)).as_slice(), [Action::Begin(_)]));
        let to = start + Vec2::new(8.0, -3.0);
        let actions = tool.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.x, to.y).with_mods(mods));
        let [Action::Preview(cmd, params)] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(cmd, "anchored.contentTransform");
        assert_eq!(params["story"], json!(sid.0));
        assert!(params["dx"].as_f64().is_some_and(|dx| dx > 0.0));
        assert!(params["dy"].as_f64().is_some_and(|dy| dy < 0.0));
        assert_eq!(tool.key(&cx, ToolKey::Right, mods), vec![Action::Handled]);
        assert_eq!(tool.pointer(&cx, &PointerEvent::new(PointerKind::Up, to.x, to.y)), vec![Action::Commit]);
        let mods = Mods { cmd: true, ..mods };
        let start = placed.canvas_rect.center() + Vec2::new(20.0, 5.0);
        let to = placed.canvas_rect.center() + (start - placed.canvas_rect.center()) * 1.25;
        assert!(matches!(tool.pointer(&cx, &PointerEvent::new(PointerKind::Down, start.x, start.y).with_mods(mods)).as_slice(), [Action::Begin(_)]));
        let actions = tool.pointer(&cx, &PointerEvent::new(PointerKind::Drag, to.x, to.y).with_mods(mods));
        let [Action::Preview(cmd, params)] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(cmd, "anchored.contentTransform");
        assert!(params["scale"].as_f64().is_some_and(|scale| scale > 1.0));
        assert_eq!(tool.key(&cx, ToolKey::Escape, Mods::default()), vec![Action::Cancel]);
        let actions = tool.key(&cx, ToolKey::Right, mods);
        assert!(
            matches!(actions.as_slice(),[Action::Exec(cmd,params)] if cmd=="anchored.contentTransform" && params["dx"].as_f64().is_some_and(|dx|dx>0.0))
        );
        assert!(selection.items.is_empty());
    }
    #[test]
    fn cmd_alt_drag_near_anchored_centre_scales_in_both_directions() {
        let (d, host, _, centre) = anchored_fixture();
        let sid = d.item(host).unwrap().text_frame().unwrap().story;
        let selection = Selection { anchored: Some(AnchoredSel { story: sid, index: 0, cell: None }), ..Default::default() };
        let cache = Cache::new();
        let layout = CanvasLayout::new(&d, false);
        let cx = context(&d, &selection, &cache, &layout, 1.0);
        let mods = Mods { cmd: true, alt: true, ..Default::default() };
        let scale = |offset: f64, dy: f64| {
            let start = centre + Vec2::new(0.0, offset);
            let mut tool = SelectionTool::new(false);
            let press = PointerEvent::new(PointerKind::Down, start.x, start.y).with_mods(mods);
            assert!(matches!(tool.pointer(&cx, &press).as_slice(), [Action::Begin(_)]));
            let drag = PointerEvent::new(PointerKind::Drag, start.x, start.y + dy).with_mods(mods);
            let actions = tool.pointer(&cx, &drag);
            let [Action::Preview(cmd, params)] = actions.as_slice() else { panic!("{actions:?}") };
            assert_eq!(cmd, "anchored.contentTransform");
            params["scale"].as_f64().unwrap()
        };
        let grow = scale(0.0, -3.0);
        let shrink = scale(0.0, 3.0);
        assert!(grow > 1.0 && shrink < 1.0);
        for offset in [-0.01, 0.01, 2.6] {
            assert!((scale(offset, -3.0) - grow).abs() < 0.01);
            assert!((scale(offset, 3.0) - shrink).abs() < 0.01);
        }
    }
}
