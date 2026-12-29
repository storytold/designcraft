//! Pen tool (P): click for corner points, drag for smooth points, click the first point to close,
//! Enter/Esc (or switching tools) to finish an open path. Each anchor is its own undo step.
//! Between paths, a click on a selected path's anchor deletes it and a click on its outline adds an
//! anchor; clicking an end point of an open path continues that path from there (dragging from it
//! first reshapes its direction lines). Clicks on a selected object's text wrap outline add and
//! delete its points the same way. The cursor shows which.

use designcraft_doc::{ItemId, SpreadRef};
use designcraft_geom::{BezPath, Point};
use serde_json::{Value, json};

use crate::anchors::segment_at;
use crate::select::anchor_at_in;
use crate::wrap_anchors::{spread_point_of_item, wrap_anchor_at, wrap_params, wrap_segment_at};
use crate::{Action, Cursor, Mods, Overlay, OverlayRole, PointerEvent, PointerKind, Tool, ToolContext, ToolKey, spread_json};

/// Lifecycle of the path being drawn: not yet created, waiting to pick up the new item id from
/// the selection after `path.create`, or an existing item id.
#[derive(Clone, Copy, Default)]
enum PathTarget {
    #[default]
    New,
    AwaitingCreate {
        before: Option<ItemId>,
    },
    Existing(u64),
}

#[derive(Default)]
pub struct PenTool {
    /// The path being drawn: (item id once created, spread, anchors in spread coords).
    path: PathTarget,
    spread: Option<SpreadRef>,
    /// Anchors as (p, in, out) in spread coordinates.
    anchors: Vec<(Point, Point, Point)>,
    dragging: bool,
    hover: Point,
    /// Smart guides in canvas coordinates, as `snap_point` returned them.
    guides: Vec<Overlay>,
    /// Continuing an existing path: the subpath the new anchors go on.
    subpath: Option<usize>,
    /// The press was on the continued path's end point: a drag reshapes its direction lines
    /// instead of adding an anchor.
    editing_end: bool,
    /// The press on the end point has been dragged.
    end_moved: bool,
    /// Continuing from the subpath's first anchor: `anchors` run in drawing order, the reverse
    /// of the path's, and new anchors go before its first one.
    from_start: bool,
    /// The anchor the continued end point is joined to (drawing order): the segment a drag of the
    /// end point's direction lines reshapes runs from it, not from the path's other end.
    joined: Option<(Point, Point, Point)>,
}

/// An end point of an open path under canvas point `p`: (item, subpath, whether it is the last
/// anchor). The selection is checked first, then the frontmost item under the pointer.
fn endpoint_at(cx: &ToolContext, p: Point) -> Option<(ItemId, usize, bool)> {
    let tol = cx.tol(6.0);
    let mut ids = cx.selection.items.clone();
    if let Some((_, id)) = cx.hit(p)
        && !ids.contains(&id)
    {
        ids.push(id);
    }
    for id in ids {
        let Some(it) = cx.doc.item(id) else { continue };
        if it.locked || it.is_group() || !matches!(it.content, designcraft_doc::Content::Unassigned) {
            continue;
        }
        let Some(xf) = cx.item_canvas_xf(id).map(|m| m * it.xf) else { continue };
        for (si, sp) in it.path.subpaths.iter().enumerate() {
            if sp.closed {
                continue;
            }
            let (Some(first), Some(last)) = (sp.anchors.first(), sp.anchors.last()) else { continue };
            if (xf * last.p - p).hypot() <= tol {
                return Some((id, si, true));
            }
            if (xf * first.p - p).hypot() <= tol {
                return Some((id, si, false));
            }
        }
    }
    None
}

fn anchor_json(a: &(Point, Point, Point)) -> Value {
    json!({"p": [a.0.x, a.0.y], "in": [a.1.x, a.1.y], "out": [a.2.x, a.2.y]})
}

/// What a pen click at the pointer does instead of placing an anchor.
#[derive(Debug, PartialEq)]
enum Hover {
    Place,
    /// Close the path being drawn (the pointer is on its first anchor).
    Close,
    /// Delete anchor (subpath, anchor) of a selected path.
    Delete(u64, usize, usize),
    /// Add an anchor on a selected path's outline.
    Add(ItemId),
    /// Delete anchor (subpath, anchor) of a selected object's text wrap outline.
    WrapDelete(u64, usize, usize),
    /// Add an anchor on a selected object's text wrap outline.
    WrapAdd(ItemId),
    /// Continue subpath `.1` of open path `.0` from its last (`.2`) or first anchor.
    Continue(ItemId, usize, bool),
}

