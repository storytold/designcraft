//! Pathfinder: Add, Subtract, Intersect, Exclude Overlap and Minus Back on closed paths, keeping
//! curves as curves (flo_curves' Bézier path arithmetic).

use flo_curves::bezier::path::{GraphPath, PathLabel, SimpleBezierPath, path_add, path_intersect, path_sub};
use flo_curves::geo::Coord2;

use crate::path::{Anchor, AnchorKind, PathData, SubPath};
use crate::{BezPath, CubicBez, ParamCurve, Point, Rect, Vec2};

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

/// Why [`combine`] made no path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CombineError {
    /// The operation leaves no area.
    #[error("the shapes don't overlap: nothing is left")]
    NothingLeft,
    /// Two outlines cross more than [`COMBINE_MAX_CROSSINGS`] times, or have so many points that
    /// counting them takes more than `COMBINE_MAX_TESTS`.
    #[error("the shapes are too dense to combine: their outlines have too many crossings or points. Simplify them first")]
    TooDense,
    /// A point or handle is infinite or not a number, on which flo_curves can loop forever.
    #[error("a shape has a point that is not a finite number")]
    NotFinite,
}

/// The most times two outlines may cross for [`combine`] to combine them. Denser ones take
/// flo_curves seconds to minutes, and it can panic on them: of pairs of many-pointed stars, the
/// first to do so crossed 4892 times. A grid of 31 by 31 bars (3844 crossings) still combines.
pub const COMBINE_MAX_CROSSINGS: usize = 4000;

/// The most pairs of curves, and of the ends of their chords, [`combine`] tests to count the crossings
/// of two outlines (about a second in a release build). flo_curves compares the same pairs of
/// curves, and takes many times as long on them.
const COMBINE_MAX_TESTS: usize = 100_000_000;

/// What [`combine`] refuses to go past in one boolean of two outlines.
#[derive(Clone, Copy)]
struct Limits {
    crossings: usize,
    tests: usize,
}

impl Limits {
    /// An error when the outlines `a` and `b` are past the limits. Only crossings of one with the
    /// other count, as flo_curves' booleans look for no others. Where outlines share an edge they
    /// don't count as crossing, even if they part on the other side. The work stops at either limit.
    fn check(self, a: &[SimpleBezierPath], b: &[SimpleBezierPath]) -> Result<(), CombineError> {
        let (a, b) = (pieces(a), pieces(b));
        // For each of `b`, the greatest x that it or any before it reaches.
        let reaches = b.iter().scan(f64::NEG_INFINITY, |reach, pb| {
            *reach = reach.max(pb.bounds.x1);
            Some(*reach)
        });
        let reaches: Vec<f64> = reaches.collect();
        let (mut crossings, mut tests) = (0, 0);
        for pa in &a {
            // `b` is sorted by its least x: skip what ends before `pa`, stop at what starts after it.
            // What only touches `pa` stays, as outlines can cross at the ends of their curves.
            let from = reaches.partition_point(|&x| x < pa.bounds.x0);
            for pb in b[from..].iter().take_while(|pb| pb.bounds.x0 <= pa.bounds.x1) {
                let near = pa.bounds.y0 <= pb.bounds.y1 && pb.bounds.y0 <= pa.bounds.y1;
                tests += if near { pa.points.len() * pb.points.len() } else { 1 };
                if near {
                    crossings += pa.crossings(pb);
                }
                if tests > self.tests || crossings > self.crossings {
                    return Err(CombineError::TooDense);
                }
            }
        }
        Ok(())
    }
}

/// How many chords stand for a curve when its crossings are counted: a fixed number, so that a huge
/// curve takes no more than a small one.
const CHORDS_PER_CURVE: u32 = 16;

/// One curve of an outline as the ends of its chords, with the box around its control points.
struct Piece {
    bounds: Rect,
    /// The chord end that comes before `points` along the outline.
    before: Point,
    /// No two in a row are the same.
    points: Vec<Point>,
}

