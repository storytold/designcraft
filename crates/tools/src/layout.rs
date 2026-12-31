//! Where spreads sit on the canvas (the pasteboard): stacked vertically, spines aligned at x = 0,
//! parents shown on their own canvas when a parent spread is being edited.

use std::collections::HashMap;

use designcraft_doc::{Document, Selection, Spread, SpreadId, SpreadRef};
use designcraft_geom::{Affine, Point, Rect, Vec2};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SpreadSlot {
    pub spread: SpreadRef,
    /// Spread → canvas: a translation, turned in quarter turns for a rotated spread view.
    #[serde(skip)]
    pub xf: Affine,
    /// Quarter turns clockwise (View › Rotate Spread).
    pub rotation: u8,
    /// Spread page bounds in canvas coordinates.
    pub bounds: Rect,
    /// This spread's own pasteboard bounds in canvas coordinates.
    pub pasteboard: Rect,
}

impl SpreadSlot {
    pub fn to_canvas(&self, p: Point) -> Point {
        self.xf * p
    }
    pub fn to_spread(&self, p: Point) -> Point {
        self.xf.inverse() * p
    }
    /// A canvas movement as a spread movement.
    pub fn delta_to_spread(&self, d: Vec2) -> Vec2 {
        let m = self.xf.inverse();
        (m * Point::new(d.x, d.y)) - (m * Point::ORIGIN)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CanvasLayout {
    pub slots: Vec<SpreadSlot>,
    /// Combined pasteboard extent across all laid-out spreads (canvas coordinates).
    pub pasteboard: Rect,
}

/// Default vertical margin above and below each spread (points) when settings are non-finite.
pub const SPREAD_GAP: f64 = 72.0;

/// Maximum pasteboard extension past a spread's pages (points), guarding hostile file coordinates.
const MAX_PASTEBOARD_EXTENT: f64 = 100_000.0;

/// Extra breathing room added when a pasteboard enlarges to show an object past its base margin.
const EXPAND_PAD: f64 = 18.0;

/// Minimum part of an object (points) kept inside its spread's pasteboard when dragging into the
/// margin, so large objects can be partly hidden while remaining selectable.
pub const MIN_PASTEBOARD_OVERLAP: f64 = 12.0;

fn finite_rect(r: Rect) -> Option<Rect> {
    (r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()).then_some(r)
}

fn stroke_outset(it: &designcraft_doc::Item) -> f64 {
    if it.stroke.is_none() {
        return 0.0;
    }
    let w = match it.stroke.align {
        designcraft_doc::StrokeAlign::Center => it.stroke.weight / 2.0,
        designcraft_doc::StrokeAlign::Inside => 0.0,
        designcraft_doc::StrokeAlign::Outside => it.stroke.weight,
    };
    let w = if it.path.is_closed() { w } else { w.max(it.stroke.extent() - it.stroke.weight) };
    if w.is_finite() { w.max(0.0) } else { 0.0 }
}

/// Visible bounds of `it` in its parent's coordinates, walking into groups so child strokes are
/// included alongside child geometry.
pub fn item_visible_bounds(it: &designcraft_doc::Item) -> Option<Rect> {
    if !it.is_group() {
        return finite_rect(it.visible_bounds()).or_else(|| finite_rect(it.bounds()));
    }
    // An explicit stack, so a deep group tree neither exhausts the call stack nor loses its deeper
    // members' bounds.
    let mut stack: Vec<(&designcraft_doc::Item, Affine)> = vec![(it, Affine::IDENTITY)];
    let mut out: Option<Rect> = None;
    while let Some((cur, parent)) = stack.pop() {
        let xf = parent * cur.xf;
        if cur.is_group() {
            for c in cur.children() {
                stack.push((c.as_ref(), xf));
            }
        } else if let Some(b) = cur.path.transformed(xf).bounds().and_then(finite_rect) {
            let w = stroke_outset(cur);
            let b = if w > 0.0 { b.inflate(w, w) } else { b };
            if let Some(b) = finite_rect(b) {
                out = Some(out.map_or(b, |u| u.union(b)));
            }
        }
    }
    out.or_else(|| finite_rect(it.bounds()))
}

/// Union of the visible bounds (`item_visible_bounds`: stroke outsets included, groups' members
/// walked) of every top-level item on `sp`, in spread coordinates.
pub fn spread_item_bounds(sp: &Spread) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    for it in &sp.items {
        let Some(b) = item_visible_bounds(it) else {
            continue;
        };
        out = Some(out.map_or(b, |u| u.union(b)));
    }
    out
}

/// Shared canvas correction keeping at least `MIN_PASTEBOARD_OVERLAP` (or each object's size if
/// smaller) of every selected item inside `pb` on moved axes, preserving relative positions.
/// `items` are the bounds after the drag moved them by `shift`. Falls back to clamping the union
/// when the selected items together span wider/taller than `pb`.
pub fn clamp_group_to_pasteboard(pb: Rect, items: &[Rect], shift: Vec2, move_x: bool, move_y: bool) -> Vec2 {
    if finite_rect(pb).is_none() || items.is_empty() {
        return Vec2::ZERO;
    }
    clamp_pairs(items.iter().map(|&r| (pb, r, Some(shift))), move_x, move_y)
}

/// Shared correction keeping at least `MIN_PASTEBOARD_OVERLAP` (or each object's size if smaller)
/// of every `(pasteboard, item_bounds, shift)` item inside its own pasteboard on moved axes. The
/// bounds are those after the drag; `shift` is how far the drag moved them within that
/// pasteboard's spread, or `None` for an item brought in from another spread.
///
/// The limits follow the drag: an item that was already outside before it (a numeric move can do
/// that) is not pulled back, it only cannot go further out, so it never jumps on an axis the user
/// isn't dragging along.
pub fn clamp_items_to_pasteboards(items: &[(Rect, Rect, Option<Vec2>)], move_x: bool, move_y: bool) -> Vec2 {
    if items.is_empty() {
        return Vec2::ZERO;
    }
    clamp_pairs(items.iter().copied(), move_x, move_y)
}

fn clamp_pairs(pairs: impl Iterator<Item = (Rect, Rect, Option<Vec2>)> + Clone, move_x: bool, move_y: bool) -> Vec2 {
    let axis = |get: fn(Rect) -> (f64, f64), moved: fn(Vec2) -> f64| -> f64 {
        let mut lo = f64::NEG_INFINITY;
        let mut hi = f64::INFINITY;
        let mut min_lo = f64::INFINITY;
        let mut max_hi = f64::NEG_INFINITY;
        let mut any = false;
        for (pb, r, shift) in pairs.clone() {
            if finite_rect(pb).is_none() || finite_rect(r).is_none() {
                continue;
            }
            let (a, b) = get(pb);
            let (pb_lo, pb_hi) = (a.min(b), a.max(b));
            let (c, d) = get(r);
            let (r0, r1) = (c.min(d), c.max(d));
            let pb_span = (pb_hi - pb_lo).max(0.0);
            let keep = MIN_PASTEBOARD_OVERLAP.min((r1 - r0).max(0.0)).min(pb_span);
            let item_lo = (pb_lo + keep) - r1;
            let item_hi = (pb_hi - keep) - r0;
            if !item_lo.is_finite() || !item_hi.is_finite() {
                continue;
            }
            // Undoing the drag's own movement is always allowed: an item that began outside is
            // held where the drag put it, not pulled back.
            let (item_lo, item_hi) = match shift.map(moved).filter(|m| m.is_finite()) {
                Some(m) => (item_lo.min(-m), item_hi.max(-m)),
                None => (item_lo, item_hi),
            };
            lo = lo.max(item_lo);
            hi = hi.min(item_hi);
            min_lo = min_lo.min(item_lo);
            max_hi = max_hi.max(item_hi);
            any = true;
        }
        if !any {
            return 0.0;
        }
        let d = if lo.is_finite() && hi.is_finite() && lo <= hi {
            0.0_f64.clamp(lo, hi)
        } else if min_lo.is_finite() && max_hi.is_finite() && min_lo <= max_hi {
            0.0_f64.clamp(min_lo, max_hi)
        } else {
            0.0
        };
        if d.is_finite() { d } else { 0.0 }
    };
    let dx = if move_x { axis(|r| (r.x0, r.x1), |v| v.x) } else { 0.0 };
    let dy = if move_y { axis(|r| (r.y0, r.y1), |v| v.y) } else { 0.0 };
    Vec2::new(dx, dy)
}

impl CanvasLayout {
    /// Layout of every document spread, hidden ones too (or of the parent spreads when `parents`
    /// is true), using each spread's base pasteboard margins.
    pub fn new(doc: &Document, parents: bool) -> Self {
        Self::with_extents(doc, parents, None, true)
    }