impl PenTool {
    /// What a click at canvas point `p` does.
    fn hover_at(&self, cx: &ToolContext, p: Point) -> Hover {
        if let Some(sr) = self.spread {
            if self.anchors.len() >= 2
                && let Some(first) = self.anchors.first()
                && (first.0 - cx.layout.to_spread(sr, p)).hypot() <= cx.tol(6.0)
            {
                return Hover::Close;
            }
            return Hover::Place;
        }
        if !self.anchors.is_empty() {
            return Hover::Place;
        }
        if let Some((id, si, at_end)) = endpoint_at(cx, p) {
            return Hover::Continue(id, si, at_end);
        }
        let ids = &cx.selection.items;
        // The paths' own points first, then their text wrap outlines' points, then the outlines.
        if let Some((id, si, ai, None)) = anchor_at_in(cx, ids, p) {
            return Hover::Delete(id, si, ai);
        }
        if let Some((id, si, ai, None)) = wrap_anchor_at(cx, ids, p) {
            return Hover::WrapDelete(id, si, ai);
        }
        segment_at(cx, ids, p).map(Hover::Add).or_else(|| wrap_segment_at(cx, ids, p).map(Hover::WrapAdd)).unwrap_or(Hover::Place)
    }

    fn finish(&mut self) -> Vec<Action> {
        self.path = PathTarget::New;
        self.spread = None;
        self.anchors.clear();
        self.dragging = false;
        self.guides.clear();
        self.subpath = None;
        self.editing_end = false;
        self.end_moved = false;
        self.from_start = false;
        self.joined = None;
        vec![]
    }

    /// Start continuing subpath `si` of `id` from its last (`at_end`) or first anchor: the anchors
    /// so far are its other end and the end point, in spread coordinates.
    fn continue_from(&mut self, cx: &ToolContext, id: ItemId, si: usize, at_end: bool) -> Vec<Action> {
        let (Some(it), Some(loc)) = (cx.doc.item(id), cx.doc.find(id)) else { return vec![] };
        let Some(sp) = it.path.subpaths.get(si) else { return vec![] };
        let (Some(first), Some(last)) = (sp.anchors.first(), sp.anchors.last()) else { return vec![] };
        let xf = cx.doc.parent_xf(&loc) * it.xf;
        let at = |a: &designcraft_geom::Anchor, flip: bool| {
            let (i, o) = if flip { (a.h_out, a.h_in) } else { (a.h_in, a.h_out) };
            (xf * a.p, xf * i, xf * o)
        };
        // From the first anchor the anchors run backwards (handles swapped); new ones are added
        // before the first, so the path keeps its direction (and its arrowheads their ends).
        let (other, end) = if at_end { (at(first, false), at(last, false)) } else { (at(last, true), at(first, true)) };
        // The anchor next to the end point, in drawing order too (the other end when there are two).
        let joined = if at_end {
            sp.anchors.len().checked_sub(2).and_then(|i| sp.anchors.get(i)).map(|a| at(a, false))
        } else {
            sp.anchors.get(1).map(|a| at(a, true))
        };
        self.joined = joined;
        self.path = PathTarget::Existing(id.0);
        self.subpath = Some(si);
        self.spread = Some(loc.spread);
        self.anchors = vec![other, end];
        self.editing_end = true;
        self.end_moved = false;
        self.dragging = true;
        self.from_start = !at_end;
        vec![]
    }

    /// Anchor `a` (drawing order) in the path's order.
    fn path_anchor(&self, a: &(Point, Point, Point)) -> (Point, Point, Point) {
        if self.from_start { (a.0, a.2, a.1) } else { *a }
    }

    /// Shift constrains first. The stored point is the snapped spread point. Guides are already canvas.
    fn snap_click(&mut self, cx: &ToolContext, spread: SpreadRef, mut p: Point, shift: bool) -> Point {
        if shift && let Some(last) = self.anchors.last() {
            p = last.0 + designcraft_geom::constrain_angle(p - last.0, 45.0);
        }
        let (p, guides) = crate::snap::snap_point(cx, spread, p);
        self.guides = guides;
        p
    }

