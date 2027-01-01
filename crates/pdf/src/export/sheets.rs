//! Placing pages on sheets of paper: where content goes on its paper, what lies beyond it, and
//! drawing under a matrix and a clip. Points, top-left origin, y down.

use super::common::{tf, to_path};
use super::*;

mod plan;
mod poster;
mod write;

/// The named papers a job can print on, each upright.
pub use craft_pages::setup::{PAPER_SIZES, PaperSize};
pub use plan::{
    Cell, CustomPaper, MAX_SHEET_SIDE, MAX_TILES, Orient, PageBox, Paper, PaperSheet, Position, ScaleMode, SheetError, SheetPlan, SheetSetup,
    THUMBNAIL_COUNTS, Tile, plan_sheets, turned_margins,
};
pub use write::export_sheets;

/// Differences below this (points) are rounding, not geometry.
pub const TOLERANCE: f64 = 0.01;

/// Where content goes on its sheet: scaled by `scale`, then moved by `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The sheet's width and height.
    pub sheet: (f64, f64),
    pub scale: f64,
    pub at: Vec2,
}

impl Placement {
    /// From the content, with its corner at the origin, to the sheet.
    pub fn matrix(&self) -> Affine {
        Affine::translate(self.at) * Affine::scale(self.scale)
    }
}

/// `content` centred on `paper`; with `shrink`, content larger than the paper is scaled down to
/// fit, never up. Without a paper the sheet is the content's own size.
pub fn place_on_paper(content: (f64, f64), paper: Option<(f64, f64)>, shrink: bool) -> Placement {
    let Some((w, h)) = paper else {
        return Placement { sheet: content, scale: 1.0, at: Vec2::ZERO };
    };
    let fits = content.0 <= w + TOLERANCE && content.1 <= h + TOLERANCE;
    let scale = if shrink && !fits { (w / content.0).min(h / content.1) } else { 1.0 };
    Placement { sheet: (w, h), scale, at: Vec2::new((w - content.0 * scale) / 2.0, (h - content.1 * scale) / 2.0) }
}

/// The parts of `rects` outside `hole`, as rectangles that don't overlap.
pub fn cut(rects: &[Rect], hole: Rect) -> Vec<Rect> {
    let mut out = Vec::new();
    for &r in rects {
        let i = r.intersect(hole);
        if i.width() <= TOLERANCE || i.height() <= TOLERANCE {
            out.push(r);
            continue;
        }
        let around = [
            Rect::new(r.x0, r.y0, r.x1, i.y0),
            Rect::new(r.x0, i.y1, r.x1, r.y1),
            Rect::new(r.x0, i.y0, i.x0, i.y1),
            Rect::new(i.x1, i.y0, r.x1, i.y1),
        ];
        out.extend(around.into_iter().filter(|p| p.width() > TOLERANCE && p.height() > TOLERANCE));
    }
    out
}

/// Runs `draw` under `matrix`, clipped to `clip` (in the space `matrix` maps from).
pub(super) fn draw_clipped(s: &mut Surface<'_>, matrix: Affine, clip: Rect, draw: impl FnOnce(&mut Surface<'_>)) {
    s.push_transform(&tf(matrix));
    if let Some(path) = to_path(&clip.to_path(0.1)) {
        s.push_clip_path(&path, &FillRule::NonZero);
        draw(s);
        s.pop();
    }
    s.pop();
}
