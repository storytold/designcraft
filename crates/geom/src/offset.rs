//! 2D contour clipping and outward offset for text-wrap boundary visualization.

use std::collections::HashMap;

use kurbo::{BezPath, PathEl, Point, Stroke, StrokeOpts, Vec2};

/// Maximum input elements across `path` and each clip before falling back to a bounding box.
const MAX_INPUT_ELEMENTS: usize = 8192;
/// Maximum flattened vertices per path.
const MAX_FLAT_POINTS: usize = 16384;
/// Largest coordinate magnitude or extent flattened without losing sub-point precision or overflowing grid keys.
const MAX_EXTENT: f64 = 1e12;
/// Cap on candidate segment-pair intersection tests in `extract_boundary`.
const MAX_INTERSECTION_TESTS: usize = 500_000;
/// Cap on emitted boundary segments.
const MAX_OUTPUT_SEGMENTS: usize = 32768;
/// Number of horizontal strips in `Region`'s spatial index.
const STRIP_COUNT: usize = 64;

/// Outer boundary polylines of `path`, optionally clipped to each `(clip_path, even_odd)` in
/// `clips`, then expanded outward by `offset` (>= 0) in the same coordinate space.
///
/// Closed contours end with their first point repeated (`poly.len() >= 4`).
/// Returns `None` when the input is non-finite, empty, or exceeds complexity bounds (callers
/// fall back to an expanded bounding box).
pub fn outline(path: &BezPath, clips: &[(&BezPath, bool)], offset: f64) -> Option<Vec<Vec<Point>>> {
    if !offset.is_finite() {
        return None;
    }
    let d = offset.max(0.0);
    if d > MAX_EXTENT {
        return None;
    }
    let path_ext = path_extent(path)?;
    if !(path_ext + 2.0 * d).is_finite() {
        return None;
    }
    let mut extent = path_ext;
    let mut clip_exts = Vec::with_capacity(clips.len());
    for &(clip, _) in clips {
        let ext = path_extent(clip)?;
        extent = extent.max(ext);
        clip_exts.push(ext);
    }
    let scale = extent.max(d).max(1.0);
    let tol = (path_ext.max(d).max(1.0) * 2e-4).max(0.25);

    let mut subpaths = flatten_subpaths(path, tol)?;
    if subpaths.is_empty() {
        return None;
    }

    if clips.is_empty() && d <= 1e-6 {
        return Some(
            subpaths
                .into_iter()
                .map(|(mut pts, closed)| {
                    if closed && let Some(&first) = pts.first() {
                        pts.push(first);
                    }
                    pts
                })
                .collect(),
        );
    }

    if !clips.is_empty() {
        let mut regions = Vec::with_capacity(1 + clips.len());
        regions.push(Region::from_subpaths(&subpaths, false));
        let mut all_edges = regions.first().map(|r| r.edges.clone()).unwrap_or_default();
        for (&(clip, even_odd), &c_ext) in clips.iter().zip(&clip_exts) {
            let c_tol = (c_ext.max(1.0) * 2e-4).max(0.25);
            let c_subs = flatten_subpaths(clip, c_tol)?;
            let r = Region::from_subpaths(&c_subs, even_odd);
            all_edges.extend(r.edges.iter().copied());
            regions.push(r);
        }
        let clipped = extract_boundary(&all_edges, |pt| regions.iter().all(|r| r.contains(pt)), scale, 0.0)?;
        if clipped.is_empty() {
            return Some(Vec::new());
        }
        if d <= 1e-6 {
            return Some(clipped);
        }
        subpaths = clipped
            .into_iter()
            .filter_map(|mut pts| {
                if pts.len() >= 2 && pts.first().zip(pts.last()).is_some_and(|(a, b)| (*a - *b).hypot2() <= 1e-18) {
                    pts.pop();
                }
                (pts.len() >= 2).then_some((pts, true))
            })
            .collect();
        if subpaths.is_empty() {
            return Some(Vec::new());
        }
    }

    // Stroking the flattened straight-segment path avoids cubic-offset cusps and swallowtails.
    let mut flat_bp = BezPath::new();
    for (pts, closed) in &subpaths {
        let Some((&first, rest)) = pts.split_first() else { continue };
        flat_bp.move_to(first);
        for &p in rest {
            flat_bp.line_to(p);
        }
        if *closed {
            flat_bp.close_path();
        }
    }

    let stroke = Stroke::new(2.0 * d).with_join(kurbo::Join::Miter).with_miter_limit(2.0).with_caps(kurbo::Cap::Round);
    let ribbon_bp = kurbo::stroke(flat_bp.iter(), &stroke, &StrokeOpts::default(), tol);
    let ribbon_subs = flatten_subpaths(&ribbon_bp, tol)?;
    let ribbon = Region::from_subpaths(&ribbon_subs, false);

    let closed_subs: Vec<(Vec<Point>, bool)> = subpaths.into_iter().filter(|(pts, closed)| *closed && pts.len() >= 3).collect();
    let src_closed = Region::from_subpaths(&closed_subs, false);

    extract_boundary(&ribbon.edges, |pt| src_closed.contains(pt) || ribbon.contains(pt), scale, d)
}

