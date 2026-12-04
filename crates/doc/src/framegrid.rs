//! Frame grids: stories set in a grid of character cells, as Chinese, Japanese and Korean text
//! is on squared manuscript paper (原稿用紙 / 稿紙 / 원고지; JLREQ §4.2, and the same character grid
//! in CLREQ and KLREQ).
//!
//! The grid belongs to the story (as IDML's `StoryPreference FrameType="FrameGridType"` and the
//! story's `GridDataInformation`), so every frame of a thread shows the same cells. A cell is the
//! grid's character size scaled by its horizontal and vertical scale; cells follow each other
//! along a line `char_aki` apart, and lines (rows) `line_aki` apart.
//!
//! The grid gives the rows a paragraph's Grid Alignment puts its lines on, in place of the baseline
//! grid (see `designcraft-compose`); text whose paragraphs don't align to a grid follows its
//! leading. Lengths are points.
//!
//! The grid also holds a format (font, alignments) that Apply Grid Format copies into the text; it
//! doesn't change composition by itself (InDesign, observed black-box).

use designcraft_geom::Rect;
use serde::{Deserialize, Serialize};

use crate::cjk::CharacterAlignment;

/// Largest character size and aki a frame grid may have (hostile files and parameters).
pub const MAX_GRID_SIZE: f64 = 1000.0;

/// Most characters per line or lines a frame grid is fitted to (hostile sizes).
pub const MAX_GRID_COUNT: u32 = 10_000;

/// How the lines of a frame grid's text line up (Frame Grid Options › Line Alignment), copied into
/// the paragraphs by Apply Grid Format. "Justify" fills the line; its side says where the last
/// line goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineAlignment {
    LeftOrTopAlign,
    CenterAlign,
    RightOrBottomAlign,
    #[default]
    LeftOrTopJustify,
    CenterJustify,
    RightOrBottomJustify,
    FullJustify,
}

impl LineAlignment {
    pub const ALL: [LineAlignment; 7] = [
        LineAlignment::LeftOrTopAlign,
        LineAlignment::CenterAlign,
        LineAlignment::RightOrBottomAlign,
        LineAlignment::LeftOrTopJustify,
        LineAlignment::CenterJustify,
        LineAlignment::RightOrBottomJustify,
        LineAlignment::FullJustify,
    ];
}

/// The grid of a frame grid story (Object › Frame Grid Options).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FrameGrid {
    /// Character size: the cell is this square, scaled by `h_scale` and `v_scale`.
    pub size: f64,
    /// Horizontal and vertical scale of the cell, 1.0 = 100 %.
    pub h_scale: f64,
    pub v_scale: f64,
    /// Character aki: space between cells along a line (negative overlaps them).
    pub char_aki: f64,
    /// Line aki: space between rows.
    pub line_aki: f64,
    /// The grid's font family and style; `None` leaves the text's own.
    pub font: Option<String>,
    pub font_style: Option<String>,
    /// The format Apply Grid Format copies into the paragraphs: line alignment, the grid alignment
    /// (`None`: lines don't align to the grid) and the character alignment.
    pub line_alignment: LineAlignment,
    pub grid_alignment: Option<CharacterAlignment>,
    pub character_alignment: CharacterAlignment,
}

impl Default for FrameGrid {
    fn default() -> Self {
        FrameGrid {
            size: 12.0,
            h_scale: 1.0,
            v_scale: 1.0,
            char_aki: 0.0,
            line_aki: 6.0,
            font: None,
            font_style: None,
            line_alignment: LineAlignment::default(),
            grid_alignment: Some(CharacterAlignment::EmCenter),
            character_alignment: CharacterAlignment::EmCenter,
        }
    }
}

impl FrameGrid {
    /// The grid with every number finite and in range: a hostile file or parameter can't make
    /// cells of no size, rows that overlap backwards, or sizes that overflow.
    pub fn sanitized(&self) -> FrameGrid {
        let fin = |v: f64, d: f64| if v.is_finite() { v } else { d };
        let size = fin(self.size, 12.0).clamp(0.5, MAX_GRID_SIZE);
        let h_scale = fin(self.h_scale, 1.0).clamp(0.01, 10.0);
        let v_scale = fin(self.v_scale, 1.0).clamp(0.01, 10.0);
        // Aki may overlap cells by at most 90 % of their smaller side, so rows and cells always
        // move forward, whichever way the text runs.
        let overlap = -0.9 * size * h_scale.min(v_scale);
        FrameGrid {
            size,
            h_scale,
            v_scale,
            char_aki: fin(self.char_aki, 0.0).clamp(overlap, MAX_GRID_SIZE),
            line_aki: fin(self.line_aki, 0.0).clamp(overlap, MAX_GRID_SIZE),
            ..self.clone()
        }
    }