    /// Layout of the document spreads (or parent spreads when `parents` is true), enlarging any
    /// spread whose snapshotted item bounds in `extents` reach past its base pasteboard margins.
    /// Without `hidden`, document spreads hidden by Hide Spread get no slot and take no room: a
    /// slot's index is then not its spread's.
    pub fn with_extents(doc: &Document, parents: bool, extents: Option<&HashMap<SpreadId, Rect>>, hidden: bool) -> Self {
        let list: Vec<SpreadRef> = if parents {
            (0..doc.parents.len()).map(SpreadRef::Parent).collect()
        } else {
            doc.spreads.iter().enumerate().filter(|(_, sp)| hidden || !sp.hidden).map(|(si, _)| SpreadRef::Doc(si)).collect()
        };
        let mut slots = Vec::with_capacity(list.len());
        let mut y_cursor = 0.0;
        let mut pb: Option<Rect> = None;
        let sanitize = |v: f64| if v.is_finite() { v.clamp(0.0, MAX_PASTEBOARD_EXTENT) } else { SPREAD_GAP };
        let (px, py) = (sanitize(doc.settings.pasteboard.0), sanitize(doc.settings.pasteboard.1));
        for r in list {
            let Some(sp) = doc.spread(r) else { continue };
            let b = sp.bounds();
            let rotation = sp.pages.first().map_or(0, |p| p.view_rotation % 4);
            // Turned about the spread's centre, then placed: centred where the unturned spread
            // would be, with its own top and bottom pasteboard margins stacked cleanly below the
            // previous spread's pasteboard.
            let turn = Affine::rotate_about(rotation as f64 * std::f64::consts::FRAC_PI_2, b.center());
            let tb = turn.transform_rect_bbox(b);
            let mut printed = tb;
            for outset in [doc.settings.bleed, doc.settings.slug] {
                if let Some(or) = sp.outset_rect(outset) {
                    printed = printed.union(turn.transform_rect_bbox(or));
                }
            }
            let side_x = px.max(tb.width()).min(MAX_PASTEBOARD_EXTENT);
            // Bleed and slug are capped like the margins: a hostile value must not make the stacked
            // spreads' coordinates infinite.
            let outset = |v: f64| if v.is_nan() { 0.0 } else { v.clamp(0.0, MAX_PASTEBOARD_EXTENT) };
            let mut left = side_x.max(outset(tb.x0 - printed.x0));
            let mut right = side_x.max(outset(printed.x1 - tb.x1));
            let mut top = py.max(outset(tb.y0 - printed.y0));
            let mut bottom = py.max(outset(printed.y1 - tb.y1));
            if let Some(items) = extents.and_then(|e| e.get(&sp.id)).copied().and_then(finite_rect) {
                let ib = turn.transform_rect_bbox(items);
                if tb.x0 - ib.x0 > left {
                    left = (tb.x0 - ib.x0 + EXPAND_PAD).min(MAX_PASTEBOARD_EXTENT);
                }
                if ib.x1 - tb.x1 > right {
                    right = (ib.x1 - tb.x1 + EXPAND_PAD).min(MAX_PASTEBOARD_EXTENT);
                }
                if tb.y0 - ib.y0 > top {
                    top = (tb.y0 - ib.y0 + EXPAND_PAD).min(MAX_PASTEBOARD_EXTENT);
                }
                if ib.y1 - tb.y1 > bottom {
                    bottom = (ib.y1 - tb.y1 + EXPAND_PAD).min(MAX_PASTEBOARD_EXTENT);
                }
            }
            let (pb_y0, page_y) = if slots.is_empty() { (-top, 0.0) } else { (y_cursor, y_cursor + top) };
            let cx = b.center().x - sp.spine_x();
            let xf = Affine::translate((cx - tb.center().x, page_y - tb.y0)) * turn;
            let cb = xf.transform_rect_bbox(b);
            let pb_y1 = cb.y1 + bottom;
            let slot_pb = Rect::new(cb.x0 - left, pb_y0, cb.x1 + right, pb_y1);
            pb = Some(pb.map_or(slot_pb, |p| p.union(slot_pb)));
            slots.push(SpreadSlot { spread: r, xf, rotation, bounds: cb, pasteboard: slot_pb });
            y_cursor = pb_y1;
        }
        let pasteboard = pb.unwrap_or(Rect::new(-500.0, -500.0, 500.0, 500.0));
        CanvasLayout { slots, pasteboard }
    }

