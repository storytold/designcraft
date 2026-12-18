//! Pathfinder: Add, Subtract, Intersect, Exclude Overlap and Minus Back on closed paths, keeping
//! curves as curves (flo_curves' Bézier path arithmetic).

use flo_curves::bezier::path::{GraphPath, PathLabel, SimpleBezierPath, path_add, path_intersect, path_sub};
use flo_curves::geo::Coord2;

use crate::path::{Anchor, AnchorKind, PathData, SubPath};
use crate::{BezPath, ParamCurve, Point};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Union of all shapes.
    Add,
    /// The front shapes cut out of the backmost one.
    Subtract,
    /// The area all shapes share.
    Intersect,
    /// Areas covered an odd number of times.
    Exclude,
    /// The back shapes cut out of the frontmost one.
    MinusBack,
}

impl Op {
    pub fn parse(s: &str) -> Option<Op> {
        Some(match s {
            "add" => Op::Add,
            "subtract" => Op::Subtract,
            "intersect" => Op::Intersect,
            "exclude" => Op::Exclude,
            "minusBack" => Op::MinusBack,
            _ => return None,
        })
    }
}

const ACCURACY: f64 = 0.01;

fn c(p: Point) -> Coord2 {
    Coord2(p.x, p.y)
}

/// Every subpath as a closed Bézier path (open ones are closed with a straight segment).
fn to_flo(path: &PathData) -> Vec<SimpleBezierPath> {
    let mut out = Vec::new();
    for sp in &path.subpaths {
        if sp.anchors.len() < 2 {
            continue;
        }
        let mut closed = sp.clone();
        closed.closed = true;
        let curves = (0..closed.segment_count()).map(|i| {
            let s = closed.segment(i);
            (c(s.p1), c(s.p2), c(s.p3))
        });
        out.push((c(closed.anchors[0].p), curves.collect()));
    }
    out
}

fn from_flo(paths: &[SimpleBezierPath]) -> PathData {
    let p = |c: &Coord2| Point::new(c.0, c.1);
    let mut subpaths = Vec::new();
    for (start, curves) in paths {
        if curves.is_empty() {
            continue;
        }
        let mut anchors = vec![Anchor::corner(p(start))];
        for (c1, c2, end) in curves {
            if let Some(prev) = anchors.last_mut() {
                prev.h_out = p(c1);
            }
            let mut a = Anchor::corner(p(end));
            a.h_in = p(c2);
            anchors.push(a);
        }
        // The last curve comes back to the start: fold its end into the first anchor.
        if anchors.len() > 2
            && anchors.last().is_some_and(|l| l.p.distance(anchors[0].p) < 1e-6)
            && let Some(last) = anchors.pop()
        {
            anchors[0].h_in = last.h_in;
        }
        for a in &mut anchors {
            *a = Anchor::with_handles(a.p, a.h_in, a.h_out);
            if !a.has_in() && !a.has_out() {
                a.kind = AnchorKind::Corner;
            }
        }
        subpaths.push(SubPath::new(anchors, true));
    }
    PathData::new(subpaths)
}

/// Unions of more shapes than this combine in pairs; up to it each is added in turn (as always).
const BALANCED_UNION_FROM: usize = 16;

/// Combine `shapes` (back to front, all in one coordinate space). `None` when nothing is left.
pub fn combine(op: Op, shapes: &[PathData]) -> Option<PathData> {
    let flo: Vec<Vec<SimpleBezierPath>> = shapes.iter().map(to_flo).filter(|p| !p.is_empty()).collect();
    let (first, rest) = flo.split_first()?;
    let union = |v: &[Vec<SimpleBezierPath>]| -> Vec<SimpleBezierPath> {
        if v.len() > BALANCED_UNION_FROM {
            // Pairs, then pairs of pairs: adding each shape to everything so far reprocesses the
            // growing result every time (quadratic for many shapes).
            let mut level: Vec<Vec<SimpleBezierPath>> = v.to_vec();
            while level.len() > 1 {
                level = level
                    .chunks(2)
                    .map(|c| match c {
                        [a, b] if a.is_empty() => b.clone(),
                        [a, b] if b.is_empty() => a.clone(),
                        [a, b] => path_add(a, b, ACCURACY),
                        _ => c.first().cloned().unwrap_or_default(),
                    })
                    .collect();
            }
            return level.pop().unwrap_or_default();
        }
        let mut acc: Vec<SimpleBezierPath> = Vec::new();
        for p in v {
            acc = if acc.is_empty() { p.clone() } else { path_add(&acc, p, ACCURACY) };
        }
        acc
    };
    let out: Vec<SimpleBezierPath> = match op {
        Op::Add => union(&flo),
        Op::Subtract => {
            let cut = union(rest);
            if cut.is_empty() { first.clone() } else { path_sub(first, &cut, ACCURACY) }
        }
        Op::MinusBack => {
            let (front, backs) = flo.split_last()?;
            let cut = union(backs);
            if cut.is_empty() { front.clone() } else { path_sub(front, &cut, ACCURACY) }
        }
        Op::Intersect => {
            let mut acc = first.clone();
            for p in rest {
                acc = path_intersect(&acc, p, ACCURACY);
                if acc.is_empty() {
                    break;
                }
            }
            acc
        }
        Op::Exclude => {
            let mut acc = first.clone();
            for p in rest {
                let a: Vec<SimpleBezierPath> = path_sub(&acc, p, ACCURACY);
                let b: Vec<SimpleBezierPath> = path_sub(p, &acc, ACCURACY);
                acc = a.into_iter().chain(b).collect();
            }
            acc
        }
    };
    let mut r = from_flo(&out);
    orient_for_nonzero(&mut r);
    if r.subpaths.is_empty() { None } else { Some(r) }
}

