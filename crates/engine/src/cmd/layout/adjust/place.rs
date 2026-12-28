//! Putting objects into new boxes when a page changes: stretched, or in proportion, with their
//! content, and whole groups by one transform.

use std::sync::Arc;

use designcraft_doc::{Content, Document, Graphic, Item, LayerId};
use designcraft_geom::{Affine, PathData, Point, Rect, Vec2};

use super::lines::{MIN_SIZE, SAME, Span};

/// The deepest group nesting that is walked, as deep as the document model allows. What is nested
/// deeper moves with its group as one object.
const MAX_DEPTH: usize = 64;

/// Where an object's bounding box goes: along x and along y.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Placement {
    pub x: Span,
    pub y: Span,
}

impl Placement {
    /// The transform that puts an object with bounds `from` into this box. With `proportional`
    /// the object keeps its shape: it is scaled by the smaller of the two ratios, touches the
    /// side that keeps to a line, and is centred along an axis where none or both do.
    pub fn transform(&self, from: Rect, proportional: bool) -> Affine {
        let (w, h) = (from.width(), from.height());
        let (rx, ry) = (ratio(w, self.x.hi - self.x.lo), ratio(h, self.y.hi - self.y.lo));
        if !proportional {
            let (sx, sy) = (rx.unwrap_or(1.0), ry.unwrap_or(1.0));
            let (dx, dy) = (offset(from.x0, from.x1, self.x, sx, false), offset(from.y0, from.y1, self.y, sy, false));
            return Affine::new([sx, 0.0, 0.0, sy, dx, dy]);
        }
        let k = match (rx, ry) {
            (Some(a), Some(b)) => a.min(b),
            (a, b) => a.or(b).unwrap_or(1.0),
        };
        // Neither axis goes below the least size, unless it was there before.
        let least = |size: f64| if size >= MIN_SIZE { MIN_SIZE / size } else { 0.0 };
        let k = k.max(least(w)).max(least(h));
        Affine::new([k, 0.0, 0.0, k, offset(from.x0, from.x1, self.x, k, true), offset(from.y0, from.y1, self.y, k, true)])
    }
}

/// How much a length grows; `None` when it is too short to say, as the height of a level line is.
fn ratio(old: f64, new: f64) -> Option<f64> {
    (old >= MIN_SIZE).then_some(new / old).filter(|k| k.is_finite() && *k > 0.0)
}

/// The translation that goes with `scale` to put `lo..hi` into `to`.
fn offset(lo: f64, hi: f64, to: Span, scale: f64, proportional: bool) -> f64 {
    match to.held {
        (true, false) => to.lo - scale * lo,
        (false, true) => to.hi - scale * hi,
        _ if proportional || hi - lo < MIN_SIZE => (to.lo + to.hi) / 2.0 - scale * (lo + hi) / 2.0,
        _ => to.lo - scale * lo,
    }
}

/// Whether an object keeps its proportions when its box changes: a group, and an object that is
/// turned or skewed or whose outline is not an upright rectangle. A level or upright straight line
/// stretches.
pub(crate) fn keeps_proportions(it: &Item) -> bool {
    if it.is_group() {
        return true;
    }
    if it.path.transformed(it.xf).bounds().is_none_or(|b| b.width() < MIN_SIZE || b.height() < MIN_SIZE) {
        return false;
    }
    let [a, b, c, d, ..] = it.xf.as_coeffs();
    b.abs().max(c.abs()) > 1e-9 * a.abs().max(d.abs()) || !is_rectangle(&it.path)
}

/// A closed outline of four straight sides along the axes.
fn is_rectangle(path: &PathData) -> bool {
    let ([sub], Some(b)) = (path.subpaths.as_slice(), path.bounds()) else { return false };
    let near = SAME.max(1e-9 * b.width().max(b.height()));
    let same = |p: f64, q: f64| (p - q).abs() <= near;
    let corner = |p: Point| (same(p.x, b.x0) || same(p.x, b.x1)) && (same(p.y, b.y0) || same(p.y, b.y1));
    let next = sub.anchors.iter().cycle().skip(1);
    sub.closed
        && sub.anchors.len() == 4
        && sub.anchors.iter().zip(next).all(|(p, q)| {
            let along_one_axis = same(p.p.x, q.p.x) != same(p.p.y, q.p.y);
            corner(p.p) && along_one_axis && !p.has_in() && !p.has_out()
        })
}