    /// Cell extent (along the line, across lines). Vertical text runs along the glyphs' height.
    pub fn cell(&self, vertical: bool) -> (f64, f64) {
        let (w, h) = (self.size * self.h_scale, self.size * self.v_scale);
        if vertical { (h, w) } else { (w, h) }
    }

    /// Distance from one row to the next: the cell across lines plus the line aki.
    pub fn row_pitch(&self, vertical: bool) -> f64 {
        self.cell(vertical).1 + self.line_aki
    }

    /// Whole cells along a line of length `along` and whole rows across `across` (at least one of
    /// each), as InDesign counts them when a frame becomes a frame grid: what fits, rounded down.
    pub fn counts(&self, along: f64, across: f64, vertical: bool) -> (u32, u32) {
        self.counted(along, across, vertical, (1e-6, 1e-6))
    }

    /// The cells and rows a resized frame takes, as InDesign rounds them (observed black-box): along
    /// an axis that `grew`, the cells that hold the new length, rounded up; along one that shrank,
    /// what fits, rounded down. At least one of each. `grew` is (along the line, across lines).
    pub fn resized_counts(&self, along: f64, across: f64, vertical: bool, grew: (bool, bool)) -> (u32, u32) {
        let up = |grew: bool| if grew { 1.0 - 1e-6 } else { 1e-6 };
        self.counted(along, across, vertical, (up(grew.0), up(grew.1)))
    }

    /// `up` is the part of a cell's pitch that counts as one more cell, along and across.
    fn counted(&self, along: f64, across: f64, vertical: bool, up: (f64, f64)) -> (u32, u32) {
        let g = self.sanitized();
        let (cell_along, cell_across) = g.cell(vertical);
        let fit = |room: f64, pitch: f64, up: f64| {
            let n = ((room + pitch) / pitch.max(1e-9) + up).floor();
            if n.is_finite() { n.clamp(1.0, f64::from(MAX_GRID_COUNT)) as u32 } else { 1 }
        };
        // n cells take n · cell + (n − 1) · aki: (room + aki) / (cell + aki) of them fit.
        let chars = fit(along - cell_along, cell_along + g.char_aki, up.0);
        let lines = fit(across - cell_across, g.row_pitch(vertical), up.1);
        (chars, lines)
    }

    /// The length of `chars` cells along a line and the depth of `lines` rows.
    pub fn extent(&self, chars: u32, lines: u32, vertical: bool) -> (f64, f64) {
        let g = self.sanitized();
        let (cell_along, cell_across) = g.cell(vertical);
        let (chars, lines) = (f64::from(chars.clamp(1, MAX_GRID_COUNT)), f64::from(lines.clamp(1, MAX_GRID_COUNT)));
        (chars * cell_along + (chars - 1.0) * g.char_aki, (lines - 1.0) * g.row_pitch(vertical) + cell_across)
    }

