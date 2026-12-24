//! Painting the hidden-character marks ([`compose::hidden`] decides which and where). Each mark
//! is drawn in its own frame on screen: along its baseline and up from it, in ems of its text,
//! so it turns with rotated frames and follows type on a path.

use compose::hidden::{BreakKind, FixedSpace, HiddenMark, MarkKind};
use egui::{Color32, FontFamily, FontId, Pos2, Shape, Stroke, Vec2};

use super::compose;

/// The smallest em a mark is drawn at, in screen pixels, so marks stay visible zoomed out.
const MIN_EM: f32 = 12.0;
/// The largest em a mark is drawn at, in screen pixels. The glyph atlas drops a glyph bitmap over
/// 1024 px, so a bigger mark (zoomed far in on large text) would stop being drawn.
const MAX_EM: f32 = 200.0;
/// The hidden-character fonts: the same shapes at three stroke weights (the files numbered 1, 3
/// and 4; the outlines of a second weight would be those of weight 1). A mark uses the first
/// weight whose smallest size (px) is at most its size: weight 1 from 31.5 px, weight 3 from 15 px,
/// weight 4 below. Strokes are about 1 px wide at the sizes the weights are designed for (37, 18
/// and 12 px), a little under for the thinnest marks, and grow to about 1.5 px for weight 3 at
/// 31 px. The font's ascent is 0.8 em.
const WEIGHT_MIN_SIZES: [f32; 3] = [31.5, 15.0, 0.0];
/// The number in the name of each weight's font file.
const WEIGHT_FILES: [usize; 3] = [1, 3, 4];
const ASCENT_EM: f32 = 0.8;

/// The egui family of weight `i` (0 is the lightest).
pub(crate) fn weight_family(i: usize) -> FontFamily {
    FontFamily::Name(format!("hidden{}", WEIGHT_FILES[i]).into())
}

/// The font glyph for `kind` and the advance it is designed for, in ems. Marks the font lacks
/// are drawn by [`paint`].
fn glyph_for(kind: &MarkKind) -> Option<(char, f32)> {
    use MarkKind::*;
    let g = |cp: u32, adv: f32| Some((char::from_u32(cp)?, adv));
    match kind {
        Dot => g(0xF100, 0.25),
        Caret { dot: false } => g(0xF101, 0.25),
        Caret { dot: true } => g(0xF102, 0.25),
        FixedSpace(f) => match f {
            self::FixedSpace::Em => g(0xF103, 1.0),
            self::FixedSpace::En => g(0xF104, 0.5),
            self::FixedSpace::Ideographic => g(0xF105, 1.0),
            self::FixedSpace::Third => g(0xF106, 0.333),
            self::FixedSpace::Quarter => g(0xF107, 0.25),
            self::FixedSpace::Sixth => g(0xF108, 0.167),
            self::FixedSpace::Thin => g(0xF109, 0.125),
            self::FixedSpace::Hair => g(0xF10A, 0.042),
            self::FixedSpace::Figure => g(0xF10B, 0.55),
            self::FixedSpace::Punctuation => g(0xF10C, 0.28),
            self::FixedSpace::Flush => g(0xF10D, 0.9),
        },
        ForcedBreak => g(0xF10E, 0.0),
        Break(b) => g(
            match b {
                BreakKind::Column => 0xF10F,
                BreakKind::Frame => 0xF110,
                BreakKind::Page => 0xF111,
                BreakKind::OddPage => 0xF112,
                BreakKind::EvenPage => 0xF113,
            },
            0.0,
        ),
        StoryEnd => g(0xF114, 0.0),
        Tab => g(0xF115, 0.0),
        RightIndentTab => g(0xF116, 0.0),
        IndentHere => g(0xF117, 0.0),
        DiscretionaryHyphen => g(0xF119, 0.0),
        NonJoiner => g(0xF11B, 0.0),
        Index => g(0xF11C, 0.0),
        Destination => g(0xF11D, 0.0),
        Anchored => g(0xF11F, 0.0),
        Hidden => g(0xF120, 0.0),
        HyphenBar | Pilcrow | DottedLine | TableAnchor | LeftToRightMark | RightToLeftMark | Tint => None,
    }
}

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
        // Along and up from the mark's baseline in its frame: a turned tint's own axes, upright otherwise.
        let (ax, ay) = mark.along;
        let start = to(mark.x, mark.baseline);
        let end = to(mark.x + mark.adv * ax, mark.baseline + mark.adv * ay);
        let up = to(mark.x + mark.em * ay, mark.baseline - mark.em * ax) - start;
        let along = to(mark.x + mark.em * ax, mark.baseline + mark.em * ay) - start;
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

