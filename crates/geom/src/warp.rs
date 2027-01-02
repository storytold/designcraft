//! Type on a path: positions along a path by arc length, with the tangent angle.

use kurbo::{Affine, BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathEl, PathSeg, Point};

/// Direction at a curve end whose derivative vanishes: from the end anchor towards the nearest
/// control point that differs from it (`at_end` selects the last anchor).
fn first_distinct(pts: &[Point], at_end: bool) -> kurbo::Vec2 {
    let n = pts.len();
    for k in 1..n {
        let (a, b) = if at_end { (pts[n - 1 - k], pts[n - 1]) } else { (pts[0], pts[k]) };
        let v = b - a;
        if v.hypot2() > 1e-18 {
            return v;
        }
    }
    kurbo::Vec2::ZERO
}

/// A path measured for placing glyphs along it.
#[derive(Clone, Debug)]
pub struct PathWarp {
    segs: Vec<(PathSeg, f64)>,
    total: f64,
    /// Glyphs run the other way (Type on a Path Options › Flip).
    flip: bool,
    /// Single closed subpath: arc lengths wrap across the seam (`total ≡ 0`).
    closed: bool,
}

impl PathWarp {
    pub fn new(bp: &BezPath, flip: bool) -> Self {
        let segs: Vec<(PathSeg, f64)> = bp.segments().map(|s| (s, s.arclen(1e-3))).collect();
        let total = segs.iter().map(|s| s.1).sum();
        let closed = bp.elements().iter().filter(|e| matches!(e, PathEl::MoveTo(_))).count() == 1
            && bp.elements().iter().any(|e| matches!(e, PathEl::ClosePath));
        PathWarp { segs, total, flip, closed }
    }