    /// The spread under (or nearest to) a canvas point, and the point in spread coordinates.
    pub fn spread_at(&self, p: Point) -> Option<(SpreadRef, Point)> {
        let s = self.slots.iter().min_by(|a, b| dist_y(a.pasteboard, p.y).total_cmp(&dist_y(b.pasteboard, p.y)))?;
        Some((s.spread, s.to_spread(p)))
    }

    /// The spread whose pasteboard contains `p` (within `tol` on outer edges), and `p` in that
    /// spread's coordinates. Between two spreads, the horizontal divider is strict so clicks on
    /// one spread never hit a clipped object belonging to its neighbour; a point exactly on the
    /// divider belongs to whichever of the two pasteboards reaches it sideways.
    pub fn spread_containing(&self, p: Point, tol: f64) -> Option<(SpreadRef, Point)> {
        if !(p.x.is_finite() && p.y.is_finite()) {
            return None;
        }
        let tol = if tol.is_finite() { tol.max(0.0) } else { 0.0 };
        let mut on_a_spread = false;
        for s in self.slots.iter().filter(|s| p.y >= s.pasteboard.y0 && p.y <= s.pasteboard.y1) {
            on_a_spread = true;
            if p.x >= s.pasteboard.x0 - tol && p.x <= s.pasteboard.x1 + tol {
                return Some((s.spread, s.to_spread(p)));
            }
        }
        if on_a_spread {
            return None;
        }
        let s = self.slots.iter().min_by(|a, b| dist_y(a.pasteboard, p.y).total_cmp(&dist_y(b.pasteboard, p.y)))?;
        (dist_y(s.pasteboard, p.y) <= tol && p.x >= s.pasteboard.x0 - tol && p.x <= s.pasteboard.x1 + tol).then(|| (s.spread, s.to_spread(p)))
    }