    fn commit_anchor(&mut self, cx: &ToolContext) -> Vec<Action> {
        let Some(sr) = self.spread else { return vec![] };
        let Some(last) = self.anchors.last() else { return vec![] };
        match self.path {
            PathTarget::New if self.anchors.len() >= 2 => {
                let anchors: Vec<Value> = self.anchors.iter().map(anchor_json).collect();
                self.path = PathTarget::AwaitingCreate { before: cx.selection.items.last().copied() };
                vec![Action::Exec("path.create".into(), json!({"spread": spread_json(sr), "anchors": anchors, "closed": false}))]
            }
            PathTarget::Existing(id) => {
                let mut p = json!({"id": id, "anchor": anchor_json(&self.path_anchor(last))});
                if let Some(si) = self.subpath {
                    p["subpath"] = json!(si);
                }
                if self.from_start {
                    p["at"] = json!("start");
                }
                vec![Action::Exec("path.appendAnchor".into(), p)]
            }
            PathTarget::New | PathTarget::AwaitingCreate { .. } => vec![],
        }
    }
}

impl Tool for PenTool {
    fn id(&self) -> &'static str {
        "pen"
    }

    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        let Some((sr, sp)) = cx.layout.spread_at(ev.pos) else {
            self.guides.clear();
            return vec![];
        };
        self.hover = ev.pos;
        // The pen continues on the spread where the path started.
        let sp = match self.spread {
            Some(s) if s != sr => cx.layout.to_spread(s, ev.pos),
            _ => sp,
        };
        let snap_spread = self.spread.unwrap_or(sr);
        // Pick up the item id created by path.create (only after path.create was emitted, so a
        // previously selected object is never mistaken for the path being started).
        if let PathTarget::AwaitingCreate { before } = self.path {
            self.path = match cx.selection.items.as_slice() {
                [id] if Some(*id) != before => PathTarget::Existing(id.0),
                _ => PathTarget::New,
            };
        }
        match ev.kind {
            PointerKind::Move => {
                let p = self.snap_click(cx, snap_spread, sp, ev.mods.shift);
                self.hover = cx.layout.to_canvas(snap_spread, p);
                vec![]
            }
            PointerKind::Down => {
                match self.hover_at(cx, ev.pos) {
                    Hover::Close => {
                        let out = match self.path {
                            PathTarget::Existing(id) => {
                                let mut p = json!({"id": id});
                                if let Some(si) = self.subpath {
                                    p["subpath"] = json!(si);
                                }
                                vec![Action::Exec("path.close".into(), p)]
                            }
                            PathTarget::New | PathTarget::AwaitingCreate { .. } => vec![],
                        };
                        self.finish();
                        return out;
                    }
                    Hover::Continue(id, si, at_end) => return self.continue_from(cx, id, si, at_end),
                    Hover::Delete(id, si, ai) => {
                        return vec![Action::Exec("path.deleteAnchor".into(), json!({"id": id, "subpath": si, "anchor": ai}))];
                    }
                    Hover::Add(id) => {
                        return vec![Action::Exec("path.addAnchor".into(), json!({"id": id.0, "at": [sp.x, sp.y], "tolerance": cx.tol(5.0)}))];
                    }
                    Hover::WrapDelete(id, si, ai) => {
                        let params = wrap_params(cx, json!({"id": id, "subpath": si, "anchor": ai}));
                        return vec![Action::Exec("path.deleteAnchor".into(), params)];
                    }
                    Hover::WrapAdd(id) => {
                        let at = spread_point_of_item(cx, id, ev.pos).unwrap_or(sp);
                        let params = wrap_params(cx, json!({"id": id.0, "at": [at.x, at.y], "tolerance": cx.tol(5.0)}));
                        return vec![Action::Exec("path.addAnchor".into(), params)];
                    }
                    Hover::Place => {}
                }
                let p = self.snap_click(cx, snap_spread, sp, ev.mods.shift);
                if self.anchors.is_empty() {
                    self.spread = Some(sr);
                }
                self.anchors.push((p, p, p));
                self.dragging = true;
                vec![]
            }
            PointerKind::Drag => {
                self.end_moved |= self.editing_end;
                if let Some(a) = self.anchors.last_mut() {
                    // Smooth point: out handle follows the pointer, in handle mirrors it.
                    a.2 = sp;
                    a.1 = a.0 - (sp - a.0);
                }
                vec![]
            }
            PointerKind::Up => {
                if !self.dragging {
                    return vec![];
                }
                self.dragging = false;
                // The continued path's end point: a drag set its direction lines.
                if std::mem::take(&mut self.editing_end) {
                    let (PathTarget::Existing(id), Some(si), Some(&(p, drawn_in, drawn_out))) = (self.path, self.subpath, self.anchors.last()) else {
                        return vec![];
                    };
                    if !std::mem::take(&mut self.end_moved) || (drawn_out - p).hypot() < 1e-9 {
                        return vec![];
                    }
                    let (_, h_in, h_out) = self.path_anchor(&(p, drawn_in, drawn_out));
                    let anchor = if self.from_start { "first" } else { "last" };
                    return vec![Action::Exec(
                        "path.setAnchor".into(),
                        json!({"id": id, "subpath": si, "anchor": anchor, "in": [h_in.x, h_in.y], "out": [h_out.x, h_out.y]}),
                    )];
                }
                self.commit_anchor(cx)
            }
            _ => vec![],
        }
    }

    fn key(&mut self, _cx: &ToolContext, key: ToolKey, _mods: Mods) -> Vec<Action> {
        match key {
            ToolKey::Enter | ToolKey::Escape => {
                let had = !self.anchors.is_empty();
                self.finish();
                if had { vec![Action::Exec("selection.set".into(), json!({"ids": []}))] } else { vec![] }
            }
            _ => vec![],
        }
    }

    fn overlays(&self, cx: &ToolContext) -> Vec<Overlay> {
        let mut out = Vec::new();
        let Some(sr) = self.spread else {
            out.extend(self.guides.iter().cloned());
            return out;
        };
        let xf = cx.layout.xf(sr);
        let selection = OverlayRole::Selection;
        if let Some(last) = self.anchors.last()
            && !self.dragging
        {
            // Rubber band to the pointer: the segment the next click would make, straight from
            // a corner, curved out of a smooth point's direction line (#1438).
            if (last.2 - last.0).hypot() > 1e-9 {
                let mut path = BezPath::new();
                path.move_to(xf * last.0);
                path.curve_to(xf * last.2, self.hover, self.hover);
                out.push(Overlay::Path { path, role: selection, dashed: true });
            } else {
                out.push(Overlay::Line { a: xf * last.0, b: self.hover, role: selection, dashed: true });
            }
        }
        if matches!(self.path, PathTarget::New) && self.anchors.len() == 1 {
            let a = self.anchors[0];
            out.push(Overlay::Line { a: xf * a.1, b: xf * a.2, role: selection, dashed: false });
        }
        if self.dragging
            && let Some(a) = self.anchors.last()
        {
            // The direction line being dragged out, and the segment it shapes: from the previous
            // anchor's out handle to the new anchor's in handle, live under the pointer (#1438). A
            // continued end point being reshaped is joined to its neighbour in the path, not to
            // the other end the anchors start with.
            out.push(Overlay::Line { a: xf * a.1, b: xf * a.2, role: selection, dashed: false });
            let prev = if self.editing_end { self.joined } else { self.anchors.len().checked_sub(2).and_then(|i| self.anchors.get(i)).copied() };
            if let Some(prev) = prev {
                let mut path = BezPath::new();
                path.move_to(xf * prev.0);
                path.curve_to(xf * prev.2, xf * a.1, xf * a.0);
                out.push(Overlay::Path { path, role: selection, dashed: false });
            }
        }
        // Guides are already canvas. Do not run them through the spread transform again.
        out.extend(self.guides.iter().cloned());
        out
    }

    fn cursor(&self, cx: &ToolContext, p: Point, _m: Mods) -> Cursor {
        match self.hover_at(cx, p) {
            Hover::Place => Cursor::Pen,
            Hover::Close => Cursor::PenClose,
            Hover::Continue(..) => Cursor::PenContinue,
            Hover::Delete(..) | Hover::WrapDelete(..) => Cursor::PenDelete,
            Hover::Add(_) | Hover::WrapAdd(_) => Cursor::PenAdd,
        }
    }

    fn busy(&self) -> bool {
        !self.anchors.is_empty()
    }
}