/// The most times the subpaths of an even-odd path may cross for [`even_odd_to_nonzero`] to
/// resolve them: the boolean's cost grows faster than their crossings (about 30 ms for 1000 in a
/// release build, 350 ms for 2500), and a paste waits for it on the UI thread.
pub const EVEN_ODD_MAX_CROSSINGS: usize = 1000;

/// The most segments the crossing subpaths of an even-odd path may have for
/// [`even_odd_to_nonzero`] to resolve them (about 25 ms for 4000 that cross twice).
pub const EVEN_ODD_MAX_SEGMENTS: usize = 2000;

/// A path filled by the even-odd rule, as the non-zero rule fills it ([`even_odd_to_nonzero`]).
#[derive(Clone, Debug, PartialEq)]
pub enum NonZero {
    /// The path itself: one subpath that crosses nothing fills the same by either rule.
    Same,
    /// A path that fills the same regions by the non-zero rule.
    Path(PathData),
    /// Subpaths cross more than [`EVEN_ODD_MAX_CROSSINGS`] times, those that cross have more than
    /// [`EVEN_ODD_MAX_SEGMENTS`] segments, or the boolean failed.
    Unresolved,
}

/// `path` (subpaths filled by the even-odd rule; open ones fill as if closed) as the non-zero rule
/// fills the same regions. Subpaths that cross nothing (glyphs, rings: the common case) only get
/// wound by how deeply they nest; those that cross another or themselves (a pentagram) are
/// replaced by the outlines of the regions they cover an odd number of times, which close every
/// one of them.
pub fn even_odd_to_nonzero(path: &PathData) -> NonZero {
    let Some(crossing) = crossing_subpaths(path, EVEN_ODD_MAX_CROSSINGS) else { return NonZero::Unresolved };
    let crossers = PathData { subpaths: path.subpaths.iter().zip(&crossing).filter(|(_, c)| **c).map(|(sp, _)| sp.clone()).collect() };
    if crossers.subpaths.is_empty() && path.subpaths.len() < 2 {
        return NonZero::Same;
    }
    if crossers.subpaths.iter().map(SubPath::segment_count).sum::<usize>() > EVEN_ODD_MAX_SEGMENTS {
        return NonZero::Unresolved;
    }
    let mut out = PathData { subpaths: Vec::with_capacity(path.subpaths.len()) };
    if !crossers.subpaths.is_empty() {
        // One graph of every crossing outline, its own crossings found, filled where a ray crosses
        // it an odd number of times.
        let flo = to_flo(&crossers);
        let mut graph = GraphPath::from_merged_paths(flo.iter().map(|p| (p, PathLabel(0))));
        graph.self_collide(ACCURACY);
        graph.round(ACCURACY);
        graph.set_edge_kinds_by_ray_casting(|crossings| crossings.first().is_some_and(|n| n & 1 != 0));
        graph.heal_exterior_gaps();
        let filled: Vec<SimpleBezierPath> = graph.exterior_paths();
        if filled.is_empty() {
            return NonZero::Unresolved;
        }
        out.subpaths.extend(from_flo(&filled).subpaths);
    }
    // The odd regions' outlines run along the crossing subpaths, so they cross none of the others.
    out.subpaths.extend(path.subpaths.iter().zip(&crossing).filter(|(_, c)| !**c).map(|(sp, _)| sp.clone()));
    orient_for_nonzero(&mut out);
    NonZero::Path(out)
}

