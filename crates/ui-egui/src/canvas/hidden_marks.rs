//! Painting the hidden-character marks ([`compose::hidden`] decides which and where). Each mark
//! is drawn in its own frame on screen: along its baseline and up from it, in ems of its text,
//! so it turns with rotated frames and follows type on a path.

use std::f32::consts::PI;

use compose::hidden::{BreakKind, FixedSpace, HiddenMark, MarkKind};
use egui::{Color32, Pos2, Shape, Stroke, Vec2};

use super::compose;

/// The smallest em a mark is drawn at, in screen pixels, so marks stay visible zoomed out.
const MIN_EM: f32 = 12.0;
/// Stroke width, small-dot radius and big-dot radius: as fractions of the em, and the least in
/// pixels so marks stay legible zoomed out.
const STROKE_EM: f32 = 0.03;
const MIN_STROKE: f32 = 1.1;
const DOT_EM: f32 = 0.034;
const MIN_DOT: f32 = 0.85;
const BIG_EM: f32 = 0.10;
const MIN_BIG: f32 = 1.9;
/// Heavier strokes, as multiples of the base stroke: hyphens, and the bars and carets that tell
/// similar marks apart.
const HYPHEN_WEIGHT: f32 = 1.6;
const BOLD_WEIGHT: f32 = 1.35;

/// A mark placed on screen.
#[derive(Clone, Debug)]
pub(super) struct ScreenMark {
    pub kind: MarkKind,
    pub color: Color32,
    /// Where its advance starts and ends on the baseline.
    pub start: Pos2,
    pub end: Pos2,
    /// Unit vectors along the baseline and up from it.
    along: Vec2,
    up: Vec2,
    /// The text's em on screen.
    em: f32,
}

impl ScreenMark {
    /// Place `mark` with `to`, which takes a point in its frame (x, y) to the screen.
    pub fn new(mark: HiddenMark, color: Color32, to: impl Fn(f64, f64) -> Pos2) -> Self {
        let start = to(mark.x, mark.baseline);
        let end = to(mark.x + mark.adv, mark.baseline);
        let up = to(mark.x, mark.baseline - mark.em) - start;
        let along = to(mark.x + mark.em, mark.baseline) - start;
        let em = up.length();
        let unit = |v: Vec2, or: Vec2| if v.length() > 1e-6 { v.normalized() } else { or };
        Self { kind: mark.kind, color, start, end, along: unit(along, Vec2::X), up: unit(up, -Vec2::Y), em: if em.is_finite() { em } else { 0.0 } }
    }

    /// The point `u` along and `v` up from `from`, in pixels.
    fn at(&self, from: Pos2, u: f32, v: f32) -> Pos2 {
        from + self.along * u + self.up * v
    }

    /// The midpoint of the advance.
    fn mid(&self) -> Pos2 {
        self.start + (self.end - self.start) / 2.0
    }
}

