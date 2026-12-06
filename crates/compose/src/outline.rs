//! The outline of a non-rectangular text frame (ovals, polygons, corner options, Pathfinder
//! results, freeform closed paths): lines are set in the part of each line band the outline covers.

use designcraft_geom::{Affine, BezPath, PathEl, Point};

/// Flattening tolerance (points) for curved frame outlines.
const TOLERANCE: f64 = 0.1;
/// Most edges a flattened outline may have; a larger one is flattened coarser.
const MAX_EDGES: usize = 4096;
/// Scanlines sampled across each inset cap above and below a band.
const CAP_SAMPLES: usize = 6;

/// A closed frame outline flattened to straight edges, in the frame spec's area space.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameOutline {
    edges: Vec<(Point, Point)>,
    /// Distance kept between text and the outline.
    inset: f64,
}

impl FrameOutline {
    /// The outline of `bp` (closed subpaths only), or None when it is its own axis-aligned
    /// rectangle (or has no area), so the frame keeps its rectangular text area.
    pub fn new(bp: &BezPath, inset: f64) -> Option<FrameOutline> {
        let bb = designcraft_geom::Shape::bounding_box(bp);
        let extent = bb.width().max(bb.height());
        if !extent.is_finite() {
            return None;
        }
        // Huge outlines are flattened relative to their size, so the edge count stays bounded.
        let mut tol = TOLERANCE.max(extent * 1e-6);
        let edges = loop {
            let (edges, over) = flatten_closed(bp, tol);
            if !over && edges.len() <= MAX_EDGES {
                break edges;
            }
            tol *= 4.0;
            if tol > 64.0 {
                return None;
            }
        };
        if edges.is_empty() || edges.iter().any(|(a, b)| !(a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite())) {
            return None;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for (a, _) in &edges {
            x0 = x0.min(a.x);
            y0 = y0.min(a.y);
            x1 = x1.max(a.x);
            y1 = y1.max(a.y);
        }
        let eps = 1e-6 * (x1 - x0).abs().max((y1 - y0).abs()).max(1.0);
        let on_box = |p: Point| (p.x - x0).abs() < eps || (p.x - x1).abs() < eps || (p.y - y0).abs() < eps || (p.y - y1).abs() < eps;
        let rect = edges.iter().all(|&(a, b)| ((a.x - b.x).abs() < eps || (a.y - b.y).abs() < eps) && on_box(a) && on_box(b));
        if rect {
            return None;
        }
        let inset = if inset.is_finite() { inset.max(0.0) } else { 0.0 };
        Some(FrameOutline { edges, inset })
    }

    /// The outline of `item`'s path with its corner options applied, or None when that is the
    /// item's own rectangle. The composer and the Properties panel's one Inset field both use it.
    pub fn of_item(item: &designcraft_doc::Item, inset: f64) -> Option<FrameOutline> {
        let bp = if item.corners.is_none() { item.path.to_bezpath() } else { designcraft_geom::corners::apply(&item.path, &item.corners) };
        FrameOutline::new(&bp, inset)
    }

    /// The outline mapped by `xf` (into a vertical frame's turned box).
    pub fn transformed(&self, xf: Affine) -> FrameOutline {
        FrameOutline { edges: self.edges.iter().map(|&(a, b)| (xf * a, xf * b)).collect(), inset: self.inset }
    }

    /// The distance kept between text and the outline.
    pub fn inset(&self) -> f64 {
        self.inset
    }

    /// The same outline keeping no distance from text.
    pub fn without_inset(&self) -> FrameOutline {
        FrameOutline { edges: self.edges.clone(), inset: 0.0 }
    }

    /// The heights of the outline's corners, sorted and without repeats: the inside intervals of a
    /// scanline change linearly between two of them.
    pub fn corner_heights(&self) -> Vec<f64> {
        let mut ys: Vec<f64> = self.edges.iter().map(|(a, _)| a.y).collect();
        ys.sort_by(f64::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        ys
    }

    /// The parts of `[x0, x1]` inside the outline over the whole band `[y0, y1]`, at least the
    /// inset away from it: the inside intervals at every height of the band are intersected, and
    /// the inset is kept by testing the heights within the inset above and below the band, each
    /// shrunk by the half-chord of an inset-radius circle there.
    pub fn intervals(&self, x0: f64, x1: f64, y0: f64, y1: f64) -> Vec<(f64, f64)> {
        let d = self.inset;
        if !(y0.is_finite() && y1.is_finite() && x0.is_finite() && x1.is_finite()) || y1 < y0 {
            return vec![];
        }
        let (lo, hi) = (y0 - d, y1 + d);
        let near: Vec<(Point, Point)> = self.edges.iter().copied().filter(|(a, b)| a.y.max(b.y) >= lo && a.y.min(b.y) <= hi).collect();
        // Heights where an edge ends (the inside intervals change linearly between them).
        let mut ys: Vec<f64> = vec![y0, y1];
        for (a, _) in &near {
            if a.y > lo && a.y < hi {
                ys.push(a.y);
            }
        }
        if d > 0.0 {
            for k in 0..=CAP_SAMPLES {
                let t = k as f64 / CAP_SAMPLES as f64;
                ys.push(lo + t * d);
                ys.push(y1 + t * d);
            }
        }
        ys.sort_by(f64::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        // Midpoints catch spans that close between two sampled heights.
        let mids: Vec<f64> = ys.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
        ys.extend(mids);
        // At a corner's height the inside can differ just above and just below it. The band keeps the
        // side below at its top, the side above at its bottom (so a band down to a bottom edge, the
        // frame's or a lobe's, is inside, as one from a top edge is), and both sides in between.
        let mut ends: Vec<f64> = near.iter().flat_map(|(a, b)| [a.y, b.y]).collect();
        ends.sort_by(f64::total_cmp);
        let eps = 1e-12 * y0.abs().max(y1.abs()).max(1.0);
        let mut free = vec![(x0, x1)];
        for y in ys {
            let off = y0 - y;
            let off = if off > 0.0 { off } else { (y - y1).max(0.0) };
            let shrink = (d * d - off * off).max(0.0).sqrt();
            let at_corner = ends.get(ends.partition_point(|&e| e < y - eps)).is_some_and(|&e| e <= y + eps);
            let inside = if !at_corner {
                inside_at(&near, y, false)
            } else {
                match (y < hi, y > lo) {
                    (true, true) => intersect(&inside_at(&near, y, false), &inside_at(&near, y, true)),
                    (true, false) => inside_at(&near, y, false),
                    (false, true) => inside_at(&near, y, true),
                    (false, false) => union(&inside_at(&near, y, false), &inside_at(&near, y, true)),
                }
            };
            let row: Vec<(f64, f64)> = inside.into_iter().map(|(a, b)| (a + shrink, b - shrink)).filter(|(a, b)| b > a).collect();
            free = intersect(&free, &row);
            if free.is_empty() {
                break;
            }
        }
        free
    }
}

/// Inside intervals of the scanline at `y` through `edges` (non-zero winding, as the frame is
/// filled). At a corner's height they are the inside just below it, or just above it when `above`.
fn inside_at(edges: &[(Point, Point)], y: f64, above: bool) -> Vec<(f64, f64)> {
    let mut xs: Vec<(f64, i32)> = Vec::new();
    for &(a, b) in edges {
        let crosses = if above { (a.y < y) != (b.y < y) } else { (a.y <= y) != (b.y <= y) };
        if crosses {
            let t = (y - a.y) / (b.y - a.y);
            let x = a.x + t * (b.x - a.x);
            if x.is_finite() {
                xs.push((x, if b.y > a.y { 1 } else { -1 }));
            }
        }
    }
    xs.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut out = Vec::new();
    let mut wind = 0;
    let mut start = 0.0;
    for (x, w) in xs {
        let was = wind != 0;
        wind += w;
        match (was, wind != 0) {
            (false, true) => start = x,
            (true, false) if x > start => out.push((start, x)),
            _ => {}
        }
    }
    out
}

/// Intersection of two sorted lists of disjoint intervals.
fn intersect(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while let (Some(&(a0, a1)), Some(&(b0, b1))) = (a.get(i), b.get(j)) {
        let (s, e) = (a0.max(b0), a1.min(b1));
        if e > s {
            out.push((s, e));
        }
        if a1 < b1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Union of two sorted lists of disjoint intervals, sorted and with overlapping ones merged.
fn union(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut all: Vec<(f64, f64)> = a.iter().chain(b).copied().collect();
    all.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(all.len());
    for (s, e) in all {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

/// The closed subpaths of `bp` as straight edges (each subpath closed back to its start), and
/// whether flattening stopped at the edge limit.
fn flatten_closed(bp: &BezPath, tol: f64) -> (Vec<(Point, Point)>, bool) {
    let mut edges = Vec::new();
    let mut sub: Vec<Point> = Vec::new();
    let mut closed = false;
    let finish = |sub: &mut Vec<Point>, closed: bool, edges: &mut Vec<(Point, Point)>| {
        if closed && sub.len() >= 3 {
            for w in sub.windows(2) {
                edges.push((w[0], w[1]));
            }
            if let (Some(&l), Some(&f)) = (sub.last(), sub.first()) {
                edges.push((l, f));
            }
        }
        sub.clear();
    };
    let mut over = false;
    designcraft_geom::kurbo::flatten(bp.iter(), tol, |el| {
        if over {
            return;
        }
        match el {
            PathEl::MoveTo(p) => {
                finish(&mut sub, closed, &mut edges);
                closed = false;
                sub.push(p);
            }
            PathEl::LineTo(p) => sub.push(p),
            PathEl::ClosePath => closed = true,
            _ => {}
        }
        if sub.len() + edges.len() > MAX_EDGES * 4 {
            over = true;
        }
    });
    finish(&mut sub, closed, &mut edges);
    (edges, over)
}