    pub fn length(&self) -> f64 {
        self.total
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Normalize a start bracket onto `[0, length]`. On a single closed path, out-of-range
    /// values (`< 0` or `> length`) wrap modulo the perimeter to match [`Self::at`], while an
    /// exact `length` stays at `length` to preserve terminal empty spans.
    pub fn normalize_start(&self, start: f64) -> f64 {
        if !self.total.is_finite() || self.total <= 0.0 || !start.is_finite() {
            return 0.0;
        }
        if self.closed && (start < 0.0 || start > self.total) {
            let r = start.rem_euclid(self.total);
            if r >= self.total { 0.0 } else { r }
        } else {
            start.max(0.0).min(self.total)
        }
    }

    /// Available arc length between `start` and `end` along the text run direction. On a closed
    /// path, `end < start` wraps across the seam (`total ≡ 0`).
    pub fn span(&self, start: f64, end: Option<f64>) -> f64 {
        if !self.total.is_finite() || self.total <= 0.0 {
            return 0.0;
        }
        let start = self.normalize_start(start);
        match end {
            None => (self.total - start).max(0.0),
            Some(e) => {
                let e = if e.is_finite() { e.max(0.0).min(self.total) } else { self.total };
                if e >= start {
                    e - start
                } else if self.closed {
                    (self.total - start) + e
                } else {
                    0.0
                }
            }
        }
    }

    /// Point and tangent angle (radians) at arc length `s` (clamped on open paths; wrapped modulo
    /// the perimeter on a single closed path).
    pub fn at(&self, s: f64) -> Option<(Point, f64)> {
        let raw = if self.flip { self.total - s } else { s };
        let mut s = if self.closed && self.total > 0.0 && raw.is_finite() && (raw < 0.0 || raw > self.total) {
            raw.rem_euclid(self.total)
        } else {
            raw.max(0.0).min(self.total)
        };
        let n = self.segs.len();
        for (i, (seg, len)) in self.segs.iter().enumerate() {
            if s <= *len || i + 1 == n {
                let t = if *len <= 1e-9 || s <= 0.0 {
                    0.0
                } else if s >= *len {
                    1.0
                } else {
                    seg.inv_arclen(s, 1e-4)
                };
                let p = seg.eval(t);
                let d = match seg {
                    PathSeg::Line(l) => l.p1 - l.p0,
                    PathSeg::Quad(q) => {
                        let d = q.deriv().eval(t).to_vec2();
                        if d.hypot2() > 1e-18 { d } else { first_distinct(&[q.p0, q.p1, q.p2], t > 0.5) }
                    }
                    PathSeg::Cubic(c) => {
                        let d = c.deriv().eval(t).to_vec2();
                        if d.hypot2() > 1e-18 { d } else { first_distinct(&[c.p0, c.p1, c.p2, c.p3], t > 0.5) }
                    }
                };
                let mut a = d.y.atan2(d.x);
                if self.flip {
                    a += std::f64::consts::PI;
                }
                return Some((p, a));
            }
            s -= len;
        }
        None
    }

    /// The arc length (as `at` measures it, so flipped paths count from their end) of the point
    /// of the path nearest `p`.
    pub fn nearest(&self, p: Point) -> f64 {
        use kurbo::ParamCurveNearest;
        let mut best = (f64::INFINITY, 0.0);
        let mut before = 0.0;
        for (seg, len) in &self.segs {
            let n = seg.nearest(p, 1e-6);
            if n.distance_sq < best.0 {
                best = (n.distance_sq, before + seg.subsegment(0.0..n.t).arclen(1e-4));
            }
            before += len;
        }
        if self.flip { self.total - best.1 } else { best.1 }
    }

    /// Transform for something laid out on a straight line (x along the line, y down from the
    /// line) whose horizontal centre is `mid`: it lands centred at arc length `mid`, turned with
    /// the path, its line at `baseline` on the path.
    pub fn glyph(&self, mid: f64, baseline: f64) -> Option<Affine> {
        let (p, a) = self.at(mid)?;
        Some(Affine::translate(p.to_vec2()) * Affine::rotate(a) * Affine::translate((-mid, -baseline)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_and_angles_along_a_path() {
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.line_to((100.0, 0.0));
        bp.line_to((100.0, 100.0));
        let w = PathWarp::new(&bp, false);
        assert!((w.length() - 200.0).abs() < 1e-6);
        let (p, a) = w.at(150.0).unwrap();
        assert!((p - Point::new(100.0, 50.0)).hypot() < 1e-6);
        assert!((a - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        // A glyph's centre (x = 50 on its line, baseline at y = 10) lands on the path at 50.
        let g = w.glyph(50.0, 10.0).unwrap();
        assert!((g * Point::new(50.0, 10.0) - Point::new(50.0, 0.0)).hypot() < 1e-9);
        let flipped = PathWarp::new(&bp, true);
        assert!((flipped.at(0.0).unwrap().0 - Point::new(100.0, 100.0)).hypot() < 1e-9);
        // The nearest point by arc length, off the path and on it; flipped counts from the end.
        assert!((w.nearest(Point::new(120.0, 50.0)) - 150.0).abs() < 1e-6);
        assert!((w.nearest(Point::new(120.0, 150.0)) - 200.0).abs() < 1e-6, "past the end: the end");
        assert!((w.nearest(Point::new(30.0, -8.0)) - 30.0).abs() < 1e-6);
        assert!((flipped.nearest(Point::new(30.0, -8.0)) - 170.0).abs() < 1e-6);
    }

    #[test]
    fn collapsed_handles_fall_back_to_the_next_control_point() {
        let half_pi = std::f64::consts::FRAC_PI_2;
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.curve_to((0.0, 0.0), (0.0, 10.0), (10.0, 10.0));
        let w = PathWarp::new(&bp, false);
        assert!((w.at(0.0).unwrap().1 - half_pi).abs() < 1e-9, "start handle on the anchor");
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.curve_to((10.0, 0.0), (10.0, 10.0), (10.0, 10.0));
        let w = PathWarp::new(&bp, false);
        assert!((w.at(w.length()).unwrap().1 - half_pi).abs() < 1e-9, "end handle on the anchor");
    }

    #[test]
    fn closed_path_wraps_arc_length_and_span() {
        // 100x20 closed rectangle: perimeter 240.
        // Seg 0 (0..100): bottom right->left (100,20)->(0,20); Seg 1 (100..120): left (0,20)->(0,0);
        // Seg 2 (120..220): top left->right (0,0)->(100,0); Seg 3 (220..240): right (100,0)->(100,20).
        let mut bp = BezPath::new();
        bp.move_to((100.0, 20.0));
        bp.line_to((0.0, 20.0));
        bp.line_to((0.0, 0.0));
        bp.line_to((100.0, 0.0));
        bp.line_to((100.0, 20.0));
        bp.close_path();

        let fwd = PathWarp::new(&bp, false);
        assert!(fwd.is_closed());
        assert!((fwd.span(200.0, Some(30.0)) - 70.0).abs() < 1e-6);
        let (p, _) = fwd.at(250.0).unwrap();
        assert!((p - Point::new(90.0, 20.0)).hypot() < 1e-6, "wraps past total onto segment 0: {p:?}");

        let rev = PathWarp::new(&bp, true);
        assert!(rev.is_closed());
        // Flipped span starting at u = 135 (s_fwd = 105, on left edge) wrapping across u = 240 to u = 5 (s_fwd = 235, on right edge).
        assert!((rev.span(135.0, Some(5.0)) - 110.0).abs() < 1e-6);
        // Past the seam (u = 243 -> s_fwd = 237, on the right edge 3 pt above (100, 20)).
        let (q, a) = rev.at(243.0).unwrap();
        assert!((q - Point::new(100.0, 17.0)).hypot() < 1e-6, "flipped wrap lands on right edge: {q:?}");
        assert!((a - (-std::f64::consts::FRAC_PI_2)).abs() < 1e-6 || (a - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-6);

        // Out-of-range closed-path starts wrap modulo the perimeter to match `at`, while an exact
        // `start == len` keeps its zero terminal span when `end` is None or 0.
        assert!((fwd.span(5000.0, Some(2.0)) - 42.0).abs() < 1e-6, "5000 mod 240 = 200 -> 240 - 200 + 2 = 42");
        assert!((fwd.span(5000.0, None) - 40.0).abs() < 1e-6);
        assert!((fwd.span(-10.0, Some(2.0)) - 12.0).abs() < 1e-6);
        assert_eq!(fwd.span(240.0, None), 0.0);
        assert_eq!(fwd.span(240.0, Some(0.0)), 0.0);
        assert!((fwd.span(240.0, Some(2.0)) - 2.0).abs() < 1e-6);

        // An open path does not wrap `end < start`.
        let mut open = BezPath::new();
        open.move_to((0.0, 0.0));
        open.line_to((100.0, 0.0));
        let ow = PathWarp::new(&open, true);
        assert!(!ow.is_closed());
        assert_eq!(ow.span(80.0, Some(20.0)), 0.0);
    }
}
