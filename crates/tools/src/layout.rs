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

/// Union of the bounds of every top-level item on `sp`, in spread coordinates.
pub fn spread_item_bounds(sp: &Spread) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    for it in &sp.items {
        let Some(b) = finite_rect(it.visible_bounds()).or_else(|| finite_rect(it.bounds())) else {
            continue;
        };
        out = Some(out.map_or(b, |u| u.union(b)));
    }
    out
}

/// Canvas correction keeping at least `MIN_PASTEBOARD_OVERLAP` (or the object's size if smaller)
/// inside `pb` on moved axes, so an object dragged into the margin stays selectable.
pub fn clamp_to_pasteboard(pb: Rect, bounds: Rect, move_x: bool, move_y: bool) -> Vec2 {
    if finite_rect(pb).is_none() || finite_rect(bounds).is_none() {
        return Vec2::ZERO;
    }
    let mut dx = 0.0;
    let mut dy = 0.0;
    if move_x {
        let kx = MIN_PASTEBOARD_OVERLAP.min(bounds.width()).max(0.0).min(pb.width().max(0.0));
        if bounds.x1 < pb.x0 + kx {
            dx = (pb.x0 + kx) - bounds.x1;
        } else if bounds.x0 > pb.x1 - kx {
            dx = (pb.x1 - kx) - bounds.x0;
        }
    }
    if move_y {
        let ky = MIN_PASTEBOARD_OVERLAP.min(bounds.height()).max(0.0).min(pb.height().max(0.0));
        if bounds.y1 < pb.y0 + ky {
            dy = (pb.y0 + ky) - bounds.y1;
        } else if bounds.y0 > pb.y1 - ky {
            dy = (pb.y1 - ky) - bounds.y0;
        }
    }
    Vec2::new(if dx.is_finite() { dx } else { 0.0 }, if dy.is_finite() { dy } else { 0.0 })
}

impl CanvasLayout {
    /// Layout of the document spreads (or the parent spreads when `parents` is true), using each
    /// spread's base pasteboard margins.
    pub fn new(doc: &Document, parents: bool) -> Self {
        Self::with_extents(doc, parents, None)
    }

    /// Layout of the document spreads (or parent spreads when `parents` is true), enlarging any
    /// spread whose snapshotted item bounds in `extents` reach past its base pasteboard margins.
    pub fn with_extents(doc: &Document, parents: bool, extents: Option<&HashMap<SpreadId, Rect>>) -> Self {
        let list: Vec<SpreadRef> =
            if parents { (0..doc.parents.len()).map(SpreadRef::Parent).collect() } else { (0..doc.spreads.len()).map(SpreadRef::Doc).collect() };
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
            let mut left = side_x.max((tb.x0 - printed.x0).max(0.0));
            let mut right = side_x.max((printed.x1 - tb.x1).max(0.0));
            let mut top = py.max((tb.y0 - printed.y0).max(0.0));
            let mut bottom = py.max((printed.y1 - tb.y1).max(0.0));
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
    /// one spread never hit a clipped object belonging to its neighbour.
    pub fn spread_containing(&self, p: Point, tol: f64) -> Option<(SpreadRef, Point)> {
        if !(p.x.is_finite() && p.y.is_finite()) {
            return None;
        }
        let tol = if tol.is_finite() { tol.max(0.0) } else { 0.0 };
        if let Some(s) = self.slots.iter().find(|s| p.y >= s.pasteboard.y0 && p.y <= s.pasteboard.y1) {
            return (p.x >= s.pasteboard.x0 - tol && p.x <= s.pasteboard.x1 + tol).then(|| (s.spread, s.to_spread(p)));
        }
        let s = self.slots.iter().min_by(|a, b| dist_y(a.pasteboard, p.y).total_cmp(&dist_y(b.pasteboard, p.y)))?;
        (dist_y(s.pasteboard, p.y) <= tol && p.x >= s.pasteboard.x0 - tol && p.x <= s.pasteboard.x1 + tol).then(|| (s.spread, s.to_spread(p)))
    }

    pub fn slot(&self, r: SpreadRef) -> Option<&SpreadSlot> {
        self.slots.iter().find(|s| s.spread == r)
    }

    /// Spread → canvas transform of spread `r`.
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

    /// Canvas rect of a document page.
    pub fn page_rect(&self, doc: &Document, abs: usize) -> Option<Rect> {
        let (si, pi) = doc.page_loc(abs)?;
        Some(self.xf(SpreadRef::Doc(si)).transform_rect_bbox(doc.spreads[si].pages[pi].bounds()))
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
        let grown = CanvasLayout::with_extents(&d, false, Some(&extents));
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
    fn clamp_keeps_part_of_large_object_visible_inside_pasteboard() {
        let pb = Rect::new(-612.0, -72.0, 1224.0, 864.0);
        // Large 200x200 box moved completely below the pasteboard: pulled back so 12 pt stay in.
        let off = Rect::new(100.0, 900.0, 300.0, 1100.0);
        let corr = clamp_to_pasteboard(pb, off, true, true);
        let clamped = off + corr;
        assert_eq!(clamped.y0, pb.y1 - MIN_PASTEBOARD_OVERLAP);
        assert_eq!(clamped.x0, off.x0);
        // Small 6x6 object stays wholly inside.
        let tiny = Rect::new(-700.0, 100.0, -694.0, 106.0);
        let clamped_tiny = tiny + clamp_to_pasteboard(pb, tiny, true, true);
        assert_eq!(clamped_tiny.x0, pb.x0);
        assert_eq!(clamped_tiny.x1, pb.x0 + 6.0);
    }
}
