//! 2D contour clipping and outward offset for text-wrap boundary visualization.

use std::collections::HashMap;

use kurbo::{BezPath, PathEl, Point, Stroke, StrokeOpts, Vec2};

/// Maximum input elements across `path` and each clip before falling back to a bounding box.
pub const MAX_INPUT_ELEMENTS: usize = 8192;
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

/// One boundary polyline produced by [`outline_parts`].
#[derive(Clone, Debug, PartialEq)]
pub struct Polyline {
    pub points: Vec<Point>,
    pub closed: bool,
}

/// Outer boundary polylines of `path`, optionally clipped to each `(clip_path, even_odd)` in
/// `clips`, then expanded outward by `offset` (>= 0) in the same coordinate space.
///
/// Closed contours end with their first point repeated (`poly.len() >= 4`).
/// Returns `None` when the input is non-finite, empty, or exceeds complexity bounds (callers
/// fall back to an expanded bounding box).
pub fn outline(path: &BezPath, clips: &[(&BezPath, bool)], offset: f64) -> Option<Vec<Vec<Point>>> {
    outline_parts(path, clips, offset).map(|parts| parts.into_iter().map(|p| p.points).collect())
}

/// Outer boundary [`Polyline`]s of `path`, preserving whether each zero-offset subpath is open or
/// closed so callers do not rely on endpoint coincidence.
pub fn outline_parts(path: &BezPath, clips: &[(&BezPath, bool)], offset: f64) -> Option<Vec<Polyline>> {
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

    let subpaths = flatten_subpaths(path, tol)?;
    if subpaths.is_empty() {
        return None;
    }
    let mut closed_subs: Vec<Vec<Point>> = Vec::new();
    let mut open_subs: Vec<Vec<Point>> = Vec::new();
    for (pts, closed) in subpaths {
        if closed && pts.len() >= 3 {
            closed_subs.push(pts);
        } else if pts.len() >= 2 {
            open_subs.push(pts);
        }
    }
    if closed_subs.is_empty() && open_subs.is_empty() {
        return None;
    }

    if !clips.is_empty() {
        let mut clip_regions = Vec::with_capacity(clips.len());
        for (&(clip, even_odd), &c_ext) in clips.iter().zip(&clip_exts) {
            let c_tol = (c_ext.max(1.0) * 2e-4).max(0.25);
            let c_subs = flatten_subpaths(clip, c_tol)?;
            let c_closed: Vec<Vec<Point>> = c_subs.into_iter().filter_map(|(pts, _)| (pts.len() >= 3).then_some(pts)).collect();
            clip_regions.push(Region::from_subpaths(&c_closed, even_odd));
        }

        let clipped_closed = if closed_subs.is_empty() {
            Vec::new()
        } else {
            let src_region = Region::from_subpaths(&closed_subs, false);
            let mut all_edges = src_region.edges.clone();
            for r in &clip_regions {
                all_edges.extend(r.edges.iter().copied());
            }
            let out = extract_boundary(&all_edges, |pt| src_region.contains(pt) && clip_regions.iter().all(|r| r.contains(pt)), scale, 0.0)?;
            if out.is_empty() && any_intersection_sample(&src_region, &clip_regions) {
                return None;
            }
            out
        };
        if !open_subs.is_empty() {
            open_subs = clip_open_subpaths(&open_subs, &clip_regions, scale)?;
        }
        if clipped_closed.is_empty() && open_subs.is_empty() {
            return Some(Vec::new());
        }
        if d <= 1e-6 {
            return Some(
                clipped_closed
                    .into_iter()
                    .map(|points| Polyline { points, closed: true })
                    .chain(open_subs.into_iter().map(|points| Polyline { points, closed: false }))
                    .collect(),
            );
        }
        closed_subs = clipped_closed
            .into_iter()
            .filter_map(|mut pts| {
                if pts.len() >= 2 && pts.first().zip(pts.last()).is_some_and(|(a, b)| (*a - *b).hypot2() <= 1e-18) {
                    pts.pop();
                }
                (pts.len() >= 3).then_some(pts)
            })
            .collect();
        if closed_subs.is_empty() && open_subs.is_empty() {
            return Some(Vec::new());
        }
    } else if d <= 1e-6 {
        if !closed_subs.is_empty() {
            let src_region = Region::from_subpaths(&closed_subs, false);
            let closed_rings = extract_boundary(&src_region.edges, |pt| src_region.contains(pt), scale, 0.0)?;
            return Some(
                closed_rings
                    .into_iter()
                    .map(|points| Polyline { points, closed: true })
                    .chain(open_subs.into_iter().map(|points| Polyline { points, closed: false }))
                    .collect(),
            );
        }
        return Some(open_subs.into_iter().map(|points| Polyline { points, closed: false }).collect());
    }

    // Stroking the flattened straight-segment path avoids cubic-offset cusps and swallowtails.
    let mut flat_bp = BezPath::new();
    for pts in &closed_subs {
        let Some((&first, rest)) = pts.split_first() else { continue };
        flat_bp.move_to(first);
        for &p in rest {
            flat_bp.line_to(p);
        }
        flat_bp.close_path();
    }
    for pts in &open_subs {
        let Some((&first, rest)) = pts.split_first() else { continue };
        flat_bp.move_to(first);
        for &p in rest {
            flat_bp.line_to(p);
        }
    }

    let stroke = Stroke::new(2.0 * d).with_join(kurbo::Join::Round).with_caps(kurbo::Cap::Round);
    let ribbon_bp = kurbo::stroke(flat_bp.iter(), &stroke, &StrokeOpts::default(), tol);
    let ribbon_subs: Vec<Vec<Point>> =
        flatten_subpaths(&ribbon_bp, tol)?.into_iter().filter_map(|(pts, _)| (pts.len() >= 3).then_some(pts)).collect();
    let ribbon = Region::from_subpaths(&ribbon_subs, false);

    let src_closed = Region::from_subpaths(&closed_subs, false);

    extract_boundary(&ribbon.edges, |pt| src_closed.contains(pt) || ribbon.contains(pt), scale, d)
        .map(|rings| rings.into_iter().map(|points| Polyline { points, closed: true }).collect())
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
    fn from_subpaths(rings: &[Vec<Point>], even_odd: bool) -> Self {
        let mut edges = Vec::new();
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for pts in rings {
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
            tests += 1;
            if tests > MAX_INTERSECTION_TESTS {
                return None;
            }
            if sj.max_y < si.min_y - split_eps || sj.min_y > si.max_y + split_eps {
                continue;
            }
            split_pair(si, sj, split_eps, i, j, &mut splits);
        }
    }

    let cell = (scale * 1e-5).clamp(1e-5, 1e-2);
    let snap_tol = (scale * 1e-6).clamp(1e-6, 1e-3);
    let mut directed: Vec<(Point, Point)> = Vec::new();
    let mut dedup_grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut saw_inside_short = false;
    let mut saw_unresolved = false;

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
            if !len.is_finite() {
                continue;
            }
            let min_step = min_probe_step(p, q);
            if len <= seg_eps {
                let mid = p.lerp(q, 0.5);
                if inside(mid)
                    || (len > 0.0 && {
                        let left = Vec2::new(-d.y / len, d.x / len);
                        inside(mid + left * min_step) || inside(mid - left * min_step)
                    })
                {
                    saw_inside_short = true;
                }
                continue;
            }
            let left = Vec2::new(-d.y / len, d.x / len);
            let mut step = probe_step(p, q, len, scale, offset_hint);
            let mid = p.lerp(q, 0.5);
            if min_step >= len * 0.5 {
                saw_unresolved = true;
            }
            let mut in_l = inside(mid + left * step);
            let mut in_r = inside(mid - left * step);
            while in_l == in_r && step > min_step {
                step = (step * 0.1).max(min_step);
                in_l = inside(mid + left * step);
                in_r = inside(mid - left * step);
            }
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

    let rings = chain_segments(&directed, cell)?;
    if rings.is_empty() && (!directed.is_empty() || saw_inside_short || saw_unresolved) {
        return None;
    }
    Some(rings)
}