    /// The cells of one column `col` of a frame, row by row, at most `max` of them: what the
    /// screen draws. `col` is in the frame's text space (the turned box of vertical text, where
    /// lines run along x), and the cells start at its top-left corner, as many whole ones as fit.
    pub fn cells(&self, col: Rect, vertical: bool, max: usize) -> Vec<Rect> {
        let g = self.sanitized();
        let (chars, lines) = g.counts(col.width(), col.height(), vertical);
        let (cell_along, cell_across) = g.cell(vertical);
        let (step, pitch) = (cell_along + g.char_aki, g.row_pitch(vertical));
        let mut out = Vec::new();
        for r in 0..lines {
            for k in 0..chars {
                if out.len() >= max {
                    return out;
                }
                let (x, y) = (col.x0 + f64::from(k) * step, col.y0 + f64::from(r) * pitch);
                out.push(Rect::new(x, y, x + cell_along, y + cell_across));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_grids_are_brought_into_range() {
        let g = FrameGrid { size: f64::NAN, h_scale: 0.0, v_scale: f64::INFINITY, char_aki: -1e9, line_aki: 1e12, ..Default::default() }.sanitized();
        assert_eq!(g.size, 12.0);
        assert_eq!((g.h_scale, g.v_scale), (0.01, 1.0));
        assert!(g.char_aki > -g.size && g.line_aki <= MAX_GRID_SIZE, "{g:?}");
        assert!(g.row_pitch(false) > 0.0);
        // A flat cell can't take a line aki that runs the rows backwards.
        let flat = FrameGrid { size: 0.0, v_scale: 0.0, line_aki: -1e9, ..Default::default() }.sanitized();
        assert!(flat.row_pitch(false) > 0.0 && flat.row_pitch(true) > 0.0, "{flat:?}");
    }

    #[test]
    fn cells_fill_a_column_with_whole_cells_and_stop_at_the_cap() {
        let g = FrameGrid { size: 10.0, char_aki: 2.0, line_aki: 4.0, ..Default::default() };
        // 46 along: 4 cells of 10 with aki 2 take 46. 30 across: 2 rows of 10, 14 apart.
        let cells = g.cells(Rect::new(5.0, 7.0, 51.0, 37.0), false, 100);
        assert_eq!(cells.len(), 8);
        assert_eq!(cells[0], Rect::new(5.0, 7.0, 15.0, 17.0));
        assert_eq!(cells[3], Rect::new(41.0, 7.0, 51.0, 17.0));
        assert_eq!(cells[4], Rect::new(5.0, 21.0, 15.0, 31.0));
        assert_eq!(g.cells(Rect::new(0.0, 0.0, 1e9, 1e9), false, 50).len(), 50, "capped");
        // Vertical text: a wide cell (h_scale 2) runs across the lines in the turned box.
        let wide = FrameGrid { size: 10.0, h_scale: 2.0, ..Default::default() };
        assert_eq!(wide.cells(Rect::new(0.0, 0.0, 30.0, 40.0), true, 100).first(), Some(&Rect::new(0.0, 0.0, 10.0, 20.0)));
    }

    #[test]
    fn counts_round_down_to_whole_cells_and_extents_follow_them() {
        // InDesign: a 205 × 100 text frame becomes 22 cells × 6 rows of 13Q (9.213 pt) cells with
        // a 0.75 em line aki, 202.677 × 89.823.
        let q13 = 13.0 * 0.25 * 72.0 / 25.4;
        let g = FrameGrid { size: q13, char_aki: 0.0, line_aki: 0.75 * q13, ..Default::default() };
        assert_eq!(g.counts(205.0, 100.0, false), (22, 6));
        let (w, h) = g.extent(22, 6, false);
        assert!((w - 202.677).abs() < 1e-3 && (h - 89.823).abs() < 1e-3, "{w} {h}");
        // 22 cells of 10 pt with a 2 pt aki: 262 (InDesign); exactly what fits counts.
        let g = FrameGrid { size: 10.0, char_aki: 2.0, line_aki: 6.0, ..Default::default() };
        assert_eq!(g.extent(22, 6, false), (262.0, 90.0));
        assert_eq!(g.counts(262.0, 90.0, false), (22, 6));
        assert_eq!(g.counts(261.9, 89.9, false), (21, 5));
        // Vertical text runs along the cell's height; nothing is ever less than one cell.
        let tall = FrameGrid { size: 10.0, h_scale: 0.5, v_scale: 2.0, ..Default::default() };
        assert_eq!(tall.counts(40.0, 40.0, true), (2, 4));
        assert_eq!(g.counts(-5.0, f64::NAN, false), (1, 1));
        assert_eq!(g.counts(1e300, 1e300, false), (MAX_GRID_COUNT, MAX_GRID_COUNT));
    }

    #[test]
    fn rows_follow_the_cell_across_lines() {
        let g = FrameGrid { size: 10.0, h_scale: 0.8, v_scale: 1.2, char_aki: 1.0, line_aki: 6.0, ..Default::default() };
        assert_eq!(g.cell(false), (8.0, 12.0));
        assert_eq!(g.row_pitch(false), 18.0);
        assert_eq!(g.cell(true), (12.0, 8.0));
        assert_eq!(g.row_pitch(true), 14.0);
    }
}