/// Checks element count and finite bounds, returning the larger of extent and coordinate magnitude.
fn path_extent(bp: &BezPath) -> Option<f64> {
    if bp.elements().len() > MAX_INPUT_ELEMENTS {
        return None;
    }
    let mut lo = Point::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut any = false;
    let mut visit = |p: Point| -> bool {
        if !p.x.is_finite() || !p.y.is_finite() {
            return false;
        }
        any = true;
        lo.x = lo.x.min(p.x);
        lo.y = lo.y.min(p.y);
        hi.x = hi.x.max(p.x);
        hi.y = hi.y.max(p.y);
        true
    };
    for &el in bp.elements() {
        let ok = match el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => visit(p),
            PathEl::QuadTo(a, b) => visit(a) && visit(b),
            PathEl::CurveTo(a, b, c) => visit(a) && visit(b) && visit(c),
            PathEl::ClosePath => true,
        };
        if !ok {
            return None;
        }
    }
    if !any {
        return Some(0.0);
    }
    let ext = (hi.x - lo.x).max(hi.y - lo.y);
    let max_abs = lo.x.abs().max(hi.x.abs()).max(lo.y.abs()).max(hi.y.abs());
    let bound = ext.max(max_abs);
    (bound.is_finite() && bound <= MAX_EXTENT).then_some(ext)
}

/// Flattens `bp` into `(vertices, closed)` subpaths, bounded by [`MAX_FLAT_POINTS`].
fn flatten_subpaths(bp: &BezPath, tol: f64) -> Option<Vec<(Vec<Point>, bool)>> {
    let mut out: Vec<(Vec<Point>, bool)> = Vec::new();
    let mut cur: Vec<Point> = Vec::new();
    let mut closed = false;
    let mut count = 0usize;
    let mut too_many = false;

    kurbo::flatten(bp.elements().iter().copied(), tol, |el| {
        if too_many {
            return;
        }
        match el {
            PathEl::MoveTo(p) => {
                if !cur.is_empty() {
                    if closed && cur.len() > 1 && cur.first().zip(cur.last()).is_some_and(|(a, b)| (*a - *b).hypot2() <= 1e-18) {
                        cur.pop();
                    }
                    if cur.len() >= 2 {
                        out.push((std::mem::take(&mut cur), closed));
                    } else {
                        cur.clear();
                    }
                }
                closed = false;
                count += 1;
                if count > MAX_FLAT_POINTS || !p.x.is_finite() || !p.y.is_finite() {
                    too_many = true;
                    return;
                }
                cur.push(p);
            }
            PathEl::LineTo(p) => {
                if !p.x.is_finite() || !p.y.is_finite() {
                    too_many = true;
                    return;
                }
                if cur.last().is_none_or(|prev| (*prev - p).hypot2() > 1e-18) {
                    count += 1;
                    if count > MAX_FLAT_POINTS {
                        too_many = true;
                        return;
                    }
                    cur.push(p);
                }
            }
            PathEl::ClosePath => {
                closed = true;
            }
            _ => {}
        }
    });

    if too_many {
        return None;
    }
    if !cur.is_empty() {
        if closed && cur.len() > 1 && cur.first().zip(cur.last()).is_some_and(|(a, b)| (*a - *b).hypot2() <= 1e-18) {
            cur.pop();
        }
        if cur.len() >= 2 {
            out.push((cur, closed));
        }
    }
    Some(out)
}