/// What an adjustment leaves alone: locked objects, unless locks are ignored, and hidden ones.
#[derive(Clone, Debug, Default)]
pub(crate) struct Held {
    hidden_layers: Vec<LayerId>,
    /// `None`: locks are ignored.
    locked_layers: Option<Vec<LayerId>>,
}

impl Held {
    pub fn new(d: &Document, ignore_locks: bool) -> Held {
        Held {
            hidden_layers: d.layers.iter().filter(|l| !l.visible).map(|l| l.id).collect(),
            locked_layers: (!ignore_locks).then(|| d.layers.iter().filter(|l| l.locked).map(|l| l.id).collect()),
        }
    }

    pub fn hides(&self, it: &Item) -> bool {
        it.hidden || self.hidden_layers.contains(&it.layer)
    }

    pub fn locks(&self, it: &Item) -> bool {
        self.locked_layers.as_ref().is_some_and(|l| it.locked || l.contains(&it.layer))
    }

    pub fn holds(&self, it: &Item) -> bool {
        self.hides(it) || self.locks(it)
    }
}

/// Apply `m`, a scale and translation in the space around `it`, to the object's geometry: its
/// transform keeps its scale, so its text, strokes and effects keep their size. Placed graphics
/// and content pasted into a frame follow the frame in proportion. Members of a group all take
/// `m`, hidden ones too, except that a locked one moves only by `follow`.
pub(crate) fn transform_item(it: &mut Item, m: Affine, follow: Affine, held: &Held) {
    transform_nested(it, m, follow, held, 0);
}

fn transform_nested(it: &mut Item, m: Affine, follow: Affine, held: &Held, depth: usize) {
    let back = it.xf.inverse();
    let inner = back * m * it.xf;
    let inner_follow = back * follow * it.xf;
    if depth >= MAX_DEPTH || !inner.is_finite() || !inner_follow.is_finite() {
        it.xf = m * it.xf;
        return;
    }
    let (before, length) = (it.path.bounds(), type_path_length(it));
    crate::cmd::object::bake(it, inner);
    let after = it.path.bounds();
    if let (Some(old), Some(new)) = (length, type_path_length(it))
        && let Some(k) = ratio(old, new)
        && let Some(path) = it.text_frame_mut().and_then(|t| t.options.path.as_mut())
    {
        // Distances along the path.
        path.start *= k;
        path.end = path.end.map(|end| end * k);
    }
    let is_group = it.is_group();
    match &mut it.content {
        Content::Group { items } => {
            let m = match (before, after) {
                (Some(from), Some(to)) if !is_group => {
                    let shown = items.iter().map(|c| c.bounds()).reduce(|a, b| a.union(b));
                    content_transform(from, to, shown.is_some_and(|b| b.inflate(MIN_SIZE, MIN_SIZE).contains_rect(from)))
                }
                _ => inner,
            };
            for child in items {
                let locked = held.locks(child);
                let child = Arc::make_mut(child);
                if locked {
                    transform_nested(child, inner_follow, inner_follow, &Held::default(), depth + 1);
                } else {
                    transform_nested(child, m, inner_follow, held, depth + 1);
                }
            }
        }
        Content::Graphic(g) => {
            let (from, to) = (before.unwrap_or(Rect::ZERO), after.unwrap_or(Rect::ZERO));
            g.xf = content_transform(from, to, covers(g, from)) * g.xf;
            if let Some(xf) = g.fitted(to, g.auto_fit) {
                g.xf = xf;
            }
        }
        Content::Unassigned | Content::Text(_) => {}
    }
}