/// Draw `m`. `_paper` is the page colour, for marks that must hide what is behind them. All
/// geometry is in ems of the text (at least [`MIN_EM`] px), measured along and up from the
/// baseline, from the start of the advance (point marks) or its middle (spaces).
pub(super) fn paint(painter: &egui::Painter, m: &ScreenMark, _paper: Color32) {
    let col = m.color;
    let s = m.em.max(MIN_EM);
    let lw = (STROKE_EM * s).max(MIN_STROKE);
    let r = (DOT_EM * s).max(MIN_DOT);
    let big = (BIG_EM * s).max(MIN_BIG);
    let o = m.start;
    let mid = m.mid();
    let adv = (m.end - m.start).length();
    let pt = |from: Pos2, u: f32, v: f32| m.at(from, u * s, v * s);
    // Strokes have round caps and joins, as egui's lines have flat ends.
    let width = |pts: Vec<Pos2>, k: f32| {
        for &p in &pts {
            painter.add(Shape::circle_filled(p, lw * k / 2.0, col));
        }
        painter.add(Shape::line(pts, Stroke::new(lw * k, col)));
    };
    let line = |pts: Vec<Pos2>| width(pts, 1.0);
    let fill = |pts: Vec<Pos2>| {
        painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
    };
    let dot = |c: Pos2| {
        painter.add(Shape::circle_filled(c, r, col));
    };
    let big_dot = |c: Pos2| {
        painter.add(Shape::circle_filled(c, big, col));
    };
    // A capsule as wide as a dot and as tall as two dots.
    let capsule = |c: Pos2| {
        let (a, b) = (c + m.up * r, c - m.up * r);
        painter.add(Shape::circle_filled(a, r, col));
        painter.add(Shape::circle_filled(b, r, col));
        painter.add(Shape::line_segment([a, b], Stroke::new(2.0 * r, col)));
    };
    // A horizontal bar across `frac` of the advance, `v` up, centred on `mid`.
    let bar = |frac: f32, v: f32| {
        let half = frac * adv / 2.0;
        line(vec![m.at(mid, -half, v * s), m.at(mid, half, v * s)]);
    };
    let caret = |c: Pos2, u: f32, v: f32, w: f32, h: f32, k: f32| {
        width(vec![pt(c, u - w / 2.0, v), pt(c, u, v + h), pt(c, u + w / 2.0, v)], k);
    };
    let chev_down = |c: Pos2, u: f32, v: f32, w: f32, h: f32| {
        line(vec![pt(c, u - w / 2.0, v + h / 2.0), pt(c, u, v - h / 2.0), pt(c, u + w / 2.0, v + h / 2.0)]);
    };
    let chev_right = |c: Pos2, u: f32, v: f32, w: f32, h: f32| {
        line(vec![pt(c, u, v + h / 2.0), pt(c, u + w, v), pt(c, u, v - h / 2.0)]);
    };
    // A number sign: two leaning stems from `v0` to `v1`, crossed by bars that follow the lean.
    let hash = |c: Pos2, u: f32, v0: f32, v1: f32, bars: [f32; 2]| {
        let (half_gap, lean, half_bar) = (0.085, 0.045, 0.20);
        let off = |v: f32| lean * (2.0 * (v - v0) / (v1 - v0) - 1.0);
        for sgn in [-1.0, 1.0] {
            line(vec![pt(c, u + sgn * half_gap + off(v0), v0), pt(c, u + sgn * half_gap + off(v1), v1)]);
        }
        for v in bars {
            line(vec![pt(c, u - half_bar + off(v), v), pt(c, u + half_bar + off(v), v)]);
        }
    };
    match &m.kind {
        MarkKind::Dot => dot(pt(mid, 0.0, 0.25)),
        MarkKind::FixedSpace(kind) => match kind {
            FixedSpace::Em => {
                bar(0.80, 0.56);
                dot(pt(mid, 0.0, 0.19));
            }
            FixedSpace::En => {
                bar(0.84, 0.52);
                dot(pt(mid, 0.0, 0.16));
            }
            FixedSpace::Ideographic => {
                bar(0.90, 0.08);
                dot(pt(mid, 0.0, 0.32));
            }
            FixedSpace::Third => {
                big_dot(pt(mid, 0.0, 0.60));
                dot(pt(mid, 0.0, 0.16));
            }
            FixedSpace::Quarter => {
                dot(pt(mid, 0.0, 0.18));
                big_dot(pt(mid, 0.0, 0.0));
            }
            FixedSpace::Sixth => {
                dot(pt(mid, 0.0, 0.33));
                capsule(pt(mid, 0.0, 0.09));
            }
            FixedSpace::Thin => {
                chev_down(mid, 0.0, 0.52, 0.17, 0.07);
                dot(pt(mid, 0.0, 0.21));
            }
            FixedSpace::Hair => {
                dot(pt(mid, -0.045, 0.54));
                dot(pt(mid, 0.045, 0.54));
                dot(pt(mid, 0.0, 0.22));
            }
            FixedSpace::Figure => {
                hash(mid, 0.0, -0.10, 0.56, [0.12, 0.35]);
                dot(pt(mid, 0.0, 0.235));
            }
            FixedSpace::Punctuation => {
                width(vec![pt(mid, 0.0, 0.22), pt(mid, 0.0, 0.58)], BOLD_WEIGHT);
                dot(pt(mid, 0.0, 0.04));
            }
            FixedSpace::Flush => {
                let wave = (0..=12).map(|k| k as f32 / 12.0).map(|t| pt(mid, (t - 0.5) * 0.30, 0.46 + 0.035 * (t * 2.0 * PI).sin())).collect();
                line(wave);
                dot(pt(mid, 0.0, 0.14));
            }
        },
        MarkKind::Caret { dot: fixed } => {
            if *fixed {
                caret(mid, 0.0, 0.49, 0.22, 0.24, 1.0);
                dot(pt(mid, 0.0, 0.24));
            } else {
                caret(mid, 0.0, 0.26, 0.28, 0.26, 1.0);
            }
        }
        MarkKind::HyphenBar => width(vec![pt(o, 0.02, 0.26), m.at(m.end, -0.02 * s, 0.26 * s)], HYPHEN_WEIGHT),
        MarkKind::DiscretionaryHyphen => width(vec![pt(o, -0.11, 0.26), pt(o, 0.11, 0.26)], HYPHEN_WEIGHT),
        MarkKind::DottedLine => {
            let mut v = 0.02;
            while v < 0.50 {
                dot(pt(o, 0.0, v));
                v += 0.12;
            }
        }
        MarkKind::NonJoiner => chev_down(o, 0.0, 0.72, 0.18, 0.08),
        MarkKind::Tab => {
            for u in [0.06, 0.18] {
                chev_right(o, u, 0.30, 0.09, 0.20);
            }
        }
        MarkKind::RightIndentTab => {
            for u in [0.03, 0.14] {
                chev_right(o, u, 0.30, 0.09, 0.22);
            }
            line(vec![pt(o, 0.23, -0.08), pt(o, 0.23, 0.68)]);
        }
        MarkKind::IndentHere => {
            line(vec![pt(o, 0.0, -0.10), pt(o, 0.0, 0.66)]);
            line(vec![pt(o, -0.08, 0.50), pt(o, 0.08, 0.50)]);
        }
        MarkKind::ForcedBreak => line(vec![pt(o, 0.04, 0.40), pt(o, 0.30, 0.40), pt(o, 0.30, 0.18)]),
        MarkKind::Pilcrow => {
            // The font's own pilcrow, 0.8 of the em, with its baseline on the text's.
            let galley = painter.layout_no_wrap("\u{b6}".to_owned(), egui::FontId::proportional(0.8 * s), col);
            let angle = m.along.y.atan2(m.along.x);
            let top_left = pt(o, 0.03, 0.0) + m.up * (0.8 * galley.size().y);
            painter.add(egui::epaint::TextShape::new(top_left, galley, col).with_angle(angle));
        }
        MarkKind::Break(kind) => {
            let u = 0.20;
            match kind {
                BreakKind::Column => chev_down(o, u, 0.10, 0.20, 0.09),
                BreakKind::Frame => {
                    chev_down(o, u, 0.28, 0.20, 0.09);
                    chev_down(o, u, 0.10, 0.20, 0.09);
                }
                BreakKind::Page => {
                    big_dot(pt(o, u, 0.32));
                    chev_down(o, u, 0.08, 0.20, 0.09);
                }
                BreakKind::OddPage => {
                    width(vec![pt(o, u, 0.25), pt(o, u, 0.34)], BOLD_WEIGHT);
                    chev_down(o, u, 0.08, 0.20, 0.09);
                }
                BreakKind::EvenPage => {
                    for x in [0.155, 0.245] {
                        width(vec![pt(o, x, 0.25), pt(o, x, 0.34)], BOLD_WEIGHT);
                    }
                    chev_down(o, u, 0.08, 0.20, 0.09);
                }
            }
        }
        MarkKind::StoryEnd => hash(o, 0.20, 0.0, 0.66, [0.22, 0.45]),
        MarkKind::Anchored => {
            // A Y with two bars across its stem.
            line(vec![pt(o, -0.11, 0.64), pt(o, 0.0, 0.42), pt(o, 0.11, 0.64)]);
            line(vec![pt(o, 0.0, 0.42), pt(o, 0.0, 0.0)]);
            for v in [0.30, 0.17] {
                line(vec![pt(o, -0.09, v), pt(o, 0.09, v)]);
            }
        }
        MarkKind::Index => {
            caret(o, 0.0, 0.0, 0.30, 0.18, 1.0);
            for v in [0.38, 0.54] {
                dot(pt(o, 0.0, v));
            }
        }
        MarkKind::Destination => {
            for v in [0.14, 0.42] {
                dot(pt(o, 0.0, v));
            }
        }
        MarkKind::Note => {
            // An hourglass.
            fill(vec![pt(o, -0.11, 0.64), pt(o, 0.11, 0.64), pt(o, 0.0, 0.33)]);
            fill(vec![pt(o, -0.11, 0.02), pt(o, 0.11, 0.02), pt(o, 0.0, 0.33)]);
        }
        MarkKind::TableAnchor => {
            let square = [(-0.11, 0.10), (0.11, 0.10), (0.11, 0.34), (-0.11, 0.34), (-0.11, 0.10)];
            line(square.iter().map(|&(u, v)| pt(o, u, v)).collect());
        }
        MarkKind::Hidden => caret(o, 0.0, 0.0, 0.34, 0.22, BOLD_WEIGHT),
        MarkKind::Tint => {
            // The text's own size: the tint covers what was generated.
            let (below, above) = (-0.22 * m.em, 0.75 * m.em);
            let tint = col.gamma_multiply(0.22);
            painter.add(Shape::convex_polygon(
                vec![m.at(o, 0.0, below), m.at(m.end, 0.0, below), m.at(m.end, 0.0, above), m.at(o, 0.0, above)],
                tint,
                Stroke::NONE,
            ));
        }
    }
}