struct Region {
    edges: Vec<(Point, Point)>,
    even_odd: bool,
    min_y: f64,
    max_y: f64,
    strips: Vec<Vec<usize>>,
}

impl Region {
    fn from_subpaths(subpaths: &[(Vec<Point>, bool)], even_odd: bool) -> Self {
        let mut edges = Vec::new();
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for (pts, _) in subpaths {
            let Some(&last) = pts.last() else { continue };
            let mut a = last;
            for &b in pts {
                if (b - a).hypot2() > 1e-18 {
                    min_y = min_y.min(a.y.min(b.y));
                    max_y = max_y.max(a.y.max(b.y));
                    edges.push((a, b));
                }
                a = b;
            }
        }
        let mut strips = Vec::new();
        if edges.len() > STRIP_COUNT && max_y > min_y {
            strips = vec![Vec::new(); STRIP_COUNT];
            let span = max_y - min_y;
            for (idx, &(a, b)) in edges.iter().enumerate() {
                if a.y == b.y {
                    continue;
                }
                let lo = a.y.min(b.y);
                let hi = a.y.max(b.y);
                let b0 = (((lo - min_y) / span) * STRIP_COUNT as f64).floor().clamp(0.0, (STRIP_COUNT - 1) as f64) as usize;
                let b1 = (((hi - min_y) / span) * STRIP_COUNT as f64).floor().clamp(0.0, (STRIP_COUNT - 1) as f64) as usize;
                for bucket in strips.get_mut(b0..=b1).into_iter().flatten() {
                    bucket.push(idx);
                }
            }
        }
        Region { edges, even_odd, min_y, max_y, strips }
    }

    fn contains(&self, pt: Point) -> bool {
        if self.edges.is_empty() || pt.y < self.min_y || pt.y >= self.max_y {
            return false;
        }
        let mut winding = 0i32;
        if self.strips.is_empty() {
            for &(a, b) in &self.edges {
                winding += edge_crossing(a, b, pt);
            }
        } else {
            let span = self.max_y - self.min_y;
            let bi = (((pt.y - self.min_y) / span) * STRIP_COUNT as f64).floor().clamp(0.0, (STRIP_COUNT - 1) as f64) as usize;
            let Some(bucket) = self.strips.get(bi) else { return false };
            for &idx in bucket {
                if let Some(&(a, b)) = self.edges.get(idx) {
                    winding += edge_crossing(a, b, pt);
                }
            }
        }
        if self.even_odd { winding % 2 != 0 } else { winding != 0 }
    }
}

fn edge_crossing(a: Point, b: Point, pt: Point) -> i32 {
    if (a.y <= pt.y && pt.y < b.y) || (b.y <= pt.y && pt.y < a.y) {
        let x = a.x + (pt.y - a.y) / (b.y - a.y) * (b.x - a.x);
        if x > pt.x {
            return if b.y > a.y { 1 } else { -1 };
        }
    }
    0
}