impl Piece {
    fn new(before: Point, curve: CubicBez) -> Piece {
        let straight = curve.p1 == curve.p0 && curve.p2 == curve.p3;
        let chords = if straight { 1 } else { CHORDS_PER_CURVE };
        let mut points: Vec<Point> = (0..=chords).map(|i| curve.eval(f64::from(i) / f64::from(chords))).collect();
        points.dedup();
        Piece { bounds: Rect::from_points(curve.p0, curve.p3).union_pt(curve.p1).union_pt(curve.p2), before, points }
    }

    /// Every chord as its start and its end, after the chord end that comes before them.
    fn chords(&self) -> impl Iterator<Item = [Point; 3]> {
        let before = std::iter::once(&self.before).chain(&self.points);
        before.zip(self.points.windows(2)).map(|(before, ends)| [*before, ends[0], ends[1]])
    }

    /// How many times the outlines cross on the chords of the two pieces.
    fn crossings(&self, other: &Piece) -> usize {
        self.chords().map(|a| other.chords().filter(|&b| chords_cross(a, b)).count()).sum()
    }
}

/// Every curve of `paths` that goes anywhere, sorted by its least x.
fn pieces(paths: &[SimpleBezierPath]) -> Vec<Piece> {
    let p = |c: &Coord2| Point::new(c.0, c.1);
    let mut out: Vec<Piece> = Vec::new();
    for (start, curves) in paths {
        let first = out.len();
        let (mut before, mut from) = (p(start), p(start));
        for (c1, c2, end) in curves {
            let piece = Piece::new(before, CubicBez::new(from, p(c1), p(c2), p(end)));
            if let [.., last_but_one, _] = piece.points[..] {
                before = last_but_one;
                out.push(piece);
            }
            from = p(end);
        }
        // The outline is closed: its last chord comes before its first.
        if let Some(piece) = out.get_mut(first) {
            piece.before = before;
        }
    }
    out.sort_by(|a, b| a.bounds.x0.total_cmp(&b.bounds.x0));
    out
}

/// Whether two outlines cross on a chord of each, given as [`Piece::chords`] gives them: inside both
/// chords, or at the start of one or both. A crossing at the end of a chord is the next chord's, so
/// each counts once. Outlines that touch without changing sides don't cross, nor do they where they
/// run along each other.
fn chords_cross([a_before, a0, a1]: [Point; 3], [b_before, b0, b1]: [Point; 3]) -> bool {
    let sides = edge_sides(a0, a1, b0, b1);
    let [a0_side, _, b0_side, _] = sides;
    let between = |p: Point, q: Point, r: Point| (q - p).dot(r - p) < 0.0;
    if edges_cross(sides) {
        true
    } else if a0 == b0 {
        passes_through(a0, [a_before, a1], [b_before, b1])
    } else if a0_side == 0.0 && between(a0, b0, b1) {
        passes_through(a0, [a_before, a1], [b0, b1])
    } else if b0_side == 0.0 && between(b0, a0, a1) {
        passes_through(b0, [a0, a1], [b_before, b1])
    } else {
        false
    }
}

/// Whether the path from `a0` to `at` to `a1` changes sides of the path from `b0` to `at` to `b1`.
/// Not when it comes to `at` or leaves it along the other, or goes back the way it came.
fn passes_through(at: Point, [a0, a1]: [Point; 2], [b0, b1]: [Point; 2]) -> bool {
    let (a0, a1, b0, b1) = (a0 - at, a1 - at, b0 - at, b1 - at);
    let along = |u: Vec2, v: Vec2| u.cross(v) == 0.0 && u.dot(v) > 0.0;
    if along(a0, a1) || along(a0, b0) || along(a0, b1) || along(a1, b0) || along(a1, b1) {
        return false;
    }
    // Whether turning from `a0` towards positive angles meets `v` before `a1`.
    let before_a1 = |v: Vec2| {
        let (past_a0, short_of_a1) = (a0.cross(v) > 0.0, v.cross(a1) > 0.0);
        if a0.cross(a1) > 0.0 { past_a0 && short_of_a1 } else { past_a0 || short_of_a1 }
    };
    before_a1(b0) != before_a1(b1)
}

/// Unions of more shapes than this combine in pairs; up to it each is added in turn (as always).
const BALANCED_UNION_FROM: usize = 16;

