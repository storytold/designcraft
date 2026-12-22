//! Type on a path: positions along a path by arc length, with the tangent angle.

use kurbo::{Affine, BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathSeg, Point};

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
    closed: bool,
    /// Glyphs run the other way (Type on a Path Options › Flip).
    flip: bool,
}

impl PathWarp {
    pub fn new(bp: &BezPath, flip: bool) -> Self {
        let segs: Vec<(PathSeg, f64)> = bp.segments().map(|s| (s, s.arclen(1e-3))).collect();
        let total = segs.iter().map(|s| s.1).sum();
        // Closed only when every subpath ends with ClosePath, matching PathData::is_closed.
        let mut closed = true;
        let mut any = false;
        let mut open_sub = false;
        for e in bp.elements() {
            match e {
                kurbo::PathEl::MoveTo(_) => {
                    if open_sub {
                        closed = false;
                    }
                    open_sub = true;
                    any = true;
                }
                kurbo::PathEl::ClosePath => open_sub = false,
                _ => {}
            }
        }
        let closed = closed && any && !open_sub;
        PathWarp { segs, total, closed, flip }
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn length(&self) -> f64 {
        self.total
    }

    /// Point and tangent angle (radians) at arc length `s` (clamped on open paths, wrapped on closed paths).
    pub fn at(&self, s: f64) -> Option<(Point, f64)> {
        let s = if self.flip { self.total - s } else { s };
        let mut s = if self.closed && self.total > 0.0 && s.is_finite() && !(0.0..=self.total).contains(&s) {
            s.rem_euclid(self.total)
        } else {
            s.max(0.0).min(self.total)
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
    fn closed_path_wraps_past_total_while_open_clamps() {
        let mut closed = BezPath::new();
        closed.move_to((0.0, 0.0));
        closed.line_to((100.0, 0.0));
        closed.line_to((100.0, 100.0));
        closed.line_to((0.0, 100.0));
        closed.close_path();

        let cw = PathWarp::new(&closed, false);
        assert!((cw.length() - 400.0).abs() < 1e-6);
        let (p, _) = cw.at(420.0).unwrap();
        assert!((p - Point::new(20.0, 0.0)).hypot() < 1e-6, "unflipped closed path wraps past total: {p:?}");

        let cf = PathWarp::new(&closed, true);
        let (pf, af) = cf.at(420.0).unwrap();
        assert!((pf - Point::new(0.0, 20.0)).hypot() < 1e-6, "flipped closed path wraps past total: {pf:?}");
        assert!((af - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "flipped tangent on last segment: {af}");

        // Exact endpoints keep their segment's tangent without wrapping to the seam's other side.
        let (p0, a0) = cw.at(0.0).unwrap();
        assert!((p0 - Point::new(0.0, 0.0)).hypot() < 1e-6);
        assert!(a0.abs() < 1e-9, "at(0.0) uses first segment tangent: {a0}");
        let (ptot, atot) = cw.at(cw.length()).unwrap();
        assert!((ptot - Point::new(0.0, 0.0)).hypot() < 1e-6);
        assert!((atot + std::f64::consts::FRAC_PI_2).abs() < 1e-9, "at(total) uses last segment tangent: {atot}");

        // Non-finite arc lengths must not produce NaN via rem_euclid.
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let (p, a) = cw.at(bad).unwrap();
            assert!(p.x.is_finite() && p.y.is_finite() && a.is_finite(), "non-finite {bad}: {p:?}, {a}");
            let (pf, af) = cf.at(bad).unwrap();
            assert!(pf.x.is_finite() && pf.y.is_finite() && af.is_finite(), "flipped non-finite {bad}: {pf:?}, {af}");
        }
    }

    #[test]
    fn mixed_closed_and_open_subpaths_do_not_wrap() {
        let mut mixed = BezPath::new();
        mixed.move_to((0.0, 0.0));
        mixed.line_to((10.0, 0.0));
        mixed.line_to((10.0, 10.0));
        mixed.close_path();
        mixed.move_to((20.0, 0.0));
        mixed.line_to((40.0, 0.0));

        let mw = PathWarp::new(&mixed, false);
        assert!(!mw.is_closed());
        let (p, _) = mw.at(mw.length() + 5.0).unwrap();
        assert!((p - Point::new(40.0, 0.0)).hypot() < 1e-6, "mixed path clamps to end: {p:?}");

        let mut all_closed = BezPath::new();
        all_closed.move_to((0.0, 0.0));
        all_closed.line_to((10.0, 0.0));
        all_closed.close_path();
        all_closed.move_to((20.0, 0.0));
        all_closed.line_to((30.0, 0.0));
        all_closed.close_path();
        assert!(PathWarp::new(&all_closed, false).is_closed());
    }
}