#[derive(Clone, Copy)]
struct Seg {
    a: Point,
    b: Point,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

fn extract_boundary(edges: &[(Point, Point)], inside: impl Fn(Point) -> bool, scale: f64, offset_hint: f64) -> Option<Vec<Vec<Point>>> {
    let seg_eps = (scale * 1e-7).clamp(1e-7, 1e-4);
    let split_eps = seg_eps;
    let mut segs: Vec<Seg> = edges
        .iter()
        .copied()
        .filter(|&(a, b)| (b - a).hypot() > seg_eps)
        .map(|(a, b)| Seg { a, b, min_x: a.x.min(b.x), max_x: a.x.max(b.x), min_y: a.y.min(b.y), max_y: a.y.max(b.y) })
        .collect();
    if segs.is_empty() {
        return Some(Vec::new());
    }
    segs.sort_by(|u, v| u.min_x.total_cmp(&v.min_x));

    let mut splits: Vec<Vec<f64>> = vec![Vec::new(); segs.len()];
    let mut tests = 0usize;
    for i in 0..segs.len() {
        let Some(&si) = segs.get(i) else { break };
        for j in (i + 1)..segs.len() {
            let Some(&sj) = segs.get(j) else { break };
            if sj.min_x > si.max_x + split_eps {
                break;
            }
            if sj.max_y < si.min_y - split_eps || sj.min_y > si.max_y + split_eps {
                continue;
            }
            tests += 1;
            if tests > MAX_INTERSECTION_TESTS {
                return None;
            }
            split_pair(si, sj, split_eps, i, j, &mut splits);
        }
    }

    let cell = (scale * 1e-5).clamp(1e-5, 1e-2);
    let snap_tol = (scale * 1e-6).clamp(1e-6, 1e-3);
    let mut directed: Vec<(Point, Point)> = Vec::new();
    let mut dedup_grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();

    for (idx, &seg) in segs.iter().enumerate() {
        let mut ts = Vec::with_capacity(splits.get(idx).map_or(0, Vec::len) + 2);
        ts.push(0.0);
        if let Some(extra) = splits.get(idx) {
            ts.extend_from_slice(extra);
        }
        ts.push(1.0);
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|u, v| (*u - *v).abs() < 1e-11);

        let dir = seg.b - seg.a;
        for w in ts.windows(2) {
            let Some(&[t0, t1]) = w.get(0..2) else { continue };
            let p = seg.a + dir * t0;
            let q = seg.a + dir * t1;
            let d = q - p;
            let len = d.hypot();
            if len <= seg_eps || !len.is_finite() {
                continue;
            }
            let left = Vec2::new(-d.y / len, d.x / len);
            let mut step = (scale * 1e-5).clamp(1e-6, 1e-3);
            if offset_hint > 0.0 {
                step = step.min(offset_hint * 0.05);
            }
            let coord_mag = p.x.abs().max(p.y.abs()).max(q.x.abs()).max(q.y.abs()).max(1.0);
            let min_step = (coord_mag * 1e-11).max(1e-7);
            step = step.min(len * 0.1).max(min_step);
            let mid = p.lerp(q, 0.5);
            let in_l = inside(mid + left * step);
            let in_r = inside(mid - left * step);
            if in_l == in_r {
                continue;
            }
            let oriented = if in_l && !in_r { (p, q) } else { (q, p) };
            if !has_nearby_segment(&directed, &dedup_grid, oriented, cell, snap_tol) {
                if directed.len() >= MAX_OUTPUT_SEGMENTS {
                    return None;
                }
                let new_idx = directed.len();
                directed.push(oriented);
                dedup_grid.entry(grid_key(oriented.0, cell)).or_default().push(new_idx);
            }
        }
    }

    Some(chain_segments(&directed, cell))
}