/// Which subpaths cross another subpath or themselves, on their flattened outlines; `None` when
/// their edges meet more than `limit` times. Touching or overlapping edges count as crossing, so
/// the boolean decides those.
fn crossing_subpaths(path: &PathData, limit: usize) -> Option<Vec<bool>> {
    // Every edge of every flattened subpath: (subpath, edge index, edge count of its subpath, ends).
    let mut edges: Vec<(usize, usize, usize, Point, Point)> = Vec::new();
    for (i, sp) in path.subpaths.iter().enumerate() {
        let mut bp = BezPath::new();
        sp.to_bezpath_into(&mut bp);
        let mut pts: Vec<Point> = Vec::new();
        kurbo::flatten(bp.iter(), ACCURACY, |el| match el {
            kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => pts.push(p),
            _ => {}
        });
        if let (Some(&first), Some(&last)) = (pts.first(), pts.last())
            && first != last
        {
            pts.push(first);
        }
        pts.dedup();
        let n = pts.len().saturating_sub(1);
        edges.extend(pts.windows(2).enumerate().map(|(k, w)| (i, k, n, w[0], w[1])));
    }
    // A sweep along x: each edge meets only the edges whose x span starts before its own ends.
    edges.sort_by(|a, b| a.3.x.min(a.4.x).total_cmp(&b.3.x.min(b.4.x)));
    let mut crossing = vec![false; path.subpaths.len()];
    let mut meetings = 0;
    for (k, &(i, ki, n, a0, a1)) in edges.iter().enumerate() {
        let max_x = a0.x.max(a1.x);
        for &(j, kj, _, b0, b1) in &edges[k + 1..] {
            if b0.x.min(b1.x) > max_x {
                break;
            }
            // Neighbouring edges of one subpath share an end.
            if i == j && (ki.abs_diff(kj) == 1 || ki.abs_diff(kj) + 1 == n) {
                continue;
            }
            if a0.y.max(a1.y) < b0.y.min(b1.y) || b0.y.max(b1.y) < a0.y.min(a1.y) {
                continue;
            }
            if edges_meet(a0, a1, b0, b1) {
                crossing[i] = true;
                crossing[j] = true;
                meetings += 1;
                if meetings > limit {
                    return None;
                }
            }
        }
    }
    Some(crossing)
}

/// Whether two line segments cross or touch.
fn edges_meet(a0: Point, a1: Point, b0: Point, b1: Point) -> bool {
    let side = |p: Point, q: Point, r: Point| {
        let c = (q - p).cross(r - p);
        if c > 0.0 {
            1.0
        } else if c < 0.0 {
            -1.0
        } else {
            0.0
        }
    };
    let (d1, d2, d3, d4) = (side(b0, b1, a0), side(b0, b1, a1), side(a0, a1, b0), side(a0, a1, b1));
    if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
        return true;
    }
    let within = |p: Point, q: Point, r: Point| r.x >= p.x.min(q.x) && r.x <= p.x.max(q.x) && r.y >= p.y.min(q.y) && r.y <= p.y.max(q.y);
    (d1 == 0.0 && within(b0, b1, a0)) || (d2 == 0.0 && within(b0, b1, a1)) || (d3 == 0.0 && within(a0, a1, b0)) || (d4 == 0.0 && within(a0, a1, b1))
}