fn any_intersection_sample(src: &Region, clips: &[Region]) -> bool {
    let hit = |pt: Point| src.contains(pt) && clips.iter().all(|r| r.contains(pt));
    src.edges.iter().chain(clips.iter().flat_map(|r| r.edges.iter())).any(|&(a, b)| hit(a) || hit(a.lerp(b, 0.5)))
}

fn min_probe_step(p: Point, q: Point) -> f64 {
    let coord_mag = p.x.abs().max(p.y.abs()).max(q.x.abs()).max(q.y.abs()).max(1.0);
    (coord_mag * (64.0 * f64::EPSILON)).max(1e-7)
}

fn probe_step(p: Point, q: Point, len: f64, scale: f64, offset_hint: f64) -> f64 {
    let mut step = (scale * 1e-5).clamp(1e-6, 1e-3);
    if offset_hint > 0.0 {
        step = step.min(offset_hint * 0.05);
    }
    step.min(len * 0.1).max(min_probe_step(p, q))
}

fn clip_open_subpaths(open_subs: &[Vec<Point>], clip_regions: &[Region], scale: f64) -> Option<Vec<Vec<Point>>> {
    if clip_regions.is_empty() {
        return Some(Vec::new());
    }
    let seg_eps = (scale * 1e-7).clamp(1e-7, 1e-4);
    let split_eps = seg_eps;
    let mut clip_segs: Vec<Seg> = clip_regions
        .iter()
        .flat_map(|r| r.edges.iter().copied())
        .filter(|&(a, b)| (b - a).hypot() > seg_eps)
        .map(|(a, b)| Seg { a, b, min_x: a.x.min(b.x), max_x: a.x.max(b.x), min_y: a.y.min(b.y), max_y: a.y.max(b.y) })
        .collect();
    if clip_segs.is_empty() {
        return Some(Vec::new());
    }
    clip_segs.sort_by(|u, v| u.min_x.total_cmp(&v.min_x));

    let mut out = Vec::new();
    let mut tests = 0usize;
    let mut scans = 0usize;
    let mut out_segs = 0usize;
    for pts in open_subs {
        let mut cur: Vec<Point> = Vec::new();
        for w in pts.windows(2) {
            let &[a, b] = w else { continue };
            if (b - a).hypot() <= seg_eps {
                continue;
            }
            let min_x = a.x.min(b.x);
            let max_x = a.x.max(b.x);
            let min_y = a.y.min(b.y);
            let max_y = a.y.max(b.y);
            let si = Seg { a, b, min_x, max_x, min_y, max_y };
            let mut ts = vec![0.0, 1.0];
            for &sj in &clip_segs {
                scans += 1;
                if scans > MAX_INTERSECTION_TESTS * 4 {
                    return None;
                }
                if sj.min_x > max_x + split_eps {
                    break;
                }
                if sj.max_x < min_x - split_eps || sj.max_y < min_y - split_eps || sj.min_y > max_y + split_eps {
                    continue;
                }
                tests += 1;
                if tests > MAX_INTERSECTION_TESTS {
                    return None;
                }
                segment_split_params(si, sj, split_eps, &mut ts, None);
            }
            ts.sort_by(f64::total_cmp);
            ts.dedup_by(|u, v| (*u - *v).abs() < 1e-11);

            let dir = b - a;
            for tw in ts.windows(2) {
                let Some(&[t0, t1]) = tw.get(0..2) else { continue };
                let p = a + dir * t0;
                let q = a + dir * t1;
                let d = q - p;
                let len = d.hypot();
                if len <= seg_eps || !len.is_finite() {
                    continue;
                }
                let left = Vec2::new(-d.y / len, d.x / len);
                let step = probe_step(p, q, len, scale, 0.0);
                let mid = p.lerp(q, 0.5);
                let kept = clip_regions.iter().all(|r| r.contains(mid))
                    || clip_regions.iter().all(|r| r.contains(mid + left * step))
                    || clip_regions.iter().all(|r| r.contains(mid - left * step));
                if kept {
                    out_segs += 1;
                    if out_segs > MAX_OUTPUT_SEGMENTS {
                        return None;
                    }
                    if cur.last().is_some_and(|&last| (last - p).hypot() <= seg_eps) {
                        cur.push(q);
                    } else {
                        if cur.len() >= 2 {
                            out.push(std::mem::take(&mut cur));
                        } else {
                            cur.clear();
                        }
                        cur.push(p);
                        cur.push(q);
                    }
                } else if cur.len() >= 2 {
                    out.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
            }
        }
        if cur.len() >= 2 {
            out.push(cur);
        }
    }
    Some(out)
}

fn split_pair(si: Seg, sj: Seg, split_eps: f64, i: usize, j: usize, splits: &mut [Vec<f64>]) {
    let mut ts_i = Vec::new();
    let mut ts_j = Vec::new();
    segment_split_params(si, sj, split_eps, &mut ts_i, Some(&mut ts_j));
    if !ts_i.is_empty()
        && let Some(vi) = splits.get_mut(i)
    {
        vi.extend_from_slice(&ts_i);
    }
    if !ts_j.is_empty()
        && let Some(vj) = splits.get_mut(j)
    {
        vj.extend_from_slice(&ts_j);
    }
}

fn segment_split_params(si: Seg, sj: Seg, split_eps: f64, ts_i: &mut Vec<f64>, mut ts_j: Option<&mut Vec<f64>>) {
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
            if (1e-9..1.0 - 1e-9).contains(&tc) {
                ts_i.push(tc);
            }
            if (1e-9..1.0 - 1e-9).contains(&uc)
                && let Some(vj) = ts_j.as_deref_mut()
            {
                vj.push(uc);
            }
        }
    } else if w.cross(r).abs() <= split_eps * r_len2.sqrt() {
        let t_c = w.dot(r) / r_len2;
        let t_d = (sj.b - si.a).dot(r) / r_len2;
        for t in [t_c, t_d] {
            if (1e-9..1.0 - 1e-9).contains(&t) {
                ts_i.push(t);
            }
        }
        if let Some(vj) = ts_j {
            let u_a = (-w).dot(s) / s_len2;
            let u_b = (si.b - sj.a).dot(s) / s_len2;
            for u in [u_a, u_b] {
                if (1e-9..1.0 - 1e-9).contains(&u) {
                    vj.push(u);
                }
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

fn chain_segments(directed: &[(Point, Point)], cell: f64) -> Option<Vec<Vec<Point>>> {
    if directed.is_empty() {
        return Some(Vec::new());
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
            if ring.len() >= 4 {
                rings.push(ring);
            }
        } else if ring.len() >= 4 {
            return None;
        }
    }
    Some(rings)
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
    fn rectangle_offset_expands_all_sides_with_round_corners() {
        let rect = Rect::new(100.0, 100.0, 200.0, 160.0).to_path(0.1);
        let rings = outline(&rect, &[], 10.0).unwrap();
        assert_eq!(rings.len(), 1);
        let r = &rings[0];
        assert_eq!(r.first(), r.last(), "closed ring");
        let b = bounds_of(&rings).unwrap();
        assert!((b.x0 - 90.0).abs() < 0.05 && (b.y0 - 90.0).abs() < 0.05 && (b.x1 - 210.0).abs() < 0.05 && (b.y1 - 170.0).abs() < 0.05, "{b:?}");
        // Straight sides expand by the full 10 pt offset while corners round with radius 10 pt.
        assert!(r.iter().any(|p| (*p - Point::new(90.0, 100.0)).hypot() < 0.25));
        assert!(r.iter().any(|p| (*p - Point::new(100.0, 90.0)).hypot() < 0.25));
        assert!(r.iter().any(|p| (*p - Point::new(210.0, 160.0)).hypot() < 0.25));
        assert!(point_in_ring(r, Point::new(90.5, 130.0)) && point_in_ring(r, Point::new(150.0, 90.5)));
        assert!(r.iter().any(|p| ((*p - Point::new(100.0, 100.0)).hypot() - 10.0).abs() < 0.25 && p.x < 98.0 && p.y < 98.0));
        assert!(!point_in_ring(r, Point::new(90.0, 90.0)), "sharp square corner stays outside round offset");
    }

    #[test]
    fn rotated_rectangle_stays_rotated_when_offset() {
        let center = Point::new(150.0, 150.0);
        let rot = Affine::rotate_about(std::f64::consts::FRAC_PI_4, center);
        let rect = rot * Rect::new(100.0, 100.0, 200.0, 200.0).to_path(0.1);
        let rings = outline(&rect, &[], 10.0).unwrap();
        assert_eq!(rings.len(), 1);
        let b = bounds_of(&rings).unwrap();
        let orig_b = rect.bounding_box();
        assert!(((orig_b.x0 - b.x0) - 10.0).abs() < 0.25, "rotated round expansion: {b:?} vs {orig_b:?}");
        assert!(((b.x1 - orig_b.x1) - 10.0).abs() < 0.25, "rotated round expansion: {b:?} vs {orig_b:?}");
        let mid = (rot * Point::new(100.0, 100.0)).lerp(rot * Point::new(200.0, 100.0), 0.5);
        let outward = (mid - center).normalize();
        assert!(point_in_ring(&rings[0], center + outward * 59.5));
        assert!(!point_in_ring(&rings[0], center + outward * 60.5));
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

        // Unclosed 3-vertex clip acts as a filled triangle (implicitly closed).
        let mut unclosed_tri = BezPath::new();
        unclosed_tri.move_to((20.0, 20.0));
        unclosed_tri.line_to((80.0, 20.0));
        unclosed_tri.line_to((20.0, 80.0));
        let tri_rings = outline(&shape, &[(&unclosed_tri, false)], 5.0).unwrap();
        assert_eq!(tri_rings.len(), 1);
        let tb = bounds_of(&tri_rings).unwrap();
        assert!((tb.x0 - 15.0).abs() < 0.25 && (tb.y0 - 15.0).abs() < 0.25 && tb.x1 < 95.0 && tb.y1 < 95.0, "{tb:?}");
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

    #[test]
    fn zero_offset_extracts_outer_boundary_for_overlapping_compound_and_preserves_single_rect() {
        let r0 = Rect::new(0.0, 0.0, 60.0, 60.0);
        let single = outline(&r0.to_path(0.1), &[], 0.0).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].first(), single[0].last());
        let b_single = bounds_of(&single).unwrap();
        assert!((b_single.x0 - 0.0).abs() < 1e-6 && (b_single.x1 - 60.0).abs() < 1e-6);

        let r1 = Rect::new(30.0, 20.0, 90.0, 80.0);
        let mut compound = r0.to_path(0.1);
        compound.extend(r1.to_path(0.1).iter());
        let rings = outline(&compound, &[], 0.0).unwrap();
        assert_eq!(rings.len(), 1, "overlapping rects yield single outer boundary: {rings:?}");
        let b = bounds_of(&rings).unwrap();
        assert!((b.x0 - 0.0).abs() < 1e-6 && (b.y0 - 0.0).abs() < 1e-6 && (b.x1 - 90.0).abs() < 1e-6 && (b.y1 - 80.0).abs() < 1e-6, "{b:?}");
        assert!(!point_in_ring(&rings[0], Point::new(10.0, 70.0)), "missing bottom-left corner must stay outside");
        assert!(!point_in_ring(&rings[0], Point::new(80.0, 10.0)), "missing top-right corner must stay outside");
        let in_union = |pt: Point| r0.contains(pt) || r1.contains(pt);
        for w in rings[0].windows(2) {
            let &[a, b] = w else { continue };
            let d = b - a;
            let len = d.hypot();
            assert!(len > 1e-6);
            let left = Vec2::new(-d.y / len, d.x / len);
            let mid = a.lerp(b, 0.5);
            assert_ne!(in_union(mid + left * 0.1), in_union(mid - left * 0.1), "segment must lie strictly on the union boundary: {w:?}");
        }
    }

    #[test]
    fn open_subpath_clipped_before_offset_preserves_capsule_and_trims_outside() {
        let clip = Rect::new(0.0, 0.0, 20.0, 100.0).to_path(0.1);

        let mut inside_line = BezPath::new();
        inside_line.move_to((10.0, 0.0));
        inside_line.line_to((10.0, 100.0));
        let capsule = outline(&inside_line, &[(&clip, false)], 3.0).unwrap();
        assert_eq!(capsule.len(), 1);
        let b = bounds_of(&capsule).unwrap();
        assert!((b.x0 - 7.0).abs() < 0.25 && (b.x1 - 13.0).abs() < 0.25 && (b.y0 + 3.0).abs() < 0.25 && (b.y1 - 103.0).abs() < 0.25, "{b:?}");
        let zero = outline(&inside_line, &[(&clip, false)], 0.0).unwrap();
        assert_eq!(zero, vec![vec![Point::new(10.0, 0.0), Point::new(10.0, 100.0)]]);

        let mut crossing_line = BezPath::new();
        crossing_line.move_to((10.0, -20.0));
        crossing_line.line_to((10.0, 120.0));
        let trimmed = outline(&crossing_line, &[(&clip, false)], 3.0).unwrap();
        assert_eq!(trimmed.len(), 1);
        let tb = bounds_of(&trimmed).unwrap();
        assert!((tb.y0 + 3.0).abs() < 0.25 && (tb.y1 - 103.0).abs() < 0.25, "{tb:?}");

        let mut outside_line = BezPath::new();
        outside_line.move_to((50.0, 0.0));
        outside_line.line_to((50.0, 100.0));
        assert!(outline(&outside_line, &[(&clip, false)], 3.0).unwrap().is_empty());
    }

    #[test]
    fn narrow_clipped_strip_is_preserved_and_never_treated_as_empty() {
        let shape = Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1);
        let strip_clip = Rect::new(99.9995, 0.0, 200.0, 100.0).to_path(0.1);
        let rings = outline(&shape, &[(&strip_clip, false)], 10.0).unwrap();
        assert_eq!(rings.len(), 1, "0.0005pt wide strip must survive pre-offset clipping: {rings:?}");
        let b = bounds_of(&rings).unwrap();
        assert!((b.x0 - 89.9995).abs() < 0.05 && (b.x1 - 110.0).abs() < 0.05 && (b.y0 + 10.0).abs() < 0.05 && (b.y1 - 110.0).abs() < 0.05, "{b:?}");

        let sub_eps_clip = Rect::new(99.9999999, 0.0, 200.0, 100.0).to_path(0.1);
        let sub_res = outline(&shape, &[(&sub_eps_clip, false)], 10.0);
        assert!(!matches!(sub_res, Some(ref v) if v.is_empty()), "sub-epsilon overlap must fall back (None), never claim empty");

        let disjoint = Rect::new(200.0, 200.0, 300.0, 300.0).to_path(0.1);
        assert!(outline(&shape, &[(&disjoint, false)], 10.0).unwrap().is_empty());
    }

    #[test]
    fn large_coordinate_unit_square_preserves_outline_and_subresolution_falls_back() {
        let unit = Rect::new(1e12 - 2.0, 0.0, 1e12 - 1.0, 1.0).to_path(0.1);
        let rings = outline(&unit, &[], 0.0).expect("1x1 square near 1e12 must resolve");
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].first(), rings[0].last());
        let b = rings[0].iter().fold(Rect::from_points(rings[0][0], rings[0][0]), |r, &p| r.union_pt(p));
        assert!((b.x0 - (1e12 - 2.0)).abs() <= 1e-3);
        assert!((b.y0 - 0.0).abs() <= 1e-3);
        assert!((b.x1 - (1e12 - 1.0)).abs() <= 1e-3);
        assert!((b.y1 - 1.0).abs() <= 1e-3);

        let sub = Rect::new(1e12 - 2.001, 0.0, 1e12 - 2.0, 0.001).to_path(0.1);
        let res = outline(&sub, &[], 0.0);
        assert!(res.is_none(), "sub-resolution shape at 1e12 must return None rather than empty: {res:?}");
    }

    #[test]
    fn stacked_disjoint_bars_hit_intersection_scan_cap() {
        let mut stacked = BezPath::new();
        for k in 0..600 {
            let y0 = f64::from(k) * 4.0;
            stacked.extend(Rect::new(0.0, y0, 100.0, y0 + 1.0).to_path(0.1).iter());
        }
        assert!(outline(&stacked, &[], 0.0).is_none());
    }

    #[test]
    fn outline_parts_distinguishes_open_loop_from_closed_polygon() {
        let mut open_loop = BezPath::new();
        open_loop.move_to((0.0, 0.0));
        open_loop.line_to((100.0, 0.0));
        open_loop.line_to((0.0, 100.0));
        open_loop.line_to((0.0, 0.0));
        let open_parts = outline_parts(&open_loop, &[], 0.0).expect("open loop resolves");
        assert_eq!(open_parts.len(), 1);
        assert!(!open_parts[0].closed);
        assert_eq!(open_parts[0].points.len(), 4);

        let mut closed_poly = open_loop.clone();
        closed_poly.close_path();
        let closed_parts = outline_parts(&closed_poly, &[], 0.0).expect("closed polygon resolves");
        assert_eq!(closed_parts.len(), 1);
        assert!(closed_parts[0].closed);
    }

    #[test]
    fn acute_corners_keep_full_offset_clearance_without_bevel_clipping() {
        let mut tri = BezPath::new();
        let apex = Point::new(150.0, 100.0);
        tri.move_to(apex);
        tri.line_to((165.0, 220.0));
        tri.line_to((135.0, 220.0));
        tri.close_path();

        let d = 12.0;
        let rings = outline(&tri, &[], d).expect("acute triangle offset resolves");
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].first(), rings[0].last());
        let b = bounds_of(&rings).unwrap();
        assert!(b.y0 <= apex.y - d + 0.25, "round corner at acute apex must reach full offset {d}: y0={}", b.y0);
        for &p in &rings[0] {
            if p.y <= apex.y {
                assert!((p - apex).hypot() >= d - 0.5, "vertex near apex must keep full offset clearance: {p:?}");
            }
        }
    }

    #[test]
    fn chain_segments_rejects_unclosed_chain() {
        let open = vec![
            (Point::new(0.0, 0.0), Point::new(10.0, 0.0)),
            (Point::new(10.0, 0.0), Point::new(10.0, 10.0)),
            (Point::new(10.0, 10.0), Point::new(20.0, 10.0)),
        ];
        assert!(chain_segments(&open, 0.01).is_none());

        let closed = vec![
            (Point::new(0.0, 0.0), Point::new(10.0, 0.0)),
            (Point::new(10.0, 0.0), Point::new(10.0, 10.0)),
            (Point::new(10.0, 10.0), Point::new(0.0, 0.0)),
        ];
        let rings = chain_segments(&closed, 0.01).expect("closed triangle chains");
        assert_eq!(rings.len(), 1);
        assert_eq!(rings[0].first(), rings[0].last());
    }
}