/// The length of the path that type runs along, when the object holds such type.
fn type_path_length(it: &Item) -> Option<f64> {
    it.text_frame()?.options.path.as_ref().map(|_| it.path.length())
}

/// How the content of a frame that went from `from` to `to` follows it: scaled by one factor
/// about the frame's centre, large enough to go on covering the frame when it did (`covering`),
/// else small enough to stay as far inside it.
fn content_transform(from: Rect, to: Rect, covering: bool) -> Affine {
    let k = match (ratio(from.width(), to.width()), ratio(from.height(), to.height())) {
        (Some(a), Some(b)) if covering => a.max(b),
        (Some(a), Some(b)) => a.min(b),
        (a, b) => a.or(b).unwrap_or(1.0),
    };
    Affine::translate(to.center().to_vec2()) * Affine::scale(k) * Affine::translate(-from.center().to_vec2())
}

/// Whether the graphic reaches every corner of `frame`.
fn covers(g: &Graphic, frame: Rect) -> bool {
    let back = g.xf.inverse();
    if !back.is_finite() {
        return false;
    }
    // A hundredth of a point on the page, in the graphic's own space.
    let near = MIN_SIZE * back.determinant().abs().sqrt();
    let area = Rect::new(-near, -near, g.size.0 + near, g.size.1 + near);
    [(frame.x0, frame.y0), (frame.x1, frame.y0), (frame.x0, frame.y1), (frame.x1, frame.y1)].into_iter().all(|(x, y)| {
        let p = back * Point::new(x, y);
        p.x >= area.x0 && p.x <= area.x1 && p.y >= area.y0 && p.y <= area.y1
    })
}

/// The bounds of what an object shows, strokes included; a group's are its visible members'.
pub(crate) fn visible_extent(it: &Item) -> Rect {
    visible_nested(it, 0).unwrap_or_else(|| it.bounds())
}

fn visible_nested(it: &Item, depth: usize) -> Option<Rect> {
    if !it.is_group() || depth >= MAX_DEPTH {
        return Some(it.visible_bounds());
    }
    let shown = it.shown_children().filter(|c| !c.hidden).filter_map(|c| visible_nested(c, depth + 1));
    Some(it.xf.transform_rect_bbox(shown.reduce(|a, b| a.union(b))?))
}

/// Whether two boxes share an area. Boxes that only touch don't.
pub(crate) fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 - SAME && a.x1 > b.x0 + SAME && a.y0 < b.y1 - SAME && a.y1 > b.y0 + SAME
}

/// The shortest move along one axis that takes `b` off every one of `areas`; zero when it is off
/// them already.
pub(crate) fn clear_of(b: Rect, areas: &[Rect]) -> Vec2 {
    if !areas.iter().any(|a| overlaps(b, *a)) {
        return Vec2::ZERO;
    }
    // A sideways move must clear every area level with `b`, not only those under it now.
    let level: Vec<&Rect> = areas.iter().filter(|a| b.y0 < a.y1 - SAME && b.y1 > a.y0 + SAME).collect();
    let above: Vec<&Rect> = areas.iter().filter(|a| b.x0 < a.x1 - SAME && b.x1 > a.x0 + SAME).collect();
    let least = |v: &[&Rect], f: fn(&Rect) -> f64| v.iter().map(|a| f(a)).fold(f64::INFINITY, f64::min);
    let most = |v: &[&Rect], f: fn(&Rect) -> f64| v.iter().map(|a| f(a)).fold(f64::NEG_INFINITY, f64::max);
    let moves = [
        Vec2::new(least(&level, |a| a.x0) - b.x1, 0.0),
        Vec2::new(most(&level, |a| a.x1) - b.x0, 0.0),
        Vec2::new(0.0, least(&above, |a| a.y0) - b.y1),
        Vec2::new(0.0, most(&above, |a| a.y1) - b.y0),
    ];
    moves.into_iter().filter(|v| v.is_finite()).min_by(|p, q| p.hypot().total_cmp(&q.hypot())).unwrap_or(Vec2::ZERO)
}