/// Combine `shapes` (back to front, all in one coordinate space).
///
/// The limit on crossings keeps the densest art from flo_curves, not everything it can panic on. It
/// sorts the edges a ray hits by an order that isn't total among those within 0.001 pt of each
/// other, and a sort of more than 20 may panic on that: 20 nearly coincident outlines in one shape
/// are enough, however seldom the shapes cross. Fixing that takes a change to flo_curves.
pub fn combine(op: Op, shapes: &[PathData]) -> Result<PathData, CombineError> {
    combine_within(op, shapes, Limits { crossings: COMBINE_MAX_CROSSINGS, tests: COMBINE_MAX_TESTS })
}

fn combine_within(op: Op, shapes: &[PathData], limits: Limits) -> Result<PathData, CombineError> {
    let finite = |p: Point| p.x.is_finite() && p.y.is_finite();
    if !shapes.iter().flat_map(PathData::anchors).all(|(_, _, a)| finite(a.p) && finite(a.h_in) && finite(a.h_out)) {
        return Err(CombineError::NotFinite);
    }
    let flo: Vec<Vec<SimpleBezierPath>> = shapes.iter().map(to_flo).filter(|p| !p.is_empty()).collect();
    let (first, rest) = flo.split_first().ok_or(CombineError::NothingLeft)?;
    let add = |a: &Vec<SimpleBezierPath>, b: &Vec<SimpleBezierPath>| -> Result<Vec<SimpleBezierPath>, CombineError> {
        limits.check(a, b)?;
        Ok(path_add(a, b, ACCURACY))
    };
    let union = |v: &[Vec<SimpleBezierPath>]| -> Result<Vec<SimpleBezierPath>, CombineError> {
        if v.len() > BALANCED_UNION_FROM {
            // Pairs, then pairs of pairs: adding each shape to everything so far reprocesses the
            // growing result every time (quadratic for many shapes).
            let mut level: Vec<Vec<SimpleBezierPath>> = v.to_vec();
            while level.len() > 1 {
                level = level
                    .chunks(2)
                    .map(|c| match c {
                        [a, b] if a.is_empty() => Ok(b.clone()),
                        [a, b] if b.is_empty() => Ok(a.clone()),
                        [a, b] => add(a, b),
                        _ => Ok(c.first().cloned().unwrap_or_default()),
                    })
                    .collect::<Result<_, _>>()?;
            }
            return Ok(level.pop().unwrap_or_default());
        }
        let mut acc: Vec<SimpleBezierPath> = Vec::new();
        for p in v {
            acc = if acc.is_empty() { p.clone() } else { add(&acc, p)? };
        }
        Ok(acc)
    };
    let out: Vec<SimpleBezierPath> = match op {
        Op::Add => union(&flo)?,
        Op::Subtract => {
            let cut = union(rest)?;
            limits.check(first, &cut)?;
            if cut.is_empty() { first.clone() } else { path_sub(first, &cut, ACCURACY) }
        }
        Op::MinusBack => {
            let (front, backs) = flo.split_last().ok_or(CombineError::NothingLeft)?;
            let cut = union(backs)?;
            limits.check(front, &cut)?;
            if cut.is_empty() { front.clone() } else { path_sub(front, &cut, ACCURACY) }
        }
        Op::Intersect => {
            let mut acc = first.clone();
            for p in rest {
                limits.check(&acc, p)?;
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
                limits.check(&acc, p)?;
                let a: Vec<SimpleBezierPath> = path_sub(&acc, p, ACCURACY);
                let b: Vec<SimpleBezierPath> = path_sub(p, &acc, ACCURACY);
                acc = a.into_iter().chain(b).collect();
            }
            acc
        }
    };
    let mut r = from_flo(&out);
    orient_for_nonzero(&mut r);
    if r.subpaths.is_empty() { Err(CombineError::NothingLeft) } else { Ok(r) }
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

/// On which side (1, -1, or 0 for on it) of the line through `b0` and `b1` the points `a0` and `a1`
/// lie, then of the line through `a0` and `a1` the points `b0` and `b1`.
fn edge_sides(a0: Point, a1: Point, b0: Point, b1: Point) -> [f64; 4] {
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
    [side(b0, b1, a0), side(b0, b1, a1), side(a0, a1, b0), side(a0, a1, b1)]
}

/// Whether two line segments with these [`edge_sides`] cross, not only touch.
fn edges_cross([d1, d2, d3, d4]: [f64; 4]) -> bool {
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// Whether two line segments cross or touch.
fn edges_meet(a0: Point, a1: Point, b0: Point, b1: Point) -> bool {
    let sides = edge_sides(a0, a1, b0, b1);
    if edges_cross(sides) {
        return true;
    }
    let [d1, d2, d3, d4] = sides;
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
        assert_eq!(combine(Op::Intersect, &[a, far]), Err(CombineError::NothingLeft));
    }

    const OPS: [Op; 5] = [Op::Add, Op::Subtract, Op::Intersect, Op::Exclude, Op::MinusBack];

    fn polygon(points: &[(f64, f64)]) -> PathData {
        PathData::single(SubPath::polyline(&points.iter().map(|&p| Point::from(p)).collect::<Vec<_>>(), true))
    }

    /// A star of `n` points whose one outline runs from each to the one opposite, crossing itself
    /// about n² / 2 times.
    fn star(n: usize, cx: f64, radius: f64) -> PathData {
        let angle = |k: usize| std::f64::consts::TAU * ((k * (n / 2)) % n) as f64 / n as f64;
        polygon(&(0..n).map(|k| (cx + radius * angle(k).sin(), radius * angle(k).cos())).collect::<Vec<_>>())
    }

    /// `n` bars across `n` others, as two compound paths: their outlines cross 4 n² times.
    fn bars(n: u32) -> [PathData; 2] {
        let across = |i: u32| (f64::from(i) * 10.0, f64::from(i) * 10.0 + 5.0);
        let end = f64::from(n) * 10.0;
        let compound = |rect: &dyn Fn(f64, f64) -> Rect| {
            PathData::new((0..n).flat_map(|i| shapes::rectangle(rect(across(i).0, across(i).1)).subpaths).collect())
        };
        [compound(&|a, b| Rect::new(-10.0, a, end, b)), compound(&|a, b| Rect::new(a, -10.0, b, end))]
    }

    /// Outlines that cross this often made flo_curves panic in every operation (the first pair,
    /// #4565) or run for minutes (the second).
    #[test]
    fn shapes_that_cross_too_often_are_refused() {
        for (what, shapes) in [
            ("two stars of 101 points, almost one over the other", [star(101, 0.0, 50.0), star(101, 0.7, 55.0)]),
            ("two stars of 201 points", [star(201, 0.0, 50.0), star(201, 30.0, 50.0)]),
        ] {
            for op in OPS {
                assert_eq!(combine(op, &shapes), Err(CombineError::TooDense), "{what}: {op:?}");
            }
        }
        // However often one shape crosses itself, that doesn't count: flo_curves looks for no such crossings.
        assert!(combine(Op::Subtract, &[star(101, 0.0, 50.0), shapes::rectangle(Rect::new(40.0, -5.0, 60.0, 5.0))]).is_ok());
    }

    #[test]
    fn shapes_combine_up_to_the_limits_and_are_refused_past_them() {
        let n = 4;
        let crossings = 4 * n as usize * n as usize;
        let within = |crossings: usize, tests: usize| combine_within(Op::Intersect, &bars(n), Limits { crossings, tests });
        let squares = within(crossings, COMBINE_MAX_TESTS).unwrap();
        assert_eq!(squares.subpaths.len(), n as usize * n as usize);
        assert_eq!(within(crossings - 1, COMBINE_MAX_TESTS), Err(CombineError::TooDense));
        assert_eq!(within(crossings, crossings), Err(CombineError::TooDense), "too many pairs to test");
        // Each step of an operation has the limits to itself.
        let [across, down] = bars(n);
        let moved = down.transformed(kurbo::Affine::translate((2.5, 0.0)));
        assert!(combine_within(Op::Exclude, &[across, down, moved], Limits { crossings, tests: COMBINE_MAX_TESTS }).is_ok());
        // Curves count too.
        let circles = [0.0, 60.0].map(|x| shapes::ellipse(Rect::new(x, 0.0, x + 100.0, 100.0)));
        for (crossings, combines) in [(2, true), (1, false)] {
            let limits = Limits { crossings, tests: COMBINE_MAX_TESTS };
            assert_eq!(combine_within(Op::Add, &circles, limits).is_ok(), combines, "{crossings}");
        }
    }

    /// `path`, whose edges are all level or upright, with one more anchor wherever an edge passes one
    /// of `stops`: the same outline.
    fn with_anchors_at(path: &PathData, stops: &[f64]) -> PathData {
        let split = |sp: &SubPath| {
            let mut points = Vec::new();
            for (i, a) in sp.anchors.iter().enumerate() {
                let (p, q) = (a.p, sp.anchors[(i + 1) % sp.anchors.len()].p);
                let on_edge = |&s: &f64| if p.y == q.y { Point::new(s, p.y) } else { Point::new(p.x, s) };
                let mut passed: Vec<Point> = stops.iter().map(on_edge).filter(|&s| (p - s).dot(q - s) < 0.0).collect();
                passed.sort_by(|s, t| p.distance(*s).total_cmp(&p.distance(*t)));
                points.push(p);
                points.extend(passed);
            }
            SubPath::polyline(&points, true)
        };
        PathData::new(path.subpaths.iter().map(split).collect())
    }

    /// Anchors where outlines cross neither hide the crossings nor add any.
    #[test]
    fn crossings_at_anchors_count_as_often_as_any_others() {
        let split = |n: u32| {
            let [across, down] = bars(n);
            let stops: Vec<f64> = (0..2 * n).map(|i| f64::from(i) * 5.0).collect();
            let (split_across, split_down) = (with_anchors_at(&across, &stops), with_anchors_at(&down, &stops));
            [
                ("anchors on one outline", [split_across.clone(), down]),
                ("anchors on the other", [across, split_down.clone()]),
                ("anchors both share", [split_across, split_down]),
            ]
        };
        let n = 4;
        let crossings = 4 * n as usize * n as usize;
        for (what, shapes) in split(n) {
            let within = |crossings: usize| combine_within(Op::Intersect, &shapes, Limits { crossings, tests: COMBINE_MAX_TESTS });
            assert_eq!(within(crossings).map(|p| p.subpaths.len()), Ok(n as usize * n as usize), "{what}");
            assert_eq!(within(crossings - 1).err(), Some(CombineError::TooDense), "{what}");
        }
        for (what, shapes) in split(32) {
            for op in OPS {
                assert_eq!(combine(op, &shapes).err(), Some(CombineError::TooDense), "{what}: {op:?}");
            }
        }
    }

    #[test]
    fn outlines_cross_where_they_change_sides_and_not_where_they_touch() {
        let crossings = |a: &PathData, b: &PathData| {
            let (a, b) = (to_flo(a), to_flo(b));
            (0..100).find(|&crossings| Limits { crossings, tests: COMBINE_MAX_TESTS }.check(&a, &b).is_ok())
        };
        let square = shapes::rectangle(Rect::new(0.0, 0.0, 20.0, 20.0));
        for (what, points, count) in [
            ("through an edge at two anchors", vec![(-10.0, 10.0), (0.0, 5.0), (10.0, 10.0), (0.0, 15.0)], 2),
            ("in at a corner, out through an edge", vec![(-10.0, -5.0), (0.0, 0.0), (10.0, 10.0), (-10.0, 10.0)], 2),
            ("in at a corner, out at the opposite one", vec![(-10.0, -5.0), (0.0, 0.0), (20.0, 20.0), (30.0, 40.0), (-10.0, 40.0)], 2),
            ("a corner on an edge, from outside", vec![(-10.0, 5.0), (0.0, 10.0), (-10.0, 15.0)], 0),
            ("a corner on an edge, from inside", vec![(10.0, 5.0), (0.0, 10.0), (10.0, 15.0)], 0),
            ("corner to corner", vec![(0.0, 0.0), (-10.0, 0.0), (-10.0, -10.0), (0.0, -10.0)], 0),
            ("a spike that ends on an edge", vec![(-10.0, 10.0), (0.0, 10.0)], 0),
            ("a shared edge", vec![(-20.0, 0.0), (0.0, 0.0), (0.0, 20.0), (-20.0, 20.0)], 0),
            ("part of an edge, from inside", vec![(0.0, 5.0), (10.0, 5.0), (10.0, 15.0), (0.0, 15.0)], 0),
            ("the same outline", vec![(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)], 0),
        ] {
            // Whichever anchor the outline starts at, with that anchor doubled, and either way round.
            for start in 0..points.len() {
                let mut around = points.clone();
                around.rotate_left(start);
                around.insert(0, around[0]);
                let there = polygon(&around);
                around.reverse();
                for b in [there, polygon(&around)] {
                    assert_eq!((crossings(&square, &b), crossings(&b, &square)), (Some(count), Some(count)), "{what}, from {start}");
                }
            }
        }
        // The row's widest edges end on the upright's side, where their width rounds up.
        let row = polygon(&[(400.4, 5.0), (0.1, 5.0), (0.1, 10.0), (400.4, 10.0), (410.0, 10.0), (410.0, 5.0)]);
        let upright = with_anchors_at(&shapes::rectangle(Rect::new(400.4, 0.0, 500.0, 20.0)), &[5.0, 10.0]);
        assert_eq!((crossings(&upright, &row), crossings(&row, &upright)), (Some(2), Some(2)), "at the end of the widest edge");
    }

    #[test]
    fn tiles_that_share_edges_and_corners_still_combine() {
        let (n, side) = (20_u32, 7.3);
        let tile = |i: u32| {
            let (x, y) = (f64::from(i % n) * side, f64::from(i / n) * side);
            shapes::rectangle(Rect::new(x, y, x + side, y + side))
        };
        let whole = (f64::from(n) * side).powi(2);
        let one_by_one: Vec<PathData> = (0..n * n).map(tile).collect();
        // The two colours of a chessboard, each a compound path.
        let colour = |c: u32| PathData::new((0..n * n).filter(|i| (i % n + i / n) % 2 == c).flat_map(|i| tile(i).subpaths).collect());
        for shapes in [one_by_one, vec![colour(0), colour(1)]] {
            let union = combine(Op::Add, &shapes).unwrap();
            assert!((area(&union) - whole).abs() < 1.0, "{} of {whole}", area(&union));
        }
    }

    /// Each combines or is refused, without a panic and in time. More hostile shapes go in this list.
    #[test]
    fn hostile_shapes_combine_or_are_refused_without_panicking() {
        let square = shapes::rectangle(Rect::new(50.0, 50.0, 150.0, 150.0));
        for p in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let point = polygon(&[(60.0, 60.0), (p, 60.0), (160.0, 160.0)]);
            let mut handle = square.clone();
            handle.subpaths[0].anchors[0].h_out.y = p;
            for bad in [point, handle] {
                for op in OPS {
                    assert_eq!(combine(op, &[bad.clone(), bad.clone()]), Err(CombineError::NotFinite), "{op:?} {p}");
                    assert_eq!(combine(op, &[square.clone(), bad.clone()]), Err(CombineError::NotFinite), "{op:?} {p}");
                }
            }
        }
        let there_and_back: Vec<(f64, f64)> = (0..60).map(|i| (f64::from(i % 2) * 200.0, 100.0)).collect();
        let mut hostile = vec![[star(101, 0.0, 50.0), star(101, 0.7, 55.0)]];
        for h in [
            PathData::default(),
            polygon(&[(60.0, 60.0)]),
            polygon(&[(60.0, 60.0); 30]),
            polygon(&[(60.0, 60.0), (60.0 + 1e-9, 60.0), (60.0, 60.0 + 1e-9)]),
            polygon(&there_and_back),
            polygon(&[(60.0, 60.0), (1e200, 60.0), (160.0, 1e200)]),
            shapes::ellipse(Rect::new(0.0, 0.0, 1e200, 1e200)),
        ] {
            hostile.extend([[h.clone(), square.clone()], [square.clone(), h.clone()], [h.clone(), h]]);
        }
        for shapes in &hostile {
            for op in OPS {
                if let Ok(p) = combine(op, shapes) {
                    assert!(!p.subpaths.is_empty(), "{op:?}");
                }
            }
        }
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