    pub fn slot(&self, r: SpreadRef) -> Option<&SpreadSlot> {
        self.slots.iter().find(|s| s.spread == r)
    }

    /// Spread → canvas transform of spread `r`; the identity for one that isn't laid out, so ask
    /// [`Self::slot`] where that can happen.
    pub fn xf(&self, r: SpreadRef) -> Affine {
        self.slot(r).map(|s| s.xf).unwrap_or(Affine::IDENTITY)
    }

    pub fn to_canvas(&self, r: SpreadRef, p: Point) -> Point {
        self.xf(r) * p
    }

    pub fn to_spread(&self, r: SpreadRef, p: Point) -> Point {
        self.xf(r).inverse() * p
    }

    /// A canvas movement as a movement in spread `r`.
    pub fn delta_to_spread(&self, r: SpreadRef, d: Vec2) -> Vec2 {
        let m = self.xf(r).inverse();
        (m * Point::new(d.x, d.y)) - (m * Point::ORIGIN)
    }

    /// The Page tool selection on the canvas currently shown.
    pub fn selected_page(&self, doc: &Document, selection: &Selection) -> Option<(SpreadRef, usize)> {
        let (sr, pi) = if self.slots.first().is_some_and(|s| matches!(s.spread, SpreadRef::Parent(_))) {
            let (id, pi) = selection.parent_page?;
            (SpreadRef::Parent(doc.parent_index(id)?), pi)
        } else {
            let (si, pi) = doc.page_loc(selection.page?)?;
            (SpreadRef::Doc(si), pi)
        };
        self.slot(sr)?;
        doc.spread(sr)?.pages.get(pi)?;
        Some((sr, pi))
    }

    /// A page on the visible canvas, including parent pages.
    pub fn page_at(&self, doc: &Document, p: Point) -> Option<(SpreadRef, usize)> {
        self.slots
            .iter()
            .find_map(|slot| doc.spread(slot.spread)?.pages.iter().position(|pg| pg.bounds().contains(slot.to_spread(p))).map(|pi| (slot.spread, pi)))
    }