fn split_pair(si: Seg, sj: Seg, split_eps: f64, i: usize, j: usize, splits: &mut [Vec<f64>]) {
    let r = si.b - si.a;
    let s = sj.b - sj.a;
    let r_len2 = r.hypot2();
    let s_len2 = s.hypot2();
    let len_prod = (r_len2 * s_len2).sqrt();
    if !len_prod.is_finite() || len_prod <= 0.0 {
        return;
    }
    let denom = r.cross(s);
    let w = sj.a - si.a;
    if denom.abs() > 1e-9 * len_prod {
        let t = w.cross(s) / denom;
        let u = w.cross(r) / denom;
        let eps_t = (split_eps / r_len2.sqrt()).clamp(1e-12, 1e-4);
        let eps_u = (split_eps / s_len2.sqrt()).clamp(1e-12, 1e-4);
        if (-eps_t..=1.0 + eps_t).contains(&t) && (-eps_u..=1.0 + eps_u).contains(&u) {
            let tc = t.clamp(0.0, 1.0);
            let uc = u.clamp(0.0, 1.0);
            if (1e-9..1.0 - 1e-9).contains(&tc)
                && let Some(vi) = splits.get_mut(i)
            {
                vi.push(tc);
            }
            if (1e-9..1.0 - 1e-9).contains(&uc)
                && let Some(vj) = splits.get_mut(j)
            {
                vj.push(uc);
            }
        }
    } else if w.cross(r).abs() <= split_eps * r_len2.sqrt() {
        let t_c = w.dot(r) / r_len2;
        let t_d = (sj.b - si.a).dot(r) / r_len2;
        for t in [t_c, t_d] {
            if (1e-9..1.0 - 1e-9).contains(&t)
                && let Some(vi) = splits.get_mut(i)
            {
                vi.push(t);
            }
        }
        let u_a = (-w).dot(s) / s_len2;
        let u_b = (si.b - sj.a).dot(s) / s_len2;
        for u in [u_a, u_b] {
            if (1e-9..1.0 - 1e-9).contains(&u)
                && let Some(vj) = splits.get_mut(j)
            {
                vj.push(u);
            }
        }
    }
}

fn grid_key(p: Point, cell: f64) -> (i64, i64) {
    ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64)
}

fn has_nearby_segment(directed: &[(Point, Point)], grid: &HashMap<(i64, i64), Vec<usize>>, seg: (Point, Point), cell: f64, tol: f64) -> bool {
    let (gx, gy) = grid_key(seg.0, cell);
    let tol2 = tol * tol;
    for dx in -1..=1 {
        for dy in -1..=1 {
            let Some(bucket) = grid.get(&(gx.saturating_add(dx), gy.saturating_add(dy))) else { continue };
            for &idx in bucket {
                if let Some(&(a, b)) = directed.get(idx)
                    && (a - seg.0).hypot2() <= tol2
                    && (b - seg.1).hypot2() <= tol2
                {
                    return true;
                }
            }
        }
    }
    false
}

fn chain_segments(directed: &[(Point, Point)], cell: f64) -> Vec<Vec<Point>> {
    if directed.is_empty() {
        return Vec::new();
    }
    let mut buckets: HashMap<(i64, i64), Vec<usize>> = HashMap::with_capacity(directed.len());
    for (idx, &(start, _)) in directed.iter().enumerate() {
        buckets.entry(grid_key(start, cell)).or_default().push(idx);
    }

    let mut used = vec![false; directed.len()];
    let mut rings = Vec::new();
    let cell2 = cell * cell;

    for start_idx in 0..directed.len() {
        if used.get(start_idx).copied().unwrap_or(true) {
            continue;
        }
        let Some(&(first_pt, mut cur_end)) = directed.get(start_idx) else { continue };
        if let Some(u) = used.get_mut(start_idx) {
            *u = true;
        }
        let mut ring = vec![first_pt, cur_end];

        for _ in 0..directed.len() {
            if ring.len() >= 4 && (cur_end - first_pt).hypot2() <= 1e-14 {
                break;
            }
            let (gx, gy) = grid_key(cur_end, cell);
            let mut best: Option<(usize, f64)> = None;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let Some(bucket) = buckets.get(&(gx.saturating_add(dx), gy.saturating_add(dy))) else { continue };
                    for &cand_idx in bucket {
                        if used.get(cand_idx).copied().unwrap_or(true) {
                            continue;
                        }
                        let Some(&(cand_start, _)) = directed.get(cand_idx) else { continue };
                        let d2 = (cand_start - cur_end).hypot2();
                        if d2 <= cell2 && best.is_none_or(|(_, best_d2)| d2 < best_d2) {
                            best = Some((cand_idx, d2));
                        }
                    }
                }
            }
            let Some((next_idx, _)) = best else { break };
            if let Some(u) = used.get_mut(next_idx) {
                *u = true;
            }
            let Some(&(_, next_end)) = directed.get(next_idx) else { break };
            if (next_end - cur_end).hypot2() > 1e-18 {
                ring.push(next_end);
                cur_end = next_end;
            }
        }

        if ring.len() >= 3 && (cur_end - first_pt).hypot2() <= 4.0 * cell2 {
            if (cur_end - first_pt).hypot2() <= 1e-12 {
                if let Some(last) = ring.last_mut() {
                    *last = first_pt;
                }
            } else {
                ring.push(first_pt);
            }
        }
        if ring.len() >= 4 {
            rings.push(ring);
        }
    }
    rings
}

