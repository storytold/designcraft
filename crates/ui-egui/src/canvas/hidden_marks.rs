//! Painting the hidden-character marks ([`compose::hidden`] decides which and where). Each mark
//! is drawn in its own frame on screen: along its baseline and up from it, in ems of its text,
//! so it turns with rotated frames and follows type on a path.

use std::f32::consts::PI;

use compose::hidden::{HiddenMark, MarkKind};
use egui::{Align2, Color32, FontId, Pos2, Shape, Stroke, Vec2};

use super::compose;

/// The smallest em a mark is drawn at, in screen pixels, so marks stay visible zoomed out.
const MIN_EM: f32 = 9.0;
/// Box and bracket letters: their size in ems, and the smallest size they are drawn at.
const LETTER_EM: f32 = 0.30;
const MIN_LETTER: f32 = 6.0;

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

    fn span(&self) -> f32 {
        (self.end - self.start).length()
    }
}

/// Draw `m`; `paper` fills letter boxes so whatever is behind them doesn't show through.
pub(super) fn paint(painter: &egui::Painter, m: &ScreenMark, paper: Color32) {
    let col = m.color;
    let s = m.em.max(MIN_EM);
    // Letter boxes and their letters, which keep a legible size when the text is small.
    let font = (LETTER_EM * s).max(MIN_LETTER);
    let b = font / LETTER_EM;
    let lw = (0.045 * s).max(1.0);
    let stroke = Stroke::new(lw, col);
    let line = |pts: Vec<Pos2>| painter.add(Shape::line(pts, stroke));
    let fill = |pts: Vec<Pos2>| painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
    let tie = |c: Pos2, width: f32| {
        let h = 0.07 * s;
        let pts = (0..=12).map(|k| k as f32 / 12.0 * PI).map(|t| m.at(c, -width / 2.0 * t.cos(), -h * t.sin())).collect();
        line(pts);
    };
    let o = m.start;
    match &m.kind {
        MarkKind::Dot { tie: nobreak } => {
            painter.add(Shape::circle_filled(m.at(m.mid(), 0.0, 0.22 * s), (0.055 * s).max(1.0), col));
            if *nobreak {
                tie(m.at(m.mid(), 0.0, -0.04 * s), m.span().min(0.3 * s));
            }
        }
        MarkKind::Bracket { label, tie: nobreak } => {
            let inset = (0.033 * s).min(m.span() / 4.0);
            let (x0, x1) = (m.at(o, inset, 0.0), m.at(m.end, -inset, 0.0));
            let (up, down) = (0.01 * s, -0.1 * s);
            line(vec![m.at(x0, 0.0, up), m.at(x0, 0.0, down), m.at(x1, 0.0, down), m.at(x1, 0.0, up)]);
            if let Some(label) = label {
                let size = (0.31 * s).max(MIN_LETTER);
                // The label's baseline sits just above the text baseline.
                letters(painter, m, m.at(m.mid(), 0.0, 0.08 * s + 0.365 * size), &label.to_string(), size, col);
            }
            if *nobreak {
                tie(m.at(m.mid(), 0.0, -0.22 * s), m.span().min(0.3 * s));
            }
        }
        MarkKind::Tie => tie(m.at(m.mid(), 0.0, -0.06 * s), m.span().max(0.2 * s)),
        MarkKind::DottedLine { hyphen } => {
            let r = (0.022 * s).max(0.7);
            let mut v = 0.02 * s;
            while v < 0.46 * s + 1e-3 {
                painter.add(Shape::circle_filled(m.at(o, 0.0, v), r, col));
                v += (0.085 * s).max(2.5 * r);
            }
            if *hyphen {
                line(vec![m.at(o, -0.08 * s, 0.49 * s), m.at(o, 0.08 * s, 0.49 * s)]);
            }
        }
        MarkKind::BrokenBar => {
            for (a, z) in [(0.36, 0.62), (-0.02, 0.24)] {
                line(vec![m.at(o, 0.0, a * s), m.at(o, 0.0, z * s)]);
            }
        }
        MarkKind::Arrow { bar } => {
            let v = 0.24 * s;
            let back = if *bar { 0.12 * s } else { 0.06 * s };
            let x0 = m.at(o, (0.06 * s).min(m.span() / 4.0), v);
            let x1 = m.at(m.end, -back.min(m.span() / 4.0), v);
            line(vec![x0, x1]);
            let h = 0.09 * s;
            fill(vec![x1, m.at(x1, -1.4 * h, -h), m.at(x1, -1.4 * h, h)]);
            if *bar {
                let x = m.at(x1, 0.05 * s, 0.0);
                line(vec![m.at(x, 0.0, -0.22 * s), m.at(x, 0.0, 0.22 * s)]);
            }
        }
        MarkKind::IndentTick => {
            let foot = m.at(o, 0.0, -0.22 * s);
            line(vec![m.at(o, 0.0, 0.46 * s), foot, m.at(foot, 0.14 * s, 0.0)]);
        }
        MarkKind::BentArrow => {
            let (xr, xl, top, bottom) = (0.5 * s, 0.04 * s, 0.66 * s, 0.12 * s);
            painter.add(Shape::line(vec![m.at(o, xr, top), m.at(o, xr, bottom), m.at(o, xl + 0.08 * s, bottom)], Stroke::new(lw * 1.6, col)));
            let h = 0.12 * s;
            let tip = m.at(o, xl, bottom);
            fill(vec![tip, m.at(tip, 1.5 * h, h), m.at(tip, 1.5 * h, -h)]);
        }
        MarkKind::Pilcrow { letter } => {
            // A filled bowl on the left of two stems.
            let (stem, stem2, top, foot) = (0.2 * s, 0.28 * s, 0.44 * s, -0.06 * s);
            let r = 0.12 * s;
            let bowl = (0..=12).map(|k| PI / 2.0 + k as f32 / 12.0 * PI).map(|t| m.at(o, stem + r * t.cos(), top - r + r * t.sin())).collect();
            fill(bowl);
            line(vec![m.at(o, stem, foot), m.at(o, stem, top), m.at(o, stem2, top), m.at(o, stem2, foot)]);
            if let Some(letter) = letter {
                boxed(painter, m, m.at(o, (stem + stem2) / 2.0 - 0.02 * s, top + 0.04 * s), &letter.to_string(), b, font, paper);
            }
        }
        MarkKind::StoryEnd => {
            // A number sign about cap height: two leaning stems crossed by two bars.
            let (h, lean) = (0.66 * s, 0.06 * s);
            for x in [0.17 * s, 0.35 * s] {
                line(vec![m.at(o, x, 0.0), m.at(o, x + lean, h)]);
            }
            for (y, x) in [(0.23 * s, 0.07 * s), (0.45 * s, 0.10 * s)] {
                line(vec![m.at(o, x, y), m.at(o, x + 0.42 * s, y)]);
            }
        }
        MarkKind::Pin { letters } => {
            let bottom = m.at(o, 0.0, 0.77 * s);
            line(vec![o, bottom]);
            boxed(painter, m, bottom, letters, b, font, paper);
        }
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

/// A rounded box whose bottom edge is centred on `bottom`, `b` ems high, with `text` in it.
fn boxed(painter: &egui::Painter, m: &ScreenMark, bottom: Pos2, text: &str, b: f32, font: f32, paper: Color32) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::monospace(font), m.color);
    let (w, h) = ((0.42 * b).max(galley.size().x + 0.14 * b), 0.42 * b);
    let r = 0.09 * b;
    let mut pts = Vec::new();
    // Corner centres counterclockwise from bottom right, each with its quarter turn.
    for (k, (cu, cv)) in [(w / 2.0 - r, r), (w / 2.0 - r, h - r), (-w / 2.0 + r, h - r), (-w / 2.0 + r, r)].into_iter().enumerate() {
        let a0 = -PI / 2.0 + k as f32 * PI / 2.0;
        pts.extend((0..=4).map(|j| a0 + j as f32 / 4.0 * PI / 2.0).map(|t| m.at(bottom, cu + r * t.cos(), cv + r * t.sin())));
    }
    painter.add(Shape::convex_polygon(pts, paper, Stroke::new((0.045 * b).max(1.0), m.color)));
    letters(painter, m, m.at(bottom, 0.0, h / 2.0), text, font, m.color);
}

/// `text` centred on `centre`, turned with the mark's baseline.
fn letters(painter: &egui::Painter, m: &ScreenMark, centre: Pos2, text: &str, size: f32, col: Color32) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::monospace(size), col);
    let pos = centre - galley.rect.center().to_vec2();
    let angle = m.along.y.atan2(m.along.x);
    painter.add(egui::epaint::TextShape::new(pos, galley, col).with_angle_and_anchor(angle, Align2::CENTER_CENTER));
}