/// Draw `m`. Geometry is in ems of the text (from [`MIN_EM`] to [`MAX_EM`] px), along and up from
/// the baseline.
pub(super) fn paint(painter: &egui::Painter, m: &ScreenMark) {
    let col = m.color;
    let s = m.em.clamp(MIN_EM, MAX_EM);
    if let Some((ch, design_adv)) = glyph_for(&m.kind) {
        paint_glyph(painter, m, ch, design_adv, s);
        return;
    }
    let o = m.start;
    let pt = |from: Pos2, u: f32, v: f32| m.at(from, u * s, v * s);
    match &m.kind {
        MarkKind::Pilcrow => {
            // The font's own pilcrow, 0.8 of the em, with its baseline on the text's.
            let galley = painter.layout_no_wrap("\u{b6}".to_owned(), FontId::proportional(0.8 * s), col);
            let angle = m.along.y.atan2(m.along.x);
            // The baseline is the first glyph's, below the top of the row.
            let baseline = galley.rows.first().and_then(|r| r.glyphs.first().map(|g| r.pos.y + g.pos.y)).unwrap_or(0.8 * galley.size().y);
            let top_left = pt(o, 0.03, 0.0) + m.up * baseline;
            painter.add(egui::epaint::TextShape::new(top_left, galley, col).with_angle(angle));
        }
        MarkKind::HyphenBar => {
            // A heavy bar over the hyphen, as wide as the character.
            let w = 1.6 * (0.03 * s).max(1.1);
            let (a, b) = (pt(o, 0.02, 0.26), m.at(m.end, -0.02 * s, 0.26 * s));
            for p in [a, b] {
                painter.add(Shape::circle_filled(p, w / 2.0, col));
            }
            painter.add(Shape::line_segment([a, b], Stroke::new(w, col)));
        }
        MarkKind::DottedLine => {
            // A dotted vertical line: the zero-width space.
            let r = (0.034 * s).max(0.85);
            let mut v = 0.02;
            while v < 0.50 {
                painter.add(Shape::circle_filled(pt(o, 0.0, v), r, col));
                v += 0.12;
            }
        }
        MarkKind::TableAnchor => {
            let w = (0.03 * s).max(1.1);
            let square = [(-0.11, 0.10), (0.11, 0.10), (0.11, 0.34), (-0.11, 0.34), (-0.11, 0.10)];
            painter.add(Shape::line(square.iter().map(|&(u, v)| pt(o, u, v)).collect(), Stroke::new(w, col)));
        }
        kind @ (MarkKind::LeftToRightMark | MarkKind::RightToLeftMark) => {
            // An arrow at the x-height, as long as the mark's ink is wide (0.3 em), pointing the way the text runs.
            let w = (0.03 * s).max(1.1);
            let (tail, tip) = if *kind == MarkKind::LeftToRightMark { (0.03, 0.30) } else { (0.30, 0.03) };
            let head = if tip > tail { tip - 0.08 } else { tip + 0.08 };
            let ends = [pt(o, tail, 0.26), pt(o, tip, 0.26)];
            let wings = [pt(o, head, 0.26 + 0.07), pt(o, head, 0.26 - 0.07)];
            painter.add(Shape::line_segment(ends, Stroke::new(w, col)));
            for wing in wings {
                painter.add(Shape::line_segment([ends[1], wing], Stroke::new(w, col)));
            }
            for p in [ends[0], ends[1], wings[0], wings[1]] {
                painter.add(Shape::circle_filled(p, w / 2.0, col));
            }
        }
        MarkKind::Tint => {
            // The text's own size: the tint covers what was generated.
            let (below, above) = (-0.22 * m.em, 0.75 * m.em);
            let tint = col.gamma_multiply(0.22);
            // Generated text with nothing to show (an empty variable) still gets a narrow tint.
            let end = if (m.end - o).length() < 0.2 * m.em { m.at(o, 0.2 * m.em, 0.0) } else { m.end };
            painter.add(Shape::convex_polygon(
                vec![m.at(o, 0.0, below), m.at(end, 0.0, below), m.at(end, 0.0, above), m.at(o, 0.0, above)],
                tint,
                Stroke::NONE,
            ));
        }
        _ => {}
    }
}

/// Draw glyph `ch` of the weight for size `s`. A glyph with an advance is centred on the
/// mark's advance; the others start at the mark's start.
fn paint_glyph(painter: &egui::Painter, m: &ScreenMark, ch: char, design_adv: f32, s: f32) {
    let weight = WEIGHT_MIN_SIZES.iter().position(|&min| s >= min).unwrap_or(WEIGHT_MIN_SIZES.len() - 1);
    let galley = painter.layout_no_wrap(ch.to_string(), FontId::new(s, weight_family(weight)), m.color);
    let design_px = design_adv * s;
    let origin = if design_px <= 0.0 { m.start } else { m.mid() - m.along * (design_px / 2.0) };
    // The galley's top-left is the ascent above the baseline origin.
    let top_left = origin + m.up * (ASCENT_EM * s);
    let angle = m.along.y.atan2(m.along.x);
    painter.add(egui::epaint::TextShape::new(top_left, galley, m.color).with_angle(angle));
}

/// Draw the mark `kind` centred in `cell`, upright, as the canvas draws it (the Special Characters panel).
pub(crate) fn paint_sample(painter: &egui::Painter, cell: egui::Rect, kind: &MarkKind, color: Color32) {
    let em = cell.height() * 0.62;
    // Marks with an advance are centred on it; point marks start at the centre, a little left of it.
    let adv = match kind {
        MarkKind::HyphenBar => 0.5,
        MarkKind::Pilcrow => 0.0,
        k => glyph_for(k).map_or(0.0, |(_, a)| a),
    };
    let x = cell.center().x - if adv > 0.0 { adv * em / 2.0 } else { 0.15 * em };
    let baseline = cell.center().y + 0.3 * em;
    let mark = HiddenMark {
        kind: kind.clone(),
        x: 0.0,
        adv: f64::from(adv * em),
        baseline: 0.0,
        em: f64::from(em),
        byte: 0,
        along: compose::hidden::UPRIGHT,
    };
    let screen = ScreenMark::new(mark, color, |u, v| Pos2::new(x + u as f32, baseline + v as f32));
    paint(painter, &screen);
}