#[cfg(test)]
mod tests {
    use kurbo::{Affine, Rect, Shape};

    use super::*;

    fn bounds_of(rings: &[Vec<Point>]) -> Option<Rect> {
        let mut pts = rings.iter().flatten();
        let &p0 = pts.next()?;
        Some(pts.fold(Rect::from_points(p0, p0), |r, &p| r.union_pt(p)))
    }

    fn point_in_ring(ring: &[Point], pt: Point) -> bool {
        let mut winding = 0i32;
        for w in ring.windows(2) {
            if let [a, b] = w {
                winding += edge_crossing(*a, *b, pt);
            }
        }
        winding != 0
    }

    #[test]
    fn rectangle_offset_expands_all_sides_with_miter_corners() {
        let rect = Rect::new(100.0, 100.0, 200.0, 160.0).to_path(0.1);
        let rings = outline(&rect, &[], 10.0).unwrap();
        assert_eq!(rings.len(), 1);
        let r = &rings[0];
        assert_eq!(r.first(), r.last(), "closed ring");
        let b = bounds_of(&rings).unwrap();
        assert!((b.x0 - 90.0).abs() < 0.05 && (b.y0 - 90.0).abs() < 0.05 && (b.x1 - 210.0).abs() < 0.05 && (b.y1 - 170.0).abs() < 0.05, "{b:?}");
        // Sharp miter corners reach all four corners of the expanded box.
        assert!(r.iter().any(|p| (*p - Point::new(90.0, 90.0)).hypot() < 0.1));
        assert!(r.iter().any(|p| (*p - Point::new(210.0, 170.0)).hypot() < 0.1));
    }

    #[test]
    fn rotated_rectangle_stays_rotated_when_offset() {
        let center = Point::new(150.0, 150.0);
        let rect = Affine::rotate_about(std::f64::consts::FRAC_PI_4, center) * Rect::new(100.0, 100.0, 200.0, 200.0).to_path(0.1);
        let rings = outline(&rect, &[], 10.0).unwrap();
        assert_eq!(rings.len(), 1);
        let b = bounds_of(&rings).unwrap();
        let orig_b = rect.bounding_box();
        let expand = 10.0 * std::f64::consts::SQRT_2;
        assert!(((orig_b.x0 - b.x0) - expand).abs() < 0.25, "rotated expansion: {b:?} vs {orig_b:?}");
        assert!(((b.x1 - orig_b.x1) - expand).abs() < 0.25, "rotated expansion: {b:?} vs {orig_b:?}");
    }

    #[test]
    fn circle_offset_keeps_only_outer_ring() {
        let c = Point::new(200.0, 200.0);
        let circle = kurbo::Circle::new(c, 40.0).to_path(0.1);
        let rings = outline(&circle, &[], 12.0).unwrap();
        assert_eq!(rings.len(), 1);
        for &p in &rings[0] {
            let r = (p - c).hypot();
            assert!((r - 52.0).abs() < 0.5, "expected radius ~52, got {r}");
        }
    }