/// Wind each subpath of a boolean result so the path fills by the non-zero rule as the result's
/// regions are: an outline inside an even number of others runs clockwise, inside an odd number
/// (a hole) anticlockwise. flo_curves returns holes wound either way, and DesignCraft fills
/// non-zero. The outlines of a result never cross, so one point tells whether an outline lies
/// inside another.
fn orient_for_nonzero(path: &mut PathData) {
    use kurbo::Shape;
    let shapes: Vec<(BezPath, kurbo::Rect)> = path
        .subpaths
        .iter()
        .map(|sp| {
            let mut bp = BezPath::new();
            sp.to_bezpath_into(&mut bp);
            let bounds = bp.bounding_box();
            (bp, bounds)
        })
        .collect();
    for (i, sp) in path.subpaths.iter_mut().enumerate() {
        let Some(probe) = sp.anchors.first().map(|_| sp.segment(0).eval(0.5)) else { continue };
        let depth = shapes.iter().enumerate().filter(|(j, (bp, b))| *j != i && b.contains(probe) && bp.winding(probe) != 0).count();
        if (sp.area() > 0.0) == (depth % 2 == 1) {
            sp.reverse();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rect, shapes};

    fn area(p: &PathData) -> f64 {
        p.subpaths.iter().map(|s| s.area()).sum::<f64>().abs()
    }

    #[test]
    fn even_odd_to_nonzero_excludes_the_overlap_of_crossing_subpaths_and_keeps_nested_holes() {
        use kurbo::Shape;
        let mut path = shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 20.0));
        path.subpaths.extend(shapes::rectangle(Rect::new(10.0, 10.0, 30.0, 30.0)).subpaths);
        // A frame far away, wound the same way as its hole.
        path.subpaths.extend(shapes::rectangle(Rect::new(100.0, 0.0, 140.0, 40.0)).subpaths);
        path.subpaths.extend(shapes::rectangle(Rect::new(110.0, 10.0, 130.0, 30.0)).subpaths);
        let NonZero::Path(out) = even_odd_to_nonzero(&path) else { panic!("not resolved") };
        let out = out.to_bezpath();
        let filled = |x: f64, y: f64| out.winding(Point::new(x, y)) != 0;
        assert!(filled(5.0, 5.0) && filled(25.0, 25.0), "the squares");
        assert!(!filled(15.0, 15.0), "their overlap");
        assert!(filled(105.0, 5.0) && !filled(120.0, 20.0), "the frame and its hole");
    }

    #[test]
    fn a_union_of_many_shapes_adds_up() {
        // 40 squares in a row, each overlapping the next by 5: width 40 * 10 + 5, height 10.
        let shapes: Vec<PathData> = (0..40).map(|i| shapes::rectangle(Rect::new(f64::from(i) * 5.0, 0.0, f64::from(i) * 5.0 + 10.0, 10.0))).collect();
        let u = combine(Op::Add, &shapes).unwrap();
        assert!((area(&u) - 205.0 * 10.0).abs() < 1.0, "{}", area(&u));
        // Far-apart squares stay separate.
        let apart: Vec<PathData> =
            (0..40).map(|i| shapes::rectangle(Rect::new(f64::from(i) * 50.0, 0.0, f64::from(i) * 50.0 + 10.0, 10.0))).collect();
        let u = combine(Op::Add, &apart).unwrap();
        assert_eq!(u.subpaths.len(), 40);
    }

    #[test]
    fn boolean_ops_on_overlapping_squares() {
        let a = shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 100.0));
        let b = shapes::rectangle(Rect::new(50.0, 50.0, 150.0, 150.0));
        let near = |x: f64, y: f64| (x - y).abs() < 1.0;
        let add = combine(Op::Add, &[a.clone(), b.clone()]).unwrap();
        assert!(near(area(&add), 17500.0), "add {}", area(&add));
        let sub = combine(Op::Subtract, &[a.clone(), b.clone()]).unwrap();
        assert!(near(area(&sub), 7500.0), "subtract {}", area(&sub));
        let int = combine(Op::Intersect, &[a.clone(), b.clone()]).unwrap();
        assert!(near(area(&int), 2500.0), "intersect {}", area(&int));
        assert_eq!(int.bounds().unwrap(), Rect::new(50.0, 50.0, 100.0, 100.0));
        let mb = combine(Op::MinusBack, &[a.clone(), b.clone()]).unwrap();
        assert!(near(area(&mb), 7500.0));
        assert!(mb.bounds().unwrap().x1 > 149.0, "the front square remains");
        let ex = combine(Op::Exclude, &[a.clone(), b]).unwrap();
        assert_eq!(ex.subpaths.len(), 2);
        let far = shapes::rectangle(Rect::new(500.0, 500.0, 510.0, 510.0));
        assert!(combine(Op::Intersect, &[a, far]).is_none());
    }

    /// A shape cut out of the middle of another leaves a hole the non-zero rule keeps empty.
    #[test]
    fn a_hole_stays_empty_when_filled_non_zero() {
        use kurbo::Shape;
        let outer = shapes::ellipse(Rect::new(0.0, 0.0, 80.0, 80.0));
        let inner = shapes::ellipse(Rect::new(20.0, 20.0, 60.0, 60.0));
        for (op, shapes) in [(Op::Subtract, [outer.clone(), inner.clone()]), (Op::Exclude, [outer, inner])] {
            let bp = combine(op, &shapes).unwrap().to_bezpath();
            assert_eq!(bp.winding(Point::new(40.0, 40.0)), 0, "{op:?}: the hole is filled");
            assert_ne!(bp.winding(Point::new(10.0, 40.0)), 0, "{op:?}: the ring is empty");
        }
    }

    #[test]
    fn curves_stay_curves() {
        let a = shapes::ellipse(Rect::new(0.0, 0.0, 100.0, 100.0));
        let b = shapes::ellipse(Rect::new(60.0, 0.0, 160.0, 100.0));
        let add = combine(Op::Add, &[a, b]).unwrap();
        assert_eq!(add.subpaths.len(), 1);
        assert!(add.anchors().any(|(_, _, a)| a.has_in() || a.has_out()), "curved anchors");
        let bb = add.bounds().unwrap();
        assert!((bb.x0 - 0.0).abs() < 0.5 && (bb.x1 - 160.0).abs() < 0.5, "{bb:?}");
    }
}