    pub fn spread_page_rect(&self, doc: &Document, sr: SpreadRef, pi: usize) -> Option<Rect> {
        Some(self.slot(sr)?.xf.transform_rect_bbox(doc.spread(sr)?.pages.get(pi)?.bounds()))
    }

    /// Canvas rect of a document page; `None` when its spread isn't laid out.
    pub fn page_rect(&self, doc: &Document, abs: usize) -> Option<Rect> {
        let (si, pi) = doc.page_loc(abs)?;
        self.spread_page_rect(doc, SpreadRef::Doc(si), pi)
    }
}

/// The same resize contract for panels, handles and the exact-size dialog.
pub fn page_size_command(doc: &Document, sr: SpreadRef, page: usize, mut params: Value) -> Option<(&'static str, Value)> {
    let sp = doc.spread(sr)?;
    sp.pages.get(page)?;
    let command = match sr {
        SpreadRef::Doc(si) => {
            params["pages"] = json!([doc.first_page_of_spread(si) + page + 1]);
            "layout.pageSize"
        }
        SpreadRef::Parent(_) => {
            params["parent"] = json!(sp.id.0);
            params["page"] = json!(page);
            "layout.parentPageSize"
        }
    };
    Some((command, params))
}

fn dist_y(r: Rect, y: f64) -> f64 {
    if y < r.y0 {
        r.y0 - y
    } else if y > r.y1 {
        y - r.y1
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_doc::build::NewDocument;

    #[test]
    fn spreads_stack_on_the_spine() {
        let d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        let l = CanvasLayout::new(&d, false);
        let gap = 2.0 * d.settings.pasteboard.1;
        assert_eq!(l.slots.len(), 2);
        // Page 1 is a right page: it starts at the spine (x = 0).
        assert_eq!(l.slots[0].bounds.x0, 0.0);
        // Spread 2 (pages 2–3) straddles the spine, separated by both spreads' vertical margins.
        assert_eq!(l.slots[1].bounds.x0, -612.0);
        assert_eq!(l.slots[1].bounds.y0, 792.0 + gap);
        assert_eq!(l.slots[0].pasteboard.y1, l.slots[1].pasteboard.y0);
        let (r, p) = l.spread_at(Point::new(-100.0, 900.0)).unwrap();
        assert_eq!(r, SpreadRef::Doc(1));
        assert_eq!(p, Point::new(512.0, 900.0 - 792.0 - gap));
        assert_eq!(l.page_rect(&d, 2).unwrap().x0, 0.0);
    }

    #[test]
    fn pasteboard_expands_from_extents_and_stays_isolated() {
        let d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        let base = CanvasLayout::new(&d, false);
        let mut extents = HashMap::new();
        // An object reaching 300 pt below spread 0's bottom edge.
        extents.insert(d.spreads[0].id, Rect::new(50.0, 700.0, 250.0, 1092.0));
        let grown = CanvasLayout::with_extents(&d, false, Some(&extents), true);
        assert!(grown.slots[0].pasteboard.y1 > base.slots[0].pasteboard.y1);
        assert!(grown.slots[0].pasteboard.y1 >= 1092.0);
        assert_eq!(grown.slots[0].pasteboard.y1, grown.slots[1].pasteboard.y0);
        assert!(grown.slots[1].bounds.y0 > base.slots[1].bounds.y0);
        // Points inside spread 0's enlarged bottom pasteboard belong to spread 0, not spread 1.
        let near_bottom = Point::new(100.0, grown.slots[0].pasteboard.y1 - 5.0);
        assert_eq!(grown.spread_at(near_bottom).unwrap().0, SpreadRef::Doc(0));
        assert_eq!(grown.spread_containing(near_bottom, 4.0).unwrap().0, SpreadRef::Doc(0));
        // Points past the divider belong strictly to spread 1.
        let below_divider = Point::new(100.0, grown.slots[0].pasteboard.y1 + 1.0);
        assert_eq!(grown.spread_containing(below_divider, 4.0).unwrap().0, SpreadRef::Doc(1));
        // Points far outside the outer pasteboard edge are rejected by `spread_containing`.
        assert!(grown.spread_containing(Point::new(100.0, grown.slots[0].pasteboard.y0 - 50.0), 4.0).is_none());
    }

    #[test]
    fn a_hidden_spread_takes_no_room_and_the_others_keep_their_own_spread() {
        // Pages 1 | 2-3 | 4-5 | 6, with 2-3 hidden.
        let mut d = Document::new(&NewDocument { pages: 6, ..Default::default() });
        let all = CanvasLayout::new(&d, false);
        d.set_spreads_hidden(&[1], true).unwrap();
        let l = CanvasLayout::with_extents(&d, false, None, false);
        assert_eq!(l.slots.iter().map(|s| s.spread).collect::<Vec<_>>(), [0, 2, 3].map(SpreadRef::Doc));
        assert_eq!(l.slots[0].pasteboard.y1, l.slots[1].pasteboard.y0, "no gap where the hidden spread was");
        assert_eq!(l.page_rect(&d, 1), None);
        // Page 4 is found where it is drawn, on its own spread.
        let page4 = l.page_rect(&d, 3).unwrap();
        assert!(page4.y0 < all.page_rect(&d, 3).unwrap().y0);
        assert_eq!(l.spread_at(page4.center()).map(|(r, _)| r), Some(SpreadRef::Doc(2)));
        assert_eq!(CanvasLayout::with_extents(&d, false, None, true), all, "shown in place");
    }

    #[test]
    fn huge_bleed_and_slug_keep_the_layout_finite() {
        let mut d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        d.settings.bleed = [1e308; 4];
        d.settings.slug = [1e308; 4];
        let l = CanvasLayout::new(&d, false);
        for s in &l.slots {
            assert!(finite_rect(s.pasteboard).is_some() && finite_rect(s.bounds).is_some(), "{s:?}");
        }
        assert!(l.slots[1].xf.as_coeffs().iter().all(|c| c.is_finite()));
    }

    #[test]
    fn spread_containing_on_the_divider_uses_either_spread_that_reaches_the_point() {
        let d = Document::new(&NewDocument { pages: 3, ..Default::default() });
        let mut extents = HashMap::new();
        // Spread 1 (a facing spread) reaches far to the left, past spread 0's pasteboard.
        extents.insert(d.spreads[1].id, Rect::new(-3000.0, 0.0, 100.0, 100.0));
        let l = CanvasLayout::with_extents(&d, false, Some(&extents), true);
        let y = l.slots[0].pasteboard.y1;
        assert_eq!(y, l.slots[1].pasteboard.y0);
        let x = l.slots[0].pasteboard.x0 - 200.0;
        assert!(x >= l.slots[1].pasteboard.x0);
        assert_eq!(l.spread_containing(Point::new(x, y), 0.0).unwrap().0, SpreadRef::Doc(1));
    }

    #[test]
    fn group_bounds_include_members_nested_deeper_than_any_cap() {
        use designcraft_doc::{Content, Item, ItemId, Shape};
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let rect = |d: &mut Document, r: Rect| Item::new(ItemId(d.alloc()), lid, Shape::Rectangle, designcraft_geom::shapes::rectangle(r));
        let mut chain = std::sync::Arc::new(rect(&mut d, Rect::new(500.0, 500.0, 510.0, 510.0)));
        for _ in 0..200 {
            let mut g = Item::new(ItemId(d.alloc()), lid, Shape::Group, designcraft_geom::PathData::default());
            g.content = Content::Group { items: vec![chain] };
            chain = std::sync::Arc::new(g);
        }
        let shallow = std::sync::Arc::new(rect(&mut d, Rect::new(0.0, 0.0, 10.0, 10.0)));
        let mut top = Item::new(ItemId(d.alloc()), lid, Shape::Group, designcraft_geom::PathData::default());
        top.content = Content::Group { items: vec![shallow, chain] };
        let b = item_visible_bounds(&top).unwrap();
        assert!(b.x1 >= 510.0 && b.y1 >= 510.0, "{b:?}");
    }

    #[test]
    fn clamp_keeps_part_of_large_object_visible_inside_pasteboard() {
        let pb = Rect::new(-612.0, -72.0, 1224.0, 864.0);
        // Where a drag by `by` leaves `start` once clamped.
        let dragged = |start: Rect, by: Vec2| {
            let moved = start + by;
            moved + clamp_items_to_pasteboards(&[(pb, moved, Some(by))], true, true)
        };
        // Large 200x200 box dragged completely below the pasteboard: pulled back so part stays in.
        let start = Rect::new(100.0, 700.0, 300.0, 900.0);
        let clamped = dragged(start, Vec2::new(0.0, 400.0));
        assert!(clamped.y0 < pb.y1 && clamped.y1 > pb.y1 && clamped.y0 > start.y0, "box straddles bottom pasteboard edge: {clamped:?}");
        assert_eq!(clamped.x0, start.x0);
        // Small 6x6 object stays wholly inside.
        let tiny = Rect::new(100.0, 100.0, 106.0, 106.0);
        let clamped_tiny = dragged(tiny, Vec2::new(-2000.0, 0.0));
        assert!(
            clamped_tiny.x0 >= pb.x0 && clamped_tiny.x1 <= pb.x1 && clamped_tiny.x0 < tiny.x0,
            "tiny object kept inside pasteboard: {clamped_tiny:?}"
        );
        assert_eq!(clamped_tiny.width(), tiny.width());
        // Multi-selection: clamping keeps each item selectable (not just their union).
        let (a, b) = (Rect::new(pb.x0 + 10.0, 100.0, pb.x0 + 30.0, 120.0), Rect::new(pb.x0 + 90.0, 100.0, pb.x0 + 110.0, 120.0));
        let by = Vec2::new(-300.0, 0.0);
        let corr_group = clamp_group_to_pasteboard(pb, &[a + by, b + by], by, true, true);
        let (a1, b1) = (a + by + corr_group, b + by + corr_group);
        assert!(a1.x1 > pb.x0 && a1.x0 < pb.x0, "leading item keeps an overlap inside the pasteboard: {a1:?}");
        assert!(b1.x0 > pb.x0, "trailing item remains further inside the pasteboard: {b1:?}");
        assert_eq!(b1.x0 - a1.x0, b.x0 - a.x0);
    }

    #[test]
    fn clamp_does_not_pull_an_item_that_began_outside() {
        let pb = Rect::new(-612.0, -72.0, 1224.0, 864.0);
        // Mostly past the right edge before the drag (a numeric move can do that).
        let out = Rect::new(pb.x1 - 5.0, 100.0, pb.x1 + 50.0, 200.0);
        let corr = |by: Vec2, prior: Option<Vec2>| clamp_items_to_pasteboards(&[(pb, out + by, prior)], true, true);
        // A vertical drag leaves it where it is sideways.
        assert_eq!(corr(Vec2::new(0.0, 30.0), Some(Vec2::new(0.0, 30.0))).x, 0.0);
        // It can move back in, but not further out.
        assert_eq!(corr(Vec2::new(-40.0, 0.0), Some(Vec2::new(-40.0, 0.0))).x, 0.0);
        let by = Vec2::new(40.0, 0.0);
        assert_eq!((out + by + corr(by, Some(by))).x0, out.x0, "dragging further out leaves it where it began");
        // Brought from another spread it has no earlier place here, so it is pulled in.
        assert!(corr(Vec2::new(0.0, 30.0), None).x < 0.0);
    }

    #[test]
    fn group_pasteboard_extents_include_child_strokes() {
        let mut d = Document::new(&NewDocument::default());
        let lid = d.default_layer();
        let mut child = designcraft_doc::Item::new(
            designcraft_doc::ItemId(d.alloc()),
            lid,
            designcraft_doc::Shape::Rectangle,
            designcraft_geom::shapes::rectangle(Rect::new(100.0, 1150.0, 200.0, 1250.0)),
        );
        child.stroke = designcraft_doc::Stroke { weight: 100.0, swatch: "Black".into(), ..Default::default() };
        let mut group =
            designcraft_doc::Item::new(designcraft_doc::ItemId(d.alloc()), lid, designcraft_doc::Shape::Group, designcraft_geom::PathData::default());
        group.content = designcraft_doc::Content::Group { items: vec![std::sync::Arc::new(child)] };
        d.insert_item(SpreadRef::Doc(0), group, None).unwrap();
        let b = spread_item_bounds(&d.spreads[0]).unwrap();
        assert!(b.y1 >= 1300.0, "grouped child's centered 100 pt stroke must reach 1300, got {}", b.y1);
    }
}