    #[test]
    fn concave_l_shape_and_star_preserve_concavity_without_inner_loops() {
        let mut l = BezPath::new();
        l.move_to((0.0, 0.0));
        l.line_to((100.0, 0.0));
        l.line_to((100.0, 40.0));
        l.line_to((40.0, 40.0));
        l.line_to((40.0, 100.0));
        l.line_to((0.0, 100.0));
        l.close_path();
        let rings = outline(&l, &[], 8.0).unwrap();
        assert_eq!(rings.len(), 1, "L-shape offset should be 1 outer ring: {rings:?}");
        // Concave bay at (80, 80) stays outside the offset outline (whereas a bounding box covers it).
        assert!(!point_in_ring(&rings[0], Point::new(80.0, 80.0)), "concavity preserved");
        // Reflex corner expands out to (48, 48).
        assert!(point_in_ring(&rings[0], Point::new(45.0, 45.0)));

        // 5-pointed star.
        let mut star = BezPath::new();
        let center = Point::new(100.0, 100.0);
        for i in 0..10 {
            let r = if i % 2 == 0 { 60.0 } else { 24.0 };
            let a = std::f64::consts::TAU * (i as f64) / 10.0 - std::f64::consts::FRAC_PI_2;
            let p = Point::new(center.x + r * a.cos(), center.y + r * a.sin());
            if i == 0 {
                star.move_to(p);
            } else {
                star.line_to(p);
            }
        }
        star.close_path();
        let star_rings = outline(&star, &[], 8.0).unwrap();
        assert_eq!(star_rings.len(), 1, "star offset should be 1 ring: {}", star_rings.len());
        let b = bounds_of(&star_rings).unwrap();
        assert!(b.x0 < 42.0 && b.y0 < 39.0 && b.x1 > 158.0 && b.y1 > 150.0, "star bounds: {b:?}");
        // Concave bay between top and upper-right star tips stays outside the offset star.
        assert!(!point_in_ring(&star_rings[0], Point::new(142.0, 48.0)));
    }

    #[test]
    fn narrow_u_shape_merges_gap_when_offset_exceeds_half_gap() {
        // Two arms x=[0..20] and x=[30..50] connected at y=[40..60], gap width = 10.
        let mut u = BezPath::new();
        u.move_to((0.0, 0.0));
        u.line_to((20.0, 0.0));
        u.line_to((20.0, 40.0));
        u.line_to((30.0, 40.0));
        u.line_to((30.0, 0.0));
        u.line_to((50.0, 0.0));
        u.line_to((50.0, 60.0));
        u.line_to((0.0, 60.0));
        u.close_path();
        let rings = outline(&u, &[], 8.0).unwrap();
        assert_eq!(rings.len(), 1, "merged U-gap leaves 1 loop without inner self-intersection");
        assert!(point_in_ring(&rings[0], Point::new(25.0, 20.0)), "gap filled by 8pt offset");
    }

    #[test]
    fn donut_shrinks_hole_and_closes_when_offset_fills_it() {
        let mut donut = BezPath::new();
        // Outer CW (in y-down): (0,0) -> (100,0) -> (100,100) -> (0,100)
        donut.move_to((0.0, 0.0));
        donut.line_to((100.0, 0.0));
        donut.line_to((100.0, 100.0));
        donut.line_to((0.0, 100.0));
        donut.close_path();
        // Inner CCW hole: (30,30) -> (30,70) -> (70,70) -> (70,30)
        donut.move_to((30.0, 30.0));
        donut.line_to((30.0, 70.0));
        donut.line_to((70.0, 70.0));
        donut.line_to((70.0, 30.0));
        donut.close_path();

        let small = outline(&donut, &[], 5.0).unwrap();
        assert_eq!(small.len(), 2, "outer expanded + shrunk hole: {small:?}");
        let winding_all = |rings: &[Vec<Point>], pt: Point| -> i32 {
            rings.iter().flat_map(|r| r.windows(2)).filter_map(|w| if let [a, b] = w { Some(edge_crossing(*a, *b, pt)) } else { None }).sum()
        };
        assert_eq!(winding_all(&small, Point::new(50.0, 50.0)), 0, "center remains a hole");
        assert_ne!(winding_all(&small, Point::new(15.0, 50.0)), 0, "body remains filled");
        let b0 = bounds_of(&small[0..1]).unwrap();
        let b1 = bounds_of(&small[1..2]).unwrap();
        let (outer, inner) = if b0.width() > b1.width() { (b0, b1) } else { (b1, b0) };
        assert!((outer.x0 + 5.0).abs() < 0.1 && (outer.x1 - 105.0).abs() < 0.1, "{outer:?}");
        assert!((inner.x0 - 35.0).abs() < 0.1 && (inner.x1 - 65.0).abs() < 0.1, "{inner:?}");

        let large = outline(&donut, &[], 25.0).unwrap();
        assert_eq!(large.len(), 1, "hole closed when offset > 20: {large:?}");
    }

    #[test]
    fn open_line_produces_capsule_outline() {
        let mut line = BezPath::new();
        line.move_to((20.0, 50.0));
        line.line_to((120.0, 50.0));
        let rings = outline(&line, &[], 6.0).unwrap();
        assert_eq!(rings.len(), 1);
        let b = bounds_of(&rings).unwrap();
        assert!((b.x0 - 14.0).abs() < 0.25 && (b.x1 - 126.0).abs() < 0.25, "{b:?}");
        assert!((b.y0 - 44.0).abs() < 0.25 && (b.y1 - 56.0).abs() < 0.25, "{b:?}");
    }

    #[test]
    fn clipping_applies_before_offset_including_even_odd_and_disjoint() {
        let shape = Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1);
        let clip = Rect::new(20.0, 30.0, 80.0, 90.0).to_path(0.1);
        let rings = outline(&shape, &[(&clip, false)], 5.0).unwrap();
        assert_eq!(rings.len(), 1);
        let b = bounds_of(&rings).unwrap();
        assert!((b.x0 - 15.0).abs() < 0.1 && (b.y0 - 25.0).abs() < 0.1 && (b.x1 - 85.0).abs() < 0.1 && (b.y1 - 95.0).abs() < 0.1, "{b:?}");

        // Inverted clip (outer box minus inner cutout, even_odd = true).
        let mut inv_clip = Rect::new(-10.0, -10.0, 110.0, 110.0).to_path(0.1);
        inv_clip.extend(Rect::new(25.0, 25.0, 75.0, 75.0).to_path(0.1).iter());
        let inv_rings = outline(&shape, &[(&inv_clip, true)], 5.0).unwrap();
        assert_eq!(inv_rings.len(), 2, "outer expanded + cutout shrunk: {inv_rings:?}");

        // Completely disjoint clip yields empty (not None).
        let far = Rect::new(200.0, 200.0, 300.0, 300.0).to_path(0.1);
        let empty = outline(&shape, &[(&far, false)], 5.0).unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn hostile_inputs_return_none_without_panicking() {
        let rect = Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1);
        assert!(outline(&rect, &[], f64::NAN).is_none());
        assert!(outline(&rect, &[], f64::INFINITY).is_none());
        assert!(outline(&BezPath::new(), &[], 5.0).is_none());

        let mut bad = BezPath::new();
        bad.move_to((0.0, 0.0));
        bad.line_to((f64::NAN, 10.0));
        assert!(outline(&bad, &[], 5.0).is_none());

        let mut huge = BezPath::new();
        huge.move_to((0.0, 0.0));
        huge.line_to((1e200, 0.0));
        huge.line_to((1e200, 10.0));
        huge.close_path();
        assert!(outline(&huge, &[], 5.0).is_none());

        let far_box = Rect::new(1e30, 1e30, 1e30 + 100.0, 1e30 + 100.0).to_path(0.1);
        assert!(outline(&far_box, &[], 5.0).is_none());
        assert!(outline(&rect, &[], 1e30).is_none());
    }
}
