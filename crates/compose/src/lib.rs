//! DesignCraft text composition.
//!
//! [`compose_story`] lays a story out through its chain of threaded frames:
//! style resolution → shaping ([`shape`]) → line breaking ([`breaker`]: the paragraph composer is
//! Knuth–Plass total fit, the single-line composer is greedy) → placement in columns and frames
//! (first-baseline offset, leading, space before/after, baseline grid, text wrap, column/frame
//! breaks, vertical justification) → overset detection.
//!
//! Output coordinates are each frame's *inner* space (apply the frame item's `xf` for spread space).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod bidi;
pub mod breaker;
mod cache;
pub mod grep;
mod grid;
pub mod hidden;
pub mod hyphen;
pub mod kenten;
mod mojikumi;
mod notes;
pub mod optical;
mod outline;
mod overlay;
mod parabox;
mod placed;
mod reuse;
mod ruby;
pub mod shape;
pub mod shatai;
pub mod table;
pub mod vars;
mod warichu;
pub mod wrap;
pub mod xref;

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use designcraft_doc::{
    Align, Content, Document, FirstBaseline, GridAlign, Item, ItemId, ListAlign, ListCounter, ParaProps, SpanColumns, StartParagraph, Story, StoryId,
    TabAlign, TextFrameOptions, VerticalJustification, WrapMode, WrapSide, story,
};
use designcraft_fonts::{FontDb, ScopedFonts, joins_next, joins_prev};
use designcraft_geom::{Affine, Point, Rect};
use unicode_script::UnicodeScript;

use crate::breaker::{Break, Spacing};
pub use crate::cache::{Cache, ShownOn};
use crate::notes::{NoteColumn, Notes};
pub use crate::notes::{find_note, hit_note, hit_note_with, note_caret};
pub use crate::outline::FrameOutline;
use crate::parabox::ParaBox;
pub use crate::placed::Placement;
use crate::shape::{Glyph, StyleTable, SubstCtx};
pub use crate::table::{
    BorderHit, FoundCell, PlacedCell, StrokeSeg, TableEdge, TableEdgeHit, TableFrag, cell_caret, find_cell, find_cell_placed, hit_border, hit_cell,
    hit_cell_with, hit_table_edge, placed_table_frags, placed_table_frags_repeat, table_column_at_x, table_row_at_y,
};

/// Character appearance shared by many glyphs (indexed from [`PlacedGlyph::style`]).
#[derive(Clone, Debug, PartialEq)]
pub struct RunStyle {
    pub fill: String,
    pub fill_tint: f32,
    pub stroke: String,
    pub stroke_tint: f32,
    pub stroke_weight: f64,
    /// The stroke goes under the fill at double width, so its full weight shows outside the glyphs.
    pub stroke_behind_fill: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// The underline and strikethrough bars (Underline / Strikethrough Options resolved).
    pub underline_rule: Rule,
    pub strike_rule: Rule,
    pub skew: f64,
    pub size: f64,
    /// Display capitalization is All Caps (PDF export maps transformed letters to their display form).
    pub all_caps: bool,
    /// The run's font isn't installed (shown in a substitute; highlighted on screen).
    pub missing_font: bool,
    /// Tracking or manual kerning (Highlight Custom Tracking/Kerning).
    pub custom_tracking: bool,
    /// The first condition applied (its indicator colour underlines the text on screen).
    pub condition: Option<String>,
    /// Added while tracking changes (marked on screen).
    pub inserted: bool,
    /// XML element the text is tagged with (tag markers on screen).
    pub xml_tag: Option<String>,
    /// Ruby over the run.
    pub ruby: Option<String>,
    /// The ruby's settings (set with `ruby`), and for per-character ruby the parent character's
    /// place in its run (see `ruby::reserve`).
    pub ruby_spec: Option<designcraft_doc::ruby::RubySpec>,
    pub ruby_unit: Option<u32>,
    /// Overprint the fill and stroke (ruby glyphs set to overprint).
    pub overprint_fill: bool,
    pub overprint_stroke: bool,
    /// Warichu: stack this run in smaller lines inside the parent em.
    pub warichu: bool,
    pub warichu_lines: u32,
    /// Percentage of the parent size.
    pub warichu_size: f64,
    /// Extra points between warichu baselines. 0 keeps baselines one small em apart. A negative
    /// value tightens that em, down to a shared baseline.
    pub warichu_line_spacing: f64,
    pub warichu_align: designcraft_doc::cjk::WarichuAlignment,
    pub warichu_chars_before: u32,
    pub warichu_chars_after: u32,
    /// Kenten Settings and Kenten Color resolved (`None` without kenten); see [`kenten`].
    pub kenten_mark: Option<kenten::KentenMark>,
    /// Shatai (`None` when off); see [`shatai`] and [`RunStyle::shatai_xf`].
    pub shatai: Option<shatai::Shatai>,
}

/// An underline or strikethrough bar: its centre `offset` below the baseline (negative =
/// above), thickness and colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub offset: f64,
    pub weight: f64,
    pub color: String,
    pub tint: f32,
}

impl Rule {
    /// The stroke is centred on the offset, matching Underline / Strikethrough Options.
    pub fn rect(&self, x0: f64, x1: f64, baseline: f64) -> Rect {
        let center = baseline + self.offset;
        Rect::new(x0, center - self.weight / 2.0, x1, center + self.weight / 2.0)
    }
}

impl RunStyle {
    /// The bars this run draws between `x0` and `x1` on a line at `baseline`.
    pub fn rules(&self, x0: f64, x1: f64, baseline: f64) -> impl Iterator<Item = (&Rule, Rect)> {
        [(self.underline, &self.underline_rule), (self.strikethrough, &self.strike_rule)]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(move |(_, r)| (r, r.rect(x0, x1, baseline)))
    }
}

/// A positioned glyph. `x` is absolute in frame inner space; `y` is relative to the line baseline.
#[derive(Clone, Debug)]
pub struct PlacedGlyph {
    /// Actual character drawn, including generated labels.
    pub rendered_char: char,
    pub face: designcraft_fonts::FaceRef,
    pub gid: u32,
    pub x: f64,
    pub y: f64,
    pub adv: f64,
    pub sx: f64,
    pub sy: f64,
    pub style: u32,
    pub byte: usize,
    pub len: usize,
    /// Text of a generated glyph (see [`shape::Glyph::generated_text`]).
    pub generated_text: Option<Box<str>>,
    /// Control characters (tabs, breaks, markers' carriers) are not drawn.
    pub visible: bool,
    /// Stays upright in vertical frames (CJK ideographs, kana, hangul, full-width forms).
    pub upright: bool,
    /// Tate-chu-yoko placement (see [`shape::Glyph::tcy`]).
    pub tcy: Option<[f64; 3]>,
    /// Set right to left (an odd bidi level): the caret before it is at its right edge.
    pub rtl: bool,
    /// How far after its pen position the glyph is drawn (CJK aki, ruby parent spacing): its
    /// advance starts at `x - dx`.
    pub dx: f64,
    /// Part of the bullet or number the paragraph's list adds (see [`shape::Glyph::list_label`]).
    /// It carries the first character's offset and no length, so anything selecting glyphs by
    /// byte range has to leave it out or it reaches text outside the range.
    pub list_label: bool,
    /// The stand-in of one character of hidden conditional text or a tracked deletion (see
    /// [`shape::Glyph::hidden_text`]); a typed U+2060 is not one.
    pub hidden_text: bool,
}

impl PlacedGlyph {
    /// Whether an underline or a strikethrough runs across this glyph.
    ///
    /// A tab is not drawn, but it is a character with an advance, and the rule runs across its
    /// whole width as InDesign draws it: forms rule their fill-in lines with underlined tabs, and
    /// without this they lost every writing line (#1466). The spaces a line break trimmed off the
    /// end, the break characters themselves and the markers' carriers are not part of the line's
    /// text and are not spanned.
    pub fn spans_rules(&self) -> bool {
        if self.visible {
            return true;
        }
        self.adv > 0.0 && matches!(self.rendered_char, '\t' | designcraft_doc::story::RIGHT_INDENT_TAB)
    }

    /// In a vertical frame, the turn that sets this glyph upright, applied after drawing it at `x`
    /// on `baseline`: it hangs from its vertical origin ([`designcraft_fonts::FontFace::v_origin`],
    /// centred across) at `x` on the line's centre, the middle of the font's em box; a tate-chu-yoko
    /// group sits across that centre.
    pub fn vertical_xf(&self, baseline: f64) -> Option<designcraft_geom::Affine> {
        let turn = -std::f64::consts::FRAC_PI_2;
        // The em box centre above the baseline, in ems.
        let (top, bottom) = self.face.em_box();
        let centre = (top + bottom) / 2.0 / self.face.units_per_em();
        if let Some([along, across, em]) = self.tcy {
            let c = Point::new(self.x + along, baseline + self.y - em * centre);
            return Some(designcraft_geom::Affine::rotate_about(turn, c) * designcraft_geom::Affine::translate((c.x + across - self.x, 0.0)));
        }
        if !self.upright {
            return None;
        }
        // Turning about c takes the glyph's vertical origin (half across, `origin` up) to the
        // centre point at `x`: c is where the two points' perpendicular bisector meets the turn.
        let half = self.face.advance(self.gid) / 2.0 * self.sx;
        let origin = self.face.v_origin(self.gid) * self.sy;
        let mid = centre * self.face.units_per_em() * self.sy;
        let c = Point::new(self.x + (origin - mid + half) / 2.0, baseline + self.y + (half - mid - origin) / 2.0);
        Some(designcraft_geom::Affine::rotate_about(turn, c))
    }
}

/// A CJK character as a drop cap counts it (see `drop_cap`): a letter or a digit set upright in
/// vertical text (Hangul, Han, kana), but not CJK punctuation (「, （, 、), which doesn't count, nor
/// a fullwidth Latin letter or digit (Ａ, ａ, １), which is a letter or a digit like the halfwidth
/// ones and has their cap height.
fn cjk_drop_cap_char(c: char) -> bool {
    upright_in_vertical(c) && c.is_alphanumeric() && !matches!(c, '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ')
}

/// Characters set upright (unrotated) in vertical text.
pub fn upright_in_vertical(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x11FF | 0x2E80..=0x2FFF | 0x3000..=0x30FF | 0xFE10..=0xFE4F | 0x3100..=0x31FF | 0x3200..=0x9FFF
        | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xF900..=0xFAFF | 0xFF01..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x20000..=0x3FFFF)
}

#[derive(Clone, Debug)]
pub struct Line {
    pub column: u32,
    /// Baseline y in frame inner space.
    pub baseline: f64,
    /// Line slot (column minus wrap) horizontal extent.
    pub x0: f64,
    pub x1: f64,
    pub ascent: f64,
    pub descent: f64,
    pub leading: f64,
    /// Story byte range (excluding the paragraph separator).
    pub range: Range<usize>,
    pub para: usize,
    pub glyphs: Vec<PlacedGlyph>,
    pub hyphenated: bool,
    pub first_in_para: bool,
    pub last_in_para: bool,
    /// x after the last glyph (caret at line end).
    pub end_x: f64,
    /// Word-space ratio actually used vs desired (H&J violation highlighting), 1.0 = desired.
    pub spacing: f64,
    /// H&J violation: 0 = within the paragraph's minimum/maximum word spacing, 1–3 = how far out
    /// (Preferences › Composition › Highlight H&J Violations shades).
    pub hj: u8,
    /// The paragraph's Keep Options couldn't be honoured here (Highlight Keep Violations).
    pub keep_violation: bool,
    /// The drop cap a paragraph's first line starts with (its first glyphs, set down to a later
    /// line's baseline).
    pub drop_cap: Option<DropCapBox>,
    /// Centred or right-aligned but too wide for its measure, so it starts at the measure's start
    /// and runs out past the end instead of past the start.
    pub pinned_to_start: bool,
    /// How far the line's text is moved in for a drop cap beside it, the drop cap's own line
    /// included; 0 for every other line.
    pub cap_indent: f64,
}

/// Where a drop cap sits (frame inner space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropCapBox {
    /// Story bytes from its line's start up to here are the drop cap's.
    pub end: usize,
    /// Its baseline.
    pub baseline: f64,
    /// The area it covers: from its line's top down to the text below its baseline.
    pub rect: Rect,
}

/// A paragraph rule, border or shading in frame inner space: `rect` filled, or `path` (non-zero
/// winding) when it has one, with `rect` its bounds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Deco {
    pub rect: Rect,
    pub color: String,
    pub tint: f32,
    pub path: Option<designcraft_geom::BezPath>,
    /// Shown on screen only (not printed or exported).
    pub nonprinting: bool,
    /// Set to overprint (paragraph shading or border).
    pub overprint: bool,
    /// The paragraphs (story indices, as [`Line::para`]) a rule, shading or border belongs to;
    /// `None` for the frame's own (column rules, the footnote separator).
    pub paras: Option<Range<usize>>,
    /// What part of its paragraphs it draws: Justify in a table cell moves each by its role.
    pub role: DecoRole,
}

/// What part of its paragraphs a [`Deco`] draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DecoRole {
    /// Shading, a border or one of its edges, spanning its paragraphs' lines (or the frame's own).
    #[default]
    Box,
    /// A rule above: it stays with its paragraph's first line.
    RuleAbove,
    /// A rule below: it stays with its paragraph's last line.
    RuleBelow,
}

#[derive(Clone, Debug, Default)]
pub struct FrameText {
    pub frame: ItemId,
    /// Vertical Type frame (upright glyphs turn back in it).
    pub vertical: bool,
    pub lines: Vec<Line>,
    pub decos: Vec<Deco>,
    /// Byte range of the story shown in this frame.
    pub range: Range<usize>,
    /// Column rectangles (inner space) for drawing column guides / hit testing.
    pub columns: Vec<Rect>,
    /// Height the text needs (for auto-sizing), from the text area top.
    pub content_height: f64,
    /// Table fragments placed in this frame (each also has a glyph-less line in `lines`).
    pub tables: Vec<TableFrag>,
    /// Footnotes placed at the bottom of this frame's columns.
    pub notes: Vec<PlacedNote>,
    /// Anchored objects placed in this frame's lines.
    pub objects: Vec<PlacedObject>,
}

/// An anchored object placed in the text.
#[derive(Clone, Debug)]
pub struct PlacedObject {
    /// Index in the story's [`Story::objects`].
    pub index: usize,
    /// Source item retained for anonymous footnote and cell stories.
    pub object: Arc<designcraft_doc::AnchoredObject>,
    /// Top-left of the object in frame inner space.
    pub origin: Point,
    pub size: (f64, f64),
    /// The line it sits on (or above).
    pub line: usize,
    x: f64,
    text_ascent: f64,
}

/// A footnote composed at the bottom of a column.
#[derive(Clone, Debug)]
pub struct PlacedNote {
    /// Footnote id (in the story's [`Story::notes`]) and its index there.
    pub id: u64,
    pub index: usize,
    pub column: u32,
    /// The number shown.
    pub label: String,
    /// Where the footnote's composed text (its frame 0) sits in the frame.
    pub origin: Point,
    /// Area of the footnote in frame inner space.
    pub rect: Rect,
    pub text: Arc<ComposedStory>,
    /// The footnote's story text (exporters map glyphs back to text).
    pub source: Arc<str>,
}

#[derive(Clone, Debug, Default)]
pub struct ComposedStory {
    pub story: StoryId,
    pub rev: u64,
    pub frames: Vec<FrameText>,
    /// First byte that didn't fit (overset text), if any.
    pub overset_at: Option<usize>,
    pub styles: Vec<RunStyle>,
    pub text_len: usize,
}

impl ComposedStory {
    pub fn is_overset(&self) -> bool {
        self.overset_at.is_some()
    }
    pub fn frame(&self, id: ItemId) -> Option<&FrameText> {
        self.frames.iter().find(|f| f.frame == id)
    }
    /// Number of lines in all frames.
    pub fn line_count(&self) -> usize {
        self.frames.iter().map(|f| f.lines.len()).sum()
    }
}

/// A text-wrap exclusion in a frame's inner space.
#[derive(Clone, Debug, PartialEq)]
pub struct Exclusion {
    /// Bounding box, offsets included.
    pub rect: Rect,
    pub mode: WrapMode,
    /// Where text may go beside the object. Spine sides are resolved to `LeftSide`/`RightSide`.
    pub side: WrapSide,
    /// Contour wrap, or a custom boundary: the outline the text follows (None wraps around `rect`).
    pub contour: Option<Contour>,
    /// An anchored object in the frame's own story: it wraps only lines that start after this
    /// story byte (its anchor).
    pub after: Option<usize>,
    /// For an anchored object in the frame's own story: the baseline of the line holding its
    /// anchor when the exclusion was taken from it.
    pub anchor_baseline: Option<f64>,
}

impl Exclusion {
    /// Does the exclusion wrap a line starting at story byte `line_start`? An own-story anchored
    /// object wraps only the lines after its anchor.
    pub fn wraps_line(&self, line_start: usize) -> bool {
        self.after.is_none_or(|a| a < line_start)
    }
}

/// An object outline for contour wrap: closed polylines in the frame's inner space and the
/// distance text keeps from them.
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    pub rings: Vec<Vec<Point>>,
    /// The frame path of an outline taken from a placed graphic: the frame clips the graphic, so
    /// the outline counts only within it (empty: no clip).
    pub clip: Vec<Vec<Point>>,
    /// The placed graphic's clipping path, for an outline traced from the graphic's pixels: the
    /// outline counts only inside it too (empty: none). An inverted clipping path is filled
    /// even-odd ([`designcraft_doc::Graphic::clip_region`]).
    pub graphic_clip: Vec<Vec<Point>>,
    pub graphic_clip_even_odd: bool,
    /// Horizontal and vertical reach in the text frame's inner space.
    pub offset: [f64; 2],
}

/// A filled shape: closed polylines and their fill rule (non-zero, or even-odd).
#[derive(Clone, Copy)]
struct Region<'a> {
    rings: &'a [Vec<Point>],
    even_odd: bool,
}

impl Region<'_> {
    fn nonzero(rings: &[Vec<Point>]) -> Region<'_> {
        Region { rings, even_odd: false }
    }

    /// Is a point with this winding number filled?
    fn fills(self, winding: i32) -> bool {
        if self.even_odd { winding % 2 != 0 } else { winding != 0 }
    }
}

/// A stroke's reach as the wrap uses it: never negative, and none when it is not a finite number
/// (an absurd stroke weight), so the wrap goes on without the stroke instead of vanishing.
fn finite_reach(r: f64) -> f64 {
    if r.is_finite() { r.max(0.0) } else { 0.0 }
}

/// Points a contour outline may have; a larger outline wraps around its bounding box.
pub const MAX_CONTOUR_POINTS: usize = 8192;
/// Flattening tolerance (points) for a contour outline.
#[cfg(test)]
const CONTOUR_TOLERANCE: f64 = 0.25;
/// Flattening tolerance as a share of the outline's extent, for an outline so large that the fixed
/// tolerance would cut its curves into millions of points: the points a curve is cut into grow with
/// the square root of its size over the tolerance, so this bounds them however large it is.
#[cfg(test)]
const CONTOUR_RELATIVE_TOLERANCE: f64 = 1e-4;
/// Largest outline extent flattened at all: past this, kurbo's subdivision count (from squared
/// distances) overflows to infinity and it tries to reserve that many pieces.
#[cfg(test)]
const MAX_CONTOUR_EXTENT: f64 = 1e100;

/// Edge visits a clipped contour may take for one line band; past it, the line's spans come from
/// the two shapes' projections instead of their intersection.
const MAX_CLIPPED_WORK: usize = 1 << 20;

impl Contour {
    /// The outline of `path` (after `to_inner`), flattened; None if it is empty or too detailed.
    #[cfg(test)]
    fn of(path: &designcraft_geom::BezPath, to_inner: designcraft_geom::Affine, offset: [f64; 2]) -> Option<Contour> {
        let rings = flatten_rings(path, to_inner)?;
        offset.iter().all(|o| o.is_finite()).then_some(Contour {
            rings,
            clip: Vec::new(),
            graphic_clip: Vec::new(),
            graphic_clip_even_odd: false,
            offset: offset.map(|o| o.max(0.0)),
        })
    }

    /// This outline counted only within `frame` (after `to_inner`); unclipped if the frame is
    /// empty or too detailed.
    #[cfg(test)]
    fn within(self, frame: &designcraft_geom::BezPath, to_inner: designcraft_geom::Affine) -> Contour {
        match flatten_rings(frame, to_inner) {
            Some(clip) => Contour { clip, ..self },
            None => self,
        }
    }

    /// The outline mapped by `a`.
    fn transformed(self, a: designcraft_geom::Affine) -> Contour {
        let map = |rings: Vec<Vec<Point>>| rings.into_iter().map(|r| r.into_iter().map(|p| a * p).collect()).collect();
        let [x, y] = self.offset;
        let [xx, yx, xy, yy, ..] = a.as_coeffs();
        Contour {
            rings: map(self.rings),
            clip: map(self.clip),
            graphic_clip: map(self.graphic_clip),
            graphic_clip_even_odd: self.graphic_clip_even_odd,
            offset: [xx.abs() * x + xy.abs() * y, yx.abs() * x + yy.abs() * y],
        }
    }

    /// The clips the outline counts within.
    fn clips(&self) -> impl Iterator<Item = Region<'_>> {
        let frame = (!self.clip.is_empty()).then(|| Region::nonzero(&self.clip));
        let graphic = (!self.graphic_clip.is_empty()).then_some(Region { rings: &self.graphic_clip, even_odd: self.graphic_clip_even_odd });
        frame.into_iter().chain(graphic)
    }

    fn bounds(&self) -> Rect {
        let Some(mut r) = rings_bounds(&self.rings) else { return Rect::ZERO };
        for c in self.clips() {
            if let Some(b) = rings_bounds(c.rings) {
                r = r.intersect(b);
            }
        }
        r.inflate(self.offset[0], self.offset[1])
    }

    /// Horizontal extent of the outline (offset included) within the band `y0..y1`: the band is
    /// widened by the offset, the outline's x-range there is limited to the clip's x-range there,
    /// then widened by the offset too.
    fn band_extent(&self, y0: f64, y1: f64) -> Option<(f64, f64)> {
        let [x_offset, y_offset] = self.offset;
        let (y0, y1) = (y0 - y_offset, y1 + y_offset);
        let (mut lo, mut hi) = rings_band_extent(&self.rings, y0, y1)?;
        for c in self.clips() {
            let (a, b) = rings_band_extent(c.rings, y0, y1)?;
            (lo, hi) = (lo.max(a), hi.min(b));
        }
        (lo <= hi).then_some((lo - x_offset, hi + x_offset))
    }

    /// Occupied intervals across the whole line band, preserving gaps between parts of a
    /// concave or compound outline. Project boundary edges and the filled middle slice: any
    /// area that starts or ends inside the band is bounded by those projected edges.
    fn band_spans(&self, y0: f64, y1: f64) -> Vec<(f64, f64)> {
        let [x_offset, y_offset] = self.offset;
        let (low, high) = (y0 - y_offset, y1 + y_offset);
        if !low.is_finite() || !high.is_finite() || high < low {
            return self.band_extent(y0, y1).into_iter().collect();
        }
        let mut spans = rings_band_spans(Region::nonzero(&self.rings), low, high);
        // Extremely fragmented imported paths use the conservative outer extent, bounding the
        // work of subtracting intervals from every line. A traced 128-column mask stays below it.
        if spans.len() > 128 {
            return self.band_extent(y0, y1).into_iter().collect();
        }
        let clips: Vec<Region> = self.clips().collect();
        if !clips.is_empty() {
            let projected: Vec<Vec<(f64, f64)>> = clips.iter().map(|c| rings_band_spans(*c, low, high)).collect();
            // A fragmented clip, or shapes too detailed to compare within each line's budget,
            // take the common part of the projections, which can block more than the clips show.
            let mut shapes = vec![Region::nonzero(&self.rings)];
            shapes.extend(&clips);
            let exact = if projected.iter().any(|p| p.len() > 128) { None } else { clipped_band_spans(&shapes, low, high) };
            spans = exact.unwrap_or_else(|| projected.iter().fold(spans, |s, p| intersect_spans(&s, p)));
        }
        merge_spans(spans.into_iter().map(|(a, b)| (a - x_offset, b + x_offset)).collect())
    }
}

/// The sorted spans in both `a` and `b` (each sorted and merged). A zero-width span (a vertical
/// open path) is kept where the other covers it.
fn intersect_spans(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while let (Some(&(p, q)), Some(&(r, s))) = (a.get(i), b.get(j)) {
        let (lo, hi) = (p.max(r), q.min(s));
        if lo < hi || (lo == hi && (p == q || r == s)) {
            out.push((lo, hi));
        }
        if q < s {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Occupied intervals across the band `y0..y1` of the part of the plane inside every one of
/// `shapes` (an outline and its clips). A vertical line through a point of that part either
/// crosses the middle of the band inside all the shapes, or stops inside the band on an edge of
/// one shape that lies inside the others. The spans are the middle slice of all the shapes and
/// the parts of each shape's edges in the band that lie inside the others, so a part of the
/// outline outside a clip blocks nothing, even where it shares x positions with the clip in the
/// same band. Only the edges that reach the band are visited. None when that takes more than
/// [`MAX_CLIPPED_WORK`] edge visits.
fn clipped_band_spans(shapes: &[Region], y0: f64, y1: f64) -> Option<Vec<(f64, f64)>> {
    let middle = y0 * 0.5 + y1 * 0.5;
    let mut slices = shapes.iter().map(|s| merge_spans(middle_spans(*s, middle)));
    let first = slices.next()?;
    let mut spans = slices.fold(first, |a, b| intersect_spans(&a, &b));
    let banded: Vec<BandEdges> = shapes.iter().map(|s| BandEdges::of(*s, y0, y1)).collect();
    let mut budget = MAX_CLIPPED_WORK;
    for k in 0..banded.len() {
        edges_inside(&banded, k, y0, y1, &mut budget, &mut spans)?;
    }
    Some(merge_spans(spans))
}

/// The edges of a shape that reach a line band, with a margin above and below. Every point
/// [`segment_inside`] tests lies within the margin, and an edge that doesn't reach a point's y
/// neither crosses the ray from it nor passes within a hair of it, so these edges give the same
/// inside and on-edge answers as the whole shape for those points.
struct BandEdges {
    edges: Vec<(Point, Point)>,
    even_odd: bool,
}

impl BandEdges {
    /// Margin added above and below the band; well above the side step in [`segment_inside`].
    const MARGIN: f64 = 1e-3;

    fn of(shape: Region, y0: f64, y1: f64) -> BandEdges {
        let (lo, hi) = (y0 - Self::MARGIN, y1 + Self::MARGIN);
        let mut edges = Vec::new();
        for ring in shape.rings {
            let Some(&last) = ring.last() else { continue };
            let mut a = last;
            for &b in ring {
                if a.y.max(b.y) >= lo && a.y.min(b.y) <= hi {
                    edges.push((a, b));
                }
                a = b;
            }
        }
        BandEdges { edges, even_odd: shape.even_odd }
    }

    /// Is a point with this winding number filled?
    fn fills(&self, winding: i32) -> bool {
        if self.even_odd { winding % 2 != 0 } else { winding != 0 }
    }
}

/// Takes `n` edge visits from `budget`; None when it doesn't hold that many.
fn spend(budget: &mut usize, n: usize) -> Option<()> {
    *budget = budget.checked_sub(n)?;
    Some(())
}

/// Pushes to `out` the x-ranges of the parts of the edges of `shapes[k]` within the band `y0..y1`
/// that bound the part of the plane inside all of `shapes` ([`segment_inside`]). None when
/// `budget` runs out.
fn edges_inside(shapes: &[BandEdges], k: usize, y0: f64, y1: f64, budget: &mut usize, out: &mut Vec<(f64, f64)>) -> Option<()> {
    let n = shapes.iter().map(|o| o.edges.len()).sum::<usize>().max(1);
    for &(a, b) in &shapes.get(k)?.edges {
        let dy = b.y - a.y;
        if a.y.max(b.y) >= y0 && a.y.min(b.y) <= y1 {
            let (t0, t1) = if dy.abs() < 1e-12 {
                (0.0, 1.0)
            } else {
                let (u, v) = ((y0 - a.y) / dy, (y1 - a.y) / dy);
                (u.min(v).clamp(0.0, 1.0), u.max(v).clamp(0.0, 1.0))
            };
            let (p, q) = (a + (b - a) * t0, a + (b - a) * t1);
            segment_inside(p, q, shapes, k, n, budget, out)?;
        }
    }
    Some(())
}

/// Pushes to `out` the x-ranges of the parts of segment `p`–`q`, an edge of `shapes[k]`, that
/// bound the part of the plane inside all of `shapes` (`n` edges in all). The segment is split
/// where it meets the other shapes' edges, and each piece is tested at its middle: it counts when
/// the points just beside it on one side are inside all the shapes. Where `shapes[k]` has no area
/// on either side (an open path), it counts when it is inside the other shapes or on their
/// boundary. Each pass over the edges takes `n` from `budget`; None when it runs out.
fn segment_inside(p: Point, q: Point, shapes: &[BandEdges], k: usize, n: usize, budget: &mut usize, out: &mut Vec<(f64, f64)>) -> Option<()> {
    let r = q - p;
    let len2 = r.hypot2();
    if !len2.is_finite() {
        return Some(());
    }
    let at = |t: f64| p + r * t;
    let in_others = |pt: Point| shapes.iter().enumerate().all(|(i, s)| i == k || inside_or_on(s, pt));
    spend(budget, n)?;
    if len2 < 1e-24 {
        if in_others(p) {
            out.push((p.x, p.x));
        }
        return Some(());
    }
    // A step to either side of the segment, well above rounding at page coordinates.
    let side = r.turn_90() * (1e-6 / len2.sqrt());
    let bounds_the_part = |m: Point| {
        let own = shapes.get(k);
        let in_own = |pt: Point| own.is_some_and(|s| inside_or_on(s, pt));
        let (a, b) = (m + side, m - side);
        match (in_own(a), in_own(b)) {
            (false, false) => in_others(m),
            (ia, ib) => (ia && in_others(a)) || (ib && in_others(b)),
        }
    };
    let (ylo, yhi) = (p.y.min(q.y), p.y.max(q.y));
    let mut ts = vec![0.0, 1.0];
    for &(c, d) in shapes.iter().enumerate().filter(|(i, _)| *i != k).flat_map(|(_, s)| &s.edges) {
        if c.y.max(d.y) >= ylo - 1e-9 && c.y.min(d.y) <= yhi + 1e-9 {
            let e = d - c;
            let denom = r.cross(e);
            let w = c - p;
            if denom.abs() > 1e-12 * (len2 * e.hypot2()).sqrt() {
                let (t, u) = (w.cross(e) / denom, w.cross(r) / denom);
                if (-1e-9..=1.0 + 1e-9).contains(&u) && (0.0..=1.0).contains(&t) {
                    ts.push(t);
                }
            } else if w.cross(r).abs() <= 1e-9 * len2.sqrt() {
                // Collinear: the edge's ends split the segment.
                for t in [w.dot(r) / len2, (d - p).dot(r) / len2] {
                    if (0.0..=1.0).contains(&t) {
                        ts.push(t);
                    }
                }
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    for w in ts.windows(2) {
        let (u, v) = (w[0], w[1]);
        spend(budget, 3 * n)?;
        if bounds_the_part(at(u * 0.5 + v * 0.5)) {
            let (x0, x1) = (at(u).x, at(v).x);
            out.push((x0.min(x1), x0.max(x1)));
        }
    }
    Some(())
}

/// Is `pt`, a point within the band of `shape`'s edges, inside the shape or within a hair of one
/// of its edges?
fn inside_or_on(shape: &BandEdges, pt: Point) -> bool {
    let mut winding = 0i32;
    for &(a, b) in &shape.edges {
        let e = b - a;
        let len2 = e.hypot2();
        let t = if len2 > 0.0 { ((pt - a).dot(e) / len2).clamp(0.0, 1.0) } else { 0.0 };
        if (a + e * t - pt).hypot2() < 1e-18 {
            return true;
        }
        if (a.y <= pt.y && pt.y < b.y) || (b.y <= pt.y && pt.y < a.y) {
            let x = a.x + (pt.y - a.y) / e.y * e.x;
            if x > pt.x {
                winding += if e.y > 0.0 { 1 } else { -1 };
            }
        }
    }
    shape.fills(winding)
}

/// Sorted, overlapping spans joined. Zero-width spans (a vertical edge of an open path) are kept:
/// the wrap offset widens them, and without one they still split the line there.
fn merge_spans(mut spans: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    spans.retain(|(a, b)| a.is_finite() && b.is_finite() && b >= a);
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in spans {
        if let Some(last) = out.last_mut().filter(|last| a <= last.1 + 1e-9) {
            last.1 = last.1.max(b);
        } else {
            out.push((a, b));
        }
    }
    out
}

fn rings_band_spans(shape: Region, y0: f64, y1: f64) -> Vec<(f64, f64)> {
    let mut spans = middle_spans(shape, y0 * 0.5 + y1 * 0.5);
    for ring in shape.rings {
        let Some(&last) = ring.last() else { continue };
        let mut a = last;
        for &b in ring {
            let dy = b.y - a.y;
            if a.y.max(b.y) >= y0 && a.y.min(b.y) <= y1 {
                let (t0, t1) = if dy.abs() < 1e-12 {
                    (0.0, 1.0)
                } else {
                    let (u, v) = ((y0 - a.y) / dy, (y1 - a.y) / dy);
                    (u.min(v).clamp(0.0, 1.0), u.max(v).clamp(0.0, 1.0))
                };
                let (x0, x1) = (a.x + t0 * (b.x - a.x), a.x + t1 * (b.x - a.x));
                spans.push((x0.min(x1), x0.max(x1)));
            }
            a = b;
        }
    }
    merge_spans(spans)
}

/// The intervals of the line at height `middle` inside `shape`, unsorted.
fn middle_spans(shape: Region, middle: f64) -> Vec<(f64, f64)> {
    let mut spans = Vec::new();
    let mut crossings = Vec::new();
    for ring in shape.rings {
        let Some(&last) = ring.last() else { continue };
        let mut a = last;
        for &b in ring {
            let dy = b.y - a.y;
            if (a.y <= middle && middle < b.y) || (b.y <= middle && middle < a.y) {
                let x = a.x + (middle - a.y) / dy * (b.x - a.x);
                if x.is_finite() {
                    crossings.push((x, if dy > 0.0 { 1i32 } else { -1 }));
                }
            }
            a = b;
        }
    }
    crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut winding = 0i32;
    let mut previous = None;
    for (x, delta) in crossings {
        if shape.fills(winding)
            && let Some(start) = previous
        {
            spans.push((start, x));
        }
        winding += delta;
        previous = Some(x);
    }
    spans
}

/// The closed polylines of `path` (after `to_inner`), flattened; None if it is empty or too detailed.
#[cfg(test)]
fn flatten_rings(path: &designcraft_geom::BezPath, to_inner: designcraft_geom::Affine) -> Option<Vec<Vec<Point>>> {
    // Every element flattens to at least one point.
    if path.elements().len() > MAX_CONTOUR_POINTS {
        return None;
    }
    let path = to_inner * path.clone();
    let extent = control_extent(&path);
    if extent > MAX_CONTOUR_EXTENT {
        return None;
    }
    let tolerance = (extent * CONTOUR_RELATIVE_TOLERANCE).max(CONTOUR_TOLERANCE);
    let mut rings: Vec<Vec<Point>> = Vec::new();
    let mut n = 0usize;
    let mut too_many = false;
    designcraft_geom::kurbo::flatten(path.elements().iter().copied(), tolerance, |el| {
        n += 1;
        too_many |= n > MAX_CONTOUR_POINTS;
        // Past the limit the outline is given up: keep nothing more.
        if too_many {
            return;
        }
        match el {
            designcraft_geom::PathEl::MoveTo(p) => rings.push(vec![p]),
            designcraft_geom::PathEl::LineTo(p) => match rings.last_mut() {
                Some(r) => r.push(p),
                None => rings.push(vec![p]),
            },
            _ => {}
        }
    });
    rings.retain(|r| r.len() >= 2 && r.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    (!too_many && !rings.is_empty()).then_some(rings)
}

/// The larger side of the box around `path`'s end and control points (0 without any; infinite if any is not finite).
#[cfg(test)]
fn control_extent(path: &designcraft_geom::BezPath) -> f64 {
    use designcraft_geom::PathEl;
    let (mut lo, mut hi) = (Point::new(f64::INFINITY, f64::INFINITY), Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    let mut all_finite = true;
    let mut add = |p: Point| {
        if p.x.is_finite() && p.y.is_finite() {
            lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
        } else {
            all_finite = false;
        }
    };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => add(p),
            PathEl::QuadTo(a, b) => [a, b].into_iter().for_each(&mut add),
            PathEl::CurveTo(a, b, c) => [a, b, c].into_iter().for_each(&mut add),
            PathEl::ClosePath => {}
        }
    }
    // A non-finite point must not slip past the extent limit, so report it as unbounded.
    if !all_finite {
        return f64::INFINITY;
    }
    if lo.x > hi.x {
        return 0.0;
    }
    // Finite points far apart can still be an infinite distance apart.
    (hi.x - lo.x).max(hi.y - lo.y).min(f64::MAX)
}

fn rings_bounds(rings: &[Vec<Point>]) -> Option<Rect> {
    let mut pts = rings.iter().flatten();
    let &p0 = pts.next()?;
    Some(pts.fold(Rect::from_points(p0, p0), |r, &p| r.union_pt(p)))
}

/// Horizontal extent of closed polylines within the band `y0..y1`.
fn rings_band_extent(rings: &[Vec<Point>], y0: f64, y1: f64) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for ring in rings {
        let Some(&last) = ring.last() else { continue };
        let mut p = last;
        for &q in ring {
            let (a, b) = (p, q);
            p = q;
            if a.y.max(b.y) < y0 || a.y.min(b.y) > y1 {
                continue;
            }
            let dy = b.y - a.y;
            let (t0, t1) = if dy.abs() < 1e-12 {
                (0.0, 1.0)
            } else {
                let (ta, tb) = ((y0 - a.y) / dy, (y1 - a.y) / dy);
                (ta.min(tb).clamp(0.0, 1.0), ta.max(tb).clamp(0.0, 1.0))
            };
            for t in [t0, t1] {
                let x = a.x + t * (b.x - a.x);
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
    }
    (lo <= hi).then_some((lo, hi))
}

fn group_has_bounds(it: &Item, depth: usize) -> bool {
    if depth > MAX_WRAP_DEPTH {
        return false;
    }
    it.children().iter().any(|c| if c.shape == designcraft_doc::Shape::Group { group_has_bounds(c, depth + 1) } else { c.path.bounds().is_some() })
}

/// The wrap exclusion of `other` (an item whose inner space maps to the spread by `xf`) for a
/// frame whose inner space is reached from the spread by `inv`. `left_page` places the object on
/// a left page (for the spine sides).
pub fn exclusion(doc: &Document, other: &Item, xf: Affine, inv: Affine, left_page: bool) -> Exclusion {
    let group = other.shape == designcraft_doc::Shape::Group;
    let b = if group {
        group_has_bounds(other, 0).then(|| (xf * other.xf.inverse()).transform_rect_bbox(other.bounds()))
    } else {
        other.path.transformed(xf).bounds()
    };
    // The offsets are measured from the outer edge of the stroke (a group has none of its own). The
    // stroke reaches `outset` in the object's own units and is drawn through `xf`.
    let outset = if group { 0.0 } else { other.stroke_outset() };
    let e = wrap_exclusion(&other.wrap, b, outset, || (!group).then(|| contour_path(doc, other, &other.wrap)), xf, inv, left_page);
    nothing_visible_wraps_nothing(doc, other, &other.wrap, e)
}

/// The wrap exclusion of the graphic placed in frame `it` (arguments as for [`exclusion`]): around
/// the part of the graphic the frame shows. None if there is no graphic or it is not shown.
pub fn graphic_exclusion(doc: &Document, it: &Item, xf: Affine, inv: Affine, left_page: bool) -> Option<Exclusion> {
    let g = it.graphic()?;
    let shown = g.shown_bounds(it.inner_bounds())?;
    let wrap = graphic_wrap_in_frame(g);
    let e = wrap_exclusion(&wrap, Some(xf.transform_rect_bbox(shown)), 0.0, || Some(contour_path(doc, it, &wrap)), xf, inv, left_page);
    Some(nothing_visible_wraps_nothing(doc, it, &wrap, e))
}

/// Visual text-wrap boundary polylines for `it` in spread space (empty when `it.wrap.mode == None`
/// or nothing visible wraps). `parent` maps `it`'s parent space to the spread.
pub fn wrap_outline(doc: &Document, it: &Item, parent: Affine) -> Vec<Vec<Point>> {
    if it.wrap.mode == WrapMode::None {
        return Vec::new();
    }
    let xf = parent * it.xf;
    let group = it.shape == designcraft_doc::Shape::Group;
    let b = if group { group_has_bounds(it, 0).then(|| parent.transform_rect_bbox(it.bounds())) } else { it.path.transformed(xf).bounds() };
    let outset = if group { 0.0 } else { it.stroke_outset() };
    ring_points(wrap_boundary_rings(doc, it, &it.wrap, b, outset, || (!group).then(|| contour_path(doc, it, &it.wrap)), xf))
}

/// Visual text-wrap boundary polylines for the graphic placed in `it` in spread space (empty when
/// there is no graphic, none of it is shown, `g.wrap.mode == None`, or nothing visible wraps).
pub fn graphic_wrap_outline(doc: &Document, it: &Item, parent: Affine) -> Vec<Vec<Point>> {
    let Some(g) = it.graphic() else { return Vec::new() };
    if g.wrap.mode == WrapMode::None {
        return Vec::new();
    }
    let Some(shown) = g.shown_bounds(it.inner_bounds()) else { return Vec::new() };
    let xf = parent * it.xf;
    let wrap = graphic_wrap_in_frame(g);
    ring_points(wrap_boundary_rings(doc, it, &wrap, Some(xf.transform_rect_bbox(shown)), 0.0, || Some(contour_path(doc, it, &wrap)), xf))
}

/// The wrap of graphic `g`, its custom boundary moved from the graphic's own space (InDesign
/// stores it there) into the frame's inner space.
fn graphic_wrap_in_frame(g: &designcraft_doc::Graphic) -> std::borrow::Cow<'_, designcraft_doc::TextWrap> {
    let mut wrap = std::borrow::Cow::Borrowed(&g.wrap);
    if let Some(path) = &g.wrap.path {
        wrap.to_mut().path = Some(Box::new(path.transformed(g.xf)));
    }
    wrap
}

/// The outline a text wrap of `it` follows, as a path to edit in the wrap's own space: the item's
/// inner space, or the placed graphic's for `content` (the graphic's wrap). That is the custom
/// boundary when the wrap has one, else the outline it resolves to with its offsets, as corner
/// points within a quarter point of it on the spread. None when that wrap is off or has no
/// outline. `parent` maps `it`'s parent space to the spread, as for [`wrap_outline`].
pub fn wrap_edit_path(doc: &Document, it: &Item, parent: Affine, content: bool) -> Option<designcraft_geom::PathData> {
    use designcraft_geom::{PathData, SubPath};
    let wrap = it.wrap_of(content);
    if wrap.mode == WrapMode::None {
        return None;
    }
    if let Some(p) = &wrap.path {
        return Some(PathData::clone(p));
    }
    // Resolved on the spread, where composition applies the offsets and takes the bounding box,
    // then carried into the wrap's space, which the custom boundary maps out of the same way.
    let xf = parent * it.xf;
    let (b, to_wrap) = if content {
        let g = it.graphic()?;
        (g.shown_bounds(it.inner_bounds()).map(|r| xf.transform_rect_bbox(r)), (xf * g.xf).inverse())
    } else if it.is_group() {
        return None;
    } else {
        (it.path.transformed(xf).bounds(), xf.inverse())
    };
    let outset = if content { 0.0 } else { it.stroke_outset() };
    let rings = wrap_boundary_rings(doc, it, wrap, b, outset, || Some(contour_path(doc, it, wrap)), xf);
    let subpaths: Vec<SubPath> = rings
        .into_iter()
        .filter_map(|r| {
            let mut pts = r.points;
            if r.closed && pts.len() > 1 && pts.first().zip(pts.last()).is_some_and(|(a, b)| (*a - *b).hypot() < 1e-9) {
                pts.pop();
            }
            let mut simple = designcraft_geom::freehand::simplify(&pts, 0.25);
            if r.closed && simple.len() < 3 {
                simple = pts;
            }
            let pts: Vec<Point> = simple.into_iter().map(|p| to_wrap * p).collect();
            (pts.len() >= if r.closed { 3 } else { 2 } && pts.iter().all(|p| p.x.is_finite() && p.y.is_finite()))
                .then(|| SubPath::polyline(&pts, r.closed))
        })
        .collect();
    (!subpaths.is_empty()).then(|| PathData::new(subpaths))
}

fn ring_points(rings: Vec<designcraft_geom::offset::Polyline>) -> Vec<Vec<Point>> {
    rings.into_iter().map(|r| r.points).collect()
}

fn wrap_boundary_rings(
    doc: &Document,
    it: &Item,
    wrap: &designcraft_doc::TextWrap,
    b: Option<Rect>,
    outset: f64,
    outline: impl FnOnce() -> Option<Outline>,
    xf: Affine,
) -> Vec<designcraft_geom::offset::Polyline> {
    if is_empty_alpha_wrap(doc, it, wrap) {
        return Vec::new();
    }
    // A custom boundary already includes the offsets.
    if let Some(p) = &wrap.path {
        return match resolve_custom_path(p, xf, wrap.mode) {
            ResolvedContour::Rings(rings) => rings,
            ResolvedContour::FallbackBox(fb) => rect_ring(fb),
        };
    }
    let Some(b) = b else {
        return Vec::new();
    };
    if !wrap.offsets.iter().all(|v| v.is_finite()) {
        return Vec::new();
    }
    let reach = stroke_reach(outset, xf);
    if wrap.mode == WrapMode::Contour
        && let Some(src) = outline()
    {
        // The boundary drawn on the canvas is one round offset, so it keeps the larger reach on every
        // side; composition keeps the reach on each axis (see `wrap_exclusion`).
        let reach = contour_reach(&src, reach);
        return match resolve_contour(b, &src, xf, wrap.offsets, reach, reach.0.max(reach.1)) {
            ResolvedContour::Rings(rings) => rings,
            ResolvedContour::FallbackBox(fb) => rect_ring(fb),
        };
    }
    let o = wrap.offsets;
    rect_ring(Rect::new(b.x0 - o[1] - reach.0, b.y0 - o[0] - reach.1, b.x1 + o[3] + reach.0, b.y1 + o[2] + reach.1))
}

/// How far a stroke reaching `outset` in an object's own units reaches on the spread along x and
/// along y when drawn through `xf`: the extent of the transformed disk its round reach sweeps. A
/// reach that is not finite (an absurd stroke weight) counts as none.
fn stroke_reach(outset: f64, xf: Affine) -> (f64, f64) {
    let [xa, xb, xc, xd, ..] = xf.as_coeffs();
    (finite_reach(outset * xa.hypot(xc)), finite_reach(outset * xb.hypot(xd)))
}

/// The stroke reach a contour wrap along `src` keeps: only an outline that is the frame's own path
/// lies along the stroke. One taken from the placed graphic (clipped by the frame) keeps the
/// offset alone, as the stroke is not at its edges.
fn contour_reach(src: &Outline, reach: (f64, f64)) -> (f64, f64) {
    if src.frame.is_none() { reach } else { (0.0, 0.0) }
}

enum ResolvedContour {
    Rings(Vec<designcraft_geom::offset::Polyline>),
    FallbackBox(Rect),
}

fn resolve_custom_path(p: &designcraft_geom::PathData, xf: Affine, mode: WrapMode) -> ResolvedContour {
    if matches!(mode, WrapMode::BoundingBox | WrapMode::Contour)
        && let Some(rings) = designcraft_geom::offset::outline_parts(&(xf * p.to_bezpath()), &[], 0.0)
    {
        return ResolvedContour::Rings(rings);
    }
    match p.transformed(xf).bounds() {
        Some(fb) => ResolvedContour::FallbackBox(fb),
        None => ResolvedContour::Rings(Vec::new()),
    }
}

/// The contour of `src` kept `offsets[0]` plus `ring_reach` away (a round offset), or, when it is
/// too detailed, its bounds kept the stroke's `reach` (on the spread, along x and along y) further
/// than the offsets.
fn resolve_contour(b: Rect, src: &Outline, xf: Affine, offsets: [f64; 4], reach: (f64, f64), ring_reach: f64) -> ResolvedContour {
    if !offsets.iter().all(|v| v.is_finite()) {
        return ResolvedContour::Rings(Vec::new());
    }
    let d = offsets[0].max(0.0) + ring_reach;
    match contour_offset_rings(src, xf, d) {
        Some(rings) => ResolvedContour::Rings(rings),
        None => ResolvedContour::FallbackBox(Rect::new(
            b.x0 - offsets[1] - reach.0,
            b.y0 - offsets[0] - reach.1,
            b.x1 + offsets[3] + reach.0,
            b.y1 + offsets[2] + reach.1,
        )),
    }
}

fn contour_offset_rings(src: &Outline, xf: Affine, offset: f64) -> Option<Vec<designcraft_geom::offset::Polyline>> {
    let path = xf * src.path.clone();
    let frame_clip = src.frame.as_ref().map(|f| xf * f);
    let graphic_clip = src.graphic_clip.as_ref().map(|(c, even_odd)| (xf * c, *even_odd));
    let mut clips: Vec<(&designcraft_geom::BezPath, bool)> = Vec::new();
    if let Some(f) = &frame_clip {
        clips.push((f, false));
    }
    if let Some((c, even_odd)) = &graphic_clip {
        clips.push((c, *even_odd));
    }
    designcraft_geom::offset::outline_parts(&path, &clips, offset.max(0.0))
}

fn rect_ring(r: Rect) -> Vec<designcraft_geom::offset::Polyline> {
    if !r.is_finite() || r.x0 > r.x1 || r.y0 > r.y1 || (r.x0 == r.x1 && r.y0 == r.y1) {
        return Vec::new();
    }
    let points = vec![Point::new(r.x0, r.y0), Point::new(r.x1, r.y0), Point::new(r.x1, r.y1), Point::new(r.x0, r.y1), Point::new(r.x0, r.y0)];
    vec![designcraft_geom::offset::Polyline { points, closed: true }]
}

/// An Alpha Channel or Detect Edges contour around an image with no pixel past the threshold
/// leaves the text alone (the exclusion's mode becomes None).
fn is_empty_alpha_wrap(doc: &Document, it: &Item, wrap: &designcraft_doc::TextWrap) -> bool {
    wrap.path.is_none()
        && it.graphic().and_then(|g| doc.wrap_outline(g.asset, wrap)).is_some_and(|o| o.width > 0 && o.height > 0 && o.outer.subpaths.is_empty())
}

fn nothing_visible_wraps_nothing(doc: &Document, it: &Item, wrap: &designcraft_doc::TextWrap, mut e: Exclusion) -> Exclusion {
    if is_empty_alpha_wrap(doc, it, wrap) {
        e.mode = WrapMode::None;
        e.contour = None;
    }
    e
}

/// The exclusion of `wrap` around an object with spread-space bounds `b` and a stroke reaching
/// `outset` (in the object's own units, so drawn `xf` times as far) outside them; `outline` gives
/// its contour in the inner space `xf` maps to the spread (None: around the bounds).
fn wrap_exclusion(
    wrap: &designcraft_doc::TextWrap,
    b: Option<Rect>,
    outset: f64,
    outline: impl FnOnce() -> Option<Outline>,
    xf: Affine,
    inv: Affine,
    left_page: bool,
) -> Exclusion {
    let side = match wrap.side {
        WrapSide::TowardsSpine if left_page => WrapSide::RightSide,
        WrapSide::TowardsSpine => WrapSide::LeftSide,
        WrapSide::AwayFromSpine if left_page => WrapSide::LeftSide,
        WrapSide::AwayFromSpine => WrapSide::RightSide,
        s => s,
    };
    // A custom boundary already includes the offsets.
    if let Some(p) = &wrap.path {
        if matches!(wrap.mode, WrapMode::BoundingBox | WrapMode::Contour) {
            return resolved_to_exclusion(resolve_custom_path(p, xf, wrap.mode), wrap.mode, side, inv, [0.0; 2]);
        }
        if wrap.mode == WrapMode::None {
            return Exclusion { rect: Rect::ZERO, mode: WrapMode::None, side, contour: None, after: None, anchor_baseline: None };
        }
        let to_inner = inv * xf;
        if !to_inner.as_coeffs().iter().all(|v| v.is_finite()) {
            return Exclusion { rect: Rect::ZERO, mode: WrapMode::None, side, contour: None, after: None, anchor_baseline: None };
        }
        return match p.transformed(to_inner).bounds() {
            Some(rect) if rect.is_finite() && rect.x0 <= rect.x1 && rect.y0 <= rect.y1 && !(rect.x0 == rect.x1 && rect.y0 == rect.y1) => {
                Exclusion { rect, mode: wrap.mode, side, contour: None, after: None, anchor_baseline: None }
            }
            _ => Exclusion { rect: Rect::ZERO, mode: WrapMode::None, side, contour: None, after: None, anchor_baseline: None },
        };
    }
    let Some(b) = b else {
        return Exclusion { rect: Rect::ZERO, mode: WrapMode::None, side, contour: None, after: None, anchor_baseline: None };
    };
    if !wrap.offsets.iter().all(|v| v.is_finite()) {
        return Exclusion { rect: Rect::ZERO, mode: WrapMode::None, side, contour: None, after: None, anchor_baseline: None };
    }
    let o = wrap.offsets;
    let reach = stroke_reach(outset, xf);
    let r = Rect::new(b.x0 - o[1] - reach.0, b.y0 - o[0] - reach.1, b.x1 + o[3] + reach.0, b.y1 + o[2] + reach.1);
    if wrap.mode == WrapMode::Contour
        && let Some(src) = outline()
    {
        // The offset is a round one on the spread; the stroke's reach goes on the contour per axis,
        // in the frame's inner space, so a transform that scales one axis more keeps the text as far
        // from the stroke on each side as the Bounding Box wrap does.
        let reach = contour_reach(&src, reach);
        let [ia, ib, ic, id, ..] = inv.as_coeffs();
        let frame_reach = [ia.abs() * reach.0 + ic.abs() * reach.1, ib.abs() * reach.0 + id.abs() * reach.1];
        return resolved_to_exclusion(resolve_contour(b, &src, xf, o, reach, 0.0), wrap.mode, side, inv, frame_reach);
    }
    fallback_box_exclusion(r, wrap.mode, side, inv, false)
}

/// The exclusion `resolved` makes in the frame's inner space (`inv` from the spread); its contour
/// is kept `reach` further away along x and along y.
fn resolved_to_exclusion(resolved: ResolvedContour, mode: WrapMode, side: WrapSide, inv: Affine, reach: [f64; 2]) -> Exclusion {
    match resolved {
        ResolvedContour::Rings(spread_rings) => {
            let rings: Vec<Vec<Point>> = spread_rings
                .into_iter()
                .filter_map(|ring| {
                    let mut pts: Vec<Point> = ring.points.into_iter().map(|p| inv * p).collect();
                    if ring.closed {
                        if pts.len() >= 4 && pts.first() == pts.last() {
                            pts.pop();
                        }
                    } else if pts.len() >= 3 {
                        // Retrace interior vertices back to the first so Region has zero
                        // interior winding and closes along the open path instead of adding a
                        // chord from end to start.
                        for i in (1..pts.len() - 1).rev() {
                            if let Some(&p) = pts.get(i) {
                                pts.push(p);
                            }
                        }
                    }
                    (pts.len() >= 2 && pts.iter().all(|p| p.x.is_finite() && p.y.is_finite())).then_some(pts)
                })
                .collect();
            if rings.is_empty() {
                Exclusion { rect: Rect::ZERO, mode: WrapMode::None, side, contour: None, after: None, anchor_baseline: None }
            } else {
                let offset = reach.map(finite_reach);
                let contour = Contour { rings, clip: Vec::new(), graphic_clip: Vec::new(), graphic_clip_even_odd: false, offset };
                let rect = contour.bounds();
                let contour = matches!(mode, WrapMode::BoundingBox | WrapMode::Contour).then_some(contour);
                Exclusion { rect, mode, side, contour, after: None, anchor_baseline: None }
            }
        }
        ResolvedContour::FallbackBox(fb) => fallback_box_exclusion(fb, mode, side, inv, matches!(mode, WrapMode::BoundingBox | WrapMode::Contour)),
    }
}

fn fallback_box_exclusion(fb: Rect, mode: WrapMode, side: WrapSide, inv: Affine, preserve_rotated: bool) -> Exclusion {
    let c = inv.as_coeffs();
    if !fb.is_finite() || fb.x0 > fb.x1 || fb.y0 > fb.y1 || (fb.x0 == fb.x1 && fb.y0 == fb.y1) || !c.iter().all(|v| v.is_finite()) {
        Exclusion { rect: Rect::ZERO, mode: WrapMode::None, side, contour: None, after: None, anchor_baseline: None }
    } else if !preserve_rotated || (c[1].abs() <= 1e-12 && c[2].abs() <= 1e-12) {
        let rect = inv.transform_rect_bbox(fb);
        if !rect.is_finite() {
            Exclusion { rect: Rect::ZERO, mode: WrapMode::None, side, contour: None, after: None, anchor_baseline: None }
        } else {
            Exclusion { rect, mode, side, contour: None, after: None, anchor_baseline: None }
        }
    } else {
        let corners =
            vec![inv * Point::new(fb.x0, fb.y0), inv * Point::new(fb.x1, fb.y0), inv * Point::new(fb.x1, fb.y1), inv * Point::new(fb.x0, fb.y1)];
        if !corners.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
            Exclusion { rect: Rect::ZERO, mode: WrapMode::None, side, contour: None, after: None, anchor_baseline: None }
        } else {
            let contour =
                Contour { rings: vec![corners], clip: Vec::new(), graphic_clip: Vec::new(), graphic_clip_even_odd: false, offset: [0.0; 2] };
            Exclusion { rect: contour.bounds(), mode, side, contour: Some(contour), after: None, anchor_baseline: None }
        }
    }
}

/// The outline a contour wrap follows, in the frame's inner space, with what clips it.
struct Outline {
    path: designcraft_geom::BezPath,
    /// For an outline taken from the placed graphic: the frame path that clips it.
    frame: Option<designcraft_geom::BezPath>,
    /// For an outline traced from the graphic's pixels: the graphic's clipping region, and
    /// whether it is filled even-odd.
    graphic_clip: Option<(designcraft_geom::BezPath, bool)>,
}

impl Outline {
    fn clipped_by(path: designcraft_geom::BezPath, frame: designcraft_geom::BezPath) -> Outline {
        Outline { path, frame: Some(frame), graphic_clip: None }
    }
}

/// The outline a contour wrap of `kind` around frame `it` follows. Bounding Box follows the part
/// of the placed graphic the frame shows; Same As Clipping follows the graphic's clipping path
/// when it has one; Alpha Channel, Detect Edges and Image Path follow the outline the engine
/// read from the image when it has read one, within the graphic's clipping path too; otherwise
/// the frame's path (as other frames do).
fn contour_path(doc: &Document, it: &Item, wrap: &designcraft_doc::TextWrap) -> Outline {
    let frame = designcraft_geom::corners::apply(&it.path, &it.corners);
    let kind = wrap.contour;
    if let Some(g) = it.graphic()
        && let Some(o) = doc.wrap_outline(g.asset, wrap)
        && o.width > 0
        && o.height > 0
    {
        let to_graphic = Affine::scale_non_uniform(g.size.0 / f64::from(o.width), g.size.1 / f64::from(o.height));
        let mut path = o.outer.to_bezpath();
        if wrap.inside_edges {
            path.extend(o.holes.to_bezpath().iter());
        }
        // The clipping path hides the pixels outside it.
        return Outline { graphic_clip: g.clip_region(), ..Outline::clipped_by(g.xf * to_graphic * path, frame) };
    }
    if kind == designcraft_doc::ContourType::SameAsClipping
        && let Some((path, _)) = it.graphic().and_then(|g| g.clip_region())
    {
        return Outline::clipped_by(close_open_subpaths(path), frame);
    }
    if kind == designcraft_doc::ContourType::BoundingBox
        && let Some(r) = it.graphic().and_then(|g| g.shown_bounds(it.inner_bounds()))
    {
        return Outline::clipped_by(designcraft_geom::kurbo::Shape::to_path(&r, 0.1), frame);
    }
    let path = if it.fill.is_none() { frame } else { close_open_subpaths(frame) };
    Outline { path, frame: None, graphic_clip: None }
}

fn close_open_subpaths(bp: designcraft_geom::BezPath) -> designcraft_geom::BezPath {
    use designcraft_geom::PathEl;

    let mut out = designcraft_geom::BezPath::new();
    let mut segs = 0usize;
    let mut closed = true;
    for el in bp.elements().iter().copied() {
        match el {
            PathEl::MoveTo(_) => {
                if !closed && segs >= 2 {
                    out.close_path();
                }
                segs = 0;
                closed = false;
                out.push(el);
            }
            PathEl::LineTo(_) => {
                segs += 1;
                closed = false;
                out.push(el);
            }
            PathEl::QuadTo(_, _) | PathEl::CurveTo(_, _, _) => {
                segs += 2;
                closed = false;
                out.push(el);
            }
            PathEl::ClosePath => {
                closed = true;
                out.push(el);
            }
        }
    }
    if !closed && segs >= 2 {
        out.close_path();
    }
    out
}

/// The rows of a frame grid story's frame ([`designcraft_doc::framegrid`]), in inner space.
/// Grid-aligned lines sit on them in place of the baseline grid's lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameRows {
    /// Top of the first row.
    pub top: f64,
    /// Row height: the grid's cell across lines.
    pub cell: f64,
    /// From one row's top to the next: the cell plus the grid's line aki.
    pub pitch: f64,
}

/// One frame of the thread, ready for composition.
#[derive(Clone, Debug)]
pub struct FrameSpec {
    pub id: ItemId,
    /// Text area (inner space, after inset).
    pub area: Rect,
    pub opts: TextFrameOptions,
    /// Lines run top to bottom and follow each other right to left (the story is vertical); the
    /// area is the turned box.
    pub vertical: bool,
    pub exclusions: Vec<Exclusion>,
    /// The frame's outline when it isn't its rectangle (area space): each line's slot is the part
    /// of its band the outline covers, minus the inset.
    pub outline: Option<Arc<FrameOutline>>,
    pub page_name: Option<String>,
    /// Marker text of the section the frame's page is in (None on parent pages).
    pub section_marker: Option<String>,
    /// Absolute document page the frame is on (None on parent pages and the pasteboard).
    pub page: Option<usize>,
    /// The frame is on a parent spread.
    pub parent: bool,
    /// Baseline grid in inner space: (first grid line y, increment).
    pub grid: Option<(f64, f64)>,
    /// A frame grid's rows in inner space, in place of the baseline grid (see [`FrameRows`]).
    pub frame_grid: Option<FrameRows>,
    /// The frame is on a left page (for towards/away-from-spine alignment).
    pub left_page: bool,
    /// The frame is on a right page of a facing spread (spine-relative anchored objects mirror
    /// there; a single page has no spine).
    pub right_page: bool,
    /// The page and its margins in the frame's inner space (custom anchored objects).
    pub page_rect: Option<(Rect, Rect)>,
}

impl FrameSpec {
    /// The baseline grid when the text area can be counted in its steps: a step so small, or a
    /// first line so far off, that the count is more than an f64 holds is no grid (as for the lines).
    fn countable_grid(&self) -> Option<(f64, f64)> {
        self.grid
            .filter(|&(g_start, inc)| inc > 0.0 && inc.is_finite() && [self.area.y0, self.area.y1].iter().all(|y| ((y - g_start) / inc).is_finite()))
    }

    pub fn columns(&self) -> Vec<Rect> {
        let a = self.area;
        // Primary frames inherit the document limit (216), beyond the interactive frame editor's 40.
        let n = self.opts.columns.clamp(1, 216);
        match self.opts.columns_kind {
            designcraft_doc::ColumnsKind::FixedWidth if self.opts.column_width > 0.0 => (0..n)
                .map(|i| {
                    let x = a.x0 + i as f64 * (self.opts.column_width + self.opts.gutter);
                    Rect::new(x, a.y0, x + self.opts.column_width, a.y1)
                })
                .collect(),
            _ => designcraft_doc::page::column_rects(a, n, self.opts.gutter),
        }
    }
}

/// The marker text of the section absolute page `abs` is in (empty when it has none).
pub fn section_marker(doc: &Document, abs: usize) -> String {
    doc.section_of(abs).map(|s| s.marker.clone()).unwrap_or_default()
}

/// Composition inputs that are not in the story itself.
#[derive(Clone, Debug, Default)]
pub struct ComposeOptions {
    /// Page name for page-number markers when the story is composed for a specific page (parent items).
    pub page_name: Option<String>,
    /// Section marker text when the story is composed for a specific page (parent items).
    pub section_marker: Option<String>,
    /// Absolute page for text variables when composed for a specific page (parent items).
    pub page: Option<usize>,
    /// Running-header index (needed when the story contains running-header variables).
    pub running: Option<std::sync::Arc<vars::RunningIndex>>,
    /// Generated text before the first paragraph (a footnote's number and separator).
    pub label: Option<String>,
    /// The character style part of the label takes on top of the paragraph's, and that part's
    /// byte range in the label (a custom footnote mark's own style, which the prefix, suffix and
    /// separator don't take).
    pub label_style: Option<(String, std::ops::Range<usize>)>,
    /// Anchor pages for cross-references (needed when the story contains cross-references).
    pub xrefs: Option<Arc<xref::XrefIndex>>,
    /// Where the story's anchored frames sit on their spreads; an anchored frame not listed is
    /// composed where it is stored, on no page.
    pub placed: Vec<(ItemId, Placement)>,
    /// Where document-wide numbering starts in each story (built from the document when absent).
    pub starts: Option<Arc<designcraft_doc::numbering::NumberStarts>>,
    /// The story is a table cell's text: a paragraph without a tab of its own lines up on the tab
    /// stop its first line reaches when that stop aligns on a character ([`aligns_on_cell_tab`]).
    pub cell: bool,
    /// Named-list counters the story's first paragraph of each list continues from, for a table
    /// cell's text: the lists run on through the cells of the host story. A list not named here
    /// starts as it does in any story.
    pub list_starts: Option<Arc<designcraft_doc::numbering::ListCounters>>,
    /// How many tables enclose the story being composed (0 for a story outside any table). A
    /// table anchored where this reaches [`designcraft_doc::TABLE_LOOKUP_DEPTH`] is not laid
    /// out, so a file nesting tables without end cannot overflow the stack.
    pub table_depth: usize,
}

/// Nesting depth past which wrap obstacles inside groups are not collected.
const MAX_WRAP_DEPTH: usize = 64;

/// Do the objects on `layer` wrap text ([`designcraft_doc::Layer::wraps_text`])? Objects on a
/// layer the document doesn't have do.
pub(crate) fn layer_wraps_text(doc: &Document, layer: designcraft_doc::LayerId) -> bool {
    doc.layer(layer).is_none_or(designcraft_doc::Layer::wraps_text)
}

/// The layer the item at `loc` is drawn on: its top-level item's. A group takes its backmost
/// object's layer and leaves the others on theirs, but draws them all on its own.
pub(crate) fn shown_layer(doc: &Document, loc: &designcraft_doc::ItemLoc) -> Option<designcraft_doc::LayerId> {
    let top = loc.path.first()?;
    Some(doc.spread(loc.spread)?.items.get(*top)?.layer)
}

/// The text wrap exclusions of a page item, the graphic it holds and the items in it, for a frame
/// whose inner space is reached from the spread by `inv`. `parent` maps the item's parent space to
/// the spread; `skip` is the text frame being wrapped; `left_page` tells whether a spread x is on
/// a left page.
#[allow(clippy::too_many_arguments)]
fn wrap_obstacles(
    doc: &Document,
    it: &Item,
    parent: Affine,
    inv: Affine,
    skip: ItemId,
    left_page: &dyn Fn(f64) -> bool,
    depth: usize,
    out: &mut Vec<Exclusion>,
) {
    if it.id == skip || it.hidden || depth > MAX_WRAP_DEPTH {
        return;
    }
    let xf = parent * it.xf;
    let left = || left_page(parent.transform_rect_bbox(it.bounds()).center().x);
    // An exclusion whose mode came back None (nothing visible to wrap) is left out.
    // A group's wrap acts on other text: not on the text of a frame inside that group.
    if it.wrap.mode != WrapMode::None && !group_holds(it, skip, 0) {
        out.extend(Some(exclusion(doc, it, xf, inv, left())).filter(|e| e.mode != WrapMode::None));
    }
    match &it.content {
        Content::Graphic(g) if g.wrap.mode != WrapMode::None => {
            out.extend(graphic_exclusion(doc, it, xf, inv, left()).filter(|e| e.mode != WrapMode::None))
        }
        Content::Group { .. } => {
            for c in it.shown_children() {
                wrap_obstacles(doc, c, xf, inv, skip, left_page, depth + 1, out);
            }
        }
        _ => {}
    }
}

/// Whether `it` is a group with the item `id` somewhere inside it, in any of its states.
fn group_holds(it: &Item, id: ItemId, depth: usize) -> bool {
    matches!(it.content, Content::Group { .. })
        && depth <= MAX_WRAP_DEPTH
        && it.children().iter().any(|c| c.id == id || group_holds(c, id, depth + 1))
}

/// Adds to `exclusions` the objects on `sp` that wrap the text of frame `item`. Only objects that
/// reach the frame's text area wrap its text: one elsewhere on the spread would otherwise cost a
/// narrow column its room (the 1.5 em minimum segment of `free_slots` applies once an object cuts
/// the column).
fn frame_wrap_exclusions(doc: &Document, sp: &designcraft_doc::Spread, item: &Item, inv: Affine, exclusions: &mut Vec<Exclusion>) {
    let left = |x: f64| sp.page_at_x(x).and_then(|pi| sp.pages.get(pi)).is_some_and(|p| p.side == designcraft_doc::PageSide::Left);
    for other in &sp.items {
        if !layer_wraps_text(doc, other.layer) {
            continue;
        }
        wrap_obstacles(doc, other, Affine::IDENTITY, inv, item.id, &left, 0, exclusions);
    }
    let a = item.text_area();
    exclusions.retain(|e| {
        let r = e.rect;
        r.is_finite() && r.x0 < a.x1 && r.x1 > a.x0 && r.y0 < a.y1 && r.y1 > a.y0
    });
}

/// The text area and options a frame composes into. On a path, one line as long as the path (from
/// the start offset).
fn frame_text_area(doc: &Document, st: &Story, item: &Item, tf: &designcraft_doc::TextFrame) -> (Rect, TextFrameOptions) {
    match &tf.options.path {
        Some(pt) => {
            let len = designcraft_geom::warp::PathWarp::new(&item.path.to_bezpath(), false).length();
            let size = st
                .paras
                .first()
                .map(|p| doc.styles.resolve_para(p).1)
                .map(|base| st.runs().map(|(_, f)| doc.styles.resolve_char(&base, f).size).fold(base.size, f64::max))
                .unwrap_or(12.0);
            let opts = TextFrameOptions {
                columns: 1,
                inset: [0.0; 4],
                first_baseline: designcraft_doc::FirstBaseline::Ascent,
                // Keep the path identity: its synthetic area uses full line extents.
                ..tf.options.clone()
            };
            let end = pt.end.map_or(len, |e| e.max(0.0).min(len));
            (Rect::new(0.0, 0.0, (end - pt.start).max(1.0), size * 1.6), opts)
        }
        None => (item.text_area(), tf.options.clone()),
    }
}

fn frame_grid(start: f64, inc: f64) -> Option<(f64, f64)> {
    (inc > 0.0 && inc.is_finite() && start.is_finite()).then_some((start, inc))
}

/// Map a page-relative horizontal baseline grid (`spread y = start + n·inc`) into a frame's inner
/// space through `xf` (inner → spread). Baselines can lie on horizontal page grid lines only when
/// inner baselines stay horizontal (`yx ≈ 0`) and advance downward (`yy > 0`).
fn page_grid_in_frame(xf: Affine, start: f64, inc: f64) -> Option<(f64, f64)> {
    let [xx, yx, xy, yy, tx, ty] = xf.as_coeffs();
    if ![xx, yx, xy, yy, tx, ty, start, inc].into_iter().all(f64::is_finite) {
        return None;
    }
    if xx == 0.0 || yy <= 0.0 || yx.abs() > 1e-6 * xx.abs() {
        return None;
    }
    frame_grid((start - ty) / yy, inc / yy)
}

/// Build the frame specs of a story from the document (geometry, wrap, page names, grid).
pub fn frame_specs(doc: &Document, sid: StoryId) -> Vec<FrameSpec> {
    frame_specs_placed(doc, sid, &[])
}

/// [`frame_specs`] with anchored frames where their host story placed them (`placed`).
pub(crate) fn frame_specs_placed(doc: &Document, sid: StoryId, placed: &[(ItemId, Placement)]) -> Vec<FrameSpec> {
    let Some(st) = doc.story(sid) else { return vec![] };
    let mut out = Vec::with_capacity(st.frames.len());
    for &fid in &st.frames {
        let loc = doc.find(fid);
        let Some(item) = loc.as_ref().and_then(|l| doc.item_at(l)).or_else(|| doc.anchored_item(fid)) else { continue };
        let Some(tf) = item.text_frame() else { continue };
        // An anchored frame takes its page, page side, page rect and grid from where it is placed.
        let placement = if loc.is_none() { placed.iter().find(|(id, _)| *id == fid).map(|(_, p)| *p) } else { None };
        let parent = match (&loc, placement) {
            (Some(l), _) => doc.parent_xf(l),
            (None, Some(p)) => p.xf,
            (None, None) => Affine::IDENTITY,
        };
        let xf = parent * item.xf;
        // Where the frame is on the spread (a group's transform included), to find its page.
        let center_x = parent.transform_rect_bbox(item.bounds()).center().x;
        let inv = xf.inverse();
        let mut exclusions = Vec::new();
        let spread_ref = loc.as_ref().map(|l| l.spread).or(placement.map(|p| p.spread));
        let spread = spread_ref.and_then(|r| doc.spread(r));
        // Page items wrap the text of frames on the spread, not of anchored frames.
        if !tf.options.ignore_wrap
            && loc.is_some()
            && let Some(sp) = spread
        {
            frame_wrap_exclusions(doc, sp, item, inv, &mut exclusions);
        }
        let (page_name, page, side) = match (spread_ref, spread) {
            (Some(designcraft_doc::SpreadRef::Doc(si)), Some(sp)) => {
                let pi = sp.page_at_x(center_x).unwrap_or(0);
                let abs = doc.first_page_of_spread(si) + pi;
                (Some(doc.page_name(abs)), Some(abs), sp.pages.get(pi).map(|p| p.side))
            }
            (Some(designcraft_doc::SpreadRef::Parent(_)), Some(sp)) => {
                let prefix = sp.parent.as_ref().map(|p| p.prefix.clone()).unwrap_or_else(|| "A".into());
                // The side of the parent page under the frame, so a folio there aligns to the spine of its own page.
                let under = sp.page_at_x(center_x).and_then(|pi| sp.pages.get(pi));
                (Some(prefix), None, under.map(|p| p.side))
            }
            _ => (None, None, None),
        };
        let left_page = side == Some(designcraft_doc::PageSide::Left);
        let right_page = side == Some(designcraft_doc::PageSide::Right);
        let section_marker = page.map(|abs| section_marker(doc, abs));
        // The page under the frame, and its bounds and margins in inner space (bounding boxes).
        let under = spread.and_then(|sp| sp.page_at_x(center_x).and_then(|pi| sp.pages.get(pi)));
        let page_rect = under.map(|pg| (inv.transform_rect_bbox(pg.bounds()), inv.transform_rect_bbox(pg.margin_rect())));
        let g = &doc.settings.baseline_grid;
        let grid = match tf.options.baseline_grid {
            None => page_grid_in_frame(xf, under.map_or(g.start, |pg| g.origin(pg)), g.increment),
            Some(f) => {
                use designcraft_doc::FrameGridRelative as R;
                match f.relative_to {
                    R::TopOfPage => page_grid_in_frame(xf, f.start, f.increment),
                    R::TopMargin => page_grid_in_frame(xf, under.map_or(0.0, |pg| pg.margins.top) + f.start, f.increment),
                    // Frame-relative grids live in inner space, so they keep their place in turned frames.
                    R::TopOfFrame => frame_grid(item.inner_bounds().y0 + f.start, f.increment),
                    R::TopInset => frame_grid(item.text_area().y0 + f.start, f.increment),
                }
            }
        };
        // Type on a path: one line as long as the path (from the start offset).
        let (area, opts) = frame_text_area(doc, st, item, tf);
        // A frame grid's rows start at the top of the text area and replace the baseline grid, in
        // every frame of the story: type on a path has no rows and follows neither grid.
        let frame_grid = st.frame_grid.filter(|_| tf.options.path.is_none()).map(|g| {
            let g = g.sanitized();
            FrameRows { top: area.y0, cell: g.cell(false).1, pitch: g.row_pitch(false) }
        });
        let grid = if st.frame_grid.is_some() { None } else { grid };
        // A non-rectangular frame keeps the top inset inward from its outline; its rectangular text
        // area (all four insets) still bounds the lines.
        let outline = match &tf.options.path {
            Some(_) => None,
            None => FrameOutline::of_item(item, tf.options.inset[0]),
        };
        // Vertical type: composed in the turned box; wraps and page rects turned with it.
        let vertical = doc.frame_vertical(item);
        let (area, exclusions, grid, page_rect, outline) = if vertical {
            let v = designcraft_doc::vertical_text_xf(area).inverse();
            let ex = exclusions
                .into_iter()
                .map(|e| Exclusion { rect: v.transform_rect_bbox(e.rect), contour: e.contour.map(|c| c.transformed(v)), ..e })
                .collect();
            let pr = page_rect.map(|(a, b)| (v.transform_rect_bbox(a), v.transform_rect_bbox(b)));
            let outline = outline.map(|o| o.transformed(v));
            (Rect::new(0.0, 0.0, area.height(), area.width()), ex, None, pr, outline)
        } else {
            (area, exclusions, grid, page_rect, outline)
        };
        // Vertical frame grids aren't set on their rows yet.
        let frame_grid = if vertical { None } else { frame_grid };
        out.push(FrameSpec {
            id: fid,
            area,
            opts,
            vertical,
            exclusions: if tf.options.path.is_some() { vec![] } else { exclusions },
            outline: outline.map(Arc::new),
            page_name,
            section_marker,
            page,
            parent: matches!(spread_ref, Some(designcraft_doc::SpreadRef::Parent(_))),
            grid,
            frame_grid,
            left_page,
            right_page,
            page_rect,
        });
    }
    out
}

/// Compose a story of `doc` through its frames, with the text wrap of page items and of anchored
/// objects ([`wrap`]).
/// Anchored frames are composed where their host story places them (unless `opts` places them).
pub fn compose_story(doc: &Document, sid: StoryId, opts: &ComposeOptions) -> ComposedStory {
    compose_story_at(doc, sid, opts, 0, &mut HashMap::new())
}

/// Where the frame `fid` of story `sid` sits, when it is anchored in another story and not on a
/// spread itself. `None` for a spread item or a frame no host places.
pub fn frame_placement(doc: &Document, sid: StoryId, fid: ItemId) -> Option<Placement> {
    frame_placement_with(doc, sid, fid, &mut |host| Arc::new(compose_story(doc, host, &ComposeOptions::default())))
}

/// [`frame_placement`] with the caller supplying (and caching) the composed host stories.
pub fn frame_placement_with(doc: &Document, sid: StoryId, fid: ItemId, host: &mut dyn FnMut(StoryId) -> Arc<ComposedStory>) -> Option<Placement> {
    if doc.find(fid).is_some() {
        return None;
    }
    placed::placements(doc, sid, host).into_iter().find_map(|(id, placement)| (id == fid).then_some(placement))
}

/// [`compose_story`] for a story `depth` hosts down from the story asked for. `hosts` holds the
/// hosts already composed (by story and depth) while composing the story asked for, so a host
/// that many anchored frames lead to is composed once.
fn compose_story_at(
    doc: &Document,
    sid: StoryId,
    opts: &ComposeOptions,
    depth: usize,
    hosts: &mut HashMap<(StoryId, usize), Arc<ComposedStory>>,
) -> ComposedStory {
    let others: Vec<ComposedStory> =
        wrap::neighbours(doc, sid).into_iter().map(|o| wrap::compose_among(doc, o, &ComposeOptions::default(), &[])).collect();
    let others: Vec<&ComposedStory> = others.iter().collect();
    if opts.placed.is_empty() && depth < placed::MAX_DEPTH {
        let placed = placed::placements(doc, sid, &mut |host| {
            if let Some(c) = hosts.get(&(host, depth + 1)) {
                return c.clone();
            }
            let c = Arc::new(compose_story_at(doc, host, &ComposeOptions::default(), depth + 1, hosts));
            hosts.insert((host, depth + 1), c.clone());
            c
        });
        if !placed.is_empty() {
            return wrap::compose_among(doc, sid, &ComposeOptions { placed, ..opts.clone() }, &others);
        }
    }
    wrap::compose_among(doc, sid, opts, &others)
}

const DEFAULT_TAB: f64 = 36.0;

/// Compose `story` into `frames`.
pub fn compose(doc: &Document, story: &Story, frames: &[FrameSpec], opts: &ComposeOptions) -> ComposedStory {
    compose_with_db(doc, story, frames, opts, FontDb::global())
}

struct SubstitutionInput<'a, 's, 'd> {
    doc: &'a Document,
    story: &'a Story,
    range: Range<usize>,
    props: &'a designcraft_doc::ParaProps,
    frame: Option<&'a FrameSpec>,
    opts: &'a ComposeOptions,
    var_story: bool,
    var_cache: &'a mut HashMap<(Option<usize>, bool), Arc<Vec<String>>>,
    notes: &'a mut Notes,
    /// The marks in the story before `range`.
    marks: MarkCounts,
    /// Where the story's endnote numbering starts (read only when it has endnotes).
    endnote_start: &'a dyn Fn() -> u32,
    /// Where document-wide numbering starts (read only when a cross-reference needs them).
    starts: &'a dyn Fn() -> &'s designcraft_doc::numbering::NumberStarts,
    /// The cross-reference destinations read so far in this composition.
    targets: &'a designcraft_doc::generated::XrefTargets<'d>,
}

/// Endnote references, anchored-object marks and cross-reference marks in a stretch of story text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct MarkCounts {
    endnotes: usize,
    objects: usize,
    xrefs: usize,
}

#[cfg(test)]
thread_local! {
    /// Bytes of story text [`MarkCounts::of`] has read on this thread.
    static MARK_BYTES_SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl MarkCounts {
    /// The marks in `text`.
    fn of(text: &str) -> Self {
        #[cfg(test)]
        MARK_BYTES_SCANNED.with(|n| n.set(n.get() + text.len()));
        let mut m = Self::default();
        for c in text.chars() {
            match c {
                designcraft_doc::ENDNOTE_REF => m.endnotes += 1,
                designcraft_doc::OBJECT_MARK => m.objects += 1,
                designcraft_doc::XREF_MARK => m.xrefs += 1,
                _ => {}
            }
        }
        m
    }

    /// The marks before each paragraph of `ranges` (the story's paragraphs, in order), read in
    /// one pass over the story. Empty when the story holds no endnotes, anchored objects or
    /// cross-references.
    fn before_paragraphs(story: &Story, ranges: &[Range<usize>]) -> Vec<Self> {
        if story.endnotes.is_empty() && story.objects.is_empty() && story.xrefs.is_empty() {
            return Vec::new();
        }
        let mut total = Self::default();
        ranges
            .iter()
            .map(|r| {
                let before = total;
                let m = story.text.get(r.clone()).map_or_else(Self::default, Self::of);
                total = Self { endnotes: total.endnotes + m.endnotes, objects: total.objects + m.objects, xrefs: total.xrefs + m.xrefs };
                before
            })
            .collect()
    }
}

fn paragraph_substitution(input: SubstitutionInput<'_, '_, '_>) -> SubstCtx {
    let SubstitutionInput {
        doc,
        story,
        range: prange,
        props: pp,
        frame: cur_frame,
        opts,
        var_story,
        var_cache,
        notes,
        marks,
        endnote_start,
        starts,
        targets,
    } = input;
    let var_values = if var_story {
        let page = opts.page.or_else(|| cur_frame.and_then(|f| f.page));
        // A parent page itself (not composed for one of the pages it applies to).
        let parent = page.is_none() && cur_frame.is_some_and(|f| f.parent);
        var_cache.entry((page, parent)).or_insert_with(|| std::sync::Arc::new(vars::values_shown(doc, page, parent, opts.running.as_deref()))).clone()
    } else {
        Default::default()
    };
    let mut sub = SubstCtx {
        page_name: opts.page_name.clone().or_else(|| cur_frame.and_then(|f| f.page_name.clone())),
        section_marker: opts.section_marker.clone().or_else(|| cur_frame.and_then(|f| f.section_marker.clone())),
        vars: var_values,
        hidden_conditions: doc.conditions.iter().filter(|c| !c.visible).map(|c| c.name.clone()).collect(),
        vertical: cur_frame.is_some_and(|f| f.vertical),
        auto_tcy: pp.auto_tcy.min(shape::AUTO_TCY_MAX),
        auto_tcy_roman: pp.auto_tcy_include_roman,
        rotate_roman: pp.rotate_roman,
        ..Default::default()
    };
    if !story.endnotes.is_empty() {
        // Endnote reference numbers continue through the document.
        let first = endnote_start().saturating_add(u32::try_from(marks.endnotes).unwrap_or(u32::MAX));
        for (k, (i, _)) in story.text[prange.clone()].match_indices(designcraft_doc::ENDNOTE_REF).enumerate() {
            sub.notes.insert(prange.start + i, doc.endnote_options.label(first.saturating_add(k as u32)));
        }
    }
    if !story.objects.is_empty() {
        let before = marks.objects;
        for (k, (i, _)) in story.text[prange.clone()].match_indices(designcraft_doc::OBJECT_MARK).enumerate() {
            let Some(o) = story.objects.get(before + k) else { continue };
            let (w, h) = o.size();
            let (y_offset, space, custom) = match &o.position {
                designcraft_doc::AnchorPosition::Inline { y_offset } => (Some(*y_offset), 0.0, false),
                designcraft_doc::AnchorPosition::AboveLine { space_before, space_after, .. } => (None, space_before + space_after, false),
                designcraft_doc::AnchorPosition::Custom { .. } => (Some(0.0), 0.0, true),
            };
            sub.objects.insert(prange.start + i, shape::ObjectSpec { index: before + k, w, h, y_offset, space, custom });
        }
    }
    if !story.xrefs.is_empty() {
        sub.xrefs = xref::texts_after(targets, story, prange.clone(), marks.xrefs, opts.xrefs.as_deref(), starts);
    }
    if notes.active() {
        notes.number_refs(doc, prange.clone(), cur_frame.and_then(|f| f.page), &mut sub);
    }
    sub
}

/// Page number markers in paragraphs that run on into a frame on another page (#2886). Shaping
/// takes the page of the frame a paragraph starts in; a line placed in a frame on another page
/// records that page from its first byte on and lays the paragraph again.
struct PageRelays {
    /// For each paragraph, the page names its markers show from a story byte on, in byte order.
    from: Vec<Vec<(usize, Option<String>)>>,
    /// Re-lays so far, and the most allowed (a guard against a layout that swings between two
    /// pages as the numbers change width).
    count: usize,
    cap: usize,
}

impl PageRelays {
    fn new(paragraphs: usize, frames: usize) -> Self {
        Self { from: vec![Vec::new(); paragraphs], count: 0, cap: paragraphs.saturating_add(frames).saturating_mul(2).saturating_add(64) }
    }

    /// Whether the page number markers in `line`, set in frame `f`, were shaped for another page.
    /// The drop cap's glyphs (`lead`) are checked with the first line. If so, records the frame's
    /// page from the line's first byte on (dropping what was recorded past it) and returns true:
    /// the paragraph is to be laid again.
    #[allow(clippy::too_many_arguments)]
    fn record(
        &mut self,
        story: &Story,
        opts: &ComposeOptions,
        f: &FrameSpec,
        sub: &shape::SubstCtx,
        paragraph: usize,
        lead: &[Glyph],
        line: &[Glyph],
    ) -> bool {
        if self.count >= self.cap {
            return false;
        }
        let shown = opts.page_name.as_deref().or(f.page_name.as_deref());
        let is_marker = |g: &Glyph| {
            story
                .text
                .get(g.byte..)
                .and_then(|t| t.chars().next())
                .is_some_and(|c| matches!(c, story::PAGE_NUMBER | story::NEXT_PAGE_NUMBER | story::PREV_PAGE_NUMBER))
        };
        if !lead.iter().chain(line).any(|g| is_marker(g) && sub.page_name_at(g.byte) != shown) {
            return false;
        }
        let (Some(start), Some(from)) = (lead.iter().chain(line).map(|g| g.byte).min(), self.from.get_mut(paragraph)) else { return false };
        from.retain(|(b, _)| *b < start);
        from.push((start, shown.map(str::to_owned)));
        self.count += 1;
        true
    }
}

fn rule_color(r: &designcraft_doc::Rule, text: &(String, f32)) -> (String, f32) {
    if r.color == designcraft_doc::TEXT_COLOR { text.clone() } else { (r.color.clone(), r.tint) }
}

fn forced_break_start(forced: bool, has_more_lines: bool, break_char: Option<char>) -> Option<StartParagraph> {
    if forced && has_more_lines { break_char.and_then(break_start) } else { None }
}

fn line_has_wrapping_exclusion(frame: &FrameSpec, range: Range<usize>, column: Rect, baseline: f64) -> bool {
    frame.exclusions.iter().any(|ex| {
        ex.after.is_some_and(|a| range.contains(&a))
            && ex.rect.x0 < column.x1
            && ex.rect.x1 > column.x0
            && ex.rect.y1 > baseline
            && ex.rect.y0 < column.y1
    })
}

/// The visible break ending the last placed paragraph before `pi`, which sends `pi` on.
pub fn previous_visible_break(doc: &Document, story: &Story, ranges: &[Range<usize>], deleted: &[bool], pi: usize) -> Option<StartParagraph> {
    (0..pi).rev().find(|&p| !deleted.get(p).copied().unwrap_or(false)).and_then(|p| {
        let range = ranges.get(p)?;
        let (index, _) = story.text.get(range.clone())?.char_indices().next_back()?;
        visible_break(doc, story, p, range.start + index)
    })
}

/// The start option of the break at byte `at` in paragraph `p`, unless deleted or hidden.
pub fn visible_break(doc: &Document, story: &Story, p: usize, at: usize) -> Option<StartParagraph> {
    let character = story.text.get(at..)?.chars().next()?;
    let start = break_start(character)?;
    let (_, chars) = doc.styles.resolve_para(story.paras.get(p)?);
    let props = doc.styles.resolve_char(&chars, story.char_format_at(at + character.len_utf8()));
    let gone = props.change == designcraft_doc::ChangeMark::Deleted || doc.conditions_hide(&props.conditions);
    (!gone).then_some(start)
}

/// The label of each paragraph a named list numbers, and, for each table paragraph, the counters
/// each of its cells starts from (the lists run on through the cells in row-major order, then on
/// through the story).
fn named_list_labels<'s>(
    doc: &Document,
    story: &Story,
    ranges: &[Range<usize>],
    deleted: &[bool],
    starts: &impl Fn() -> &'s designcraft_doc::numbering::NumberStarts,
    list_starts: Option<&designcraft_doc::numbering::ListCounters>,
) -> (Vec<Option<String>>, HashMap<usize, Vec<Option<Arc<designcraft_doc::numbering::ListCounters>>>>) {
    // Only lists that continue across stories need the document-wide starts.
    let continuing: std::collections::HashSet<&str> =
        doc.settings.lists.iter().filter(|l| l.continue_across_stories).map(|l| l.name.as_str()).collect();
    let init = |name: &str| -> ListCounter {
        if let Some(c) = list_starts.and_then(|l| l.get(name)) {
            c.clone()
        } else if continuing.contains(name) {
            starts().list(story.id, name)
        } else {
            ListCounter::default()
        }
    };
    let mut counters: designcraft_doc::numbering::ListCounters = HashMap::new();
    let mut cell_starts = HashMap::new();
    let mut labels = Vec::with_capacity(story.paras.len());
    for (k, ((paragraph, range), is_deleted)) in story.paras.iter().zip(ranges).zip(deleted).enumerate() {
        if range.is_empty() || *is_deleted {
            labels.push(None);
            continue;
        }
        let (props, _) = doc.styles.resolve_para(paragraph);
        let mut label = None;
        if props.list_type == designcraft_doc::ListType::Numbers && !props.list_name.is_empty() {
            let counter = counters.entry(props.list_name.clone()).or_insert_with(|| init(&props.list_name));
            counter.advance(&props);
            label = Some(props.number_label_in(counter));
        }
        labels.push(label);
        if let Some(table) = story.para_table(k) {
            let table_starts = designcraft_doc::numbering::cell_list_starts(doc, table, &mut counters, &init);
            if table_starts.iter().any(Option::is_some) {
                cell_starts.insert(k, table_starts);
            }
        }
    }
    (labels, cell_starts)
}

fn deleted_paragraph_info(info: &[ParaInfo], cursor: &Cursor) -> ParaInfo {
    info.last().map_or(
        ParaInfo {
            start: (cursor.fi, cursor.col),
            at_top: cursor.last_baseline.is_none(),
            end: (cursor.fi, cursor.col),
            lines: 0,
            lines_in_end_col: 0,
            keep_with_next: 0,
            keep_together: false,
            keep_all: false,
            keep_first: 1,
            keep_last: 1,
        },
        |previous| ParaInfo { lines_in_end_col: 0, ..previous.clone() },
    )
}

fn frame_columns(frames: &[FrameSpec], direction: designcraft_doc::TextDirection) -> Vec<Vec<Rect>> {
    frames
        .iter()
        .map(|frame| {
            let mut frame_columns = frame.columns();
            if direction == designcraft_doc::TextDirection::RightToLeft && !frame.vertical {
                frame_columns.reverse();
            }
            frame_columns
        })
        .collect()
}

fn frame_texts(frames: &[FrameSpec], cols: &[Vec<Rect>]) -> Vec<FrameText> {
    frames
        .iter()
        .zip(cols)
        .map(|(frame, columns)| FrameText { frame: frame.id, vertical: frame.vertical, columns: columns.clone(), ..Default::default() })
        .collect()
}

struct ParagraphProgressInput<'a> {
    /// Nothing is left to lay: the rest of the story is in place, or the pass is abandoned
    /// ([`reuse::Pass::step`]).
    done: bool,
    paragraph: usize,
    count: usize,
    balance_frames: usize,
    trial: &'a mut Option<Trial>,
    limits: &'a mut Rc<Vec<(BandKey, f64)>>,
    cursor: &'a Cursor,
    columns: &'a [Vec<Rect>],
    frames: &'a [FrameSpec],
    out: &'a ComposedStory,
    may_retry: bool,
}

enum ParagraphProgress {
    Continue,
    Restart(usize),
    Complete,
}

fn paragraph_progress(input: ParagraphProgressInput<'_>) -> ParagraphProgress {
    let ParagraphProgressInput { done, paragraph, count, balance_frames, trial, limits, cursor, columns, frames, out, may_retry } = input;
    if done {
        return ParagraphProgress::Complete;
    }
    // A balancing trial whose band ran past its frame: re-lay the band with more room.
    if trial.as_ref().is_some_and(|t| cursor.fi > t.key.0)
        && let Some(j) = trial_failed(trial, limits, may_retry)
    {
        return ParagraphProgress::Restart(j);
    }
    if paragraph < count {
        return ParagraphProgress::Continue;
    }
    if balance_frames > 0
        && let Some(j) = balance_end(trial, limits, cursor, columns, frames, out, count, may_retry)
    {
        return ParagraphProgress::Restart(j);
    }
    ParagraphProgress::Complete
}

struct TableParagraphInput<'a> {
    doc: &'a Document,
    table: &'a designcraft_doc::Table,
    anchor: usize,
    paragraph: usize,
    range_start: usize,
    props: &'a designcraft_doc::ParaProps,
    start: StartParagraph,
    frames: &'a [FrameSpec],
    columns: &'a [Vec<Rect>],
    cursor: &'a mut Cursor,
    out: &'a mut ComposedStory,
    opts: &'a ComposeOptions,
    /// The named-list counters each cell of the table starts from (by cell index).
    cell_list_starts: &'a [Option<Arc<designcraft_doc::numbering::ListCounters>>],
    trial: &'a mut Option<Trial>,
    limits: &'a mut Rc<Vec<(BandKey, f64)>>,
    balance_runs: &'a mut usize,
    balance_budget: usize,
    snaps: &'a [Snapshot],
    note_snaps: &'a [(u32, Option<usize>, usize)],
    notes: &'a mut Notes,
    list_counter: &'a mut ListCounter,
    force_col: &'a mut [bool],
    line_cap: &'a mut [Option<usize>],
    no_hyph: &'a mut [Vec<usize>],
    info: &'a mut Vec<ParaInfo>,
    boxes: &'a mut [Option<ParaBox>],
    story: &'a Story,
    /// Where a Keep with Next chain must start once a kept table after it has moved.
    force_to: &'a mut [Option<ForceTo>],
    /// Paragraphs set across the columns.
    span_paras: &'a [bool],
    /// Paragraphs tracked changes delete.
    deleted: &'a [bool],
    /// Re-lays spent on keeps, and the story's paragraph count (their budget).
    restores: &'a mut usize,
    paragraph_count: usize,
}

enum TableParagraphResult {
    Placed,
    Restart(usize),
    Overset,
}

/// Places the table anchored in `paragraph`, moving it to the next column first when a keep
/// (Keep with Next, or the next paragraph's Keep with Previous) couldn't be met where it was.
fn place_table_paragraph(input: TableParagraphInput<'_>) -> TableParagraphResult {
    let TableParagraphInput {
        doc,
        table,
        anchor,
        paragraph,
        range_start,
        props,
        start,
        frames,
        columns,
        cursor,
        out,
        opts,
        cell_list_starts,
        trial,
        limits,
        balance_runs,
        balance_budget,
        snaps,
        note_snaps,
        notes,
        list_counter,
        force_col,
        line_cap,
        no_hyph,
        info,
        boxes,
        story,
        force_to,
        span_paras,
        deleted,
        restores,
        paragraph_count,
    } = input;
    // A table set across the columns moves on to the next frame where others move on to the next
    // column, as spanning text does.
    let spanning = spans_columns(props);
    let start = if spanning && start == StartParagraph::NextColumn { StartParagraph::NextFrame } else { start };
    let step = |cursor: &mut Cursor| {
        if spanning {
            cursor.next_frame()
        } else if cursor.can_next_sub() {
            cursor.next_sub()
        } else {
            cursor.next_column(columns)
        }
    };
    // A keep that couldn't be met where the table was first placed moves it to the next column.
    if force_col.get(paragraph).copied().unwrap_or(false) {
        step(cursor);
    }
    // A table that leads a Keep with Next chain starts where the chain is forced to.
    advance_to(cursor, force_to.get(paragraph).copied().flatten(), spanning, frames.len(), &step);
    if cursor.last_baseline.is_some() {
        cursor.start(start, columns, frames, doc);
    } else {
        cursor.start_at_top(start, frames, doc);
    }
    // Before a spanning table, the columns above it are balanced as before a spanning paragraph of
    // text: the band is closed and re-laid at trial bottoms until they end at about the same depth.
    if spanning && cursor.fi < frames.len() && columns.get(cursor.fi).is_some_and(|c| c.len() > 1) {
        let key = cursor.band_key();
        let bottom = out.frames[cursor.fi].lines.get(cursor.band.line0..).unwrap_or_default().iter().map(|l| l.baseline + l.descent).reduce(f64::max);
        if let Some(bottom) = bottom {
            let active = trial.as_ref().is_some_and(|t| t.key == key && t.span == paragraph);
            if !active && let Some(t) = trial.take() {
                set_limit(limits, t.key, None);
            }
            if active || limit_of(limits, key).is_none() && *balance_runs < balance_budget {
                let top = cursor.clip(columns[cursor.fi][0]).y0;
                let mut t = trial.take().unwrap_or(Trial { key, span: paragraph, lo: top, hi: bottom, tries: 0, done: false });
                // This layout fits: its bottom is the best so far.
                t.hi = t.hi.min(bottom);
                let next = if t.done { t.hi } else { t.next() };
                set_limit(limits, key, Some(next));
                if !t.done {
                    *trial = Some(t);
                    *balance_runs += 1;
                    rewind(key.1, snaps, note_snaps, notes, out, cursor, list_counter, force_col, line_cap, no_hyph);
                    return TableParagraphResult::Restart(key.1);
                }
            }
        }
    }
    let at_top = cursor.last_baseline.is_none();
    let start_at = (cursor.fi, cursor.col);
    // No column holds the chain with the whole table: the chain stays, and the table splits from
    // where it starts, as other tables do, instead of leaving the chain behind.
    let head = chain_head(info, deleted, paragraph, start_at);
    let state = if head < paragraph { force_to.get(head).copied().flatten() } else { None };
    let split_here = state == Some(ForceTo::Stay);
    // The chain before the table that was sent on with it, if any.
    let replayed = replayed_head(story, info, deleted, force_to, paragraph)
        .or_else(|| (head < paragraph && state.and_then(ForceTo::dest).is_some()).then_some(head));
    let first_row_replay = replayed.filter(|&h| force_to.get(h).copied().flatten().is_some_and(ForceTo::first_row));
    // The first row of a table sent on with its chain went to that column, so its start option is
    // met there. A kept table's row counts so only when nothing else decides where the chain goes.
    let alone = |h: usize| leads_to_this_table_alone(doc, story, deleted, span_paras, h, paragraph, props.keep_with_next);
    let row_met =
        first_row_replay.or_else(|| replayed.filter(|&h| alone(h))).and_then(|h| force_to.get(h).copied().flatten()).and_then(ForceTo::dest);
    let placed = if split_here {
        let unkept = designcraft_doc::ParaProps { keep_all_lines: false, ..props.clone() };
        table::place_table(doc, table, anchor, paragraph, &unkept, frames, columns, cursor, out, notes, opts, cell_list_starts, row_met)
    } else {
        table::place_table(doc, table, anchor, paragraph, props, frames, columns, cursor, out, notes, opts, cell_list_starts, row_met)
    };
    let budget = *restores < (4 * paragraph_count + 64) * (*balance_runs + 1);
    if !placed {
        // A chain replayed ahead of its table that left the table no room: give the replay up, so
        // the chain stays where it was and the table is set from there. This needs no budget: it
        // turns the head's budgeted replay into `Stay`, which is never replayed again.
        if let Some(h) = replayed {
            *restores += 1;
            keep_chain_in_place(h, force_to, force_col, line_cap);
            rewind(h, snaps, note_snaps, notes, out, cursor, list_counter, force_col, line_cap, no_hyph);
            return TableParagraphResult::Restart(h);
        }
        if let Some(j) = trial_failed(trial, limits, *balance_runs < balance_budget) {
            *balance_runs += 1;
            rewind(j, snaps, note_snaps, notes, out, cursor, list_counter, force_col, line_cap, no_hyph);
            return TableParagraphResult::Restart(j);
        }
        out.overset_at = Some(range_start);
        return TableParagraphResult::Overset;
    }
    // Table anchors must honour the preceding keep-with-next chain too.
    let dest = (cursor.fi, cursor.col);
    let whole = out.frames.get(cursor.fi).and_then(|f| f.tables.last()).is_some_and(|t| t.first && t.last);
    let first_at = first_fragment_at(out, anchor, start_at.0);
    let moved = table_moved_on(spanning, start_at, dest);
    if moved && props.keep_all_lines && head < paragraph && budget && first_row_replay.is_none() && !state.is_some_and(ForceTo::first_row) {
        // A head that started in an earlier column and only ends where the table was is not moved
        // whole (that would leave the columns it started in empty): as in the text keep options,
        // only its last lines go on, when it can be capped before them.
        let straddles = state.is_none() && info[head].start != start_at && story.para_table(head).is_none();
        let straddle_cap = if straddles { tail_cap(&info[head], line_cap[head]) } else { None };
        // The chain is replayed at the table's column when the table moved there whole, and again
        // when, set below the replayed chain, it moved on whole to a later column: the column held
        // the table alone. A chain that spans columns stays above a table that is still in its
        // frame.
        let replay = whole
            && !(span_paras.get(head).copied().unwrap_or(false) && dest.0 == start_at.0)
            && match state {
                None if straddles => straddle_cap.is_some(),
                // A head at the top of its column stays when the first row has a start option: the
                // table goes on anyway, and the column would be left empty.
                None => !force_col.get(head).copied().unwrap_or(true) && !(info[head].at_top && first_body_row_starts(table) && alone(head)),
                Some(ForceTo::Column(d, _) | ForceTo::Tail(d, _)) => dest > d,
                Some(ForceTo::Stay) => false,
            };
        // A replayed chain whose table no longer fits whole beside it: no column holds both, so
        // the chain goes back where it was.
        let give_up = !whole && state.and_then(ForceTo::dest).is_some();
        if give_up || replay {
            *restores += 1;
            let tail = straddles || matches!(state, Some(ForceTo::Tail(..)));
            if give_up {
                keep_chain_in_place(head, force_to, force_col, line_cap);
            } else if let Some(n) = straddle_cap {
                line_cap[head] = Some(n);
            } else if !tail {
                force_col[head] = true;
            }
            rewind(head, snaps, note_snaps, notes, out, cursor, list_counter, force_col, line_cap, no_hyph);
            // Replay the chain where the table went, not just one column on.
            force_to[head] = Some(match (give_up, tail) {
                (true, _) => ForceTo::Stay,
                (false, true) => ForceTo::Tail(dest, Follow::Whole),
                (false, false) => ForceTo::Column(dest, Follow::Whole),
            });
            return TableParagraphResult::Restart(head);
        }
    }
    // A table whose first row went on from the column its chain ends in, split or not, takes the
    // chain along to that row's column (#2935). A kept table that moved whole is handled above.
    if let Some(h) = first_row_replay {
        // Below the replayed chain the first row went on past the column it was sent to: that
        // column can't hold both, and sending the chain on again would leave it empty. The chain
        // goes back where it was and the table is set from there, flagged as a keep violation.
        // This needs no budget, as `Stay` is never replayed again.
        if first_at != row_met {
            *restores += 1;
            keep_chain_in_place(h, force_to, force_col, line_cap);
            rewind(h, snaps, note_snaps, notes, out, cursor, list_counter, force_col, line_cap, no_hyph);
            return TableParagraphResult::Restart(h);
        }
    } else if head < paragraph
        && budget
        && state.is_none()
        && !(props.keep_all_lines && whole)
        && let Some(to) = first_at.filter(|&f| f > start_at)
    {
        let p = &info[head];
        // A head that started in an earlier column sends on only its last lines, as above.
        let straddles = p.start != start_at && story.para_table(head).is_none();
        let cap = if straddles { tail_cap(p, line_cap[head]) } else { None };
        // A head at the top of its column stays: moving it would leave the column empty, as in the
        // text keep options. So does one that a keep has already moved on.
        let movable = if straddles { cap.is_some() } else { p.start == start_at && !p.at_top && !force_col[head] };
        let spans = span_paras.get(head).copied().unwrap_or(false) && to.0 == start_at.0;
        if movable && !spans {
            *restores += 1;
            match cap {
                Some(n) => line_cap[head] = Some(n),
                None => force_col[head] = true,
            }
            rewind(head, snaps, note_snaps, notes, out, cursor, list_counter, force_col, line_cap, no_hyph);
            force_to[head] = Some(if cap.is_some() { ForceTo::Tail(to, Follow::FirstRow) } else { ForceTo::Column(to, Follow::FirstRow) });
            return TableParagraphResult::Restart(head);
        }
    }
    info.push(ParaInfo {
        start: start_at,
        at_top,
        end: (cursor.fi, cursor.col),
        lines: 1,
        lines_in_end_col: 1,
        keep_with_next: props.keep_with_next,
        keep_together: false,
        keep_all: false,
        keep_first: 1,
        keep_last: 1,
    });
    boxes[paragraph] = None;
    cursor.pending += props.space_after;
    TableParagraphResult::Placed
}

struct NestedLineStyleInput<'a, 'b, 'font> {
    db: &'a ScopedFonts<'font>,
    doc: &'a Document,
    story: &'a Story,
    plain_english: &'a OnceCell<bool>,
    range: Range<usize>,
    props: &'a designcraft_doc::ParaProps,
    para_chars: &'a designcraft_doc::CharProps,
    /// The paragraph has CJK text, so its 禁則 priority applies.
    cjk: bool,
    drop_end: usize,
    base_leading: f64,
    base_cap: f64,
    drop_grid: Option<f64>,
    drop_align: bool,
    drop_tabs: (&'a [designcraft_doc::TabStop], f64),
    cursor: &'a Cursor,
    frames: &'a [FrameSpec],
    columns: &'a [Vec<Rect>],
    exceptions: &'a HyphenExceptions<'a>,
    suppressed_hyphens: &'a [usize],
    subst: &'a SubstCtx,
    style_table: &'a mut StyleTable<'b>,
    env: shape::TypeEnv,
    shaped: &'a mut shape::ShapedPara,
    /// A table cell's paragraph that lines up on its stop without a tab of its own
    /// ([`aligns_on_cell_tab`]): the tab layout adds is measured too.
    cell_tab: bool,
}

fn apply_nested_line_styles(input: NestedLineStyleInput<'_, '_, '_>) {
    let NestedLineStyleInput {
        db,
        doc,
        story,
        plain_english,
        range: prange,
        props: pp,
        para_chars: base_chars,
        cjk,
        drop_end,
        base_leading,
        base_cap,
        drop_grid,
        drop_align,
        drop_tabs,
        cursor: cur,
        frames,
        columns: cols,
        exceptions: hyph_exceptions,
        suppressed_hyphens,
        subst: sub,
        style_table: table,
        env,
        shaped: sp,
        cell_tab,
    } = input;
    if !pp.nested_line_styles.is_empty()
        && cur.fi < frames.len()
        && let Some(col) = paragraph_column(cols, cur, pp)
    {
        // Nested line styles: find where the first lines end in this column, restyle them, and
        // look again (the style changes the widths) until the lines settle.
        let spacing = spacing_for(pp, base_chars.size, story, cjk);
        let mut lines: Vec<(std::ops::Range<usize>, String)> = Vec::new();
        for _ in 0..3 {
            // The same drop cap, spacing, hyphenation and breaker as the layout below.
            let mut gl = sp.glyphs.clone();
            // Classified before the drop cap is split off: `split_drop_cap` takes those glyphs out
            // of the vector, and the drop cap's character still votes (#1688).
            let korean = hyphen::korean_paragraph(gl.iter().map(|g| (g.byte, g.ch, g.list_label || g.generated_text.is_some())));
            let dc = split_drop_cap(db, &mut gl, drop_end, pp.drop_cap_lines, base_leading, base_cap, drop_grid, drop_align, drop_tabs);
            if cell_tab {
                prepend_cell_tab(db, &mut gl, prange.start, base_chars, shape::TypeEnv { adv: Default::default(), ..env }, &mut *table);
            }
            let width = |j: usize| {
                let ind = match &dc {
                    Some(dc) if j < dc.lines => dc.indent(),
                    _ if j == 0 => pp.first_line_indent,
                    _ => 0.0,
                };
                (col.width() - pp.left_indent - pp.right_indent - ind).max(1.0)
            };
            apply_desired_spacing(&mut gl, pp);
            mojikumi::apply(&mut gl, &doc.styles, &pp.mojikumi);
            let mut hy = hyphenation_points(
                &story.text,
                &gl,
                pp,
                hyph_exceptions,
                &foreign_ranges(doc, story, prange.clone(), base_chars, plain_english, hyph_exceptions.per_language()),
                korean,
            );
            suppress_hyphens(&mut hy, &gl, suppressed_hyphens);
            let breaks = if pp.composer.single_line() || gl.iter().any(|g| g.ch == '\t') || gl.len() > 4000 {
                let tab = |j: usize, x: f64, i: usize| {
                    let ind = pp.left_indent + if j == 0 { pp.first_line_indent } else { 0.0 };
                    tab_advance(&pp.tabs, pp.left_indent, ind + x, gl.get(i + 1..).unwrap_or_default()).0
                };
                breaker::greedy(&story.text, &gl, &hy, &spacing, &width, &tab)
            } else if pp.balance_ragged && !spacing.justify {
                breaker::balanced(&story.text, &gl, &hy, &spacing, &width)
            } else {
                breaker::knuth_plass(&story.text, &gl, &hy, &spacing, &width)
            };
            // Byte where line `k` starts (the paragraph end past the last line).
            let byte_at =
                |k: usize| if k == 0 { prange.start } else { breaks.get(k - 1).and_then(|b| gl.get(b.next)).map_or(prange.end, |g| g.byte) };
            let mut want = Vec::new();
            let mut line = 0usize;
            for nl in &pp.nested_line_styles {
                if line >= breaks.len() || nl.lines == 0 {
                    break;
                }
                let end = line + nl.lines as usize;
                if !nl.style.is_empty() && nl.style != designcraft_doc::NO_CHAR_STYLE {
                    want.push((byte_at(line)..byte_at(end).max(byte_at(line)), nl.style.clone()));
                }
                line = end;
            }
            if want == lines {
                break;
            }
            lines = want;
            *sp = shape::shape_para(
                shape::ShapeInput {
                    db,
                    styles: &doc.styles,
                    story,
                    range: prange.clone(),
                    para_chars: base_chars,
                    auto_leading: env,
                    sub,
                    nested: &pp.nested_styles,
                    grep: &pp.grep_styles,
                    lines: &lines,
                    drop_cap: (drop_end, &pp.drop_cap_style),
                },
                &mut *table,
            );
        }
    }
}

struct PlacementShared<'a, 'font> {
    doc: &'a Document,
    story: &'a Story,
    frames: &'a [FrameSpec],
    cols: &'a [Vec<Rect>],
    opts: &'a ComposeOptions,
    db: &'a ScopedFonts<'font>,
    out: &'a mut ComposedStory,
    styles_tab: &'a mut Vec<RunStyle>,
    cur: &'a mut Cursor,
    notes: &'a mut Notes,
    snaps: &'a [Snapshot],
    note_snaps: &'a [(u32, Option<usize>, usize)],
    list_counter: &'a mut ListCounter,
    force_col: &'a mut [bool],
    line_cap: &'a mut [Option<usize>],
    no_hyph: &'a mut [Vec<usize>],
    trial: &'a mut Option<Trial>,
    limits: &'a mut Rc<Vec<(BandKey, f64)>>,
    balance_runs: &'a mut usize,
    balance_budget: usize,
    split_trial: &'a mut Option<Trial<SplitKey>>,
    split_limits: &'a mut Rc<Vec<(SplitKey, f64)>>,
    split_runs: &'a mut usize,
    split_budget: usize,
    hyph_relays: &'a mut usize,
    restores: &'a mut usize,
    page_relays: &'a mut PageRelays,
}

struct ParagraphLines<'a> {
    paragraph: usize,
    range: Range<usize>,
    props: &'a designcraft_doc::ParaProps,
    glyphs: &'a [Glyph],
    hyph_after: &'a [u8],
    drop_cap: Option<&'a DropCap>,
    base_chars: &'a designcraft_doc::CharProps,
    mark_chars: &'a designcraft_doc::CharProps,
    mark_em: &'a MarkEm,
    mark_leading: f64,
    base_leading: f64,
    last_line_mark: Option<f64>,
    base_size: f64,
    spacing: &'a Spacing,
    bidi_info: &'a unicode_bidi::BidiInfo<'a>,
    sub_objects: &'a HashMap<usize, shape::ObjectSpec>,
    spanning: bool,
    at_top: bool,
    /// The start option a break character that ends the paragraph before it asks for.
    after_break: Option<StartParagraph>,
    /// Where the last lines of a head capped for its kept table go on to.
    tail_to: Option<(usize, usize)>,
    paragraph_count: usize,
    info: &'a [ParaInfo],
    label_aligned: usize,
    label_tab: bool,
    list_align: ListAlign,
    /// The substitutions the paragraph was shaped with (its page numbers' pages).
    subst: &'a shape::SubstCtx,
}

enum LinePlacement {
    Complete { line_no: usize, col_first_line: usize, first_line_rect: Option<(usize, f64, f64, f64)> },
    Restart(usize),
    Overset,
    StoryComplete,
}

struct PositionLineInput<'a, 'font> {
    text: &'a str,
    frame: &'a FrameSpec,
    column: Rect,
    glyphs: &'a [Glyph],
    hyph_after: &'a [u8],
    range_start: usize,
    props: &'a designcraft_doc::ParaProps,
    cursor: &'a mut Cursor,
    line_no: usize,
    carry: &'a mut Vec<(f64, f64)>,
    carry_baseline: &'a mut f64,
    carry_grid: &'a mut Option<f64>,
    para_block: &'a mut Option<((usize, usize), f64)>,
    index: usize,
    glyph_offset: usize,
    breaks: &'a [Break],
    break_index: usize,
    line_glyphs: &'a [Glyph],
    spacing: &'a Spacing,
    ascent: f64,
    tops: Tops,
    descent: f64,
    ordinary_lead: f64,
    /// Ruby Adjusts Leading below this line, returned by `line_metrics` for the line above's gap.
    below: f64,
    reference: f64,
    model: designcraft_doc::cjk::LeadingModel,
    advance: f64,
    base_size: f64,
    rtl: bool,
    db: &'a ScopedFonts<'font>,
    styles_tab: &'a [RunStyle],
    mark_leading: f64,
    mark_chars: &'a designcraft_doc::CharProps,
    mark_em: &'a MarkEm,
    last_line_mark: Option<f64>,
    /// The line is set beside the drop cap, whose indent the breaker adds ([`line_indents`]).
    beside_cap: bool,
}

struct LinePosition {
    x0: f64,
    x1: f64,
    baseline: f64,
    /// The baseline before a text wrap pushed the line down.
    natural: f64,
    grid_end: Option<f64>,
    continues: bool,
}

fn position_line(input: PositionLineInput<'_, '_>) -> LinePosition {
    let PositionLineInput {
        text,
        frame: f,
        column: col,
        glyphs,
        hyph_after,
        range_start,
        props: pp,
        cursor: cur,
        line_no,
        carry,
        carry_baseline,
        carry_grid,
        para_block,
        index: s,
        glyph_offset: g0,
        breaks,
        break_index: k,
        line_glyphs,
        spacing,
        ascent: asc,
        tops,
        descent: desc,
        ordinary_lead,
        below,
        reference,
        model,
        advance,
        base_size,
        rtl,
        db,
        styles_tab,
        mark_leading,
        mark_chars,
        mark_em,
        last_line_mark,
        beside_cap,
    } = input;
    let (mut x0, mut x1) = (col.x0, col.x1);
    let ind = pp.left_indent + pp.right_indent + if line_no == 0 { pp.first_line_indent } else { 0.0 };
    let need = if f.exclusions.is_empty() && f.outline.is_none() {
        0.0
    } else {
        let w = breaker::first_word_width(text, glyphs.get(s..).unwrap_or_default(), hyph_after.get(s..).unwrap_or_default(), spacing);
        if w > col.width() - ind { 0.0 } else { w }
    };
    let holds = |&(a, b): &(f64, f64)| b - a - ind + 0.01 >= need;
    let mut continues = false;
    let mut baseline = *carry_baseline;
    let mut natural = baseline;
    let mut grid_end = None;
    if let Some(i) = carry.iter().position(holds) {
        continues = i == 0;
        grid_end = *carry_grid;
        (x0, x1) = carry.get(i).copied().unwrap_or((x0, x1));
        carry.drain(..=i);
    } else {
        carry.clear();
        baseline = cur.next_baseline(f, col, advance, asc, tops);
        if cur.last_baseline.is_some() {
            baseline += cur.last_reference - reference;
        }
        let rule_floor = kept_rule_baseline(f, pp, line_no);
        // A frame grid's first line, under an Ascent or Em Box Height first baseline, starts with
        // its own em box at the column top, so it goes on the first row whatever the face's
        // ascender (InDesign, observed black-box: Ascent sets as Em Box Height there).
        // An empty line has no glyph to measure: in a frame grid its em box is its paragraph mark's,
        // where a glyph of the mark's face has its own ([`em_box`]; InDesign gives an empty 36 pt
        // paragraph the rows a 36 pt em box needs).
        let mark_box_of = |line: &[Glyph], asc: f64, desc: f64| {
            (f.frame_grid.is_some() && line.iter().all(|g| g.adv <= 0.0))
                .then(|| em_box(&mark_em.face, mark_em.height, asc, desc))
                .filter(|(top, bottom)| top.is_finite() && bottom.is_finite())
        };
        let mark_box = mark_box_of(line_glyphs, asc, desc);
        // Where the mark's face puts its roman baseline and ICF in that em box, for the rows'
        // reference points: the ones a character of that face would take.
        let mark_cell = mark_box.map(|(top, bottom)| {
            let (icf_top, icf_bottom) = icf_insets(&mark_em.face);
            (-top / (bottom - top).max(1e-9), icf_top, 1.0 - icf_bottom)
        });
        // A line's reference point below its baseline: an empty line's is on its mark's em box.
        let offset_of = |line: &[Glyph], mark_box: Option<(f64, f64)>, r: designcraft_doc::cjk::CharacterAlignment| {
            use designcraft_doc::cjk::CharacterAlignment as R;
            match mark_box {
                Some((top, bottom)) => match r {
                    R::Baseline => 0.0,
                    R::EmTop => top,
                    R::EmCenter => (top + bottom) / 2.0,
                    R::EmBottom => bottom,
                    R::IcfTop => top + 0.05 * (bottom - top),
                    R::IcfBottom => bottom - 0.05 * (bottom - top),
                },
                None => grid::reference_offset(line, r),
            }
        };
        let reference_offset = |r: designcraft_doc::cjk::CharacterAlignment| offset_of(line_glyphs, mark_box, r);
        let em_start = (f.frame_grid.is_some()
            && cur.last_baseline.is_none()
            && matches!(f.opts.first_baseline, FirstBaseline::Ascent | FirstBaseline::EmboxHeight))
        .then(|| {
            let above = -reference_offset(designcraft_doc::cjk::CharacterAlignment::EmTop);
            col.y0 + above.max(f.opts.first_baseline_min)
        })
        .filter(|b| b.is_finite());
        // A step so small that the column holds more steps than an f64 can count is no grid: the
        // line is placed as it is without one.
        let countable = |g_start: f64, inc: f64| [baseline, rule_floor.max(col.y0), col.y0, col.y1].iter().all(|y| ((y - g_start) / inc).is_finite());
        let aligned = pp.grid_align == GridAlign::AllLines || (pp.grid_align == GridAlign::FirstLineOnly && line_no == 0);
        // A frame grid's rows replace the baseline grid; its ICF references take the line's em box.
        let line_ref = if f.frame_grid.is_some() { grid::frame_line_reference(pp.grid_reference) } else { pp.grid_reference };
        let grid = match f.frame_grid {
            Some(rows) => Some(rows.grid_for(line_glyphs, pp.grid_reference, mark_cell)),
            None => f.grid,
        }
        .filter(|&(g_start, inc)| aligned && inc > 0.0 && inc.is_finite() && g_start.is_finite() && countable(g_start, inc));
        if let Some((g_start, inc)) = grid {
            let n = pp.grid_gyoudori.min(grid::MAX_GYOUDORI);
            match para_block.filter(|(at, _)| line_no > 0 && *at == (cur.fi, cur.col)) {
                Some((_, end)) => grid_end = Some(end),
                None => {
                    let r = reference_offset(line_ref);
                    let block = n > 0 && pp.paragraph_gyoudori && line_no == 0;
                    let span = if block {
                        // From this line's reference point to the paragraph's last line's:
                        // each gap is the line above's below-ruby room on top of either
                        // leading model's advance.
                        let aki_below = |line_model, line_lead| (line_model == designcraft_doc::cjk::LeadingModel::AkiBelow).then_some(line_lead);
                        let (mut down, mut prev, mut prev_aki, mut last_r, mut prev_below) =
                            (0.0, reference, aki_below(model, ordinary_lead), r, below);
                        for (j, next_break) in breaks.iter().enumerate().skip(k + 1) {
                            let (ns, ne) = (g0 + next_break.start, g0 + next_break.end);
                            let next_glyphs = glyphs.get(ns..ne.max(ns)).unwrap_or_default();
                            let RubyLeading { asc: next_asc, desc: next_desc, lead: next_ordinary, below: next_below, above: next_above, .. } =
                                line_metrics(LineMetricsInput {
                                    line: next_glyphs,
                                    all: glyphs,
                                    s: ns,
                                    base_leading: mark_leading,
                                    base_size: mark_chars.size,
                                    db,
                                    base: mark_chars,
                                    styles: styles_tab,
                                    vertical: f.vertical,
                                });
                            let next_ordinary = match last_line_mark {
                                Some(mark) if j + 1 == breaks.len() => next_ordinary.max(mark),
                                _ => next_ordinary,
                            };
                            let next_lead = next_ordinary + next_above;
                            let (next_reference, next_model) = line_reference(next_glyphs, mark_em, pp, f.vertical);
                            down += prev_aki.map_or(next_lead, |aki| aki + next_above) + prev_below + prev - next_reference;
                            prev = next_reference;
                            prev_aki = aki_below(next_model, next_ordinary);
                            prev_below = next_below;
                            last_r = offset_of(next_glyphs, mark_box_of(next_glyphs, next_asc, next_desc), line_ref);
                        }
                        (down + last_r - r).max(0.0)
                    } else {
                        0.0
                    };
                    let lines = match f.frame_grid {
                        _ if block => grid::lines_for(span, inc, n),
                        // Auto gyoudori in a frame grid: the rows the line's em box needs.
                        Some(rows) if n == 0 => {
                            let em = reference_offset(designcraft_doc::cjk::CharacterAlignment::EmBottom)
                                - reference_offset(designcraft_doc::cjk::CharacterAlignment::EmTop);
                            rows.rows_for(em)
                        }
                        _ => n.max(1),
                    };
                    // A frame grid's `g_start` moves with the line's reference, so the end of a band
                    // is kept from the row tops and taken back to this line's reference here.
                    let row_shift = f.frame_grid.map_or(0.0, |rows| g_start - rows.top);
                    // At the top of a column, a frame grid's first row is free: gyoudori given starts there.
                    let free = cur
                        .grid_next
                        .filter(|(b, _)| cur.last_baseline == Some(*b))
                        .map(|(_, y)| y + row_shift)
                        .or_else(|| (f.frame_grid.is_some() && cur.last_baseline.is_none()).then_some(g_start));
                    let band = grid::Band {
                        natural: em_start.unwrap_or(baseline) + r,
                        floor: rule_floor + r,
                        free,
                        pending: cur.pending,
                        fixed: n > 0,
                        lines,
                        span,
                        at_reference: f.frame_grid.is_some(),
                    };
                    let (y, end) = grid::place((g_start, inc), pp.grid_reference, band);
                    let end = end - row_shift;
                    baseline = y - r;
                    grid_end = Some(end);
                    if block {
                        *para_block = Some(((cur.fi, cur.col), end));
                    }
                }
            }
        } else {
            // Without a grid the rule's room is the line's own; on a grid `grid::Band::floor` keeps
            // it, so a line whose rule fits stays on its grid line.
            baseline = baseline.max(rule_floor);
        }
        let on_grid = baseline;
        natural = baseline;
        let snap = |y: f64| grid.map_or(y, |(_, inc)| on_grid + ((y - on_grid) / inc - 1e-6).ceil().max(0.0) * inc);
        if !f.exclusions.is_empty() || f.outline.is_some() {
            let jump = cur.jump(f, advance, asc, tops);
            let line_start = glyphs.get(s).map_or(range_start, |g| g.byte);
            // How wide a segment of a shaped frame must be to hold the rest of the paragraph (see
            // `free_slots`). A drop cap's indent is the breaker's to add, so its lines keep the
            // minimum.
            let rest = if f.outline.is_none() || beside_cap {
                base_size * 1.5
            } else {
                rest_width(glyphs.get(s..).unwrap_or_default(), ind, base_size * 1.5)
            };
            let outline_top = cur.band.above.map_or(f.area.y0, |a| a.top.max(f.area.y0).min(col.y1.max(f.area.y0)));
            let mut tries = 0;
            loop {
                let Some((next_baseline, segments)) =
                    wrap_slot(f, col, outline_top, baseline, asc, desc, jump, base_size, rest, rtl, line_start, &holds)
                else {
                    baseline = baseline.max(col.y1) + 1.0;
                    carry.clear();
                    break;
                };
                let pushed = next_baseline > baseline;
                baseline = next_baseline;
                if let Some((&first, rest)) = segments.split_first() {
                    (x0, x1) = first;
                    *carry = rest.to_vec();
                }
                tries += 1;
                if !pushed || grid.is_none() || tries > 4000 {
                    break;
                }
                baseline = snap(baseline);
            }
        }
        grid_end = grid_end.map(|end| end + baseline - on_grid);
        *carry_baseline = baseline;
        *carry_grid = grid_end;
    }
    LinePosition { x0, x1, baseline, natural, grid_end, continues }
}

struct BreakInput<'a> {
    text: &'a str,
    glyphs: &'a [Glyph],
    hyphens: &'a [u8],
    props: &'a designcraft_doc::ParaProps,
    slots: &'a [(f64, f64)],
    column: Rect,
    drop_cap: Option<&'a DropCap>,
    line_no: usize,
    col_first_line: usize,
    rtl: bool,
    has_tabs: bool,
    spacing: &'a Spacing,
}

fn choose_paragraph_breaks(input: BreakInput<'_>) -> Vec<Break> {
    let BreakInput { text, glyphs, hyphens, props: pp, slots, column: col, drop_cap, line_no, col_first_line, rtl, has_tabs, spacing } = input;
    let width = |j: usize| -> f64 {
        let (x0, x1) = slots.get(j).copied().unwrap_or((col.x0, col.x1));
        let indent = pp.left_indent
            + pp.right_indent
            + match drop_cap {
                Some(dc) if line_no + j < dc.lines && col_first_line == 0 => dc.indent(),
                _ if line_no + j == 0 => pp.first_line_indent,
                _ => 0.0,
            };
        (x1 - x0 - indent).max(1.0)
    };
    if pp.composer.single_line() || has_tabs || glyphs.len() > 4000 {
        let tab = |j: usize, x: f64, i: usize| {
            let x0 = slots.get(j).map_or(col.x0, |s| s.0);
            let indent = pp.left_indent
                + match drop_cap {
                    Some(dc) if line_no + j < dc.lines && col_first_line == 0 => {
                        if rtl {
                            0.0
                        } else {
                            dc.indent()
                        }
                    }
                    _ if line_no + j == 0 => pp.first_line_indent,
                    _ => 0.0,
                };
            tab_advance(&pp.tabs, pp.left_indent, x0 + indent + x - col.x0, glyphs.get(i + 1..).unwrap_or_default()).0
        };
        breaker::greedy(text, glyphs, hyphens, spacing, &width, &tab)
    } else if pp.balance_ragged && !spacing.justify {
        breaker::balanced(text, glyphs, hyphens, spacing, &width)
    } else {
        breaker::knuth_plass(text, glyphs, hyphens, spacing, &width)
    }
}

struct LineFitInput<'a> {
    doc: &'a Document,
    story: &'a Story,
    cols: &'a [Vec<Rect>],
    opts: &'a ComposeOptions,
    out: &'a mut ComposedStory,
    cur: &'a mut Cursor,
    notes: &'a mut Notes,
    snaps: &'a [Snapshot],
    note_snaps: &'a [(u32, Option<usize>, usize)],
    list_counter: &'a mut ListCounter,
    force_col: &'a mut [bool],
    line_cap: &'a mut [Option<usize>],
    no_hyph: &'a mut [Vec<usize>],
    split_trial: &'a mut Option<Trial<SplitKey>>,
    split_limits: &'a mut Rc<Vec<(SplitKey, f64)>>,
    split_runs: &'a mut usize,
    split_budget: usize,
    trial: &'a mut Option<Trial>,
    limits: &'a mut Rc<Vec<(BandKey, f64)>>,
    balance_runs: &'a mut usize,
    balance_budget: usize,
    hyph_relays: &'a mut usize,
    restores: &'a mut usize,
    paragraph_count: usize,
    info: &'a [ParaInfo],
    props: &'a designcraft_doc::ParaProps,
    paragraph: usize,
    line_no: usize,
    col_first_line: usize,
    at_top: bool,
    remaining_lines: usize,
    frame: &'a FrameSpec,
    column: Rect,
    line_glyphs: &'a [Glyph],
    baseline: f64,
    natural: f64,
    descent: f64,
    hyphen_at: Option<usize>,
    sub_objects: &'a HashMap<usize, shape::ObjectSpec>,
    carry: &'a mut Vec<(f64, f64)>,
}

enum LineFit {
    Ready(Vec<usize>),
    Restart(usize),
    NextSub,
    NextColumn,
}

fn fit_line(input: LineFitInput<'_>) -> LineFit {
    let LineFitInput {
        doc,
        story,
        cols,
        opts,
        out,
        cur,
        notes,
        snaps,
        note_snaps,
        list_counter,
        force_col,
        line_cap,
        no_hyph,
        split_trial,
        split_limits,
        split_runs,
        split_budget,
        trial,
        limits,
        balance_runs,
        balance_budget,
        restores,
        paragraph_count,
        info,
        props: pp,
        paragraph: pi,
        line_no,
        col_first_line,
        at_top,
        remaining_lines,
        frame: f,
        column: col,
        line_glyphs,
        baseline,
        natural,
        descent: desc,
        hyph_relays,
        hyphen_at,
        sub_objects,
        carry,
    } = input;
    let capped = cur.split.is_none() && line_cap[pi] == Some(line_no) && line_no > col_first_line;
    let line_notes = if notes.active() { notes.refs_in(line_glyphs) } else { Vec::new() };
    let col_w = notes.area(&cols[cur.fi], cur.col).map_or(0.0, |r| r.width());
    let note_column = NoteColumn { frame_index: cur.fi, column_index: cur.col, width: col_w, frame: f };
    let reserve = notes.reserve(doc, note_column, &line_notes, opts);
    let reserve = if cur.last_baseline.is_none() { notes.reserve(doc, note_column, &[], opts) } else { reserve };
    // A line's text descenders may hang below the frame; an inline object on it may not. Only the
    // part of an inline object below the baseline counts, so an inline graphic as tall as its
    // frame sits on the bottom edge instead of oversetting the whole story (#2369). An above-line
    // object lies wholly above the text, so it adds nothing below the baseline.
    // Generated list-label glyphs share the object's byte offset but have `len == 0`; skip them.
    let objects = line_glyphs.iter().filter(|g| g.len > 0).filter_map(|g| sub_objects.get(&g.byte).filter(|o| !o.custom).map(|o| (g, o)));
    let object_descent = objects.fold(None, |d: Option<f64>, (g, o)| {
        let below = if o.y_offset.is_some() { g.descent - g.shift.min(0.0) } else { 0.0 };
        Some(d.map_or(below, |d| d.max(below)))
    });
    let fit_descent = if f.opts.path.is_some() || f.vertical || reserve > 0.0 { desc } else { object_descent.unwrap_or(0.0) };
    // A text area with no height (insets that fill the frame) holds no line, even one whose first
    // baseline is on its top.
    let fits = f.area.height() > 0.0 && baseline + fit_descent <= col.y1 - reserve + 0.01 && !capped;
    if !fits
        && !pp.hyph_across_column
        && line_no > col_first_line
        && let Some(at) = hyphen_at
        && *hyph_relays < story.text.len().saturating_add(64).saturating_mul(restores.saturating_add(1))
    {
        *hyph_relays += 1;
        no_hyph[pi].push(at);
        rewind(pi, snaps, note_snaps, notes, out, cur, list_counter, force_col, line_cap, no_hyph);
        return LineFit::Restart(pi);
    }
    if fits {
        return LineFit::Ready(line_notes);
    }
    if cur.can_next_sub() {
        cur.next_sub();
        carry.clear();
        return LineFit::NextSub;
    }
    if let Some(key) = cur.split_key()
        && limit_of(split_limits, key).is_some_and(f64::is_finite)
    {
        let j = if split_trial.as_ref().is_some_and(|t| t.key == key) {
            trial_failed(split_trial, split_limits, *split_runs < split_budget)
        } else {
            set_limit(split_limits, key, Some(f64::INFINITY));
            Some(key.2)
        };
        if let Some(j) = j {
            *split_runs += 1;
            rewind(j, snaps, note_snaps, notes, out, cur, list_counter, force_col, line_cap, no_hyph);
            return LineFit::Restart(j);
        }
    }
    if !capped && cur.split.is_none_or(|s| s.part_lines == 0) {
        let ctx = KeepCtx {
            pi,
            line_no,
            in_col: line_no - col_first_line,
            started_here: col_first_line == 0,
            at_top,
            remaining: remaining_lines,
            here: (cur.fi, cur.col),
        };
        let action =
            if *restores < (4 * paragraph_count + 64) * (*balance_runs + 1) { keep_violation(&ctx, pp, info, force_col, line_cap) } else { None };
        // A balancing trial of this band (after a column break, of its tail) fails, and the band is
        // laid out again lower, when its bottom is what breaks keep options: a text wrap pushed the
        // line below the shortened column, though unpushed it fits there. (The pushed baseline
        // says nothing more: past the shortened bottom it is always set 1 pt below it.) A line
        // that doesn't fit for want of room moves on with its keep chain, as without balancing.
        let trial_bottom_pushes = natural + fit_descent <= col.y1 - reserve + 0.01;
        if action.is_some()
            && trial_bottom_pushes
            && trial.as_ref().is_some_and(|t| cur.in_band_trial(t.key))
            && let Some(j) = trial_failed(trial, limits, *balance_runs < balance_budget)
        {
            *balance_runs += 1;
            rewind(j, snaps, note_snaps, notes, out, cur, list_counter, force_col, line_cap, no_hyph);
            return LineFit::Restart(j);
        }
        if let Some(action) = action {
            let j = match action {
                KeepAction::Force(j) => {
                    force_col[j] = true;
                    j
                }
                KeepAction::Cap(j, count) => {
                    line_cap[j] = Some(count);
                    j
                }
            };
            *restores += 1;
            rewind(j, snaps, note_snaps, notes, out, cur, list_counter, force_col, line_cap, no_hyph);
            return LineFit::Restart(j);
        }
    }
    carry.clear();
    LineFit::NextColumn
}

struct PlacementOverflow<'a> {
    story: &'a Story,
    range: &'a Range<usize>,
    glyphs: &'a [Glyph],
    glyph_index: usize,
    trial: &'a mut Option<Trial>,
    limits: &'a mut Rc<Vec<(BandKey, f64)>>,
    balance_runs: &'a mut usize,
    balance_budget: usize,
    snaps: &'a [Snapshot],
    note_snaps: &'a [(u32, Option<usize>, usize)],
    notes: &'a mut Notes,
    out: &'a mut ComposedStory,
    cur: &'a mut Cursor,
    list_counter: &'a mut ListCounter,
    force_col: &'a mut [bool],
    line_cap: &'a mut [Option<usize>],
    no_hyph: &'a mut [Vec<usize>],
}

fn placement_overflow(input: PlacementOverflow<'_>) -> LinePlacement {
    let PlacementOverflow {
        story,
        range,
        glyphs,
        glyph_index,
        trial,
        limits,
        balance_runs,
        balance_budget,
        snaps,
        note_snaps,
        notes,
        out,
        cur,
        list_counter,
        force_col,
        line_cap,
        no_hyph,
    } = input;
    if let Some(j) = trial_failed(trial, limits, *balance_runs < balance_budget) {
        *balance_runs += 1;
        rewind(j, snaps, note_snaps, notes, out, cur, list_counter, force_col, line_cap, no_hyph);
        return LinePlacement::Restart(j);
    }
    if range.is_empty() && range.start >= story.text.len() {
        return LinePlacement::StoryComplete;
    }
    out.overset_at = Some(glyphs.get(glyph_index).map(|g| g.byte).unwrap_or(range.start));
    LinePlacement::Overset
}

fn advance_placement_column(cursor: &mut Cursor, spanning: bool, columns: &[Vec<Rect>]) {
    if spanning {
        cursor.next_frame();
    } else if cursor.can_next_sub() {
        cursor.next_sub();
    } else {
        cursor.next_column(columns);
    }
}

fn advance_tail(cursor: &mut Cursor, dest: Option<(usize, usize)>, spanning: bool, columns: &[Vec<Rect>], frames: usize) {
    let Some(dest) = dest else { return };
    while cursor.fi < frames && if spanning { cursor.fi < dest.0 } else { (cursor.fi, cursor.col) < dest } {
        advance_placement_column(cursor, spanning, columns);
    }
}

fn start_placement(cursor: &mut Cursor, start: StartParagraph, spanning: bool, frames: &[FrameSpec], columns: &[Vec<Rect>], doc: &Document) {
    if matches!(start, StartParagraph::NextColumn) {
        let (fi, col) = (cursor.fi, cursor.col);
        advance_placement_column(cursor, spanning, columns);
        if cursor.fi == fi && cursor.col != col {
            cursor.band.tail = Some((cursor.pi, cursor.col));
        }
    } else {
        cursor.start(start, columns, frames, doc);
    }
}

fn place_sub_objects(
    story: &Story,
    frame: &mut FrameText,
    objects: &HashMap<usize, shape::ObjectSpec>,
    line_index: usize,
    line_glyphs: &[Glyph],
    base_size: f64,
) {
    if objects.is_empty() {
        return;
    }
    let text_ascent = line_glyphs.iter().filter(|g| g.ch != designcraft_doc::OBJECT_MARK).map(|g| g.ascent).fold(0.0, f64::max);
    let text_ascent = if text_ascent > 0.0 { text_ascent } else { base_size * 0.75 };
    for glyph in frame.lines[line_index].glyphs.iter().filter(|g| g.len > 0) {
        if let Some(object) = objects.get(&glyph.byte)
            && let Some(source) = story.objects.get(object.index)
        {
            frame.objects.push(PlacedObject {
                index: object.index,
                object: Arc::clone(source),
                origin: Point::ZERO,
                size: (object.w, object.h),
                line: line_index,
                x: glyph.x,
                text_ascent,
            });
        }
    }
}

/// Sets one paragraph's lines, column after column and frame after frame. It stops when the
/// paragraph ends, when the frames run out, or when an earlier paragraph has to be set again.
fn place_paragraph_lines(shared: PlacementShared<'_, '_>, paragraph: ParagraphLines<'_>) -> LinePlacement {
    let PlacementShared {
        doc,
        story,
        frames,
        cols,
        opts,
        db,
        out,
        styles_tab,
        cur,
        notes,
        snaps,
        note_snaps,
        list_counter,
        force_col,
        line_cap,
        no_hyph,
        trial,
        limits,
        balance_runs,
        balance_budget,
        split_trial,
        split_limits,
        split_runs,
        split_budget,
        hyph_relays,
        restores,
        page_relays,
    } = shared;
    let ParagraphLines {
        paragraph: pi,
        range: prange,
        props: para_props,
        glyphs,
        hyph_after,
        drop_cap,
        base_chars,
        mark_chars,
        mark_em,
        mark_leading,
        base_leading,
        last_line_mark,
        base_size,
        spacing,
        bidi_info,
        sub_objects,
        spanning,
        at_top,
        after_break,
        tail_to,
        paragraph_count: np,
        info,
        label_aligned,
        label_tab,
        list_align,
        subst,
    } = paragraph;
    let mut g0 = 0usize;
    let mut line_no = 0usize;
    // Paragraph line number of the first line in the current column.
    let mut col_first_line = 0usize;
    // The story byte at which the last line set ended at an automatic hyphenation point.
    let mut hyphen_at: Option<usize> = None;
    let has_tabs = glyphs.iter().any(|g| g.ch == '\t');
    let mut first_line_rect: Option<(usize, f64, f64, f64)> = None; // frame, baseline, ascent, x-span
    let rtl = lines_rtl(para_props);
    // The paragraph's settings with the start-side indent an Indent to Here character set for
    // the lines after it (InDesign's ^i): those lines start where the character sits.
    let mut indented: Option<designcraft_doc::ParaProps> = None;
    // Paragraph gyoudori: the (frame, column) of the block and the grid line after it.
    let mut para_block: Option<((usize, usize), f64)> = None;
    // Segments of a line already placed (beside an object with text on both sides) that the
    // next lines of the paragraph fill before a new line starts, and that line's baseline.
    let mut carry: Vec<(f64, f64)> = Vec::new();
    let mut carry_baseline = 0.0;
    // The grid line after the carried line's band (see `grid_end`).
    let mut carry_grid: Option<f64> = None;
    // Re-breaks after a line's segment turned out other than the breaker assumed.
    let mut rebreaks = 0usize;
    loop {
        if cur.fi >= frames.len() {
            // An empty last paragraph isn't overset text, as in InDesign.
            return placement_overflow(PlacementOverflow {
                story,
                range: &prange,
                glyphs,
                glyph_index: g0,
                trial,
                limits,
                balance_runs,
                balance_budget,
                snaps,
                note_snaps,
                notes,
                out,
                cur,
                list_counter,
                force_col,
                line_cap,
                no_hyph,
            });
        }
        let pp = indented.as_ref().unwrap_or(para_props);
        // The Indent to Here character sits past the drop cap, so the lines that start at it
        // aren't indented by the drop cap again.
        let beside_cap = drop_cap.filter(|_| indented.is_none());
        let f = &frames[cur.fi];
        let base = cols[cur.fi][cur.col.min(cols[cur.fi].len() - 1)];
        let col = cur.clip(base);
        // A spanning paragraph isn't held to the balanced bottom of the columns above it.
        let col = if spanning { span_rect(&cols[cur.fi], Rect::new(col.x0, col.y0, col.x1, base.y1), pp.span_columns) } else { col };
        let col = cur.split_rect(col);
        // Estimate slots for the breaker with the paragraph's base leading.
        let (est_asc, est_band) = estimate_line_extent(f, &glyphs[g0..], base_chars, mark_leading, mark_chars, db, styles_tab);
        let est_tops = Tops { typo_ascent: est_asc, cap: est_asc * 0.72, xh: est_asc * 0.5, em: base_chars.size * 0.88 };
        let est_next = cur.next_baseline(f, col, base_leading, est_asc, est_tops).max(kept_rule_baseline(f, pp, line_no));
        let est_first = estimate_first_baseline(&carry, carry_baseline, base_leading, est_next);
        let est_jump = cur.jump(f, base_leading, est_asc, est_tops);
        let floor = base_chars.size * 1.5;
        // The pass's lines keep the minimum from its first beside the drop cap (see `position_line`).
        let est_rest = if f.outline.is_none() || beside_cap.is_some_and(|dc| line_no < dc.lines && col_first_line == 0) {
            floor
        } else {
            let ind = pp.left_indent + pp.right_indent + if line_no == 0 { pp.first_line_indent } else { 0.0 };
            rest_width(&glyphs[g0..], ind, floor)
        };
        let outline_top = cur.band.above.map_or(f.area.y0, |a| a.top.max(f.area.y0).min(col.y1.max(f.area.y0)));
        let slots =
            estimate_slots(f, col, outline_top, est_first, est_jump, base_leading, base_chars.size, est_band, &glyphs[g0..], est_rest, rtl, &carry);
        let breaks = choose_paragraph_breaks(BreakInput {
            text: &story.text,
            glyphs: &glyphs[g0..],
            hyphens: &hyph_after[g0..],
            props: pp,
            slots: &slots,
            column: col,
            drop_cap: beside_cap,
            line_no,
            col_first_line,
            rtl,
            has_tabs,
            spacing,
        });
        let mut moved = false;
        // Set by a line with an Indent to Here character, for the lines broken again after it.
        let mut reindented = None;
        for (k, b) in breaks.iter().enumerate() {
            let (s, e) = (g0 + b.start, g0 + b.end);
            let line_glyphs = &glyphs[s..e.max(s)];
            let RubyLeading { asc, tops, desc, lead: ordinary_lead, below: below_grow, above: above_grow } = line_metrics(LineMetricsInput {
                line: line_glyphs,
                all: glyphs,
                s,
                base_leading: mark_leading,
                base_size: mark_chars.size,
                db,
                base: mark_chars,
                styles: styles_tab,
                vertical: f.vertical,
            });
            let ordinary_lead = match last_line_mark {
                Some(m) if k + 1 == breaks.len() => ordinary_lead.max(m),
                _ => ordinary_lead,
            };
            let lead = ordinary_lead + above_grow;
            // Ruby set below the previous line takes its room from the gap to this line, on top
            // of either leading model's advance.
            let below = cur.ruby_below.filter(|(fi, column, _)| *fi == cur.fi && *column == cur.col).map_or(0.0, |(_, _, v)| v);
            let (reference, model) = line_reference(line_glyphs, mark_em, pp, f.vertical);
            let base = if cur.last_baseline.is_some() { cur.aki_below.map_or(lead, |aki| aki + above_grow) } else { lead };
            let advance = if cur.last_baseline.is_some() { base + below } else { base };
            // The line's stored leading grows by the room the line above's below ruby needs (the
            // above ruby's room is already in `lead`).
            let line_lead = if cur.last_baseline.is_some() { lead + below } else { lead };
            let position = position_line(PositionLineInput {
                text: &story.text,
                frame: f,
                column: col,
                glyphs,
                hyph_after,
                range_start: prange.start,
                props: pp,
                cursor: cur,
                line_no,
                carry: &mut carry,
                carry_baseline: &mut carry_baseline,
                carry_grid: &mut carry_grid,
                para_block: &mut para_block,
                index: s,
                glyph_offset: g0,
                breaks: &breaks,
                break_index: k,
                line_glyphs,
                spacing,
                ascent: asc,
                tops,
                descent: desc,
                ordinary_lead,
                below: below_grow,
                reference,
                model,
                advance,
                base_size,
                rtl,
                db,
                styles_tab,
                mark_leading,
                mark_chars,
                mark_em,
                last_line_mark,
                beside_cap: beside_cap.is_some_and(|dc| line_no < dc.lines && col_first_line == 0),
            });
            let LinePosition { x0, x1, baseline, natural, grid_end, continues } = position;
            // The breaker set this line for another segment width: re-break the rest of the
            // paragraph from here, starting with this line's segments as they are. A pass
            // re-breaks at its first line only for a new line, whose segments it carries, so
            // every re-break makes progress; their number is capped too.
            // Past the estimated slots the breaker assumes the whole column. Check that
            // fallback too: narrow wrap segments may need more lines than the estimate.
            let (estimated_x0, estimated_x1) = slots.get(k).copied().unwrap_or((col.x0, col.x1));
            if (k > 0 || !continues) && rebreaks < 256 && ((estimated_x1 - estimated_x0) - (x1 - x0)).abs() > 0.5 {
                rebreaks += 1;
                carry.insert(0, (x0, x1));
                g0 = s;
                moved = true;
                break;
            }
            let line_notes = match fit_line(LineFitInput {
                doc,
                story,
                cols,
                opts,
                out,
                cur,
                notes,
                snaps,
                note_snaps,
                list_counter,
                force_col,
                line_cap,
                no_hyph,
                split_trial,
                split_limits,
                split_runs,
                split_budget,
                trial,
                limits,
                balance_runs,
                balance_budget,
                hyph_relays,
                restores,
                paragraph_count: np,
                info,
                props: pp,
                paragraph: pi,
                line_no,
                col_first_line,
                at_top,
                remaining_lines: breaks.len() - k,
                frame: f,
                column: col,
                line_glyphs,
                baseline,
                natural,
                descent: desc,
                hyphen_at,
                sub_objects,
                carry: &mut carry,
            }) {
                // The line goes in this frame: its page numbers show this frame's page.
                LineFit::Ready(_)
                    if page_relays.record(
                        story,
                        opts,
                        f,
                        subst,
                        pi,
                        drop_cap.filter(|_| line_no == 0).map_or(&[] as &[Glyph], |dc| dc.glyphs.as_slice()),
                        line_glyphs,
                    ) =>
                {
                    rewind(pi, snaps, note_snaps, notes, out, cur, list_counter, force_col, line_cap, no_hyph);
                    return LinePlacement::Restart(pi);
                }
                LineFit::Ready(line_notes) => line_notes,
                LineFit::Restart(j) => return LinePlacement::Restart(j),
                LineFit::NextSub => {
                    g0 = s;
                    col_first_line = line_no;
                    moved = true;
                    break;
                }
                LineFit::NextColumn => {
                    g0 = s;
                    advance_placement_column(cur, spanning, cols);
                    // The last lines of a head kept with its table go on to the table's column.
                    advance_tail(cur, tail_to.filter(|_| line_cap[pi] == Some(line_no)), spanning, cols, frames.len());
                    // The first line didn't fit where the start option put the paragraph: it still
                    // has to start on a page of the asked parity, not on whatever frame comes next.
                    if line_no == 0 {
                        for start in after_break.into_iter().chain([para_props.start_paragraph]) {
                            cur.start_at_top(start, frames, doc);
                        }
                    }
                    col_first_line = line_no;
                    moved = true;
                    break;
                }
            };
            let col_w = notes.area(&cols[cur.fi], cur.col).map_or(0.0, |r| r.width());
            let note_column = NoteColumn { frame_index: cur.fi, column_index: cur.col, width: col_w, frame: f };
            let (ind_l, ind_r) = line_indents(pp, beside_cap, line_no, col_first_line, rtl);
            let lx0 = x0 + ind_l;
            let lx1 = x1 - ind_r;
            let last = k + 1 == breaks.len();
            // The break character that ends this line, if any (it is the line's last glyph).
            let brk =
                if b.forced && e > s { e.checked_sub(1).and_then(|i| glyphs.get(i)).map(|g| g.ch).filter(|&c| breaker::is_forced(c)) } else { None };
            // A column, frame or page break ends the line as a paragraph's last line (last-line
            // alignment); a justified line ended by a forced line break stays justified.
            let ends_para = last || brk.is_some_and(story::is_break_char);
            let forced_mid = brk == Some(story::FORCED_LINE_BREAK) && !last;
            // An overfull centred line hangs left of its slot only at the column's edge, not onto a drop cap or wrap.
            let beside = beside_cap.filter(|dc| line_no < dc.lines && col_first_line == 0).map(|dc| dc.indent());
            let hang_left = beside.is_none() && x0 <= col.x0;
            let (mut placed, end_x, ratio, pinned_to_start) =
                layout_line(glyphs, s, e, b.hyphen, lx0, lx1, col.x0, pp, spacing, ends_para, forced_mid, f.left_page, hang_left, bidi_info);
            let end_x = if line_no == 0 && s == 0 { align_label(&mut placed, label_aligned, label_tab, list_align, end_x) } else { end_x };
            // Warichu runs before ruby so a reading is placed over the stacked note, and before
            // the trimmed spaces and the drop cap join the line, so neither is stacked.
            let end_x = end_x + warichu::place(styles_tab, &mut placed);
            // The lines' own direction: a paragraph that isn't World-Ready is set left to right.
            let direction = if rtl { designcraft_doc::TextDirection::RightToLeft } else { designcraft_doc::TextDirection::LeftToRight };
            push_trailing_spaces(&mut placed, glyphs, e, (g0 + b.next).min(glyphs.len()), end_x, direction);
            let mut drop_box = None;
            if line_no == 0
                && let Some(dc) = &drop_cap
            {
                let at = if rtl { x1 - pp.right_indent - dc.width } else { x0 + pp.left_indent - dc.lsb };
                placed.splice(0..0, place_drop_cap(dc, at, rtl));
                drop_box = Some(DropCapBox {
                    end: dc.end,
                    baseline: baseline + dc.drop,
                    // From its line's top, or its own top when it rises above that line.
                    rect: Rect::new(at, (baseline - asc).min(baseline + dc.drop - dc.cap), at + dc.width, baseline + dc.drop + desc.max(dc.below)),
                });
            }
            ruby::annotate(db, styles_tab, &story.text, &mut placed, doc.settings.glyph_fallback, f.vertical);
            kenten::annotate(db, styles_tab, &mut placed, doc.settings.glyph_fallback);
            let here_props = indent_here(&placed, pp, x0, x1, rtl);
            let range_end = if last { prange.end } else { glyphs.get(g0 + b.next).map(|g| g.byte).unwrap_or(prange.end) };
            let range_start = glyphs.get(s).map(|g| g.byte).unwrap_or(prange.start).min(range_end);
            let range_start = if line_no == 0 { prange.start } else { range_start };
            let ft = &mut out.frames[cur.fi];
            if line_no == 0 {
                first_line_rect = Some((cur.fi, baseline, asc, x0));
            }
            if let Some(sb) = cur.split.as_mut() {
                sb.line0.get_or_insert(ft.lines.len());
                sb.sub_lines += 1;
                sb.part_lines += 1;
            }
            // Segments that share a baseline pool their below-ruby room: the next row clears
            // the largest room any segment of the row needs.
            let same_row = cur.last_baseline == Some(baseline);
            if same_row && let Some((fi, column, v)) = cur.ruby_below.filter(|(fi, column, _)| *fi == cur.fi && *column == cur.col) {
                cur.ruby_below = Some((fi, column, v.max(below_grow)));
            } else {
                cur.ruby_below = Some((cur.fi, cur.col, below_grow));
            }
            ft.lines.push(Line {
                column: cur.col as u32,
                baseline,
                x0,
                x1,
                ascent: asc,
                descent: desc,
                leading: line_lead,
                range: range_start..range_end,
                para: pi,
                glyphs: placed,
                hyphenated: b.hyphen,
                first_in_para: line_no == 0,
                last_in_para: last,
                end_x,
                spacing: ratio,
                hj: hj_severity(ratio, pp.word_space_min, pp.word_space_max),
                keep_violation: false,
                drop_cap: drop_box,
                pinned_to_start,
                cap_indent: beside.unwrap_or(0.0),
            });
            let placed_notes = !line_notes.is_empty();
            for k in line_notes {
                notes.place(doc, k, note_column, opts);
            }
            // Notes spanning the columns take room from the columns before this one too: re-lay
            // the frame with that room left.
            if placed_notes {
                let r = notes.reserve(doc, note_column, &[], opts);
                if notes.earlier_columns_collide(&out.frames[cur.fi].lines, cur.fi, cur.col, &cols[cur.fi], r)
                    && let Some(j) = out.frames[cur.fi].lines.first().map(|l| l.para)
                {
                    rewind(j, snaps, note_snaps, notes, out, cur, list_counter, force_col, line_cap, no_hyph);
                    return LinePlacement::Restart(j);
                }
            }
            let ft = &mut out.frames[cur.fi];
            place_sub_objects(story, ft, sub_objects, ft.lines.len() - 1, line_glyphs, base_chars.size);
            cur.last_baseline = Some(baseline);
            cur.last_reference = reference;
            cur.aki_below = (model == designcraft_doc::cjk::LeadingModel::AkiBelow).then_some(ordinary_lead);
            cur.last_descent = desc;
            cur.after_table = false;
            cur.pending = 0.0;
            cur.grid_next = grid_end.map(|end| (baseline, end));
            // The end of the cluster that owns the break glyph (a glyph without bytes of its own is
            // part of the cluster before it), which is what `suppress_hyphens` compares against.
            hyphen_at = e
                .checked_sub(1)
                .filter(|&i| b.hyphen && hyph_after.get(i).is_some_and(|&r| r > 0))
                .and_then(|i| glyphs.get(..=i)?.iter().rev().find(|g| g.len > 0))
                .map(|g| g.byte + g.len);
            line_no += 1;
            // An Indent to Here character in this line moves the start of the lines after it:
            // break them again with that indent (it holds into the next columns too).
            let reindent = here_props.is_some();
            reindented = here_props.or(reindented);
            // A column / frame / page break inside the paragraph: the rest of it continues in the
            // new column/frame/page, re-broken there. (A break that ends the paragraph moves the
            // next paragraph instead.)
            if let Some(start) = forced_break_start(b.forced, k + 1 < breaks.len(), brk) {
                start_placement(cur, start, spanning, frames, cols, doc);
                col_first_line = line_no;
                g0 += b.next;
                carry.clear();
                moved = true;
                break;
            }
            // An own-story anchored object anchored in this line wraps the lines after it,
            // which were broken without it: break them again.
            if k + 1 < breaks.len() && (reindent || line_has_wrapping_exclusion(f, range_start..range_end, col, baseline)) {
                g0 += b.next;
                moved = true;
                break;
            }
        }
        indented = reindented.or(indented);
        if !moved {
            break;
        }
    }
    LinePlacement::Complete { line_no, col_first_line, first_line_rect }
}

/// Estimates the ascent and the vertical band (`top` and `bottom`) a line of the paragraph will
/// occupy in `frame`, for the breaker's slots. A shaped frame's slots change from line to line, so
/// they are estimated with the band the lines are placed with (or a taller one, so no line
/// outgrows its slot). `glyphs` are the paragraph's glyphs from this line's start.
fn estimate_line_extent(
    frame: &FrameSpec,
    glyphs: &[Glyph],
    base_chars: &designcraft_doc::CharProps,
    mark_leading: f64,
    mark_chars: &designcraft_doc::CharProps,
    db: &ScopedFonts<'_>,
    styles: &[RunStyle],
) -> (f64, (f64, f64)) {
    if frame.outline.is_some() {
        let RubyLeading { asc: a, desc: d, .. } = line_metrics(LineMetricsInput {
            line: &[],
            all: glyphs,
            s: 0,
            base_leading: mark_leading,
            base_size: mark_chars.size,
            db,
            base: mark_chars,
            styles,
            vertical: frame.vertical,
        });
        (a, (a.max(base_chars.size * 0.8), d.max(base_chars.size * 0.25)))
    } else {
        (base_chars.size * 0.75, (base_chars.size * 0.8, 0.0))
    }
}

/// The baseline the first estimated slot starts at: after the carried line's band when the
/// previous line left segments for this one to fill, else the cursor's next baseline.
fn estimate_first_baseline(carry: &[(f64, f64)], carry_baseline: f64, base_leading: f64, next: f64) -> f64 {
    if carry.is_empty() { next } else { carry_baseline + base_leading }
}

/// The spaces the break trimmed off the end follow the line undrawn, so the caret and the selection
/// reach them; alignment and justification ignore them. They are not drawn, so `end_x` stays.
fn push_trailing_spaces(
    placed: &mut Vec<PlacedGlyph>,
    glyphs: &[Glyph],
    from: usize,
    to: usize,
    end_x: f64,
    direction: designcraft_doc::TextDirection,
) {
    if direction == designcraft_doc::TextDirection::RightToLeft || placed.iter().any(|g| g.rtl) {
        return;
    }
    let mut x = end_x;
    for g in glyphs.get(from..to).unwrap_or(&[]).iter().filter(|g| g.is_space()) {
        placed.push(PlacedGlyph { visible: false, ..place(g, x) });
        x += g.adv;
    }
}

/// A line's start- and end-side indents: the drop cap the line sits beside (only on its first
/// lines), and the first-line indent. A drop cap sits at the start-side indent, so the first-line
/// indent doesn't move it. The first-line indent is at the paragraph's start side, which is the
/// right one in a right-to-left paragraph: applied on the left it moved the line the wrong way, out
/// of the frame for the hanging indent a numbered list uses (#1448).
fn line_indents(props: &designcraft_doc::ParaProps, drop_cap: Option<&DropCap>, line_no: usize, col_first_line: usize, rtl: bool) -> (f64, f64) {
    let beside = drop_cap.filter(|dc| line_no < dc.lines && col_first_line == 0).map(|dc| dc.indent());
    let first_line = if line_no == 0 { props.first_line_indent } else { 0.0 };
    match beside {
        Some(w) if rtl => (props.left_indent, props.right_indent + w),
        Some(w) => (props.left_indent + w, props.right_indent),
        None if rtl => (props.left_indent, props.right_indent + first_line),
        None => (props.left_indent + first_line, props.right_indent),
    }
}

struct ParagraphShapeInput<'a, 'font> {
    db: &'a ScopedFonts<'font>,
    doc: &'a Document,
    story: &'a Story,
    /// [`runs_plain_english`] for the story, worked out by the first paragraph that asks.
    plain_english: &'a OnceCell<bool>,
    opts: &'a ComposeOptions,
    range: Range<usize>,
    props: &'a mut designcraft_doc::ParaProps,
    para_chars: &'a designcraft_doc::CharProps,
    frame: Option<&'a FrameSpec>,
    paragraph: usize,
    subst: &'a SubstCtx,
    exceptions: &'a HyphenExceptions<'a>,
    suppressed_hyphens: &'a [usize],
    named_labels: &'a [Option<String>],
    list_counter: &'a mut ListCounter,
    styles: &'a mut Vec<RunStyle>,
    missing_fonts: &'a mut HashMap<String, bool>,
    frames: &'a [FrameSpec],
    columns: &'a [Vec<Rect>],
    cursor: &'a Cursor,
}

struct ShapedParagraph {
    sub_objects: HashMap<usize, shape::ObjectSpec>,
    base_leading: f64,
    above: (String, f32),
    below: (String, f32),
    drop_cap: Option<DropCap>,
    label_aligned: usize,
    label_tab: bool,
    list_align: ListAlign,
    glyphs: Vec<Glyph>,
    bidi_text: String,
    hyph_after: Vec<u8>,
    base_size: f64,
    spacing: Spacing,
    mark_chars: designcraft_doc::CharProps,
    mark_em: MarkEm,
    mark_leading: f64,
    last_line_mark: Option<f64>,
    para_box: Option<ParaBox>,
}

/// Shape one paragraph of a story: its glyphs and pieces, with a footnote label (and the custom
/// mark's own character style over its range) put before the text of a note's first paragraph.
fn shape_paragraph(input: ParagraphShapeInput<'_, '_>) -> ShapedParagraph {
    let ParagraphShapeInput {
        db,
        doc,
        story,
        plain_english,
        opts,
        range: prange,
        props: pp,
        para_chars: base_chars,
        frame: cur_frame,
        paragraph,
        subst: sub,
        exceptions: hyph_exceptions,
        suppressed_hyphens,
        named_labels,
        list_counter,
        styles,
        missing_fonts,
        frames,
        columns,
        cursor,
    } = input;
    let drop_end = drop_cap_end(&story.text, prange.clone(), pp, sub.vertical);
    let mut table = StyleTable { styles, missing: missing_fonts };
    let env = shape::TypeEnv {
        auto_leading: pp.auto_leading,
        adv: doc.settings.advanced_type,
        glyph_fallback: doc.settings.glyph_fallback,
        unjoined: !pp.is_world_ready(),
    };
    let mut sp = shape::shape_para(
        shape::ShapeInput {
            db,
            styles: &doc.styles,
            story,
            range: prange.clone(),
            para_chars: base_chars,
            auto_leading: env,
            sub,
            nested: &pp.nested_styles,
            grep: &pp.grep_styles,
            lines: &[],
            drop_cap: (drop_end, &pp.drop_cap_style),
        },
        &mut table,
    );
    // The paragraph's script decides whether its 禁則 priority applies. Classify the shaped
    // glyphs before split_drop_cap removes the drop cap and prepend_label adds the list
    // label: a CJK drop cap is part of the paragraph, a generated label is not.
    let cjk = paragraph_is_cjk(&sp.glyphs);
    // An empty paragraph has no glyphs of its own, so its only addressable character is its
    // hidden paragraph mark (the `\n` just past `prange.end`). A leading/size override applied
    // there (e.g. selecting the pilcrow to adjust line height) still needs to set the line's
    // height, so resolve the mark's own run instead of the paragraph's plain default when present.
    let mark_chars = prange
        .is_empty()
        .then(|| story.runs().find(|(r, _)| r.contains(&prange.end)))
        .flatten()
        .map(|(_, fmt)| doc.styles.resolve_char(base_chars, fmt))
        .unwrap_or_else(|| base_chars.clone());
    let leading_chars = &mark_chars;
    // Drop cap: the size and indent come from the text beside it (`base_*` when there's none).
    let base_leading = match leading_chars.leading {
        designcraft_doc::Leading::Auto => leading_chars.size * pp.auto_leading,
        designcraft_doc::Leading::Points(v) => v,
    };
    let base_cap = {
        let face = db.face(&base_chars.font_family, &base_chars.font_style);
        face.cap_height * base_chars.size / face.upem * base_chars.v_scale
    };
    let drop_grid = cur_frame.and_then(FrameSpec::countable_grid).filter(|_| pp.grid_align == GridAlign::AllLines).map(|g| g.1);
    // Align Left Edge (lines set left to right).
    let drop_align = pp.drop_cap_align_left && !lines_rtl(pp);
    // Tab stops for the drop cap, with the start-side indent (the right one, right to left).
    let drop_tab_indent = if lines_rtl(pp) { pp.right_indent } else { pp.left_indent };
    // In a table cell the Tab key moves to the next cell, so a decimal tab is rarely typed: a
    // paragraph without one, a list label or a drop cap lines up on the character-aligned stop its
    // first line reaches as if it began with a tab.
    let cell_tab = opts.cell
        && pp.list_type == designcraft_doc::ListType::None
        && drop_end == prange.start
        && aligns_on_cell_tab(pp, &story.text[prange.clone()], cur_frame.is_some_and(|f| f.left_page))
        && paragraph_column(columns, cursor, pp).is_some_and(|col| cell_tab_fits(pp, &sp.glyphs, col.width()));
    apply_nested_line_styles(NestedLineStyleInput {
        db,
        doc,
        story,
        plain_english,
        range: prange.clone(),
        props: pp,
        para_chars: base_chars,
        cjk,
        drop_end,
        base_leading,
        base_cap,
        drop_grid,
        drop_align,
        drop_tabs: (&pp.tabs[..], drop_tab_indent),
        cursor,
        frames,
        columns,
        exceptions: hyph_exceptions,
        suppressed_hyphens,
        subst: sub,
        style_table: &mut table,
        env,
        shaped: &mut sp,
        cell_tab,
    });
    // Rules in Text Color: the colour of the paragraph's first character (rule above) and last
    // character (rule below).
    let text_color = |g: Option<&Glyph>| {
        g.and_then(|g| table.styles.get(g.style as usize)).map_or((base_chars.fill.clone(), base_chars.fill_tint), |s| (s.fill.clone(), s.fill_tint))
    };
    let (above, below) = (text_color(sp.glyphs.iter().find(|g| g.len > 0)), text_color(sp.glyphs.iter().rev().find(|g| g.len > 0)));
    // The drop cap's mirrored characters resolve in the whole paragraph, before it's split off.
    if sp.glyphs.first().is_some_and(|g| g.byte < drop_end) {
        paragraph_bidi(&mut sp.glyphs, &story.text, pp);
    }
    // Classified before the drop cap is split off (see the same call in the measuring loop above).
    let korean = hyphen::korean_paragraph(sp.glyphs.iter().map(|g| (g.byte, g.ch, g.list_label || g.generated_text.is_some())));
    let drop_cap = split_drop_cap(
        db,
        &mut sp.glyphs,
        drop_end,
        pp.drop_cap_lines,
        base_leading,
        base_cap,
        drop_grid,
        drop_align,
        (&pp.tabs[..], drop_tab_indent),
    );
    // List labels take the default super/subscript settings.
    let label_env = shape::TypeEnv { adv: Default::default(), ..env };
    let list_label = match pp.list_type {
        // An empty paragraph has no bullet or number, and the numbering carries on past it.
        designcraft_doc::ListType::Numbers | designcraft_doc::ListType::Bullets if prange.is_empty() => None,
        // A named list: carries on past other paragraphs (and from earlier stories).
        designcraft_doc::ListType::Numbers if !pp.list_name.is_empty() => {
            Some(named_labels.get(paragraph).cloned().flatten().unwrap_or_else(|| pp.number_label(1)))
        }
        designcraft_doc::ListType::Numbers => {
            list_counter.advance(pp);
            Some(pp.number_label_in(list_counter))
        }
        designcraft_doc::ListType::Bullets => Some(pp.bullet_label()),
        // A paragraph outside the list doesn't end it: the next numbered paragraph carries on
        // (only a start number or a higher level restarts it).
        designcraft_doc::ListType::None => None,
    };
    // The label's glyphs at the paragraph start, and how many of them (up to its first tab)
    // the list alignment places.
    let mut label_aligned = 0usize;
    let mut label_tab = false;
    if let Some(label) = &list_label {
        let mut chars = label_chars(doc, pp, base_chars);
        // The number is drawn in the Digits of the paragraph's first run, so Persian text
        // gets Persian numbers whether Digits is set on the paragraph style or on the text
        // (unless the number's character style sets its own).
        if chars.digits == base_chars.digits
            && let Some((_, fmt)) = story.runs().find(|(rr, _)| rr.end > prange.start && rr.start < prange.end)
        {
            chars.digits = doc.styles.resolve_char(base_chars, fmt).digits;
        }
        let n = prepend_label(db, &mut sp.glyphs, label, prange.start, &chars, label_env, &mut table);
        for g in sp.glyphs.iter_mut().take(n) {
            g.list_label = true;
        }
        label_aligned = sp.glyphs.get(..n).unwrap_or_default().iter().position(|g| g.ch == '\t').unwrap_or(n);
        label_tab = label_aligned < n;
        // Tab Position: a stop for the text after the label.
        if let Some(t) = pp.list_tab.filter(|t| t.is_finite() && *t >= 0.0)
            && !pp.tabs.iter().any(|s| (s.position - t).abs() < 1e-6)
        {
            pp.tabs.push(designcraft_doc::TabStop { position: t, align: TabAlign::Left, leader: String::new(), align_on: String::new() });
            pp.tabs.sort_by(|a, b| a.position.total_cmp(&b.position));
        }
    }
    if cell_tab {
        prepend_cell_tab(db, &mut sp.glyphs, prange.start, base_chars, label_env, &mut table);
    }
    if paragraph == 0
        && let Some(label) = &opts.label
    {
        // A custom footnote mark's own character style, on top of the paragraph's, for the mark
        // alone. The parts go on in reverse: each goes before what is there.
        let styled = opts.label_style.as_ref().and_then(|(s, range)| {
            let chars = doc.styles.resolve_char(base_chars, &designcraft_doc::CharFormat { style: s.clone(), ..Default::default() });
            Some((chars, label.get(..range.start)?, label.get(range.clone())?, label.get(range.end..)?))
        });
        match &styled {
            Some((chars, before, mark, after)) => {
                for (part, chars) in [(*after, base_chars), (*mark, chars), (*before, base_chars)] {
                    if !part.is_empty() {
                        prepend_label(db, &mut sp.glyphs, part, prange.start, chars, label_env, &mut table);
                    }
                }
            }
            None => {
                prepend_label(db, &mut sp.glyphs, label, prange.start, base_chars, label_env, &mut table);
            }
        }
        label_aligned = 0;
    }
    let list_align = match pp.list_type {
        _ if label_aligned == 0 || lines_rtl(pp) => designcraft_doc::ListAlign::Left,
        designcraft_doc::ListType::Bullets => pp.bullet_align,
        _ => pp.number_align,
    };
    let para_box = ParaBox::of(doc, pp);
    let mut glyphs = sp.glyphs;
    if !pp.composer.japanese() {
        // Every IDML's root style carries a leading model and character alignment, which only
        // the Japanese composers use.
        for g in &mut glyphs {
            g.leading_model = designcraft_doc::cjk::LeadingModel::Roman;
            g.character_alignment = designcraft_doc::cjk::CharacterAlignment::Baseline;
        }
    }
    let bidi_text = paragraph_bidi(&mut glyphs, &story.text, pp);
    apply_desired_spacing(&mut glyphs, pp);
    mojikumi::apply(&mut glyphs, &doc.styles, &pp.mojikumi);
    let mut hyph_after = hyphenation_points(
        &story.text,
        &glyphs,
        pp,
        hyph_exceptions,
        &foreign_ranges(doc, story, prange.clone(), base_chars, plain_english, hyph_exceptions.per_language()),
        korean,
    );
    suppress_hyphens(&mut hyph_after, &glyphs, suppressed_hyphens);
    let base_size = base_chars.size;
    let spacing = spacing_for(pp, base_size, story, cjk);
    // An empty line takes its height from its paragraph mark's character format, the one character
    // it holds: an empty paragraph's line, the line left once a drop cap that is the whole
    // paragraph is split off, and the line a trailing forced line break leaves.
    let mark_chars = if glyphs.is_empty() || glyphs.last().is_some_and(|g| g.ch == designcraft_doc::story::FORCED_LINE_BREAK) {
        doc.styles.resolve_char(base_chars, story.char_format_of(prange.end))
    } else {
        base_chars.clone()
    };
    let mark_em = {
        let mark = story.text.get(prange.end..).and_then(|t| t.chars().next()).unwrap_or('\n');
        let (face, height) = shape::em_face(db, &doc.styles, &mark_chars, mark, &doc.settings.advanced_type);
        MarkEm { face, height, model: mark_chars.leading_model }
    };
    let mark_leading = match mark_chars.leading {
        designcraft_doc::Leading::Auto => mark_chars.size * pp.auto_leading,
        designcraft_doc::Leading::Points(v) => v,
    };
    // The paragraph mark is a character of the last line: its leading counts there like any
    // other character's. It doesn't set the line's ascent or descent. A hidden or deleted
    // mark takes no room.
    let last_line_mark = story.text.get(prange.end..).filter(|t| t.starts_with('\n')).and_then(|_| {
        let props = doc.styles.resolve_char(base_chars, story.format_after(prange.end));
        let hidden = props.change == designcraft_doc::ChangeMark::Deleted
            || (!props.conditions.is_empty() && props.conditions.iter().all(|c| sub.hidden_conditions.contains(c)));
        (!hidden).then_some(match props.leading {
            designcraft_doc::Leading::Auto => props.size * pp.auto_leading,
            designcraft_doc::Leading::Points(v) => v,
        })
    });
    ShapedParagraph {
        sub_objects: sub.objects.clone(),
        base_leading,
        above,
        below,
        drop_cap,
        label_aligned,
        label_tab,
        list_align,
        glyphs,
        bidi_text,
        hyph_after,
        base_size,
        spacing,
        mark_chars,
        mark_em,
        mark_leading,
        last_line_mark,
        para_box,
    }
}

struct ParagraphFinishInput<'a> {
    doc: &'a Document,
    story: &'a Story,
    frames: &'a [FrameSpec],
    cols: &'a [Vec<Rect>],
    out: &'a mut ComposedStory,
    cur: &'a mut Cursor,
    notes: &'a mut Notes,
    snaps: &'a [Snapshot],
    note_snaps: &'a [(u32, Option<usize>, usize)],
    list_counter: &'a mut ListCounter,
    force_col: &'a mut [bool],
    line_cap: &'a mut [Option<usize>],
    no_hyph: &'a mut [Vec<usize>],
    split_trial: &'a mut Option<Trial<SplitKey>>,
    split_limits: &'a mut Rc<Vec<(SplitKey, f64)>>,
    split_runs: &'a mut usize,
    split_budget: usize,
    paragraph: usize,
    paragraph_count: usize,
    props: &'a designcraft_doc::ParaProps,
    info: &'a mut Vec<ParaInfo>,
    start_at: (usize, usize),
    at_top: bool,
    end_line: usize,
    end_column_first_line: usize,
    first_line_rect: Option<(usize, f64, f64, f64)>,
    above: &'a (String, f32),
    below: &'a (String, f32),
    spanning: bool,
}

enum ParagraphFinish {
    Done(bool),
    Restart(usize),
}

fn finish_paragraph(input: ParagraphFinishInput<'_>) -> ParagraphFinish {
    let ParagraphFinishInput {
        doc,
        story,
        frames,
        cols,
        out,
        cur,
        notes,
        snaps,
        note_snaps,
        list_counter,
        force_col,
        line_cap,
        no_hyph,
        split_trial,
        split_limits,
        split_runs,
        split_budget,
        paragraph: pi,
        paragraph_count: np,
        props: pp,
        info,
        start_at,
        at_top,
        end_line: line_no,
        end_column_first_line: col_first_line,
        first_line_rect,
        above,
        below,
        spanning,
    } = input;
    let spans_in = |fi: usize| spanning && cols.get(fi).is_some_and(|c| c.len() > 1);
    info.push(ParaInfo {
        start: start_at,
        at_top,
        end: (cur.fi, cur.col),
        lines: line_no,
        lines_in_end_col: line_no - col_first_line,
        keep_with_next: pp.keep_with_next,
        keep_together: pp.keep_lines_together,
        keep_all: pp.keep_all_lines,
        keep_first: pp.keep_first as usize,
        keep_last: pp.keep_last as usize,
    });
    // The columns below a spanning paragraph start under it.
    if spanning
        && let Some(ft) = out.frames.get(cur.fi)
        && let Some(l) = ft.lines.last().filter(|l| l.para == pi)
    {
        let top_band = Above {
            top: l.baseline + l.descent,
            baseline: l.baseline,
            descent: l.descent,
            reference: cur.last_reference,
            aki_below: cur.aki_below,
            ruby_below: cur.ruby_below.filter(|(fi, column, _)| *fi == cur.fi && *column == cur.col).map(|(_, _, room)| room),
            pending: if spans_in(cur.fi) { pp.space_after.max(pp.span_space_after) } else { pp.space_after },
            grid_next: cur.grid_next.filter(|(b, _)| *b == l.baseline),
        };
        cur.band = Band { para: pi + 1, line0: ft.lines.len(), above: Some(top_band), tail: None };
    }
    // Rules and shading for the paragraph.
    if let Some((fi, bl, _, _)) = first_line_rect {
        let ft = &mut out.frames[fi];
        if pp.rule_above.on {
            let r = &pp.rule_above;
            // The offset runs from the first line's baseline up to the rule's bottom edge.
            let y = bl - r.offset;
            let col = ft
                .lines
                .iter()
                .find(|l| l.para == pi && l.first_in_para)
                .map(|l| if r.column_width { (l.x0, l.x1) } else { (l.x0, l.end_x) })
                .unwrap_or((0.0, 0.0));
            let (color, tint) = rule_color(r, above);
            let rect = Rect::new(col.0 + r.left_indent, y - r.weight, col.1 - r.right_indent, y);
            ft.decos.extend(rule_decos(doc, r, rect, (color, tint), above).into_iter().map(|d| Deco {
                paras: Some(pi..pi + 1),
                role: DecoRole::RuleAbove,
                ..d
            }));
        }
    }
    if pp.rule_below.on
        && let Some(ft) = out.frames.get_mut(cur.fi.min(frames.len().saturating_sub(1)))
        && let Some(l) = ft.lines.iter().rev().find(|l| l.para == pi)
    {
        let r = &pp.rule_below;
        let y = l.baseline + r.offset;
        let (x0, x1) = if r.column_width { (l.x0, l.x1) } else { (l.x0, l.end_x) };
        let (color, tint) = rule_color(r, below);
        let rect = Rect::new(x0 + r.left_indent, y, x1 - r.right_indent, y + r.weight);
        ft.decos.extend(rule_decos(doc, r, rect, (color, tint), below).into_iter().map(|d| Deco {
            paras: Some(pi..pi + 1),
            role: DecoRole::RuleBelow,
            ..d
        }));
    }
    // The end of a split block: text after it continues below its deepest sub-column, which
    // are balanced first. A block that ends the story fills its sub-columns in turn.
    let mut ends_split = false;
    if let Some(sb) = cur.split {
        let next = story.paras.get(pi + 1).filter(|_| story.para_table(pi + 1).is_none()).and_then(|p| SplitCfg::of(&doc.styles.resolve_para(p).0));
        if next != Some(sb.cfg) {
            cur.split = None;
            ends_split = true;
            let part = out.frames.get(cur.fi).and_then(|ft| {
                let lines = ft.lines.get(sb.line0?..)?;
                let top = lines.first().map(|l| l.baseline - l.ascent)?;
                let deepest = lines.iter().map(|l| (l.baseline, l.descent)).max_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)))?;
                Some((sb.top.unwrap_or(top), deepest))
            });
            if pi + 1 < np
                && let Some((top, (baseline, descent))) = part
            {
                let key = (cur.fi, cur.col, sb.para);
                let active = split_trial.as_ref().is_some_and(|t| t.key == key);
                if !active && let Some(t) = split_trial.take() {
                    set_limit(split_limits, t.key, None);
                }
                if sb.part_lines > 1 && (active || limit_of(split_limits, key).is_none() && *split_runs < split_budget) {
                    let bottom = baseline + descent;
                    let mut t = split_trial.take().unwrap_or(Trial { key, span: pi, lo: top, hi: bottom, tries: 0, done: false });
                    // This layout fits: its bottom is the best so far.
                    t.hi = t.hi.min(bottom);
                    let next = if t.done { t.hi } else { t.next() };
                    set_limit(split_limits, key, Some(next));
                    if !t.done {
                        *split_trial = Some(t);
                        *split_runs += 1;
                        rewind(key.2, snaps, note_snaps, notes, out, cur, list_counter, force_col, line_cap, no_hyph);
                        return ParagraphFinish::Restart(key.2);
                    }
                }
                cur.last_baseline = Some(baseline);
                cur.last_descent = descent;
                cur.after_table = false;
            }
        }
    }
    ParagraphFinish::Done(ends_split)
}

struct TrialSeed<'a> {
    start_pi: usize,
    snap: &'a Snapshot,
    note_snap: (u32, Option<usize>, usize),
    init_frame: Option<&'a FrameText>,
    init_notes: &'a Notes,
    init_info: &'a [ParaInfo],
}

#[derive(Default)]
struct VjLayout<'a> {
    /// Per-(frame, column) downward shift added to `col.y0` during composition.
    top_shifts: &'a [Vec<f64>],
    /// Per-(frame, column) flag: already vertically positioned by wrap-aware reflow;
    /// `vertical_justify_skip` skips these columns.
    settled: &'a [Vec<bool>],
    /// Per-frame unshifted content height from the initial pass, preserving top-down wrap
    /// clearance for auto-size independently of any wrap-VJ downward shift.
    unshifted_heights: &'a [Option<f64>],
    /// When `Some(end_pi)`, lightweight search trial: stop laying paragraphs past `end_pi`
    /// (when `balance_frames == 0`) and skip final decorations/parabox/column rules/keep
    /// violations/vertical_justify (still run `notes.finish` if `!story.notes.is_empty()`).
    trial_end_para: Option<usize>,
    /// Optional snapshot seed so wrap-VJ trials start at the target column instead of paragraph 0.
    trial_seed: Option<&'a TrialSeed<'a>>,
}

impl VjLayout<'_> {
    fn shift_of(&self, fi: usize, col: usize) -> f64 {
        self.top_shifts.get(fi).and_then(|fc| fc.get(col)).copied().unwrap_or(0.0)
    }
}

struct StoryPrep<'d> {
    orig_cols: Vec<Vec<Rect>>,
    total_cols: usize,
    para_ranges: Vec<Range<usize>>,
    deleted: Vec<bool>,
    hyph_exceptions: HyphenExceptions<'d>,
    targets: designcraft_doc::generated::XrefTargets<'d>,
    starts_cell: std::cell::OnceCell<Arc<designcraft_doc::numbering::NumberStarts>>,
    named_labels: Vec<Option<String>>,
    cell_list_starts: HashMap<usize, Vec<Option<Arc<designcraft_doc::numbering::ListCounters>>>>,
    marks_before: Vec<MarkCounts>,
    var_story: bool,
    note_refs: Arc<[usize]>,
    note_start: u32,
    balance_frames: usize,
    balance_budget: usize,
    split_budget: usize,
    anchors: std::cell::OnceCell<Vec<usize>>,
}

impl<'d> StoryPrep<'d> {
    fn new(doc: &'d Document, story: &Story, frames: &[FrameSpec], opts: &ComposeOptions) -> Self {
        let orig_cols = frame_columns(frames, story.direction);
        let total_cols = orig_cols.iter().map(Vec::len).sum();
        let para_ranges = story.para_ranges();
        let deleted = deleted_paras(story, &para_ranges);
        let hyph_exceptions = HyphenExceptions::new(doc);
        let targets = designcraft_doc::generated::XrefTargets::new(doc);
        let starts_cell = std::cell::OnceCell::new();
        let starts = || -> &designcraft_doc::numbering::NumberStarts {
            starts_cell.get_or_init(|| opts.starts.clone().unwrap_or_else(|| Arc::new(doc.number_starts())))
        };
        let (named_labels, cell_list_starts) = named_list_labels(doc, story, &para_ranges, &deleted, &starts, opts.list_starts.as_deref());
        let marks_before = MarkCounts::before_paragraphs(story, &para_ranges);
        let var_story = vars::has_vars(story);
        let note_refs: Arc<[usize]> =
            if story.notes.is_empty() { Arc::from([]) } else { story.text.match_indices(designcraft_doc::FOOTNOTE_REF).map(|(i, _)| i).collect() };
        let note_start = if note_refs.is_empty() { 1 } else { starts().footnote(story.id) };
        let balance_frames = frames.iter().zip(&orig_cols).filter(|(f, c)| f.opts.balance_columns && c.len() > 1).count();
        let (mut span_count, mut split_count) = (0usize, 0usize);
        for p in &story.paras {
            match doc.styles.resolve_para(p).0.span_columns {
                SpanColumns::Span(_) => span_count += 1,
                SpanColumns::Split(_) => split_count += 1,
                _ => {}
            }
        }
        let balance_budget = 20 * (span_count + usize::from(balance_frames > 0));
        let split_budget = 20 * split_count;
        Self {
            orig_cols,
            total_cols,
            para_ranges,
            deleted,
            hyph_exceptions,
            targets,
            starts_cell,
            named_labels,
            cell_list_starts,
            marks_before,
            var_story,
            note_refs,
            note_start,
            balance_frames,
            balance_budget,
            split_budget,
            anchors: std::cell::OnceCell::new(),
        }
    }

    fn starts(&self, doc: &Document, opts: &ComposeOptions) -> &designcraft_doc::numbering::NumberStarts {
        self.starts_cell.get_or_init(|| opts.starts.clone().unwrap_or_else(|| Arc::new(doc.number_starts())))
    }

    fn anchors(&self, story: &Story) -> &[usize] {
        self.anchors.get_or_init(|| story.text.match_indices(designcraft_doc::OBJECT_MARK).map(|(i, _)| i).collect())
    }
}

enum ComposePass<'a, 'd> {
    Initial { before: Option<&'a reuse::Reuse<'a>>, traced: bool },
    Resolved { vj: &'a VjLayout<'a>, prep: &'a StoryPrep<'d> },
}

impl<'a, 'd> ComposePass<'a, 'd> {
    fn unpack<'p>(
        self,
        default_vj: &'p VjLayout<'p>,
        slot: &'p mut Option<StoryPrep<'d>>,
        doc: &'d Document,
        story: &Story,
        frames: &[FrameSpec],
        opts: &ComposeOptions,
    ) -> (Option<&'a reuse::Reuse<'a>>, bool, bool, &'p VjLayout<'p>, &'p StoryPrep<'d>)
    where
        'a: 'p,
    {
        match self {
            ComposePass::Initial { before, traced } => (before, traced, false, default_vj, slot.insert(StoryPrep::new(doc, story, frames, opts))),
            ComposePass::Resolved { vj, prep } => (None, false, true, vj, prep),
        }
    }
}

/// [`compose`] with an explicit font database, so tests can compose with their own fonts.
fn compose_with_db(doc: &Document, story: &Story, frames: &[FrameSpec], opts: &ComposeOptions, db: &FontDb) -> ComposedStory {
    compose_run(doc, story, frames, opts, db, ComposePass::Initial { before: None, traced: false }).map(|(out, _)| out).unwrap_or_default()
}

/// [`compose`], leaving a trace for composing the story again after an edit when it can
/// ([`reuse`]). With `before` (the story before an edit, its composition and trace), only the
/// paragraphs the edit can change are composed, when the trace covers the edit.
pub(crate) fn compose_traced(
    doc: &Document,
    story: &Story,
    frames: &[FrameSpec],
    opts: &ComposeOptions,
    before: Option<reuse::Reuse<'_>>,
) -> (ComposedStory, Option<reuse::Trace>) {
    let db = FontDb::global();
    if before.is_some()
        && let Some(done) = compose_run(doc, story, frames, opts, db, ComposePass::Initial { before: before.as_ref(), traced: true })
    {
        return done;
    }
    compose_run(doc, story, frames, opts, db, ComposePass::Initial { before: None, traced: true }).unwrap_or_default()
}

fn shifted_columns(orig_cols: &[Vec<Rect>], vj: &VjLayout<'_>) -> Vec<Vec<Rect>> {
    orig_cols
        .iter()
        .enumerate()
        .map(|(fi, fc)| {
            fc.iter()
                .enumerate()
                .map(|(ci, &col)| {
                    let dy = vj.shift_of(fi, ci);
                    if dy > 0.0 && dy.is_finite() { Rect::new(col.x0, (col.y0 + dy).min(col.y1), col.x1, col.y1) } else { col }
                })
                .collect()
        })
        .collect()
}

struct ComposeState {
    pi: usize,
    cur: Cursor,
    list_counter: ListCounter,
    info: Vec<ParaInfo>,
    limits: Rc<Vec<(BandKey, f64)>>,
    split_limits: Rc<Vec<(SplitKey, f64)>>,
    notes: Notes,
    snaps: Vec<Snapshot>,
    note_snaps: Vec<(u32, Option<usize>, usize)>,
}

fn init_compose_state(
    doc: &Document,
    story: &Story,
    prep: &StoryPrep<'_>,
    seed: Option<&TrialSeed<'_>>,
    out: &mut ComposedStory,
    active_np: usize,
) -> ComposeState {
    let mut snaps = Vec::with_capacity(active_np + 1);
    let mut note_snaps = Vec::with_capacity(active_np + 1);
    if let Some(seed) = seed {
        let mut cur = seed.snap.cur.clone();
        let limits: Rc<Vec<(BandKey, f64)>> = Rc::new(cur.limits.iter().copied().filter(|&(k, _)| k.0 < cur.fi && k.1 < seed.start_pi).collect());
        let split_limits: Rc<Vec<(SplitKey, f64)>> = Rc::new(cur.split_limits.iter().copied().filter(|&(k, _)| k.2 < seed.start_pi).collect());
        cur.limits = Rc::clone(&limits);
        cur.split_limits = Rc::clone(&split_limits);
        if let (Some(src), Some(dst)) = (seed.init_frame, out.frames.get_mut(cur.fi)) {
            let (l, d, t) = (seed.snap.lines.min(src.lines.len()), seed.snap.decos.min(src.decos.len()), seed.snap.tables.min(src.tables.len()));
            dst.lines.extend(src.lines[..l].iter().cloned());
            dst.decos.extend(src.decos[..d].iter().cloned());
            dst.tables.extend(src.tables[..t].iter().cloned());
            dst.objects.extend(src.objects.iter().filter(|o| o.line < l).cloned());
        }
        let notes = seed.init_notes.seeded(doc, story, Arc::clone(&prep.note_refs), seed.note_snap, cur.fi);
        snaps.resize_with(seed.start_pi, Snapshot::empty);
        note_snaps.resize(seed.start_pi, (notes.num, notes.key, notes.placed.len()));
        ComposeState {
            pi: seed.start_pi,
            cur,
            list_counter: seed.snap.list_counter.clone(),
            info: seed.init_info.to_vec(),
            limits,
            split_limits,
            notes,
            snaps,
            note_snaps,
        }
    } else {
        ComposeState {
            pi: 0,
            cur: Cursor {
                fi: 0,
                col: 0,
                last_baseline: None,
                last_descent: 0.0,
                after_table: false,
                last_reference: 0.0,
                aki_below: None,
                ruby_below: None,
                pending: 0.0,
                pi: 0,
                band: Band::default(),
                limits: Rc::default(),
                split: None,
                split_limits: Rc::default(),
                grid_next: None,
            },
            list_counter: ListCounter::default(),
            info: Vec::with_capacity(active_np),
            limits: Rc::default(),
            split_limits: Rc::default(),
            notes: Notes::from_prepared(doc, story, Arc::clone(&prep.note_refs), prep.note_start),
            snaps,
            note_snaps,
        }
    }
}

/// Compose `story` into `frames`, from its start or from what `before` holds for it; with
/// `traced`, also give the trace when the composition can leave one. `None` only with `before`:
/// its trace does not cover the edit, so the story has to be composed from its start.
fn compose_run<'d>(
    doc: &'d Document,
    story: &Story,
    frames: &[FrameSpec],
    opts: &ComposeOptions,
    db: &FontDb,
    pass_mode: ComposePass<'_, 'd>,
) -> Option<(ComposedStory, Option<reuse::Trace>)> {
    let default_vj = VjLayout::default();
    let mut owned_prep = None;
    let (before, traced, resolved, vj, prep) = pass_mode.unpack(&default_vj, &mut owned_prep, doc, story, frames, opts);
    let font_db = db;
    let db = &font_db.scoped(doc.font_scope);
    let mut out = ComposedStory { story: story.id, rev: story.rev, text_len: story.text.len(), ..Default::default() };
    let mut styles_tab: Vec<RunStyle> = Vec::new();
    let mut missing_fonts: HashMap<String, bool> = HashMap::new();
    let plain_english = OnceCell::new();
    out.frames = frame_texts(frames, &prep.orig_cols);
    let cols = shifted_columns(&prep.orig_cols, vj);
    let np = prep.para_ranges.len();
    let para_limit = vj.trial_end_para.filter(|_| prep.balance_frames == 0).map_or(np, |end| end.min(np));
    let active_np = para_limit.saturating_add(1).min(np);
    // Border and shading of each paragraph set, drawn once the lines are in place.
    let mut boxes: Vec<Option<ParaBox>> = vec![None; active_np];
    // Keep options: paragraphs are re-laid from a snapshot when a keep is violated, either forced
    // into the next column or with a cap on the lines set before moving on (widow control).
    let mut force_col = vec![false; active_np];
    // Where a forced paragraph must start, when a kept table it leads moved further than one column.
    let mut force_to: Vec<Option<ForceTo>> = vec![None; active_np];
    let mut line_cap: Vec<Option<usize>> = vec![None; active_np];
    // Hyphenate Across Column off: the hyphenation points (story bytes) a paragraph is re-laid
    // without, because a line ending at one of them ended a column or frame. Each re-lay leaves
    // out one more point of the paragraph, so they are bounded by its points; the cap only guards
    // against keep options clearing them over and over.
    let mut no_hyph: Vec<Vec<usize>> = vec![Vec::new(); active_np];
    let mut hyph_relays = 0usize;
    let mut restores = 0usize;
    let mut page_relays = PageRelays::new(active_np, frames.len());
    let seed_start_pi = vj.trial_seed.map_or(0, |s| s.start_pi);
    let ComposeState { mut pi, mut cur, mut list_counter, mut info, mut limits, mut split_limits, mut notes, mut snaps, mut note_snaps } =
        init_compose_state(doc, story, prep, vj.trial_seed, &mut out, active_np);
    let mut var_cache: std::collections::HashMap<(Option<usize>, bool), std::sync::Arc<Vec<String>>> = Default::default();
    // Column balancing above spanning paragraphs: settled and trial bottoms by band, the search
    // in progress, and a budget for the re-lays.
    let mut trial: Option<Trial> = None;
    let mut balance_runs = 0usize;
    // Balancing split-column blocks that text follows.
    let mut split_trial: Option<Trial<SplitKey>> = None;
    let mut split_runs = 0usize;
    // Paragraphs set across columns (vertical justification moves their frames' lines together),
    // and in split columns.
    let mut span_paras = vec![false; active_np];
    let mut split_paras = vec![false; active_np];
    // Each paragraph's Align to Baseline Grid (vertical justification moves grid-aligned lines by
    // whole grid steps).
    let mut grid_paras = vec![GridAlign::None; active_np];
    // Composing again after an edit starts at the paragraph above it ([`reuse`]). The entries
    // for the paragraphs before that one are never read: going back over a paragraph abandons the
    // pass.
    let plain = traced && reuse::plain(story, frames, opts, &prep.named_labels, &prep.deleted);
    let (mut pass, start) = reuse::Pass::new(before, story, plain, reuse::Start { pi, cur, list_counter, info }, &mut out, &mut styles_tab);
    (pi, cur, list_counter, info) = (start.pi, start.cur, start.list_counter, start.info);
    snaps.extend((snaps.len()..pi).map(|_| Snapshot::take(&out, &cur, &list_counter)));
    note_snaps.resize(pi, (notes.num, notes.key, 0));
    let mut reached = 0usize;
    'paras: while pi <= para_limit {
        if pi < seed_start_pi {
            return None;
        }
        drop_trial_after(&mut trial, &mut limits, pi);
        drop_trial_after(&mut split_trial, &mut split_limits, pi);
        cur.pi = pi;
        cur.limits = Rc::clone(&limits);
        cur.split_limits = Rc::clone(&split_limits);
        let snap = Snapshot::take(&out, &cur, &list_counter);
        snaps.truncate(pi);
        snaps.push(snap);
        note_snaps.truncate(pi);
        note_snaps.push((notes.num, notes.key, notes.placed.len()));
        info.truncate(pi);
        // Going back to a paragraph gives the kept tables after it fresh decisions.
        forget_forced_after(&mut force_to, pi, &mut reached);
        // Whether nothing is left to lay: the rest of the story is in place, copied from its
        // composition before an edit, or that composition turned out not to hold for this one.
        let done = pass.step((pi, np), snaps.last(), &mut out, &mut styles_tab, &mut info);
        match paragraph_progress(ParagraphProgressInput {
            done,
            paragraph: pi,
            count: np,
            balance_frames: prep.balance_frames,
            trial: &mut trial,
            limits: &mut limits,
            cursor: &cur,
            columns: &cols,
            frames,
            out: &out,
            may_retry: balance_runs < prep.balance_budget,
        }) {
            ParagraphProgress::Continue => {}
            ParagraphProgress::Restart(j) => {
                balance_runs += 1;
                rewind(j, &snaps, &note_snaps, &mut notes, &mut out, &mut cur, &mut list_counter, &mut force_col, &mut line_cap, &mut no_hyph);
                pi = j;
                continue 'paras;
            }
            ParagraphProgress::Complete => break 'paras,
        }
        if prep.deleted.get(pi).copied().unwrap_or(false) {
            // A deleted paragraph takes no room; for keeps it stands in for the one before it.
            info.push(deleted_paragraph_info(&info, &cur));
            pi += 1;
            continue;
        }
        let prange = prep.para_ranges[pi].clone();
        let pf = &story.paras[pi];
        let (mut pp, base_chars) = doc.styles.resolve_para(pf);
        pp.keep_with_next = keep_with_next(doc, story, &prep.deleted, pi, &pp);
        // A break character that ends the previous paragraph sends this one on, like a start option.
        // Deleted paragraphs in between don't count, nor does a deleted or hidden break.
        let after_break = previous_visible_break(doc, story, &prep.para_ranges, &prep.deleted, pi);
        if let Some(t) = story.para_table(pi).filter(|_| opts.table_depth < designcraft_doc::TABLE_LOOKUP_DEPTH) {
            span_paras[pi] = spans_columns(&pp);
            let start = after_break.unwrap_or(pp.start_paragraph);
            let anchor = prange.start + story.text[prange.clone()].find(story::TABLE_ANCHOR).unwrap_or(0);
            match place_table_paragraph(TableParagraphInput {
                doc,
                table: t,
                anchor,
                paragraph: pi,
                range_start: prange.start,
                props: &pp,
                start,
                frames,
                columns: &cols,
                cursor: &mut cur,
                out: &mut out,
                opts,
                cell_list_starts: prep.cell_list_starts.get(&pi).map_or(&[][..], Vec::as_slice),
                trial: &mut trial,
                limits: &mut limits,
                balance_runs: &mut balance_runs,
                balance_budget: prep.balance_budget,
                snaps: &snaps,
                note_snaps: &note_snaps,
                notes: &mut notes,
                list_counter: &mut list_counter,
                force_col: &mut force_col,
                line_cap: &mut line_cap,
                no_hyph: &mut no_hyph,
                info: &mut info,
                boxes: &mut boxes,
                story,
                force_to: &mut force_to,
                span_paras: &span_paras,
                deleted: &prep.deleted,
                restores: &mut restores,
                paragraph_count: active_np,
            }) {
                TableParagraphResult::Placed => {
                    pi += 1;
                    continue;
                }
                TableParagraphResult::Restart(j) => {
                    pi = j;
                    continue 'paras;
                }
                TableParagraphResult::Overset => break 'paras,
            }
        }
        // Bullets & numbering: generated prefix (shaped as its own glyphs, mapped to the paragraph start).
        let cur_frame = frames.get(cur.fi.min(frames.len().saturating_sub(1)));
        let mut sub = paragraph_substitution(SubstitutionInput {
            doc,
            story,
            range: prange.clone(),
            props: &pp,
            frame: cur_frame,
            opts,
            var_story: prep.var_story,
            var_cache: &mut var_cache,
            notes: &mut notes,
            marks: prep.marks_before.get(pi).copied().unwrap_or_default(),
            endnote_start: &|| prep.starts(doc, opts).endnote(story.id),
            starts: &|| prep.starts(doc, opts),
            targets: &prep.targets,
        });
        sub.page_names_from = page_relays.from.get(pi).cloned().unwrap_or_default();
        #[cfg(test)]
        reuse::SHAPED.with(|n| n.set(n.get() + 1));
        let shaped = shape_paragraph(ParagraphShapeInput {
            db,
            doc,
            story,
            plain_english: &plain_english,
            opts,
            range: prange.clone(),
            props: &mut pp,
            para_chars: &base_chars,
            frame: cur_frame,
            paragraph: pi,
            subst: &sub,
            exceptions: &prep.hyph_exceptions,
            suppressed_hyphens: no_hyph.get(pi).map_or(&[], Vec::as_slice),
            named_labels: &prep.named_labels,
            list_counter: &mut list_counter,
            styles: &mut styles_tab,
            missing_fonts: &mut missing_fonts,
            frames,
            columns: &cols,
            cursor: &cur,
        });
        boxes[pi] = shaped.para_box;
        let ShapedParagraph {
            sub_objects,
            base_leading,
            above,
            below,
            drop_cap,
            label_aligned,
            label_tab,
            list_align,
            glyphs,
            bidi_text,
            hyph_after,
            base_size,
            spacing,
            mark_chars,
            mark_em,
            mark_leading,
            last_line_mark,
            para_box: _,
        } = shaped;
        let bidi_info = unicode_bidi::BidiInfo::new(&bidi_text, Some(bidi_level(&pp)));
        // A paragraph set across the columns moves on to the next frame where others move on to
        // the next column.
        let spanning = spans_columns(&pp);
        span_paras[pi] = spanning;
        // Consecutive paragraphs with the same Split Columns settings share a split block; within
        // it, a paragraph moves on to the next sub-column.
        let split_cfg = SplitCfg::of(&pp);
        split_paras[pi] = split_cfg.is_some();
        grid_paras[pi] = pp.grid_align;
        if cur.split.is_some_and(|s| Some(s.cfg) != split_cfg) {
            cur.split = None;
        }
        let next_column = |cur: &mut Cursor| {
            if spanning {
                cur.next_frame()
            } else if cur.can_next_sub() {
                cur.next_sub()
            } else {
                cur.next_column(&cols)
            }
        };
        // A paragraph start or a break character; Next Column while a paragraph spans columns is
        // the next frame, as above.
        let go = |cur: &mut Cursor, start: StartParagraph| match start {
            StartParagraph::NextColumn => {
                let (fi, col) = (cur.fi, cur.col);
                next_column(cur);
                if cur.fi == fi && cur.col != col {
                    cur.band.tail = Some((cur.pi, cur.col));
                }
            }
            other => cur.start(other, &cols, frames, doc),
        };
        // Paragraph start options. At the top of a frame there is nothing to break away from, but
        // an odd or even page start still has to land on a page of that parity.
        if let Some(start) = after_break {
            if cur.last_baseline.is_some() {
                go(&mut cur, start);
            } else {
                cur.start_at_top(start, frames, doc);
            }
        }
        if force_col[pi] {
            next_column(&mut cur);
        }
        advance_to(&mut cur, force_to.get(pi).copied().flatten(), spanning, frames.len(), &next_column);
        if cur.last_baseline.is_some() {
            go(&mut cur, pp.start_paragraph);
        } else {
            cur.start_at_top(pp.start_paragraph, frames, doc);
        }
        // Text in the columns above a spanning paragraph, or a split block starting below text.
        let mut text_above = cur.split.is_none() && split_cfg.is_some();
        if spanning && cur.fi < frames.len() {
            // Close the band: the paragraph goes below the deepest of its columns, which are
            // balanced first.
            let key = cur.band_key();
            let deepest = out.frames[cur.fi]
                .lines
                .get(cur.band.line0..)
                .unwrap_or_default()
                .iter()
                .map(|l| (l.baseline, l.descent))
                .max_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
            if let Some((baseline, descent)) = deepest {
                let bottom = baseline + descent;
                let multi = cols[cur.fi].len() > 1;
                let active = trial.as_ref().is_some_and(|t| t.key == key && t.span == pi);
                if !active && let Some(t) = trial.take() {
                    set_limit(&mut limits, t.key, None);
                }
                if multi && (active || limit_of(&limits, key).is_none() && balance_runs < prep.balance_budget) {
                    let top = cur.clip(cols[cur.fi][0]).y0;
                    let mut t = trial.take().unwrap_or(Trial { key, span: pi, lo: top, hi: bottom, tries: 0, done: false });
                    // This layout fits: its bottom is the best so far.
                    t.hi = t.hi.min(bottom);
                    let next = if t.done { t.hi } else { t.next() };
                    set_limit(&mut limits, key, Some(next));
                    if !t.done {
                        trial = Some(t);
                        balance_runs += 1;
                        rewind(
                            key.1,
                            &snaps,
                            &note_snaps,
                            &mut notes,
                            &mut out,
                            &mut cur,
                            &mut list_counter,
                            &mut force_col,
                            &mut line_cap,
                            &mut no_hyph,
                        );
                        pi = key.1;
                        continue 'paras;
                    }
                }
                cur.col = 0;
                cur.last_baseline = Some(baseline);
                cur.last_descent = descent;
                cur.after_table = false;
                text_above = multi;
            } else if cur.col != 0 {
                cur.col = 0;
                cur.resume();
            }
        }
        if cur.last_baseline.is_some() {
            // Same style as the previous paragraph with a same-style spacing: it replaces space after + before.
            let same_style = pi.checked_sub(1).and_then(|p| story.paras.get(p)).is_some_and(|prev| prev.style == pf.style && prev.table.is_none());
            // A negative value is how a file says "none" (InDesign ignores it), not a gap.
            match pp.same_para_style_spacing {
                Some(gap) if same_style && gap >= 0.0 => cur.pending = gap,
                _ => cur.pending += if text_above { pp.space_before.max(pp.span_space_before) } else { pp.space_before },
            }
        }
        if let Some(cfg) = split_cfg
            && cur.split.is_none()
        {
            let start = cur.state();
            cur.split = Some(SplitBlock { cfg, sub: 0, sub_lines: 0, part_lines: 0, line0: None, para: pi, start, top: None });
            cur.split_part();
        }
        let at_top = cur.last_baseline.is_none();
        let start_at = (cur.fi, cur.col);
        // Rule above / shading track the paragraph's first line.
        let placement = place_paragraph_lines(
            PlacementShared {
                doc,
                story,
                frames,
                cols: &cols,
                opts,
                db,
                out: &mut out,
                styles_tab: &mut styles_tab,
                cur: &mut cur,
                notes: &mut notes,
                snaps: &snaps,
                note_snaps: &note_snaps,
                list_counter: &mut list_counter,
                force_col: &mut force_col,
                line_cap: &mut line_cap,
                no_hyph: &mut no_hyph,
                trial: &mut trial,
                limits: &mut limits,
                balance_runs: &mut balance_runs,
                balance_budget: prep.balance_budget,
                split_trial: &mut split_trial,
                split_limits: &mut split_limits,
                split_runs: &mut split_runs,
                split_budget: prep.split_budget,
                hyph_relays: &mut hyph_relays,
                restores: &mut restores,
                page_relays: &mut page_relays,
            },
            ParagraphLines {
                paragraph: pi,
                range: prange.clone(),
                props: &pp,
                glyphs: &glyphs,
                hyph_after: &hyph_after,
                drop_cap: drop_cap.as_ref(),
                base_chars: &base_chars,
                mark_chars: &mark_chars,
                mark_em: &mark_em,
                mark_leading,
                base_leading,
                last_line_mark,
                base_size,
                spacing: &spacing,
                bidi_info: &bidi_info,
                sub_objects: &sub_objects,
                spanning,
                at_top,
                after_break,
                tail_to: force_to.get(pi).copied().flatten().and_then(ForceTo::tail),
                paragraph_count: active_np,
                info: &info,
                label_aligned,
                label_tab,
                list_align,
                subst: &sub,
            },
        );
        let (line_no, col_first_line, first_line_rect) = match placement {
            LinePlacement::Restart(j) => {
                pi = j;
                continue 'paras;
            }
            LinePlacement::Overset => {
                // A Keep with Next chain sent on with its table that runs out of frames itself goes
                // back where it was, which held it, and the table is set from there. Unbudgeted,
                // as giving up a replay in `place_table_paragraph`.
                if let Some(h) = replay_holding(story, &info, &prep.deleted, &force_to, pi) {
                    restores += 1;
                    keep_chain_in_place(h, &mut force_to, &mut force_col, &mut line_cap);
                    rewind(h, &snaps, &note_snaps, &mut notes, &mut out, &mut cur, &mut list_counter, &mut force_col, &mut line_cap, &mut no_hyph);
                    pi = h;
                    continue 'paras;
                }
                break 'paras;
            }
            LinePlacement::StoryComplete => break 'paras,
            LinePlacement::Complete { line_no, col_first_line, first_line_rect } => (line_no, col_first_line, first_line_rect),
        };
        let ends_split = match finish_paragraph(ParagraphFinishInput {
            doc,
            story,
            frames,
            cols: &cols,
            out: &mut out,
            cur: &mut cur,
            notes: &mut notes,
            snaps: &snaps,
            note_snaps: &note_snaps,
            list_counter: &mut list_counter,
            force_col: &mut force_col,
            line_cap: &mut line_cap,
            no_hyph: &mut no_hyph,
            split_trial: &mut split_trial,
            split_limits: &mut split_limits,
            split_runs: &mut split_runs,
            split_budget: prep.split_budget,
            paragraph: pi,
            paragraph_count: np,
            props: &pp,
            info: &mut info,
            start_at,
            at_top,
            end_line: line_no,
            end_column_first_line: col_first_line,
            first_line_rect,
            above: &above,
            below: &below,
            spanning,
        }) {
            ParagraphFinish::Done(ends_split) => ends_split,
            ParagraphFinish::Restart(j) => {
                pi = j;
                continue 'paras;
            }
        };
        let spans_in_current_frame = spanning && cols.get(cur.fi).is_some_and(|c| c.len() > 1);
        cur.pending += if spans_in_current_frame || ends_split { pp.space_after.max(pp.span_space_after) } else { pp.space_after };
        pi += 1;
    }
    let mut notes_done = false;
    if let Some(res) = maybe_recompose_or_trial_end(
        WrapVjRecompose {
            doc,
            story,
            frames,
            opts,
            db: font_db,
            prep,
            out: &mut out,
            notes: &mut notes,
            snaps: &snaps,
            note_snaps: &note_snaps,
            init_info: &info,
            span_paras: &span_paras,
            split_paras: &split_paras,
            grid_paras: &grid_paras,
            styles_tab: &styles_tab,
        },
        vj.trial_end_para.is_some(),
        resolved,
        &mut notes_done,
    ) {
        return res;
    }
    pass.trace(reuse::plain_end(&span_paras, &split_paras, &boxes), &snaps, info).map(|trace| {
        let out = finish_composition(FinishInput {
            doc,
            story,
            frames,
            prep,
            notes: &mut notes,
            notes_done,
            out: &mut out,
            boxes: &boxes,
            span_paras: &span_paras,
            split_paras: &split_paras,
            grid_paras: &grid_paras,
            styles_tab,
            vj,
        });
        (out, trace)
    })
}

struct WrapVjRecompose<'a, 'd> {
    doc: &'d Document,
    story: &'a Story,
    frames: &'a [FrameSpec],
    opts: &'a ComposeOptions,
    db: &'a FontDb,
    prep: &'a StoryPrep<'d>,
    out: &'a mut ComposedStory,
    notes: &'a mut Notes,
    snaps: &'a [Snapshot],
    note_snaps: &'a [(u32, Option<usize>, usize)],
    init_info: &'a [ParaInfo],
    span_paras: &'a [bool],
    split_paras: &'a [bool],
    grid_paras: &'a [GridAlign],
    styles_tab: &'a [RunStyle],
}

fn maybe_recompose_or_trial_end(
    input: WrapVjRecompose<'_, '_>,
    trial: bool,
    resolved: bool,
    notes_done: &mut bool,
) -> Option<Option<(ComposedStory, Option<reuse::Trace>)>> {
    if trial {
        if !input.story.notes.is_empty() {
            input.notes.finish(input.doc, input.story, input.frames, &input.prep.orig_cols, input.out);
        }
        return Some(Some((std::mem::take(input.out), None)));
    }
    if resolved || !input.frames.iter().any(frame_needs_wrap_vj) {
        return None;
    }
    input.notes.finish(input.doc, input.story, input.frames, &input.prep.orig_cols, input.out);
    *notes_done = true;
    let (doc, story, frames, opts, db, prep) = (input.doc, input.story, input.frames, input.opts, input.db, input.prep);
    let unshifted_heights: Vec<Option<f64>> = input
        .out
        .frames
        .iter()
        .enumerate()
        .map(|(fi, ft)| {
            let z = ft.lines.last()?;
            let bottom = ft.lines.iter().filter(|l| l.column == z.column).map(|l| l.baseline + l.descent).fold(z.baseline + z.descent, f64::max);
            Some((bottom - frames[fi].area.y0).max(0.0))
        })
        .collect();
    let (top_shifts, settled) = resolve_wrap_vj(WrapVjInput {
        doc,
        story,
        frames,
        opts,
        db,
        prep,
        out: input.out,
        init_notes: input.notes,
        snaps: input.snaps,
        note_snaps: input.note_snaps,
        init_info: input.init_info,
        span_paras: input.span_paras,
        split_paras: input.split_paras,
        grid_paras: input.grid_paras,
        styles_tab: input.styles_tab,
    })?;
    Some(compose_run(
        doc,
        story,
        frames,
        opts,
        db,
        ComposePass::Resolved {
            vj: &VjLayout {
                top_shifts: &top_shifts,
                settled: &settled,
                unshifted_heights: &unshifted_heights,
                trial_end_para: None,
                trial_seed: None,
            },
            prep,
        },
    ))
}

struct FinishInput<'a, 'd> {
    doc: &'a Document,
    story: &'a Story,
    frames: &'a [FrameSpec],
    prep: &'a StoryPrep<'d>,
    notes: &'a mut Notes,
    notes_done: bool,
    out: &'a mut ComposedStory,
    boxes: &'a [Option<ParaBox>],
    span_paras: &'a [bool],
    split_paras: &'a [bool],
    grid_paras: &'a [GridAlign],
    styles_tab: Vec<RunStyle>,
    vj: &'a VjLayout<'a>,
}

fn finish_composition(input: FinishInput<'_, '_>) -> ComposedStory {
    let FinishInput { doc, story, frames, prep, notes, notes_done, out, boxes, span_paras, split_paras, grid_paras, styles_tab, vj } = input;
    if !notes_done {
        notes.finish(doc, story, frames, &prep.orig_cols, out);
    }
    // Ranges, content heights and vertical justification.
    for (fi, ft) in out.frames.iter_mut().enumerate() {
        let f = &frames[fi];
        if let (Some(a), Some(z)) = (ft.lines.first(), ft.lines.last()) {
            ft.range = a.range.start..z.range.end;
            // The deepest line of the last column (split columns can end higher up).
            let bottom = ft.lines.iter().filter(|l| l.column == z.column).map(|l| l.baseline + l.descent).fold(z.baseline + z.descent, f64::max);
            let shift = vj.shift_of(fi, z.column as usize);
            ft.content_height = if shift > 0.0 {
                vj.unshifted_heights.get(fi).copied().flatten().unwrap_or_else(|| (bottom - f.area.y0 - shift).max(0.0))
            } else {
                (bottom - f.area.y0).max(0.0)
            };
        } else {
            let p = ft_prev_end(&out.overset_at, story.text.len());
            ft.range = p..p;
        }
        let before: Vec<f64> = ft.tables.iter().map(|t| ft.lines.get(t.line).map_or(0.0, |l| l.baseline)).collect();
        let spanned = ft.columns.len() > 1 && ft.lines.iter().any(|l| span_paras.get(l.para) == Some(&true))
            || ft.lines.iter().any(|l| split_paras.get(l.para) == Some(&true));
        let anchors: &[usize] = if ft.objects.is_empty() { &[] } else { prep.anchors(story) };
        let skip = vj.settled.get(fi).map_or(&[][..], Vec::as_slice);
        let prior_shifts = vj.top_shifts.get(fi).map_or(&[][..], Vec::as_slice);
        vertical_justify_skip(ft, f, spanned, &doc.footnote_options, grid_paras, anchors, (skip, prior_shifts));
        for (t, b) in ft.tables.iter_mut().zip(before) {
            let now = ft.lines.get(t.line).map_or(b, |l| l.baseline);
            t.shift(now - b);
        }
        // Anchored objects follow their (finally placed) lines.
        if !ft.objects.is_empty() {
            for o in &mut ft.objects {
                let Some(l) = ft.lines.get(o.line) else { continue };
                let Some(obj) = story.objects.get(o.index) else { continue };
                let (w, h) = o.size;
                o.origin = match &obj.position {
                    designcraft_doc::AnchorPosition::Inline { y_offset } => Point::new(o.x, l.baseline - y_offset - h),
                    designcraft_doc::AnchorPosition::AboveLine { align, space_after, .. } => {
                        let x = match align {
                            designcraft_doc::anchored::AnchorAlign::Left => l.x0,
                            designcraft_doc::anchored::AnchorAlign::Center => (l.x0 + l.x1 - w) / 2.0,
                            designcraft_doc::anchored::AnchorAlign::Right => l.x1 - w,
                        };
                        Point::new(x, l.baseline - o.text_ascent - space_after - h)
                    }
                    designcraft_doc::AnchorPosition::Custom {
                        x_relative,
                        y_relative,
                        x_offset,
                        y_offset,
                        object_point,
                        ref_point,
                        keep_within_column,
                        spine_relative,
                    } => {
                        use designcraft_doc::anchored::AnchorRelative as R;
                        let col = ft.columns.get(l.column as usize).copied().unwrap_or(f.area);
                        let area = |r: R| match r {
                            R::Anchor => None,
                            R::TextFrame => Some(f.area),
                            R::ColumnEdge => Some(col),
                            R::PageMargin => Some(f.page_rect.map_or(f.area, |p| p.1)),
                            R::PageEdge => Some(f.page_rect.map_or(f.area, |p| p.0)),
                        };
                        let frac = |i: u8| ([0.0, 0.5, 1.0][(i % 3) as usize], [0.0, 0.5, 1.0][(i / 3).min(2) as usize]);
                        let (mut rfx, rfy) = frac(*ref_point);
                        let (mut ofx, ofy) = frac(*object_point);
                        let mut dx = *x_offset;
                        // The settings describe a left-hand page; a right-hand page mirrors them
                        // across the spine.
                        if *spine_relative && f.right_page {
                            (rfx, ofx, dx) = (1.0 - rfx, 1.0 - ofx, -dx);
                        }
                        let rx = area(*x_relative).map_or(o.x, |a| a.x0 + a.width() * rfx);
                        let ry = area(*y_relative).map_or(l.baseline, |a| a.y0 + a.height() * rfy);
                        let mut y = ry + y_offset - h * ofy;
                        if *keep_within_column {
                            y = y.clamp(col.y0, (col.y1 - h).max(col.y0));
                        }
                        Point::new(rx + dx - w * ofx, y)
                    }
                };
            }
        }
    }
    // Frame ranges for empty frames after the text: start at the end of the text shown.
    let mut last_end = 0;
    for ft in &mut out.frames {
        if ft.lines.is_empty() {
            let p = out.overset_at.unwrap_or(last_end).max(last_end);
            ft.range = p..p;
        } else {
            last_end = ft.range.end;
        }
    }
    // Paragraph borders and shading (the part of a paragraph that fits keeps its box), and column
    // rules, once vertical justification has put the lines in place.
    parabox::draw(out, boxes, frames);
    for (ft, f) in out.frames.iter_mut().zip(frames) {
        if f.opts.column_rule {
            let rects = column_rule_rects(&ft.columns, &ft.lines, &f.opts);
            let tint = if f.opts.column_rule_tint.is_finite() { f.opts.column_rule_tint.clamp(0.0, 1.0) } else { 1.0 };
            ft.decos.extend(rects.into_iter().map(|rect| Deco { rect, color: f.opts.column_rule_color.clone(), tint, ..Deco::default() }));
        }
    }
    out.styles = styles_tab;
    mark_keep_violations(doc, story, out);
    std::mem::take(out)
}

/// Whether a paragraph is set across columns (Span Columns over more than one).
fn spans_columns(pp: &ParaProps) -> bool {
    matches!(pp.span_columns, SpanColumns::Span(n) if n != 1)
}

/// The column a paragraph that starts at `cur` is first set in, across the columns it spans or in
/// its first split column.
fn paragraph_column(cols: &[Vec<Rect>], cur: &Cursor, pp: &ParaProps) -> Option<Rect> {
    let here = cols.get(cur.fi)?;
    let col = span_rect(here, *here.get(cur.col.min(here.len().checked_sub(1)?))?, pp.span_columns);
    Some(SplitCfg::of(pp).map_or(col, |c| c.sub_rect(col, 0)))
}

/// The columns a spanning paragraph is set across, from `col`'s top to its bottom.
fn span_rect(cols: &[Rect], col: Rect, span: SpanColumns) -> Rect {
    let SpanColumns::Span(n) = span else { return col };
    let n = if n == 0 { cols.len() } else { (n as usize).min(cols.len()) };
    let (Some(a), Some(b)) = (cols.first(), n.checked_sub(1).and_then(|i| cols.get(i))) else { return col };
    Rect::new(a.x0.min(b.x0), col.y0, a.x1.max(b.x1), col.y1)
}

/// The first paragraph after `pi` that tracked changes don't delete.
fn next_visible_paragraph(story: &Story, deleted: &[bool], pi: usize) -> Option<usize> {
    let first = pi.checked_add(1)?;
    (first..story.paras.len()).find(|&n| !deleted.get(n).copied().unwrap_or(false))
}

/// Lines paragraph `pi` keeps with the next one: its own Keep with Next, or at least one when the
/// next visible paragraph has Keep with Previous (its first line stays with this paragraph's last
/// line). Deleted paragraphs in between take no room, so they don't break the keep.
fn keep_with_next(doc: &Document, story: &Story, deleted: &[bool], pi: usize, pp: &designcraft_doc::ParaProps) -> u32 {
    let next_keeps_with_previous =
        next_visible_paragraph(story, deleted, pi).and_then(|n| story.paras.get(n)).is_some_and(|p| doc.styles.resolve_para(p).0.keep_with_previous);
    if next_keeps_with_previous { pp.keep_with_next.max(1) } else { pp.keep_with_next }
}

/// Flag the lines of paragraphs whose Keep Options the layout couldn't honour: lines kept
/// together that split, too few lines at the bottom (orphans) or top (widows) of a column, or a
/// keep-with-next paragraph separated from the next one.
fn mark_keep_violations(doc: &Document, story: &Story, out: &mut ComposedStory) {
    // Per paragraph, the columns its lines sit in: ((frame, column), line count) in order.
    let mut cols: HashMap<usize, Vec<((usize, u32), usize)>> = HashMap::new();
    for (fi, ft) in out.frames.iter().enumerate() {
        for l in &ft.lines {
            let v = cols.entry(l.para).or_default();
            match v.last_mut() {
                Some((c, n)) if *c == (fi, l.column) => *n += 1,
                _ => v.push(((fi, l.column), 1)),
            }
        }
    }
    let deleted = deleted_paras(story, &story.para_ranges());
    // A table set across the columns sits in column 0 of its frame, below the columns above it: a
    // paragraph kept with it is apart from it only when they are in different frames.
    let apart = |n: usize, next: (usize, u32), end: (usize, u32)| {
        let spans = story.para_table(n).is_some() && story.paras.get(n).is_some_and(|p| spans_columns(&doc.styles.resolve_para(p).0));
        if spans { next.0 != end.0 } else { next != end }
    };
    let mut bad: Vec<usize> = Vec::new();
    for (&pi, v) in &cols {
        let Some(pf) = story.paras.get(pi) else { continue };
        let (mut pp, _) = doc.styles.resolve_para(pf);
        pp.keep_with_next = keep_with_next(doc, story, &deleted, pi, &pp);
        if pp.keep_lines_together && v.len() > 1 {
            let (first, last) = (v[0].1, v[v.len() - 1].1);
            if pp.keep_all_lines || first < pp.keep_first.max(1) as usize || last < pp.keep_last.max(1) as usize {
                bad.push(pi);
                continue;
            }
        }
        // A table has one line per column it is in, so it is kept with by its first column only.
        if pp.keep_with_next > 0
            && let Some(n) = next_visible_paragraph(story, &deleted, pi)
            && let (Some(end), Some(next)) = (v.last(), cols.get(&n))
            && next.first().is_some_and(|(c, lines)| {
                apart(n, *c, end.0) || (*lines < pp.keep_with_next as usize && next.len() > 1 && story.para_table(n).is_none())
            })
        {
            bad.push(pi);
        }
    }
    if bad.is_empty() {
        return;
    }
    for ft in &mut out.frames {
        for l in &mut ft.lines {
            if bad.contains(&l.para) {
                l.keep_violation = true;
            }
        }
    }
}

/// Thickest column rule drawn (points).
const MAX_COLUMN_RULE_WEIGHT: f64 = 1000.0;

/// Text Frame Options › Column Rules: one bar per gutter, `column_rule_weight` wide, centred
/// between the facing edges of the two columns and moved by `column_rule_offset`, from the top of
/// the frame's top line (its ascent) to the bottom of its bottom line (its descent), as InDesign
/// draws them, shortened by the rule's top and bottom insets (a negative inset extends it). Works
/// in the composed space, so right-to-left and vertical frames (whose columns are laid out in the
/// turned box) get their rules between the columns too.
///
/// A paragraph that spans columns interrupts the rule: the bar stops at the top of its first line
/// and resumes below its last line. Nothing is drawn for a frame without lines, a single column or
/// a weight that is not a positive finite number.
pub fn column_rule_rects(columns: &[Rect], lines: &[Line], opts: &TextFrameOptions) -> Vec<Rect> {
    let weight = opts.column_rule_weight;
    if !weight.is_finite() || weight <= 0.0 || columns.len() < 2 {
        return Vec::new();
    }
    let (text_top, text_bottom) = lines
        .iter()
        .map(|l| (l.baseline - l.ascent, l.baseline + l.descent))
        .filter(|(t, z)| t.is_finite() && z.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(t, z), (lt, lz)| (t.min(lt), z.max(lz)));
    if text_bottom < text_top {
        return Vec::new();
    }
    let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
    let (offset, top_inset, bottom_inset) =
        (finite(opts.column_rule_offset), finite(opts.column_rule_top_inset), finite(opts.column_rule_bottom_inset));
    let half = weight.min(MAX_COLUMN_RULE_WEIGHT) / 2.0;
    let mut cols: Vec<Rect> =
        columns.iter().copied().filter(|c| c.x0.is_finite() && c.x1.is_finite() && c.y0.is_finite() && c.y1.is_finite()).collect();
    cols.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let mut out = Vec::new();
    for pair in cols.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        let cx = (a.x1 + b.x0) / 2.0;
        let (top, bottom) = (text_top + top_inset, text_bottom - bottom_inset);
        if bottom <= top {
            continue;
        }
        // Vertical bands of the paragraphs whose lines cross this gutter.
        // Grouped by paragraph through an index, in first-seen order: searching the bands for
        // each line was quadratic in the number of paragraphs.
        let mut spans: Vec<(usize, f64, f64)> = Vec::new();
        let mut band_of: HashMap<usize, usize> = HashMap::new();
        for l in lines.iter().filter(|l| l.x0 < cx && l.x1 > cx) {
            let (t, z) = (l.baseline - l.ascent, l.baseline + l.descent);
            match band_of.get(&l.para) {
                Some(&k) => {
                    let s = &mut spans[k];
                    s.1 = s.1.min(t);
                    s.2 = s.2.max(z);
                }
                None => {
                    band_of.insert(l.para, spans.len());
                    spans.push((l.para, t, z));
                }
            }
        }
        spans.sort_by(|p, q| p.1.total_cmp(&q.1));
        let x = cx + offset;
        let mut y = top;
        for (_, t, z) in spans {
            if t > y {
                out.push(Rect::new(x - half, y, x + half, t.min(bottom)));
            }
            y = y.max(z);
            if y >= bottom {
                break;
            }
        }
        if y < bottom {
            out.push(Rect::new(x - half, y, x + half, bottom));
        }
    }
    out
}

/// Optical margin alignment for a paragraph of `story`: (on, the size the hang is set for).
/// Ignore Optical Margin turns it off; the story's setting, when on, applies to every other
/// paragraph; otherwise the paragraph's own switch hangs at each glyph's own size.
fn optical_for(pp: &ParaProps, story: &Story) -> (bool, Option<f64>) {
    if pp.ignore_optical_margin {
        return (false, None);
    }
    match story.optical_margin.hang_size() {
        Some(size) => (true, Some(size)),
        None => (pp.optical_margin, None),
    }
}

/// Breaker parameters from the paragraph's settings; `cjk` says the paragraph has CJK text (so
/// its 禁則 priority applies).
fn spacing_for(pp: &ParaProps, base_size: f64, story: &Story, cjk: bool) -> Spacing {
    let (optical, optical_size) = optical_for(pp, story);
    Spacing {
        justify: pp.align.is_justified(),
        justify_last: pp.align == Align::FullyJustified,
        word_min: pp.word_space_min,
        word_desired: pp.word_space_desired,
        word_max: pp.word_space_max,
        letter_min: pp.letter_space_min.min(pp.letter_space_desired),
        letter_desired: pp.letter_space_desired,
        letter_max: pp.letter_space_max.max(pp.letter_space_desired),
        glyph_min: pp.glyph_scale_min.min(pp.glyph_scale_desired).max(0.01),
        glyph_desired: pp.glyph_scale_desired.max(0.01),
        glyph_max: pp.glyph_scale_max.max(pp.glyph_scale_desired),
        hyphen_penalty: 50.0 + 450.0 * pp.hyph_weight,
        hyphen_limit: pp.hyph_limit,
        ragged_stretch: base_size * 2.0,
        // The zone is the Single-line Composer's (unjustified text only), as in InDesign: the
        // Paragraph Composer weighs every break of the paragraph instead.
        hyph_zone: if pp.align.is_justified() || !pp.composer.single_line() { 0.0 } else { pp.hyph_zone },
        optical,
        optical_size,
        korean_char_breaks: pp.korean_char_breaks,
        kinsoku_cjk: cjk,
        // JIS X 4051 禁則処理: the empty value is InDesign's default and the UI's "Push In First",
        // and 調整量優先 (adjustment amount) is the breaker's minimum-adjustment mode 0.
        kinsoku_priority: match pp.kinsoku_type.as_str() {
            "" | "KinsokuPushInFirst" => 1,
            "KinsokuPushOutFirst" => 2,
            "KinsokuPushOutOnly" => 3,
            "KinsokuPrioritizeAdjustmentAmount" => 0,
            _ => 0,
        },
    }
}

/// Whether the paragraph's own shaped glyphs contain CJK text, the gate for its 禁則 priority.
/// Called before `split_drop_cap` and `prepend_label`, so a drop cap counts and generated list
/// and story labels do not. A text variable or page number keeps its marker in [`Glyph::ch`], so
/// its replacement text is what the paragraph shows; inspect that too.
fn paragraph_is_cjk(glyphs: &[Glyph]) -> bool {
    glyphs.iter().any(|g| is_cjk_char(g.ch) || g.generated_text.as_deref().is_some_and(|text| text.chars().any(is_cjk_char)))
}

/// Is `c` CJK text (the scripts the 禁則 line-start/line-end rules are about): ideographs, kana,
/// CJK punctuation and full/half-width forms, bopomofo, Hangul.
fn is_cjk_char(c: char) -> bool {
    // Hangul comes from the breaker's classification (Jamo including Extended-A/B, syllables),
    // so the two sets agree. Bopomofo is 0x3100..=0x312F; 0x3130..=0x318F is Hangul.
    breaker::is_hangul(c)
        || matches!(
            c as u32,
            0x2E80..=0x2FFF
                | 0x3000..=0x30FF
                | 0x3100..=0x312F
                | 0x3190..=0x33FF
                | 0x3400..=0x4DBF
                | 0x4E00..=0x9FFF
                | 0xA000..=0xA4CF
                | 0xF900..=0xFAFF
                | 0xFE30..=0xFE4F
                | 0xFF00..=0xFFEF
                // Extension B and later (U+20000..): the same range as the breaker's Han check,
                // so the kinsoku settings apply to a paragraph of supplementary-plane text alone.
                | 0x20000..=0x3FFFF
        )
}

/// Desired word spacing, letter spacing and glyph scaling apply to every line (any alignment).
fn apply_desired_spacing(glyphs: &mut [Glyph], pp: &ParaProps) {
    for i in 0..glyphs.len() {
        let (left, right) = glyphs.split_at_mut(i + 1);
        let Some(g) = left.last_mut() else { continue };
        if pp.kinsoku_hang != designcraft_doc::cjk::KinsokuHang::None && pp.kinsoku.as_ref().is_some_and(|k| k.hanging.contains(g.ch)) {
            g.cjk_hang = g.adv;
        }
        g.ideographic_space_elastic = pp.treat_ideographic_space_as_space;
        if g.ch == '\u{3000}' && pp.treat_ideographic_space_as_space {
            g.space = g.adv;
        }
        if let Some(next) = right.first() {
            let a = g.ch;
            let b = next.ch;
            // A kinsoku set rules where CJK text may break; Korean still breaks at spaces.
            let cjk = breaker::cjk_pair(g, next, pp.korean_char_breaks);
            if g.break_after != Some(false) {
                if let Some(set) = &pp.kinsoku {
                    if !set.allows(a, b) {
                        g.break_after = Some(false);
                    } else if cjk {
                        g.break_after = Some(true);
                    }
                }
                if (pp.bunri_kinshi && a == b && matches!(a, '.' | '-' | '…' | '‥' | '—' | '―')) || (pp.rensuuji && a.is_numeric() && b.is_numeric())
                {
                    g.break_after = Some(false);
                }
                // Roman word break: a roman word may break between any two of its letters.
                if pp.roman_word_break && g.break_after.is_none() && roman_letter(a) && roman_letter(b) {
                    g.break_after = Some(true);
                }
            }
        }
    }
    let ws = pp.word_space_desired;
    let ls = pp.letter_space_desired;
    let gs = pp.glyph_scale_desired.max(0.01);
    if (ws - 1.0).abs() < 1e-9 && ls.abs() < 1e-9 && (gs - 1.0).abs() < 1e-9 {
        return;
    }
    for g in glyphs {
        if g.locked_advance {
            continue;
        }
        if g.is_word_space() {
            g.adv += g.space * (ws - 1.0);
        } else if !g.is_space() && g.adv > 0.0 {
            g.adv = g.adv * gs + ls * g.space;
            g.track *= gs;
            g.sx *= gs;
            g.dx *= gs;
            g.track_hang *= gs;
        }
    }
}

/// Letters of the roman scripts (Latin, Greek, Cyrillic), which Roman Word Break lets break.
fn roman_letter(c: char) -> bool {
    c.is_alphabetic() && matches!(c as u32, 0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F | 0x370..=0x3FF | 0x400..=0x4FF | 0x1E00..=0x1EFF)
}

/// Lengths of the composed output and the cursor before a paragraph (keep resolution re-lays
/// paragraphs from here). Only the cursor's frame and later ones can change afterwards.
#[derive(Clone)]
struct Snapshot {
    cur: Cursor,
    list_counter: ListCounter,
    lines: usize,
    decos: usize,
    tables: usize,
}

impl Snapshot {
    fn empty() -> Snapshot {
        Snapshot {
            cur: Cursor {
                fi: 0,
                col: 0,
                last_baseline: None,
                last_descent: 0.0,
                after_table: false,
                last_reference: 0.0,
                aki_below: None,
                ruby_below: None,
                pending: 0.0,
                pi: 0,
                band: Band::default(),
                limits: Rc::default(),
                split: None,
                split_limits: Rc::default(),
                grid_next: None,
            },
            list_counter: ListCounter::default(),
            lines: 0,
            decos: 0,
            tables: 0,
        }
    }
    fn take(out: &ComposedStory, cur: &Cursor, list_counter: &ListCounter) -> Snapshot {
        let (lines, decos, tables) = out.frames.get(cur.fi).map_or((0, 0, 0), |f| (f.lines.len(), f.decos.len(), f.tables.len()));
        Snapshot { cur: cur.clone(), list_counter: list_counter.clone(), lines, decos, tables }
    }
    fn restore(&self, out: &mut ComposedStory, cur: &mut Cursor, list_counter: &mut ListCounter) {
        let fi = self.cur.fi;
        for (i, f) in out.frames.iter_mut().enumerate().skip(fi) {
            let (l, d, t) = if i == fi { (self.lines, self.decos, self.tables) } else { (0, 0, 0) };
            f.lines.truncate(l);
            f.decos.truncate(d);
            f.tables.truncate(t);
            f.objects.retain(|o| o.line < l);
        }
        *cur = self.cur.clone();
        *list_counter = self.list_counter.clone();
        out.overset_at = None;
    }
}

/// Re-lay from paragraph `j`: back to its snapshot and footnote numbering, with fresh keep
/// decisions for the paragraphs after it.
#[allow(clippy::too_many_arguments)]
fn rewind(
    j: usize,
    snaps: &[Snapshot],
    note_snaps: &[(u32, Option<usize>, usize)],
    notes: &mut Notes,
    out: &mut ComposedStory,
    cur: &mut Cursor,
    list_counter: &mut ListCounter,
    force_col: &mut [bool],
    line_cap: &mut [Option<usize>],
    no_hyph: &mut [Vec<usize>],
) {
    force_col.iter_mut().skip(j + 1).for_each(|f| *f = false);
    line_cap.iter_mut().skip(j + 1).for_each(|c| *c = None);
    no_hyph.iter_mut().skip(j + 1).for_each(Vec::clear);
    if let Some(s) = snaps.get(j) {
        s.restore(out, cur, list_counter);
    }
    if let Some(&(num, key, placed)) = note_snaps.get(j) {
        (notes.num, notes.key) = (num, key);
        notes.placed.truncate(placed);
    }
}

/// Paragraphs that tracked changes delete ([`Story::deleted_paras`]). Composing skips them.
pub fn deleted_paras(story: &Story, ranges: &[Range<usize>]) -> Vec<bool> {
    story.deleted_paras(ranges)
}

/// Where a placed paragraph sits (for keep resolution).
#[derive(Clone, Debug, PartialEq)]
struct ParaInfo {
    start: (usize, usize),
    /// Started at the top of a column (moving it can't help).
    at_top: bool,
    end: (usize, usize),
    lines: usize,
    lines_in_end_col: usize,
    keep_with_next: u32,
    keep_together: bool,
    keep_all: bool,
    keep_first: usize,
    keep_last: usize,
}

/// Whether a table placed from `start` (frame, column) ended at `dest` has moved on. A table set
/// across the columns goes below them, in column 0 of its frame: it has moved on only when the
/// frame changed.
fn table_moved_on(spanning: bool, start: (usize, usize), dest: (usize, usize)) -> bool {
    if spanning { dest.0 != start.0 } else { dest != start }
}

/// Whether the first body row of `table` has a start option.
fn first_body_row_starts(table: &designcraft_doc::Table) -> bool {
    table.rows.iter().find(|row| row.kind == designcraft_doc::RowKind::Body).is_some_and(|row| row.start != StartParagraph::Anywhere)
}

/// Whether nothing but the table in `paragraph` decides where the Keep with Next chain from `head`
/// goes: no paragraph between them spans columns, and the chain holds no other table, before this
/// one or, following the chain on from it (`kept_on`: this one is kept with the next paragraph),
/// after it. Paragraphs tracked changes delete don't count.
fn leads_to_this_table_alone(
    doc: &Document,
    story: &Story,
    deleted: &[bool],
    span_paras: &[bool],
    head: usize,
    paragraph: usize,
    kept_on: u32,
) -> bool {
    let is = |flags: &[bool], p: usize| flags.get(p).copied().unwrap_or(false);
    let table = |p: usize| story.para_table(p).is_some();
    if (head..paragraph).any(|p| !is(deleted, p) && (table(p) || is(span_paras, p))) {
        return false;
    }
    let (mut p, mut kept) = (paragraph, kept_on > 0);
    while kept && let Some(next) = next_visible_paragraph(story, deleted, p) {
        if table(next) {
            return false;
        }
        p = next;
        kept = keep_with_next(doc, story, deleted, p, &doc.styles.resolve_para(&story.paras[p]).0) > 0;
    }
    true
}

/// What a table decided for the Keep with Next chain that leads to it, by the chain's head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ForceTo {
    /// Start the chain at this (frame, column): the table follows it.
    Column((usize, usize), Follow),
    /// The chain's head started in an earlier column and ends where the table was: only its last
    /// lines (it is capped before them) go on to this (frame, column) with the table.
    Tail((usize, usize), Follow),
    /// The chain was tried there and no column holds it with the table: leave it where it is.
    Stay,
}

/// What of the table a replayed chain went on with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Follow {
    /// A table that keeps its lines together, moved whole.
    Whole,
    /// The first row of a table that went on from the column the chain ends in.
    FirstRow,
}

impl ForceTo {
    /// Where the last lines of a capped head were sent.
    fn tail(self) -> Option<(usize, usize)> {
        match self {
            ForceTo::Tail(d, _) => Some(d),
            _ => None,
        }
    }
    /// Where a replayed chain was sent, None when it stays.
    fn dest(self) -> Option<(usize, usize)> {
        match self {
            ForceTo::Column(d, _) | ForceTo::Tail(d, _) => Some(d),
            ForceTo::Stay => None,
        }
    }
    /// The chain went on with the table's first row.
    fn first_row(self) -> bool {
        matches!(self, ForceTo::Column(_, Follow::FirstRow) | ForceTo::Tail(_, Follow::FirstRow))
    }
}

/// Gives up a replayed chain headed by `head`: it is laid where it was before, and stays there.
/// A head is replayed only when it had no line cap (a capped head is replayed as a tail, which
/// sets its cap), so any cap it has now came from the replay: a cap set in the column it was sent
/// to, or the tail's own.
fn keep_chain_in_place(head: usize, force_to: &mut [Option<ForceTo>], force_col: &mut [bool], line_cap: &mut [Option<usize>]) {
    force_col[head] = false;
    if force_to[head].and_then(ForceTo::dest).is_some() {
        line_cap[head] = None;
    }
    force_to[head] = Some(ForceTo::Stay);
}

/// The line to cap a Keep with Next head before, so that only its last lines go on with what
/// follows: for a head with more than its kept last lines in the column it ends in. None when it
/// can't be capped (kept together whole, too few lines there, or capped already).
fn tail_cap(p: &ParaInfo, cap: Option<usize>) -> Option<usize> {
    if p.lines_in_end_col <= 1 || (p.keep_together && p.keep_all) || cap.is_some() {
        return None;
    }
    let keep_last = if p.keep_together { p.keep_last.max(1) } else { 1 };
    (p.lines_in_end_col.saturating_sub(keep_last) >= 1).then_some(p.lines.saturating_sub(keep_last))
}

/// The (frame, column) of the first fragment of the table anchored at `anchor`, looking from
/// frame `from` on.
fn first_fragment_at(out: &ComposedStory, anchor: usize, from: usize) -> Option<(usize, usize)> {
    out.frames
        .iter()
        .enumerate()
        .skip(from)
        .find_map(|(fi, ft)| ft.tables.iter().find(|t| t.anchor == anchor && t.first).map(|t| (fi, t.column as usize)))
}

/// The paragraph of the Keep with Next chain before table paragraph `pi` that was sent on with
/// the table, looking past tracked deletions. A chain that ran past the column it was sent to
/// ends in a later one, so this looks across columns; it stops at a table, whose chain is its own.
fn replayed_head(story: &Story, info: &[ParaInfo], deleted: &[bool], force_to: &[Option<ForceTo>], pi: usize) -> Option<usize> {
    let mut j = pi;
    while j > 0 {
        j -= 1;
        if deleted.get(j).copied().unwrap_or(false) {
            continue;
        }
        if !info.get(j).is_some_and(|p| p.keep_with_next > 0) {
            return None;
        }
        if force_to.get(j).copied().flatten().and_then(ForceTo::dest).is_some() {
            return Some(j);
        }
        if story.para_table(j).is_some() {
            return None;
        }
    }
    None
}

/// The head of the replayed Keep with Next chain that paragraph `pi` belongs to, `pi` itself
/// included.
fn replay_holding(story: &Story, info: &[ParaInfo], deleted: &[bool], force_to: &[Option<ForceTo>], pi: usize) -> Option<usize> {
    if force_to.get(pi).copied().flatten().and_then(ForceTo::dest).is_some() {
        return Some(pi);
    }
    replayed_head(story, info, deleted, force_to, pi)
}

/// Moves the cursor on with `next`, column by column, to where a Keep with Next chain was told to
/// start. A paragraph that spans columns goes on frame by frame, and stops in the frame.
fn advance_to(cur: &mut Cursor, to: Option<ForceTo>, spanning: bool, frames: usize, next: &impl Fn(&mut Cursor)) {
    let Some(ForceTo::Column(dest, _)) = to else { return };
    while cur.fi < frames && if spanning { cur.fi < dest.0 } else { (cur.fi, cur.col) < dest } {
        next(cur);
    }
}

/// Going back to a paragraph before the one the last pass started at (`reached`) leaves those after
/// it no kept-table decisions, as `rewind` leaves them no other keep decisions. Going on costs nothing.
fn forget_forced_after(force_to: &mut [Option<ForceTo>], pi: usize, reached: &mut usize) {
    if pi < *reached {
        force_to.iter_mut().skip(pi + 1).for_each(|f| *f = None);
    }
    *reached = pi;
}

/// The first paragraph of the Keep with Next chain that ends in column `at` and leads to `pi`.
/// Only the head can have started in an earlier column. Paragraphs tracked changes delete are not
/// members: the chain is found from the visible ones around them.
fn chain_head(info: &[ParaInfo], deleted: &[bool], pi: usize, at: (usize, usize)) -> usize {
    let (mut j, mut head) = (pi, pi);
    while j > 0 {
        j -= 1;
        if deleted.get(j).copied().unwrap_or(false) {
            continue;
        }
        if !info.get(j).is_some_and(|p| p.keep_with_next > 0 && p.end == at) {
            break;
        }
        head = j;
    }
    head
}

/// The paragraph being placed when a line doesn't fit its column.
struct KeepCtx {
    pi: usize,
    /// Paragraph line number of the line that doesn't fit.
    line_no: usize,
    /// Lines of this paragraph already in the column.
    in_col: usize,
    /// The paragraph started in this column.
    started_here: bool,
    at_top: bool,
    /// Lines left to set, including the one that doesn't fit.
    remaining: usize,
    here: (usize, usize),
}

enum KeepAction {
    /// Re-lay from paragraph `j`, starting it in the next column.
    Force(usize),
    /// Re-lay from paragraph `j`, moving to the next column after `n` of its lines.
    Cap(usize, usize),
}

/// Keep Options (plan: typography §8): keep with next, keep all lines together, keep first/last
/// lines. Returns how to re-lay, or None to just continue in the next column (also when a keep
/// can't be satisfied, e.g. a paragraph already at the top of a column).
fn keep_violation(ctx: &KeepCtx, pp: &ParaProps, info: &[ParaInfo], force_col: &[bool], line_cap: &[Option<usize>]) -> Option<KeepAction> {
    // The first paragraph of the chain of keep-with-next paragraphs ending in `pi` that sit in this column.
    let chain_start = |pi: usize| {
        let mut j = pi;
        while j > 0 {
            let p = &info[j - 1];
            let starts_here = if j == ctx.pi { ctx.started_here } else { info[j].start == ctx.here };
            if p.keep_with_next > 0 && p.end == ctx.here && starts_here {
                j -= 1;
            } else {
                break;
            }
        }
        j
    };
    let force = |j: usize| -> Option<KeepAction> {
        let top = if j == ctx.pi { ctx.at_top } else { info[j].at_top };
        // Keep the top-of-column fallback even when this paragraph has continued
        // into a later column. Rewinding and forcing its original start would leave
        // that earlier column empty when a spanning keep chain cannot be satisfied.
        (!(force_col[j] || top)).then_some(KeepAction::Force(j))
    };
    let total_lines = ctx.line_no + ctx.remaining;
    // Keep with next: the previous paragraph's last line must share a column with our first lines.
    if ctx.started_here && ctx.pi > 0 {
        let prev = info.get(ctx.pi - 1)?;
        let need = (prev.keep_with_next as usize).min(total_lines);
        if prev.keep_with_next > 0 && prev.end == ctx.here && ctx.line_no < need {
            let j = chain_start(ctx.pi);
            if j == ctx.pi - 1 && prev.lines_in_end_col > 1 && !(prev.keep_together && prev.keep_all) && line_cap[j].is_none() {
                // Move only the previous paragraph's last lines (respecting its widow control).
                let keep_last = if prev.keep_together { prev.keep_last.max(1) } else { 1 };
                let stay = prev.lines_in_end_col.saturating_sub(keep_last);
                let min_stay = if prev.start == ctx.here { if prev.keep_together { prev.keep_first.max(1) } else { 1 } } else { 1 };
                if stay >= min_stay {
                    return Some(KeepAction::Cap(j, prev.lines - keep_last));
                }
            }
            if let Some(a) = force(j) {
                return Some(a);
            }
        }
    }
    if !pp.keep_lines_together || ctx.in_col == 0 {
        return None;
    }
    if pp.keep_all_lines {
        return if ctx.started_here { force(chain_start(ctx.pi)) } else { None };
    }
    // Orphan control: at least `keep_first` lines at the bottom of the column.
    if ctx.started_here && ctx.in_col < (pp.keep_first as usize).max(1) {
        return force(chain_start(ctx.pi));
    }
    // Widow control: at least `keep_last` lines at the top of the next column.
    let keep_last = (pp.keep_last as usize).max(1);
    if ctx.remaining < keep_last {
        let need = keep_last - ctx.remaining;
        let min_stay = if ctx.started_here { (pp.keep_first as usize).max(1) } else { 1 };
        if ctx.in_col >= need + min_stay && line_cap[ctx.pi].is_none() {
            return Some(KeepAction::Cap(ctx.pi, ctx.line_no - need));
        }
        if ctx.started_here {
            return force(chain_start(ctx.pi));
        }
    }
    None
}

/// The start option a column, frame or page break character stands for.
fn break_start(c: char) -> Option<StartParagraph> {
    match c {
        story::COLUMN_BREAK => Some(StartParagraph::NextColumn),
        story::FRAME_BREAK => Some(StartParagraph::NextFrame),
        story::PAGE_BREAK => Some(StartParagraph::NextPage),
        story::ODD_PAGE_BREAK => Some(StartParagraph::NextOddPage),
        story::EVEN_PAGE_BREAK => Some(StartParagraph::NextEvenPage),
        _ => None,
    }
}

fn ft_prev_end(overset: &Option<usize>, len: usize) -> usize {
    overset.unwrap_or(len)
}

#[derive(Clone)]
struct Cursor {
    fi: usize,
    col: usize,
    last_baseline: Option<f64>,
    last_descent: f64,
    /// The element above is a table, whose space after does not carry into a table below it.
    after_table: bool,
    last_reference: f64,
    /// The line above's leading when it sets the advance to the next line: under the Japanese
    /// composers' Aki Below model the leading is the space below its line.
    aki_below: Option<f64>,
    /// Ruby Adjusts Leading below the last placed line, for the gap to the next line: its frame
    /// and column, and the room needed; an entry for another column never matches. Kept with the
    /// rest of the cursor state so a rewind restores the room of the line that stays.
    ruby_below: Option<(usize, usize, f64)>,
    /// Space before/after waiting to be added to the next line.
    pending: f64,
    /// The paragraph being laid.
    pi: usize,
    /// The band of columns the cursor is in.
    band: Band,
    /// Column bottoms that balance bands, by band key (kept by the compose loop).
    limits: Rc<Vec<(BandKey, f64)>>,
    /// The split-column block the text is in.
    split: Option<SplitBlock>,
    /// Bottoms that balance split blocks, by block part (kept by the compose loop).
    split_limits: Rc<Vec<(SplitKey, f64)>>,
    /// The first grid line after the last grid-aligned line's band, with that line's baseline (it
    /// holds while `last_baseline` is still that baseline).
    grid_next: Option<(f64, f64)>,
}

/// A band's frame and first paragraph.
type BandKey = (usize, usize);

/// A split block's part in one column: frame, column and the paragraph it starts in.
type SplitKey = (usize, usize, usize);

/// What a balancing trial re-lays from.
trait TrialKey: Copy + PartialEq {
    fn para(&self) -> usize;
}

impl TrialKey for BandKey {
    fn para(&self) -> usize {
        self.1
    }
}

impl TrialKey for SplitKey {
    fn para(&self) -> usize {
        self.2
    }
}

/// Split Columns settings: sub-columns, inside and outside gutters.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SplitCfg {
    n: usize,
    inside: f64,
    outside: f64,
}

impl SplitCfg {
    fn of(pp: &ParaProps) -> Option<SplitCfg> {
        let SpanColumns::Split(n) = pp.span_columns else { return None };
        let gutter = |g: f64| if g.is_finite() { g.max(0.0) } else { 0.0 };
        Some(SplitCfg { n: (n as usize).clamp(2, 64), inside: gutter(pp.split_inside_gutter), outside: gutter(pp.split_outside_gutter) })
    }
    /// Sub-column `sub` of `col`.
    fn sub_rect(&self, col: Rect, sub: usize) -> Rect {
        let (x0, x1) = (col.x0 + self.outside, col.x1 - self.outside);
        let w = ((x1 - x0 - self.inside * (self.n - 1) as f64) / self.n as f64).max(1.0);
        let x = x0 + sub.min(self.n - 1) as f64 * (w + self.inside);
        Rect::new(x, col.y0, x + w, col.y1)
    }
}

/// Where the cursor resumes: the line above (if any) and the space waiting below it.
#[derive(Clone, Copy, Debug)]
struct Resume {
    last_baseline: Option<f64>,
    last_descent: f64,
    last_reference: f64,
    aki_below: Option<f64>,
    ruby_below: Option<(usize, usize, f64)>,
    pending: f64,
    /// The cursor's `grid_next`: every sub-column starts on the grid line the first one does.
    grid_next: Option<(f64, f64)>,
    /// A table ended the line above, so its space after is not waiting below it.
    after_table: bool,
}

/// Consecutive paragraphs with the same Split Columns settings, set in sub-columns of their
/// column: text fills the sub-columns one after the other from the block's top, then moves on to
/// the next column. Text after the block continues below its deepest sub-column.
#[derive(Clone, Copy, Debug)]
struct SplitBlock {
    cfg: SplitCfg,
    /// The sub-column the text is in.
    sub: usize,
    /// Lines set in the current sub-column, and in the block's part in this column.
    sub_lines: usize,
    part_lines: usize,
    /// The part's first line in its frame.
    line0: Option<usize>,
    /// The paragraph the part starts in (balancing re-lays from there).
    para: usize,
    /// Every sub-column starts from here.
    start: Resume,
    /// The part's top.
    top: Option<f64>,
}

/// A run of the frame's columns: the whole frame, or the part between spanning paragraphs.
/// Text fills its columns one after the other; a spanning paragraph closes it.
#[derive(Clone, Copy, Debug, Default)]
struct Band {
    /// First paragraph laid (at least in part) in the band: balancing re-lays from there.
    para: usize,
    /// Lines of the frame above the band.
    line0: usize,
    /// Below a spanning paragraph, its last line: every column of the band continues from it.
    above: Option<Above>,
    /// After the band's last explicit column break: the paragraph after it and the column it
    /// starts. Balance Columns evens out only the columns from there on.
    tail: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug)]
struct Above {
    /// Bottom of the spanning paragraph's last line (the band's top).
    top: f64,
    baseline: f64,
    descent: f64,
    reference: f64,
    aki_below: Option<f64>,
    /// Extra room below the spanning line's ruby, carried to every resumed column.
    ruby_below: Option<f64>,
    /// The spanning paragraph's space after.
    pending: f64,
    /// The grid end of the spanning paragraph's last line, with its baseline: every column under
    /// it starts on the first row after the rows it took.
    grid_next: Option<(f64, f64)>,
}

/// Balancing the columns above a spanning paragraph: a search for the lowest column bottom at
/// which the band's text still fits its frame, re-laying the band at each trial bottom.
#[derive(Debug)]
struct Trial<K = BandKey> {
    key: K,
    /// The spanning paragraph that closes the band.
    span: usize,
    /// Highest bottom known not to fit / lowest known to fit.
    lo: f64,
    hi: f64,
    tries: u32,
    /// The band is laid at `hi` for good.
    done: bool,
}

impl<K> Trial<K> {
    /// The next bottom to try: half way, or `hi` once settled.
    fn next(&mut self) -> f64 {
        self.tries += 1;
        if self.hi - self.lo > 0.5 && self.tries < 16 {
            (self.lo + self.hi) / 2.0
        } else {
            self.done = true;
            self.hi
        }
    }
}

/// A balancing trial whose band didn't fit its frame: records the next bottom to try in
/// `limits` (or, when even the settled bottom fails or the budget is spent, leaves the band
/// unbalanced) and returns the paragraph to re-lay from.
fn trial_failed<K: TrialKey>(trial: &mut Option<Trial<K>>, limits: &mut Rc<Vec<(K, f64)>>, budget_left: bool) -> Option<usize> {
    let t = trial.as_mut()?;
    let key = t.key;
    let bottom = if t.done || !budget_left {
        *trial = None;
        f64::INFINITY
    } else {
        t.lo = limit_of(limits, key).unwrap_or(t.lo);
        t.next()
    };
    set_limit(limits, key, Some(bottom));
    Some(key.para())
}

/// At the end of the story, Balance Columns in the frame the text ends in: lowers the bottom of
/// the frame's last band of columns (from its last explicit column break on) as far as the text
/// still fits the frame, so the columns end at about the same depth. Returns the paragraph to
/// re-lay from while the search goes on; None once the layout is final.
#[allow(clippy::too_many_arguments)]
fn balance_end(
    trial: &mut Option<Trial>,
    limits: &mut Rc<Vec<(BandKey, f64)>>,
    cur: &Cursor,
    cols: &[Vec<Rect>],
    frames: &[FrameSpec],
    out: &ComposedStory,
    np: usize,
    budget_left: bool,
) -> Option<usize> {
    let fi = cur.fi;
    let (para, col0) = cur.band.tail.unwrap_or((cur.band.para, 0));
    let key = (fi, para);
    let active = trial.as_ref().is_some_and(|t| t.key == key && t.span == np);
    if !active && let Some(t) = trial.take() {
        set_limit(limits, t.key, None);
    }
    let columns = cols.get(fi)?;
    if !frames.get(fi)?.opts.balance_columns || col0.saturating_add(1) >= columns.len() {
        return None;
    }
    let lines: Vec<&Line> =
        out.frames.get(fi)?.lines.get(cur.band.line0..).unwrap_or_default().iter().filter(|l| l.column as usize >= col0).collect();
    let bottom = lines.iter().map(|l| l.baseline + l.descent).filter(|b| b.is_finite()).max_by(f64::total_cmp)?;
    if lines.len() < 2 || !(active || limit_of(limits, key).is_none() && budget_left) {
        return None;
    }
    let top = cur.clip(*columns.get(col0)?).y0;
    if !top.is_finite() || bottom <= top {
        return None;
    }
    let mut t = trial.take().unwrap_or(Trial { key, span: np, lo: top, hi: bottom, tries: 0, done: false });
    // This layout fits: its bottom is the best so far.
    t.hi = t.hi.min(bottom);
    let next = if t.done { t.hi } else { t.next() };
    set_limit(limits, key, Some(next));
    if t.done {
        return None;
    }
    *trial = Some(t);
    Some(key.1)
}

/// A rewind to before a balancing trial's paragraph (keep options) lays that paragraph out again:
/// its trial and the bottoms it found are stale. Left in place, the trial would rewind forward to
/// its paragraph when it fails, past paragraphs not laid out yet.
fn drop_trial_after<K: TrialKey>(trial: &mut Option<Trial<K>>, limits: &mut Rc<Vec<(K, f64)>>, pi: usize) {
    if trial.as_ref().is_some_and(|t| t.key.para() > pi)
        && let Some(t) = trial.take()
    {
        set_limit(limits, t.key, None);
    }
}

fn set_limit<K: TrialKey>(limits: &mut Rc<Vec<(K, f64)>>, key: K, bottom: Option<f64>) {
    let v = Rc::make_mut(limits);
    v.retain(|(k, _)| *k != key);
    if let Some(b) = bottom {
        v.push((key, b));
    }
}

fn limit_of<K: TrialKey>(limits: &[(K, f64)], key: K) -> Option<f64> {
    limits.iter().find(|(k, _)| *k == key).map(|&(_, b)| b)
}

impl Cursor {
    fn next_column(&mut self, cols: &[Vec<Rect>]) {
        self.col += 1;
        if self.fi < cols.len() && self.col >= cols[self.fi].len() {
            self.next_frame();
        } else {
            self.resume();
            self.split_part();
        }
    }
    fn next_frame(&mut self) {
        self.fi += 1;
        self.col = 0;
        self.band = Band { para: self.pi, ..Band::default() };
        self.resume();
        self.split_part();
    }
    fn state(&self) -> Resume {
        Resume {
            last_baseline: self.last_baseline,
            last_descent: self.last_descent,
            last_reference: self.last_reference,
            aki_below: self.aki_below,
            ruby_below: self.ruby_below,
            pending: self.pending,
            grid_next: self.grid_next,
            after_table: self.after_table,
        }
    }
    /// Start a split block (or its part in a new column) here.
    fn split_part(&mut self) {
        let start = self.state();
        let top = start.last_baseline.map(|b| b + start.last_descent);
        let para = self.pi;
        if let Some(s) = self.split.as_mut() {
            *s = SplitBlock { sub: 0, sub_lines: 0, part_lines: 0, line0: None, para, start, top, ..*s };
        }
    }
    /// Move on to the next sub-column of the split block, back at the block's top.
    fn next_sub(&mut self) {
        let Some(s) = self.split.as_mut() else { return };
        s.sub += 1;
        s.sub_lines = 0;
        let r = s.start;
        self.last_baseline = r.last_baseline;
        self.last_descent = r.last_descent;
        self.last_reference = r.last_reference;
        self.aki_below = r.aki_below;
        self.ruby_below = r.ruby_below;
        self.pending = r.pending;
        self.grid_next = r.grid_next;
        self.after_table = r.after_table;
    }
    /// Within a split block, the next sub-column when there's one to go to.
    fn can_next_sub(&self) -> bool {
        self.split.is_some_and(|s| s.sub_lines > 0 && s.sub + 1 < s.cfg.n)
    }
    fn split_key(&self) -> Option<SplitKey> {
        self.split.map(|s| (self.fi, self.col, s.para))
    }
    /// The sub-column the split block's text is in, within `col` and above its balanced bottom.
    fn split_rect(&self, col: Rect) -> Rect {
        let Some(s) = self.split else { return col };
        let r = s.cfg.sub_rect(col, s.sub);
        let y1 = self.split_key().and_then(|k| limit_of(&self.split_limits, k)).map_or(col.y1, |b| b.min(col.y1).max(col.y0));
        Rect::new(r.x0, r.y0, r.x1, y1)
    }
    /// Start the current column at the top of the band.
    fn resume(&mut self) {
        // The band's line above is text (or nothing), never a table, so the space after it
        // is waiting even when a table ended the column before.
        self.after_table = false;
        // Only a spanning paragraph can carry ruby room into a new column.
        self.ruby_below = None;
        match self.band.above {
            Some(a) => {
                self.last_baseline = Some(a.baseline);
                self.last_descent = a.descent;
                self.last_reference = a.reference;
                self.aki_below = a.aki_below;
                self.ruby_below = a.ruby_below.map(|room| (self.fi, self.col, room));
                self.pending = a.pending;
                self.grid_next = a.grid_next;
            }
            None => {
                self.last_baseline = None;
                self.aki_below = None;
                self.pending = 0.0;
                self.grid_next = None;
            }
        }
    }
    /// Move on as a paragraph start option (or a break character) asks.
    fn start(&mut self, start: StartParagraph, cols: &[Vec<Rect>], frames: &[FrameSpec], doc: &Document) {
        match start {
            StartParagraph::Anywhere => {}
            StartParagraph::NextColumn => self.next_column(cols),
            StartParagraph::NextFrame => self.next_frame(),
            StartParagraph::NextPage => self.next_page(frames, doc, None),
            StartParagraph::NextOddPage => self.next_page(frames, doc, Some(true)),
            StartParagraph::NextEvenPage => self.next_page(frames, doc, Some(false)),
        }
    }
    /// A start option for a paragraph at the top of a frame: there is nothing to break away from,
    /// but an odd or even page start still has to land on a page of that parity, so a paragraph
    /// at the top of an even page that asks for the next odd page moves on (and vice versa).
    fn start_at_top(&mut self, start: StartParagraph, frames: &[FrameSpec], doc: &Document) {
        let want_odd = match start {
            StartParagraph::NextOddPage => true,
            StartParagraph::NextEvenPage => false,
            _ => return,
        };
        let Some(page) = frames.get(self.fi).and_then(|f| f.page) else { return };
        if (doc.page_number(page) % 2 == 1) != want_odd {
            self.next_page(frames, doc, Some(want_odd));
        }
    }
    /// Move to the next frame on a later page, one with an odd page number (`odd` true) or an
    /// even one (false) when asked. Frames without a page (parent pages) qualify; with no frame
    /// left, the rest of the story is overset.
    fn next_page(&mut self, frames: &[FrameSpec], doc: &Document, odd: Option<bool>) {
        let from = frames.get(self.fi).and_then(|f| f.page);
        let skip = |f: &FrameSpec| f.page.is_some_and(|p| Some(p) == from || odd.is_some_and(|o| (doc.page_number(p) % 2 == 1) != o));
        let mut fi = self.fi.saturating_add(1);
        while frames.get(fi).is_some_and(skip) {
            fi += 1;
        }
        self.next_frame();
        self.fi = fi;
    }
    fn band_key(&self) -> BandKey {
        (self.fi, self.band.para)
    }
    /// The band's tail (the columns from its last column break on), keyed by its paragraph.
    fn tail_key(&self) -> Option<BandKey> {
        self.band.tail.filter(|&(_, c)| self.col >= c).map(|(p, _)| (self.fi, p))
    }
    /// Whether a balancing trial with this key limits the column the cursor is in.
    fn in_band_trial(&self, key: BandKey) -> bool {
        key == self.band_key() || self.tail_key() == Some(key)
    }
    /// The current column of the frame (`col`) limited to the band: below the spanning paragraph
    /// above it and, while balancing, above the trial bottom (Balance Columns limits only the
    /// columns after the band's last column break).
    fn clip(&self, col: Rect) -> Rect {
        let y0 = self.band.above.map_or(col.y0, |a| a.top.max(col.y0).min(col.y1.max(col.y0)));
        let limit = limit_of(&self.limits, self.band_key()).or_else(|| self.tail_key().and_then(|k| limit_of(&self.limits, k)));
        let y1 = limit.filter(|b| !b.is_nan()).map_or(col.y1, |b| b.min(col.y1).max(y0));
        Rect::new(col.x0, y0, col.x1, y1)
    }
    /// Baseline for the next line with leading `lead`, ascent `asc` and first baseline heights
    /// `tops`.
    fn next_baseline(&self, f: &FrameSpec, col: Rect, lead: f64, asc: f64, tops: Tops) -> f64 {
        match self.last_baseline {
            Some(b) => b + lead + self.pending,
            None => col.y0 + first_baseline_offset(f, lead, asc, tops),
        }
    }
    /// How the next line clears a Jump Object wrap: by whole leadings below the line above, or, first
    /// in its column, as at the top of a frame whose top is the wrap bottom.
    fn jump(&self, f: &FrameSpec, lead: f64, asc: f64, tops: Tops) -> Jump {
        match self.last_baseline {
            Some(_) => Jump { top: lead, step: lead },
            None => Jump { top: first_baseline_offset(f, lead, asc, tops), step: 0.0 },
        }
    }
}

/// The highest baseline of a paragraph's line `line_no` that leaves its rule above in the frame
/// (Keep In Frame): the rule keeps its offset from the first line, which moves down for it, as in
/// InDesign. The frame's top counts, not the text area's below the top inset (a vertical
/// frame's right edge, not the text area's inside the right inset). Text on a path has
/// no frame to keep the rule in.
fn kept_rule_baseline(f: &FrameSpec, pp: &ParaProps, line_no: usize) -> f64 {
    let r = &pp.rule_above;
    if line_no > 0 || !r.on || !r.keep_in_frame || f.opts.path.is_some() {
        return f64::NEG_INFINITY;
    }
    // A vertical frame's turned box starts at the text area's right edge: the frame's is the right inset further out.
    let top = f.area.y0 - if f.vertical { f.opts.inset[3] } else { f.opts.inset[0] };
    Some(top + r.weight + r.offset).filter(|y| y.is_finite()).unwrap_or(f64::NEG_INFINITY)
}

/// The frame's first baseline offset below the top of a column, for a line with leading `lead`,
/// ascent `asc` and first baseline heights `tops`.
fn first_baseline_offset(f: &FrameSpec, lead: f64, asc: f64, tops: Tops) -> f64 {
    let off = match f.opts.first_baseline {
        // Vertical frames measure from the ascent.
        FirstBaseline::Ascent | FirstBaseline::EmboxHeight if f.vertical => asc,
        FirstBaseline::CapHeight if f.vertical => asc * 0.72,
        FirstBaseline::XHeight if f.vertical => asc * 0.5,
        FirstBaseline::Ascent => tops.typo_ascent,
        FirstBaseline::CapHeight => tops.cap,
        FirstBaseline::XHeight => tops.xh,
        FirstBaseline::EmboxHeight => tops.em,
        FirstBaseline::Leading => lead,
        FirstBaseline::Fixed => 0.0,
    };
    off.max(f.opts.first_baseline_min)
}

/// A line's tallest typographic ascender, cap height, x height and em box top above its baseline:
/// the first baseline offsets.
#[derive(Clone, Copy, Default)]
struct Tops {
    typo_ascent: f64,
    cap: f64,
    xh: f64,
    em: f64,
}

/// The em box top above the baseline at `size` ([`designcraft_fonts::FontFace::em_box`]).
fn em_box_top(face: &designcraft_fonts::FontFace, size: f64) -> f64 {
    let em = Some(face.em_box().0 / face.upem).filter(|e| e.is_finite()).unwrap_or(0.88);
    em * size
}

/// Em box relative to the baseline (y down), one em tall. A font with an ideographic em box of
/// its own ([`designcraft_fonts::FontFace::ideographic_em_box`]) has it there: its line metrics
/// (`hhea` 1160 and -288 in Noto CJK and Shippori Mincho) have other proportions than its em box
/// (880 and -120), and a line aligned by them sat 0.08 em too high. A font without one is placed
/// by its ascender and descender proportions.
fn cjk_em_box(g: &Glyph) -> (f64, f64) {
    em_box(&g.face, g.face.units_per_em() * g.sy.abs(), g.ascent, g.descent)
}
/// An em box `height` tall relative to the baseline: where `face` declares its ideographic em
/// box, else placed by the `ascent` and `descent` proportions (see [`cjk_em_box`]).
fn em_box(face: &designcraft_fonts::FontFace, height: f64, ascent: f64, descent: f64) -> (f64, f64) {
    let declared = face.ideographic_em_box().map(|b| -b.0 / face.units_per_em() * height).filter(|t| t.is_finite());
    let top = declared.unwrap_or_else(|| -height * ascent / (ascent + descent).max(1e-9));
    (top, top + height)
}
/// The ideographic character face (ICF) box relative to the baseline: the em box of
/// [`cjk_em_box`] inset by the font's own ICF insets (`BASE` `icft`/`icfb`, else 5% of the em).
fn cjk_icf_box(g: &Glyph) -> (f64, f64) {
    let (top, bottom) = cjk_em_box(g);
    let (inset_top, inset_bottom) = icf_insets(&g.face);
    let height = bottom - top;
    (top + inset_top * height, bottom - inset_bottom * height)
}
/// A face's ICF insets from the top and the bottom of its em box, as fractions of the em: the
/// font's own (`BASE` `icft`/`icfb`), else 5 %.
fn icf_insets(face: &designcraft_fonts::FontFace) -> (f64, f64) {
    let (em_top, em_bottom) = face.em_box();
    let (icf_top, icf_bottom) = face.icf_box();
    let em = (em_top - em_bottom).max(1e-9);
    let inset = |v: f64| if v.is_finite() { v.clamp(0.0, 0.5) } else { 0.05 };
    (inset((em_top - icf_top) / em), inset((icf_bottom - em_bottom) / em))
}
/// Em box that character alignment lines up, relative to the baseline (y down) at the glyph's
/// size: the font's `BASE` em box, else 0.88 em above and 0.12 em below the baseline. A font's
/// ascender/descender proportions put a Latin em box's centre too low for this.
fn alignment_em_box(g: &Glyph) -> (f64, f64) {
    let upem = g.face.units_per_em();
    let (top, bottom) = g.face.declared_em_box().unwrap_or((upem * 0.88, upem * -0.12));
    let k = g.sy.abs();
    (-top * k, -bottom * k)
}
/// Upward shift that puts `g`'s em box (or ICF) edge or centre where the reference glyph's is.
fn cjk_alignment_shift(g: &Glyph, reference: &Glyph) -> f64 {
    use designcraft_doc::cjk::CharacterAlignment as A;
    let (t, b) = alignment_em_box(g);
    let (rt, rb) = alignment_em_box(reference);
    match g.character_alignment {
        A::Baseline => 0.0,
        A::EmTop => t - rt,
        A::EmCenter => (t + b - rt - rb) / 2.0,
        A::EmBottom => b - rb,
        A::IcfTop => cjk_icf_box(g).0 - cjk_icf_box(reference).0,
        A::IcfBottom => cjk_icf_box(g).1 - cjk_icf_box(reference).1,
    }
}
/// The point leading measures a line from, relative to its baseline, and the leading model of
/// the line's largest character, which sets both. A list's bullet or number is left out while the
/// line has text of its own: that text also sets the line's leading (see [`line_metrics`]), so a
/// larger label must not set a different reference and move the next line by the difference.
fn cjk_line_reference(line: &[Glyph]) -> (f64, designcraft_doc::cjk::LeadingModel) {
    use designcraft_doc::cjk::LeadingModel as L;
    let text = line.iter().filter(|g| !g.list_label).max_by(|a, b| a.size.total_cmp(&b.size));
    let Some(g) = text.or_else(|| line.iter().max_by(|a, b| a.size.total_cmp(&b.size))) else { return (0.0, L::Roman) };
    (leading_reference(g.leading_model, cjk_em_box(g)), g.leading_model)
}

/// The paragraph mark's em box, which an empty line measures leading from: the face and em box
/// height the mark is shaped with (a composite font's entry, a superscript or subscript at its
/// Advanced Type size; see [`shape::em_face`]) and its leading model.
struct MarkEm {
    face: std::sync::Arc<designcraft_fonts::FontFace>,
    height: f64,
    model: designcraft_doc::cjk::LeadingModel,
}

/// [`cjk_line_reference`] of a line of paragraph `pp`. An empty line (an empty paragraph, or the
/// line a trailing forced line break leaves) has no character to measure from: it measures from
/// its paragraph mark's em box under the mark's leading model (`mark`), as in InDesign, so it
/// keeps the leading like any other line instead of moving by the em box's offset from the
/// baseline. In `vertical` text that is the upright em box, as for the upright characters around
/// it. Only the Japanese composers use a leading model.
fn line_reference(line: &[Glyph], mark: &MarkEm, pp: &ParaProps, vertical: bool) -> (f64, designcraft_doc::cjk::LeadingModel) {
    use designcraft_doc::cjk::LeadingModel as L;
    if !line.is_empty() {
        return cjk_line_reference(line);
    }
    if !pp.composer.japanese() || mark.model == L::Roman {
        return (0.0, L::Roman);
    }
    // Placed by the proportions the shaper gives the glyphs: upright ones fill the em box.
    let (ascent, descent) = if vertical {
        let (top, bottom) = mark.face.em_box();
        (top, -bottom)
    } else {
        (mark.face.ascent, mark.face.descent)
    };
    (leading_reference(mark.model, em_box(&mark.face, mark.height, ascent, descent)), mark.model)
}

/// Where `model` measures leading from, for an em box at `top..bottom` from the baseline.
fn leading_reference(model: designcraft_doc::cjk::LeadingModel, (top, bottom): (f64, f64)) -> f64 {
    use designcraft_doc::cjk::LeadingModel as L;
    match model {
        L::Roman => 0.0,
        // "Space below" measures from the em box top (Em Box Top/Right), "space above" from its
        // bottom (Em Box Bottom/Left).
        L::AkiBelow => top,
        L::AkiAbove => bottom,
        L::Center | L::CenterDown => (top + bottom) / 2.0,
    }
}

/// One `line_metrics` call: the line, the paragraph's glyphs, the line's first glyph index, the
/// paragraph's base leading and size, the fonts, its character settings, the runs, and whether the
/// frame is vertical (Ruby Adjusts Leading is for horizontal text only).
struct LineMetricsInput<'a, 'font> {
    line: &'a [Glyph],
    all: &'a [Glyph],
    s: usize,
    base_leading: f64,
    base_size: f64,
    db: &'a ScopedFonts<'font>,
    base: &'a designcraft_doc::CharProps,
    styles: &'a [RunStyle],
    vertical: bool,
}

fn line_metrics(m: LineMetricsInput<'_, '_>) -> RubyLeading {
    let LineMetricsInput { line, all, s, base_leading, base_size, db, base, styles, vertical } = m;
    let src: &[Glyph] = if line.is_empty() { all.get(s..(s + 1).min(all.len())).unwrap_or(&[]) } else { line };
    let face = || db.face(&base.font_family, &base.font_style);
    if src.is_empty() {
        let face = face();
        let k = base_size / face.upem;
        let tops = Tops { typo_ascent: face.typo_ascent * k, cap: face.cap_height * k, xh: face.x_height * k, em: em_box_top(&face, base_size) };
        return RubyLeading { asc: face.ascent * k, tops, desc: face.descent * k, lead: base_leading, below: 0.0, above: 0.0 };
    }
    let mut asc: f64 = 0.0;
    let mut tops = Tops::default();
    let mut desc: f64 = 0.0;
    let mut lead: f64 = 0.0;
    let reference = src.iter().max_by(|a, b| a.size.total_cmp(&b.size));
    let mut own_text = false;
    for g in src {
        let align = reference.map_or(0.0, |r| cjk_alignment_shift(g, r));
        let shift = g.shift + align;
        let up = shift.max(0.0);
        asc = asc.max(g.ascent + up);
        // A list's bullet or number doesn't raise the Ascent offset or set the leading: only the
        // line's own text does. Labels still contribute to the line's height (ascent, cap,
        // x-height and descent), so keep those maxima outside this block.
        if !g.list_label {
            own_text = true;
            // The first baseline offsets do not rise with a raised run, nor with the lift of
            // superscript (measured in InDesign, with fixed and auto leading); the CJK alignment
            // shift counts as before.
            let first_up = align.max(0.0);
            tops.typo_ascent = tops.typo_ascent.max(g.typo_ascent + first_up);
            // The em box sits at the unshifted baseline: a baseline shift moves only the drawn glyphs.
            tops.em = tops.em.max(em_box_top(&g.face, g.size) + align.max(0.0));
            lead = lead.max(g.leading);
        }
        // The Cap Height and x Height offsets still rise with a raised run (only the Ascent offset
        // was measured).
        tops.cap = tops.cap.max(g.cap + up);
        tops.xh = tops.xh.max(g.xh + up);
        desc = desc.max(g.descent - shift.min(0.0));
    }
    if !own_text {
        // Only a label (an empty list paragraph, or a bulleted paragraph whose text is entirely
        // drop cap): as an empty paragraph, with the paragraph's base leading.
        let face = face();
        tops.typo_ascent = face.typo_ascent * base_size / face.upem;
        tops.em = em_box_top(&face, base_size);
        lead = base_leading;
    }
    ruby_leading(src, styles, vertical, asc, tops, desc, lead)
}

/// A line's metrics after the Ruby Adjusts Leading growth: the ascent, descent, first-baseline
/// heights and ordinary leading, plus ruby room above and below the parent. Above belongs to
/// this line's incoming gap; below belongs to the following line's incoming gap.
struct RubyLeading {
    asc: f64,
    tops: Tops,
    desc: f64,
    lead: f64,
    below: f64,
    above: f64,
}

/// Ruby Adjusts Leading: the line grows by the room its ruby needs, above and/or below the parent, so
/// the ruby no longer runs into the line beside it. Vertical ruby is placed along the frame's across
/// axis, so this leading rule belongs to horizontal text (as in the plan).
fn ruby_leading(src: &[Glyph], styles: &[RunStyle], vertical: bool, asc: f64, tops: Tops, desc: f64, lead: f64) -> RubyLeading {
    let (mut asc, mut desc, mut tops) = (asc, desc, tops);
    let mut below_room = 0.0;
    let mut above_room = 0.0;
    if !vertical {
        let (mut above, mut below) = (0.0_f64, 0.0_f64);
        for g in src {
            let Some(st) = styles.get(g.style as usize) else { continue };
            if let Some(spec) = st.ruby_spec.as_ref().filter(|s| s.adjust_leading) {
                let (a, b) = spec.leading_extent(g.size);
                above = above.max(a);
                below = below.max(b);
            }
        }
        let grow_asc = (above - asc).max(0.0);
        let grow_desc = (below - desc).max(0.0);
        asc += grow_asc;
        desc += grow_desc;
        // The Ascent first baseline sits at the tallest typographic ascender; above ruby now
        // reaches higher, so the first baseline has to move down with it (the other first-baseline
        // kinds keep their own heights).
        if grow_asc > 0.0 {
            tops.typo_ascent = tops.typo_ascent.max(asc);
        }
        // Keep both additions separate from ordinary leading so neither leaks to the wrong gap.
        above_room = grow_asc;
        below_room = grow_desc;
    }
    RubyLeading { asc, tops, desc, lead, below: below_room, above: above_room }
}

/// How a line clears Jump Object wraps. The line occupies `[baseline − top, baseline]` (its leading,
/// or its first baseline offset at the top of a column) and must not overlap the wrap; it may hang its
/// descenders into the wrap. Below a wrap it moves down from its place in whole `step`s until it clears
/// the wrap bottom (`step` 0: its top lands on the wrap bottom).
#[derive(Clone, Copy, Debug)]
struct Jump {
    top: f64,
    step: f64,
}

/// Slack for float error when a line is tested against a Jump Object wrap's edges.
const JUMP_EPS: f64 = 1e-6;

/// The first baseline at or below `baseline` where a line with ascent `asc` has free segments in
/// `col`, from its top to its baseline, one of which `holds` the line (its first word fits), and
/// the segments from that one on (see [`free_slots`], never empty); None if there are none above
/// the column bottom. `size` and `rest` set the narrowest segment (see [`free_slots`]);
/// `line_start` is the story byte the line starts at (see [`Exclusion::wraps_line`]).
///
/// A line under a Jump Object wrap moves below it as `jump` says. Around a rectangular wrap the
/// free space only grows where one in the line's band ends: the search jumps from one such bottom
/// edge to the next, and a line that clears a wrap has its top exactly on the wrap's bottom. A
/// contour's width changes within its box, and a shaped frame's along its outline, so beside one
/// the search moves down 1 pt at a time.
#[allow(clippy::too_many_arguments)]
fn wrap_slot(
    f: &FrameSpec,
    col: Rect,
    outline_top: f64,
    baseline: f64,
    asc: f64,
    desc: f64,
    jump: Jump,
    size: f64,
    rest: f64,
    rtl: bool,
    line_start: usize,
    holds: &dyn Fn(&(f64, f64)) -> bool,
) -> Option<(f64, Vec<(f64, f64)>)> {
    let top = jump.top.max(0.0);
    let mut b = baseline;
    // Each step passes at least one wrap; the cap bounds hostile geometry.
    for _ in 0..4000 {
        let jumped = f
            .exclusions
            .iter()
            .filter(|e| e.mode == WrapMode::JumpObject && e.wraps_line(line_start))
            .map(|e| e.rect)
            .filter(|r| r.x0 < col.x1 && r.x1 > col.x0 && b > r.y0 + JUMP_EPS && b - top < r.y1 - JUMP_EPS)
            .fold(f64::NEG_INFINITY, |m, r| m.max(r.y1));
        b = if jumped > f64::NEG_INFINITY {
            if jump.step > 0.0 {
                // Whole steps from the line's own place (at least one step past the line above).
                baseline + ((jumped + top - baseline - JUMP_EPS / 2.0) / jump.step).ceil().max(0.0) * jump.step
            } else {
                jumped + top
            }
        } else {
            // Segments before the first that `holds` the line's first word stay empty.
            let segs: Vec<(f64, f64)> =
                free_slots(f, col, outline_top, b - asc, b, desc, size, rest, rtl, line_start).into_iter().skip_while(|seg| !holds(seg)).collect();
            if !segs.is_empty() {
                return Some((b, segs));
            }
            let (y0, y1) = (b - asc, b);
            let in_band = || {
                f.exclusions
                    .iter()
                    .filter(|e| e.mode != WrapMode::JumpObject && e.wraps_line(line_start))
                    .filter(|e| e.rect.y0 < y1 && e.rect.y1 > y0)
            };
            let edge = in_band().fold(f64::INFINITY, |m, e| m.min(e.rect.y1)) + asc;
            // A contour's or a shaped frame's width changes within the band: 1 pt at a time.
            let next = if f.outline.is_some() || in_band().any(|e| e.contour.is_some()) { edge.min(b + 1.0) } else { edge };
            // No progress (coordinates so large that a point no longer moves the line) or none left.
            if next <= b || !next.is_finite() {
                return None;
            }
            next
        };
        if b.is_nan() || b > col.y1 {
            return None;
        }
    }
    None
}

/// Free segments of `col` in the band `y0..y1` (a line's top to its baseline: descenders may reach
/// into the wrap; a shaped frame's outline holds them too, `desc` below `y1` and, in a horizontal
/// frame, no lower than the text area's bottom), in the order text
/// fills them (left to right, or right to left for right-to-left paragraphs); empty if the band is blocked. A line beside an
/// object that lets text through on both sides has a segment on each side. When an object cuts
/// the column, segments narrower than 1.5 em of `size` are skipped (slivers beside it); a column
/// no object reaches is free however narrow (a one-character frame such as an article's closing
/// tombstone). A shaped frame's outline is held to the same minimum, except by a segment as wide
/// as `rest`, the rest of the paragraph: with nothing left to follow it, it isn't a sliver (a
/// number in a small round frame). `line_start` is the story byte the line starts at (see
/// [`Exclusion::wraps_line`]).
#[allow(clippy::too_many_arguments)]
fn free_slots(
    f: &FrameSpec,
    col: Rect,
    outline_top: f64,
    y0: f64,
    y1: f64,
    desc: f64,
    size: f64,
    rest: f64,
    rtl: bool,
    line_start: usize,
) -> Vec<(f64, f64)> {
    // A shaped frame: the parts of the band its outline covers (a concave one can give several),
    // descenders included: they stay inside the frame. The part of the band above the column
    // band's actual top (`outline_top`, unshifted by wrap-VJ) is not tested, as in a rectangular
    // frame: a Cap Height first line reaches above it. Nor, in a horizontal frame, is the part
    // below the text area's bottom, where a rectangular frame lets the last line's descenders
    // hang; a vertical frame keeps them inside, as it does when the line is fitted.
    let bottom = if f.vertical { f64::INFINITY } else { f.area.y1.max(y1) };
    let mut free = match &f.outline {
        Some(o) => o.intervals(col.x0, col.x1, y0.max(outline_top).min(y1), (y1 + desc.max(0.0)).min(bottom)),
        None => vec![(col.x0, col.x1)],
    };
    let mut cut = false;
    for ex in f.exclusions.iter().filter(|e| e.wraps_line(line_start)) {
        let r = ex.rect;
        let overlaps_band = r.y0 < y1 && r.y1 > y0;
        let blocked = match ex.mode {
            WrapMode::JumpToNextColumn if y1 > r.y0 && r.x0 < col.x1 && r.x1 > col.x0 => return vec![],
            WrapMode::BoundingBox | WrapMode::Contour if overlaps_band => match &ex.contour {
                Some(c) => c.band_spans(y0, y1),
                None => vec![(r.x0, r.x1)],
            },
            _ => Vec::new(),
        };
        for (a, b) in blocked.into_iter().filter(|&(a, b)| a < col.x1 && b > col.x0) {
            cut = true;
            // One-sided wraps also block the column on the other side of the object.
            let text_left = match ex.side {
                WrapSide::LeftSide => Some(true),
                WrapSide::RightSide => Some(false),
                WrapSide::LargestArea => Some(r.x0 - col.x0 >= col.x1 - r.x1),
                WrapSide::BothSides | WrapSide::TowardsSpine | WrapSide::AwayFromSpine => None,
            };
            let (a, b) = match text_left {
                Some(true) => (a, b.max(col.x1)),
                Some(false) => (a.min(col.x0), b),
                None => (a, b),
            };
            let mut next = Vec::with_capacity(free.len() + 1);
            for (fa, fb) in free {
                if b <= fa || a >= fb {
                    next.push((fa, fb));
                    continue;
                }
                if a > fa {
                    next.push((fa, a));
                }
                if b < fb {
                    next.push((b, fb));
                }
            }
            free = next;
        }
    }
    if cut {
        free.retain(|(a, b)| b - a >= size * 1.5);
    } else if f.outline.is_some() {
        free.retain(|(a, b)| b - a >= (size * 1.5).min(rest));
    }
    if rtl {
        free.reverse();
    }
    free
}

/// How wide a segment of a shaped frame's outline must be for the rest of a paragraph, `glyphs`
/// set with indents `ind` (see [`free_slots`]): `floor`, or less when the rest ends before it is
/// that wide. The width is the widest the line gets as the breaker sets it: each cut it weighs,
/// after a glyph, with the mojikumi spacing the line's start takes and the spacing its end takes
/// there ([`mojikumi::edges`]). So a negative advance doesn't give back width the breaker has
/// already met, and a line end that takes space back is measured with it. Spaces the line may
/// break at ([`breaker::is_break_space`]) count only once a glyph follows them: before the
/// paragraph's end or a forced break they hang, taking no room on the line (`hangs` in the
/// breaker's items). After a column, frame or page break the text goes
/// on in the next column or frame, so no line follows in this one.
///
/// `floor` stays for a line with nothing to set (an empty paragraph, the line a trailing forced
/// line break leaves): it has no text that a narrower segment would hold. It stays too for a tab,
/// whose width only the line's layout finds, or a forced line break, after which more lines
/// follow. The glyphs are read only until one of those decides it.
fn rest_width(glyphs: &[Glyph], ind: f64, floor: f64) -> f64 {
    let mut rest = ind + glyphs.first().map_or(0.0, |g| g.moji.start);
    // None until a glyph that doesn't hang is measured.
    let mut widest: Option<f64> = None;
    let mut spaces = 0.0;
    for g in glyphs {
        if widest.is_some_and(|w| w >= floor) || g.ch == '\t' || g.ch == story::RIGHT_INDENT_TAB || g.ch == story::FORCED_LINE_BREAK {
            return floor;
        }
        if story::is_break_char(g.ch) {
            break;
        }
        if breaker::is_break_space(g) {
            spaces += g.adv;
            continue;
        }
        let before = widest.unwrap_or(rest);
        rest += spaces + g.adv;
        spaces = 0.0;
        widest = Some(before.max(rest + g.moji.end));
    }
    widest.map_or(floor, |w| w.min(floor))
}

/// Line slots for the breaker: the free segments of each line from baseline `first` down, `lead`
/// apart, for lines with `band` (ascent, descent); `carry` holds segments left on the line above
/// (they come first). `rest` is how wide a segment of a shaped frame must be ([`rest_width`]).
#[allow(clippy::too_many_arguments)]
fn estimate_slots(
    f: &FrameSpec,
    col: Rect,
    outline_top: f64,
    first: f64,
    jump: Jump,
    lead: f64,
    size: f64,
    band: (f64, f64),
    glyphs: &[Glyph],
    rest: f64,
    rtl: bool,
    carry: &[(f64, f64)],
) -> Vec<(f64, f64)> {
    if f.exclusions.is_empty() && f.outline.is_none() {
        return vec![];
    }
    // Rough upper bound on lines: total advance / column width × 2.
    let total: f64 = glyphs.iter().map(|g| g.adv).sum();
    let n = ((total / (col.width().max(10.0) * 0.5)).ceil() as usize + 2).min(2000);
    let mut v = Vec::with_capacity(n + carry.len());
    v.extend_from_slice(carry);
    let mut b = first;
    let mut jump = jump;
    // Own-story anchored objects whose anchor is in these lines wrap only the lines after it: the
    // rest is broken again once that line is set.
    let line_start = glyphs.first().map_or(0, |g| g.byte);
    while v.len() < n + carry.len() {
        let slots = match wrap_slot(f, col, outline_top, b, band.0, band.1, jump, size, rest, rtl, line_start, &|_| true) {
            Some((nb, s)) => {
                b = nb;
                s
            }
            None => {
                b = b.max(col.y1);
                vec![(col.x0, col.x1)]
            }
        };
        v.extend(slots);
        b += lead;
        jump = Jump { top: lead, step: lead };
    }
    v
}

/// How far a line's word spacing falls outside `[min, max]` (ratios of the space width): 0 inside,
/// then 1–3 for up to 10%, 25% and beyond.
pub fn hj_severity(ratio: f64, min: f64, max: f64) -> u8 {
    let r = if ratio > max + 1e-6 {
        ratio / max.max(1e-6)
    } else if ratio < min - 1e-6 {
        min / ratio.max(1e-6)
    } else {
        return 0;
    };
    if r < 1.1 {
        1
    } else if r < 1.25 {
        2
    } else {
        3
    }
}

/// The explicit tab stop a tab that starts `abs` from the tab origin reaches: the first past it
/// (none: the left indent or the next default stop, left aligned).
///
/// The left indent is a left stop of its own: in a hanging indent, the tab after a bullet or
/// number reaches it unless an explicit stop comes first.
fn tab_stop(tabs: &[designcraft_doc::TabStop], left_indent: f64, abs: f64) -> Option<&designcraft_doc::TabStop> {
    let indent_ahead = left_indent > abs + 0.01;
    tabs.iter().find(|t| t.position > abs + 0.01).filter(|t| !indent_ahead || t.position <= left_indent)
}

/// Advance of a tab that starts `abs` from the tab origin and is followed by `after`, and the
/// explicit tab stop it reaches ([`tab_stop`]). Right, centre and character alignment look at the
/// text up to the next tab or forced break.
fn tab_advance<'a>(tabs: &'a [designcraft_doc::TabStop], left_indent: f64, abs: f64, after: &[Glyph]) -> (f64, Option<&'a designcraft_doc::TabStop>) {
    let indent_ahead = left_indent > abs + 0.01;
    let stop = tab_stop(tabs, left_indent, abs);
    let (pos, align) = match stop {
        Some(t) => (t.position, t.align),
        None if indent_ahead => (left_indent, TabAlign::Left),
        None => (((abs / DEFAULT_TAB).floor() + 1.0) * DEFAULT_TAB, TabAlign::Left),
    };
    let seg = after.iter().take_while(|g| g.ch != '\t' && !breaker::is_forced(g.ch));
    let gap = pos - abs;
    let w = match align {
        TabAlign::Left => gap,
        TabAlign::Right => gap - seg.map(|g| g.adv).sum::<f64>(),
        TabAlign::Center => gap - seg.map(|g| g.adv).sum::<f64>() / 2.0,
        TabAlign::Char => {
            let ch = stop.and_then(|t| t.align_on.chars().next()).unwrap_or('.');
            gap - seg.take_while(|g| g.ch != ch).map(|g| g.adv).sum::<f64>()
        }
    };
    (w.max(0.0), stop)
}

/// Geometry needed to measure tabs on a line with hanging edge glyphs.
struct TabMeasure {
    x0: f64,
    x1: f64,
    tab_origin: f64,
    hl: f64,
    optical_right: f64,
    cjk_right: f64,
    regular_hang: bool,
}

/// Does paragraph `pp` with text `text`, in a table cell on a left page or not (`left_page`), line
/// up on a tab stop without a tab of its own? It has text and no tab (nor a right indent tab), and
/// it is left to right. Its first line is set flush left on this page (another alignment, such as
/// centred, overrides the stop): it is left aligned, spine-relative alignment that resolves to
/// left, or left justified or justified with a last line flush left, which a line with a character
/// tab is set like. The stop a tab at the start of its first line reaches ([`tab_stop`], from its
/// left and first-line indents) aligns on a character. The caller also leaves out a paragraph with
/// a list label or a drop cap.
fn aligns_on_cell_tab(pp: &ParaProps, text: &str, left_page: bool) -> bool {
    !text.is_empty()
        && !text.contains(['\t', story::RIGHT_INDENT_TAB])
        && unjustified_alignment(page_alignment(pp.align, left_page)) == Align::Left
        && pp.direction != designcraft_doc::TextDirection::RightToLeft
        && tab_stop(&pp.tabs, pp.left_indent, pp.left_indent + pp.first_line_indent).is_some_and(|t| t.align == TabAlign::Char)
}

/// Does the first word of a table cell's paragraph (its `glyphs` up to the first space or break
/// the breaker may take) fit on its first line, in a column `width` wide, once a tab at its start
/// has lined it up on its stop ([`aligns_on_cell_tab`])? One that doesn't would leave the tab on a
/// line of its own and push the number to the next.
fn cell_tab_fits(pp: &ParaProps, glyphs: &[Glyph], width: f64) -> bool {
    let start = pp.left_indent + pp.first_line_indent;
    let measure = (width - start - pp.right_indent).max(1.0);
    let tab = tab_advance(&pp.tabs, pp.left_indent, start, glyphs).0;
    let breaks = |g: &&Glyph| (g.is_space() && !g.no_break && g.break_after != Some(false)) || breaker::is_forced(g.ch);
    let word: f64 = glyphs.iter().take_while(|g| !breaks(g)).map(|g| g.adv).sum();
    tab + word <= measure + 0.01
}

/// Put the tab that lines a table cell's paragraph up on its stop ([`aligns_on_cell_tab`]) before
/// its glyphs. It only moves the text along the line, so it is set in the font, size and character
/// style of the first character shown after it (hidden conditional text is passed over), as a tab
/// typed in that character's formatting would be. The line's height and first baseline stay the
/// text's, and the tab is underlined or struck through only when the text is. A paragraph whose
/// text is all hidden gets no tab.
fn prepend_cell_tab(
    db: &ScopedFonts<'_>,
    glyphs: &mut Vec<Glyph>,
    at: usize,
    base: &designcraft_doc::CharProps,
    env: shape::TypeEnv,
    table: &mut StyleTable<'_>,
) {
    let Some(next) = glyphs.iter().find(|g| g.ch != shape::HIDDEN) else { return };
    let (face, gid) = (next.face, next.face.glyph_for(' '));
    let scale = (next.sx, next.sy, next.space, next.style, next.character_alignment, next.leading_model);
    let height = (next.size, next.ascent, next.typo_ascent, next.descent, next.leading, next.cap, next.xh, next.shift);
    let n = prepend_label(db, glyphs, "\t", at, base, env, table);
    for g in glyphs.iter_mut().take(n) {
        (g.face, g.gid) = (face, gid);
        (g.sx, g.sy, g.space, g.style, g.character_alignment, g.leading_model) = scale;
        (g.size, g.ascent, g.typo_ascent, g.descent, g.leading, g.cap, g.xh, g.shift) = height;
    }
}

/// Measure tabs left to right while preserving their stops across hanging margins.
fn layout_tabs(line: &mut [Glyph], pp: &ParaProps, geometry: TabMeasure) -> (Vec<(usize, String)>, Option<(usize, bool)>) {
    let TabMeasure { x0, x1, tab_origin, hl, optical_right, cjk_right, regular_hang } = geometry;
    let measure = x1 - x0;
    let mut x = -hl;
    let mut i = 0;
    let mut leaders: Vec<(usize, String)> = Vec::new();
    // The line's last tab and whether it is a left tab (only text after a left tab justifies).
    let mut last_tab: Option<(usize, bool)> = None;
    while i < line.len() {
        if line[i].ch == '\t' {
            let (w, stop) = tab_advance(&pp.tabs, pp.left_indent, x0 + x - tab_origin, line.get(i + 1..).unwrap_or_default());
            if let Some(t) = stop
                && !t.leader.is_empty()
            {
                leaders.push((i, t.leader.clone()));
            }
            line[i].adv = w;
            // A default tab stop is a left tab.
            last_tab = Some((i, stop.as_ref().is_none_or(|t| t.align == TabAlign::Left)));
        } else if line[i].ch == story::RIGHT_INDENT_TAB {
            // Use the first stop past the right margin, or the last stop at/before it.
            // Choose the stop before checking its leader: an empty leader takes precedence too.
            let right = x1 - tab_origin;
            let stop = pp
                .tabs
                .iter()
                .filter(|t| t.position > right)
                .min_by(|a, b| a.position.total_cmp(&b.position))
                .or_else(|| pp.tabs.iter().filter(|t| t.position <= right).max_by(|a, b| a.position.total_cmp(&b.position)));
            if let Some(t) = stop.filter(|t| !t.leader.is_empty()) {
                leaders.push((i, t.leader.clone()));
            }
            let rest: f64 = line[i + 1..].iter().map(|g| g.adv).sum();
            let hr = if regular_hang { optical_right } else { optical_right.max(cjk_right) };
            line[i].adv = (measure + hr - x - rest).max(0.0);
            last_tab = Some((i, false));
        }
        x += line[i].adv;
        i += 1;
    }
    (leaders, last_tab)
}

/// How a line of a paragraph aligned `align` (resolved for its page) is set when it isn't
/// justified: a justified paragraph's line by its last-line alignment. Justify All Lines has no
/// last-line alignment of its own, so a line it leaves unjustified starts at the left edge.
fn unjustified_alignment(align: Align) -> Align {
    match align {
        Align::LeftJustified | Align::FullyJustified => Align::Left,
        Align::CenterJustified => Align::Center,
        Align::RightJustified => Align::Right,
        a => a,
    }
}

/// Resolve spine-relative alignment to a physical edge for this page.
fn page_alignment(align: Align, left_page: bool) -> Align {
    match align {
        Align::TowardsSpine => {
            if left_page {
                Align::Right
            } else {
                Align::Left
            }
        }
        Align::AwayFromSpine => {
            if left_page {
                Align::Left
            } else {
                Align::Right
            }
        }
        a => a,
    }
}

/// Allocate justified Arabic elongation before distributing the remaining space.
fn allocate_kashidas(line: &[Glyph], add: &mut [f64], pp: &ParaProps, seg: usize, extra: &mut f64) -> Vec<(usize, f64)> {
    // Not World-Ready, Arabic letters stand unjoined: there are no joins to stretch.
    if !(*extra > 0.0 && pp.is_world_ready() && pp.kashidas && pp.arabic_justification != "DefaultJustification") {
        return Vec::new();
    }
    let points: Vec<usize> = kashida_points(line).into_iter().filter(|&i| i >= seg).collect();
    if points.is_empty() {
        return Vec::new();
    }
    let total = extra.min(points.iter().map(|&i| line[i].size * 1.5).sum());
    let per = total / points.len() as f64;
    *extra -= total;
    let kashidas: Vec<(usize, f64)> = points.into_iter().map(|i| (i, per)).collect();
    for &(i, length) in &kashidas {
        add[i] += length;
    }
    kashidas
}

/// Add stretched tatweel glyphs to the gaps allocated for Arabic elongation.
fn append_kashidas(line: &[Glyph], out: &mut Vec<PlacedGlyph>, kashidas: Vec<(usize, f64)>) {
    for (i, l) in kashidas {
        let first = (0..=i).rev().take_while(|&j| line[j].byte == line[i].byte).last().unwrap_or(i);
        let (g, at) = (&line[i], out[first].x - line[first].dx - l);
        let gid = designcraft_fonts::first_glyph(&g.face, &['\u{0640}']);
        let w = g.face.advance(gid) * g.sx;
        if gid == 0 || w <= 0.0 {
            continue;
        }
        // One tatweel stretched over the gap (overlapping its neighbours a little).
        let k = (l + 0.4) / w;
        out.push(PlacedGlyph {
            gid,
            x: at - 0.2,
            y: -g.shift,
            adv: 0.0,
            sx: g.sx * k,
            len: 0,
            generated_text: None,
            upright: false,
            tcy: None,
            dx: 0.0,
            ..place(g, at)
        });
    }
}

/// Average the actual word-space ratios for H&J highlighting.
fn word_space_ratio(line: &[Glyph], add: &[f64], spaces: &[usize]) -> f64 {
    let mut ratio_sum = 0.0;
    let mut ratio_n = 0usize;
    for &i in spaces {
        let g = &line[i];
        if matches!(g.ch, ' ' | shape::NBSP) && g.space > 0.0 {
            ratio_sum += (g.adv + add[i]) / g.space;
            ratio_n += 1;
        }
    }
    if ratio_n > 0 { ratio_sum / ratio_n as f64 } else { 1.0 }
}

/// Alignment for an unjustified line in `align`, preserving tab stops when `has_tab` is set.
fn last_line_align(align: Align, has_tab: bool, direction: designcraft_doc::TextDirection) -> Align {
    match align {
        Align::LeftJustified => Align::Left,
        Align::CenterJustified => Align::Center,
        Align::RightJustified => Align::Right,
        Align::FullyJustified if !has_tab && direction == designcraft_doc::TextDirection::RightToLeft => Align::Right,
        Align::FullyJustified => Align::Left,
        a => a,
    }
}

/// Where a squeezed last line of `width` sits in a measure that may still be too narrow: the
/// offset from the measure's start and whether it is set from that start though its alignment
/// would put it elsewhere. A centred line hangs out on both sides like one with nothing to
/// squeeze; a right-aligned one, or a centred one that can't hang left, starts at the measure's
/// start.
fn squeezed_placement(measure: f64, width: f64, last_align: Align, hang_left: bool) -> (f64, bool) {
    if last_align == Align::Center && hang_left {
        return (((measure - width) / 2.0).min(0.0), false);
    }
    (0.0, width > measure && matches!(last_align, Align::Center | Align::Right))
}

/// Position glyphs `s..e` within `[x0, x1]`; returns (glyphs, end x, word-space ratio, whether the
/// line is set from the start of its measure though its alignment would put it elsewhere).
///
/// Justified lines distribute the difference to the measure in priority order: word spaces up to
/// their limit, then letter spacing, then glyph scaling, and anything left over to the word spaces
/// (an H&J violation). With optical margin alignment, edge punctuation hangs outside `[x0, x1]`.
#[allow(clippy::too_many_arguments)]
fn layout_line(
    glyphs: &[Glyph],
    s: usize,
    e: usize,
    hyphen: bool,
    x0: f64,
    x1: f64,
    tab_origin: f64,
    pp: &ParaProps,
    sp: &Spacing,
    last: bool,
    forced_mid: bool,
    left_page: bool,
    hang_left: bool,
    bidi_info: &unicode_bidi::BidiInfo<'_>,
) -> (Vec<PlacedGlyph>, f64, f64, bool) {
    let mut line: Vec<Glyph> = glyphs[s..e.max(s)].to_vec();
    mojikumi::edges(&mut line);
    let reference = line.iter().max_by(|a, b| a.size.total_cmp(&b.size)).cloned();
    if let Some(reference) = reference {
        for g in &mut line {
            g.shift += cjk_alignment_shift(g, &reference);
        }
    }
    // No hyphen after a word of an Indian script (its last letter before any soft hyphens).
    let marked = line.iter().rev().find(|g| g.ch != shape::SOFT_HYPHEN).is_none_or(|g| !shape::breaks_without_hyphen(g));
    if hyphen
        && marked
        && let Some(g) = line.last()
    {
        let h = shape::hyphen_after(g);
        line.push(h);
    }
    let measure = x1 - x0;
    // Optical margin alignment and hanging punctuation: the glyphs at the line's edges hang
    // outside the measure. A tab at an edge hangs nothing.
    let is_tab = |g: &Glyph| g.ch == '\t' || g.ch == story::RIGHT_INDENT_TAB;
    let at_edge = |g: &&Glyph| is_tab(g) || (g.adv > 0.0 && !g.is_space());
    let first = line.iter().find(at_edge);
    let lastg = line.iter().rev().find(at_edge);
    let hl = first.map_or(0.0, |g| breaker::hang_left(g, sp));
    let optical_right = lastg.map_or(0.0, |g| breaker::hang_right(g, sp));
    let cjk_right = lastg.map_or(0.0, |g| g.cjk_hang);
    let track_last = lastg.map_or(0.0, |g| g.track_hang);
    let regular_hang = pp.kinsoku_hang == designcraft_doc::cjk::KinsokuHang::Regular;
    let tab_measure = TabMeasure { x0, x1, tab_origin, hl, optical_right, cjk_right, regular_hang };
    let (leaders, last_tab) = layout_tabs(&mut line, pp, tab_measure);
    // Justification adjusts only the text after the last tab (InDesign keeps tab stops aligned);
    // a line whose last tab is a right, centre, character or right-indent tab is not justified.
    let seg = last_tab.map_or(0, |(i, _)| i + 1);
    let seg_justifies = last_tab.is_none_or(|(_, left)| left);
    let align = page_alignment(pp.align, left_page);
    let justify_this = align.is_justified() && (!last || align == Align::FullyJustified || forced_mid) && seg_justifies;
    // The measure grows by the hang of the edge glyphs.
    let (mut x0, mut measure) = (x0, measure);
    // The tracking after the last glyph hangs only as far as the line would otherwise overflow
    // (counting the room the left hang adds), so it decides whether the line fits and does not
    // move aligned lines that already do. A justified line shrinks flush to the measure instead.
    let overflow = (line.iter().map(|g| g.adv).sum::<f64>() - (measure + hl)).max(0.0);
    let track_right = if justify_this { 0.0 } else { track_last.min(overflow) };
    if sp.optical || pp.kinsoku_hang != designcraft_doc::cjk::KinsokuHang::None || track_right > 0.0 {
        let cjk_right = if regular_hang { cjk_right.min((line.iter().map(|g| g.adv).sum::<f64>() - measure).max(0.0)) } else { cjk_right };
        let hr = optical_right.max(cjk_right).max(track_right);
        x0 -= hl;
        measure += hl + hr;
    }
    let natural: f64 = line.iter().map(|g| g.adv).sum();
    let mut extra = measure - natural;
    // Spaces inside a jidori run keep the run's fitted width, as in the breaker.
    let spaces: Vec<usize> = line.iter().enumerate().skip(seg).filter(|(_, g)| g.is_justify_space() && !g.locked_advance).map(|(i, _)| i).collect();
    // How a line that isn't justified aligns: a justified paragraph's last line by its last-line
    // alignment. Justify All Lines has no last-line alignment of its own (its last line is
    // justified too), so a line it leaves unjustified starts at the right edge in a right-to-left
    // paragraph without a tab, and at the left edge otherwise (a line with a tab keeps its tab
    // stops, in either direction).
    let last_align = last_line_align(align, last_tab.is_some(), pp.direction);
    // A justified paragraph's last line may have been composed with shrunk spaces: shrink it too.
    let squeeze_last = !justify_this
        && seg_justifies
        && extra < 0.0
        && (align.is_justified() || line.iter().any(|g| g.moji.shrink > 0.0 || mojikumi::start_elastic(g, false, true)[1] > 0.0));
    // Extra advance per glyph (word spaces and letter gaps) and horizontal scale per glyph.
    let mut add = vec![0.0; line.len()];
    let mut scale = vec![1.0; line.len()];
    let mut offset = 0.0;
    let mut pinned = false;
    // Kashidas: in justified Arabic, the joins of words take the extra length first.
    let kashidas = if justify_this { allocate_kashidas(&line, &mut add, pp, seg, &mut extra) } else { Vec::new() };
    if (justify_this || squeeze_last) && (extra >= 0.0 || !sp.push_out_only()) {
        extra = mojikumi::distribute(line.get_mut(seg..).unwrap_or_default(), extra, add.get_mut(seg..).unwrap_or_default());
    }
    if (justify_this || squeeze_last) && !spaces.is_empty() {
        let rebased: Vec<usize> = spaces.iter().map(|&i| i - seg).collect();
        let (seg_line, seg_add, seg_scale) =
            (line.get(seg..).unwrap_or(&[]), add.get_mut(seg..).unwrap_or(&mut []), scale.get_mut(seg..).unwrap_or(&mut []));
        distribute(seg_line, &rebased, extra, sp, seg_add, seg_scale);
        if squeeze_last {
            let width: f64 = line.iter().zip(&add).zip(&scale).map(|((g, a), k)| g.adv * k + a).sum();
            (offset, pinned) = squeezed_placement(measure, width, last_align, hang_left);
        }
    } else if justify_this && spaces.is_empty() && line.len() > seg + 1 && !last && extra < 0.0 {
        // An overfull single word shrinks only as far as the minimum letter spacing and glyph scaling allow.
        let (seg_line, seg_add, seg_scale) =
            (line.get(seg..).unwrap_or(&[]), add.get_mut(seg..).unwrap_or(&mut []), scale.get_mut(seg..).unwrap_or(&mut []));
        distribute(seg_line, &[], extra, sp, seg_add, seg_scale);
    } else if justify_this && spaces.is_empty() && line.len() > seg + 1 && !last {
        // Single word: Single Word Justification.
        match pp.single_word_justify {
            Align::FullyJustified => {
                let gaps: Vec<_> = line
                    .iter()
                    .enumerate()
                    .take(line.len() - 1)
                    .skip(seg)
                    .filter(|(i, g)| !g.moji.active && (!g.locked_advance || g.break_after != Some(false)) && !inside_tcy_group(&line, *i))
                    .map(|(i, _)| i)
                    .collect();
                if !gaps.is_empty() {
                    let per = extra / gaps.len() as f64;
                    for i in gaps {
                        add[i] += per;
                    }
                }
            }
            // After a tab the word moves by widening the tab, so text before it stays put.
            Align::Center | Align::Right => {
                let shift = if pp.single_word_justify == Align::Center { extra / 2.0 } else { extra };
                match seg.checked_sub(1).and_then(|t| add.get_mut(t)) {
                    Some(tab) => *tab += shift,
                    None => offset = shift,
                }
            }
            _ => {}
        }
    } else {
        offset = match last_align {
            Align::Center => extra / 2.0,
            Align::Right => extra,
            _ => 0.0,
        };
        // An overfull ragged line is not shifted left of the slot, except a centred one: InDesign
        // centres it, hanging out on both sides.
        if offset < 0.0 && !(last_align == Align::Center && hang_left) {
            offset = 0.0;
            pinned = true;
        }
    }
    let ratio = word_space_ratio(&line, &add, &spaces);
    let mut out = Vec::with_capacity(line.len());
    let mut x = x0 + offset;
    let bidi = bidi_info.has_rtl();
    let mut pens = Vec::with_capacity(if bidi { line.len() } else { 0 });
    // The tracking each placed advance carries, scaled with it.
    let mut tracks = Vec::with_capacity(if bidi { line.len() } else { 0 });
    for (i, g) in line.iter().enumerate() {
        if bidi {
            pens.push(x);
            tracks.push(g.track * scale[i]);
        }
        let mut p = place(g, x);
        if scale[i] != 1.0 {
            p.sx *= scale[i];
            p.x = x + g.dx * scale[i];
            p.dx = g.dx * scale[i];
            p.adv *= scale[i];
        }
        p.adv += add[i];
        if let Some((_, l)) = kashidas.iter().find(|k| line[k.0].byte == g.byte) {
            // Move the whole cluster, including its attached marks, past the elongation.
            p.x += l;
        }
        x += p.adv;
        if let Some((_, l)) = kashidas.iter().find(|k| k.0 == i) {
            // The glyph keeps its own width; the gap before it is the tatweel's.
            p.adv -= l;
        }
        out.push(p);
    }
    if bidi {
        pens.push(x);
        reorder_visual(&line, &mut out, &pens, &tracks, x0 + offset, bidi_info);
    }
    for (i, leader) in &leaders {
        if let Some((g, p)) = line.get(*i).zip(out.get(*i)) {
            tab_leader(g, leader, p.x, p.adv, tab_origin, &mut out);
        }
    }
    append_kashidas(&line, &mut out, kashidas);
    (out, x, ratio, pinned)
}

/// Whether the paragraph's lines run right to left: a World-Ready right-to-left paragraph. A
/// paragraph that isn't World-Ready sets its lines left to right whatever its direction, as
/// InDesign's Paragraph Composer does, so its start edge (first-line indent, drop cap, list label)
/// is the left one and beside an object the left segment fills first.
fn lines_rtl(pp: &designcraft_doc::ParaProps) -> bool {
    pp.is_world_ready() && pp.direction == designcraft_doc::TextDirection::RightToLeft
}

/// The paragraph's base bidi level ([`lines_rtl`]).
fn bidi_level(pp: &designcraft_doc::ParaProps) -> unicode_bidi::Level {
    if lines_rtl(pp) { unicode_bidi::Level::rtl() } else { unicode_bidi::Level::ltr() }
}

/// The paragraph's bidi input ([`bidi::paragraph_text`]), with its mirrored characters resolved
/// at their levels. Not World-Ready, the line runs left to right in text order whatever the script:
/// every glyph is set left to right and bidi controls in the text don't reorder it.
fn paragraph_bidi(glyphs: &mut [Glyph], source: &str, pp: &designcraft_doc::ParaProps) -> String {
    if !pp.is_world_ready() {
        glyphs.iter_mut().for_each(|g| g.character_direction = designcraft_doc::arabic::CharacterDirection::LeftToRight);
    }
    let text = bidi::paragraph_text(glyphs, source, pp.is_world_ready());
    bidi::resolve_mirroring(glyphs, &unicode_bidi::BidiInfo::new(&text, Some(bidi_level(pp))));
    text
}

/// Arabic combining marks, which sit on a letter and never take part in a join.
fn is_arabic_mark(c: char) -> bool {
    matches!(c as u32, 0x064B..=0x065F | 0x0670)
}

/// Letters whose initial and medial forms are a tooth (ب ت ث ن ي ئ).
fn is_tooth(c: char) -> bool {
    matches!(c as u32, 0x0626 | 0x0628 | 0x062A | 0x062B | 0x0646 | 0x064A)
}

/// How well Arabic typography takes a kashida at the join of `g` and `n`, from 0 (best) to 4, or
/// `None` where one must not go. `prev` is the letter before `g` and `next` the one after `n`.
fn kashida_rank(prev: Option<char>, g: char, n: char, next: Option<char>) -> Option<u8> {
    let medial = prev.is_some_and(joins_next);
    let last = !(joins_next(n) && next.is_some_and(joins_prev));
    let forbidden = n == '\u{0648}'
        || (last && matches!(n as u32, 0x0649 | 0x064A | 0x0646))
        || (is_tooth(g) && matches!(n as u32, 0x0631 | 0x0632 | 0x0635 | 0x0636 | 0x0639 | 0x063A | 0x0641 | 0x0642))
        || g == '\u{0643}'
        || (g == '\u{0644}' && (!medial || matches!(n as u32, 0x0644 | 0x062F)));
    if forbidden {
        return None;
    }
    Some(match n as u32 {
        0x0629 | 0x0647 if last => 0,
        0x0627 if last => 1,
        0x0631 | 0x0632 => 2,
        _ if !last && is_tooth(g) && is_tooth(n) => 3,
        _ => 4,
    })
}

/// Where kashidas go on a line: one join per word, the best by [`kashida_rank`] and the later in
/// the word among equals (indices of the glyph before the join).
fn kashida_points(line: &[Glyph]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut best: Option<(u8, usize)> = None;
    for (i, g) in line.iter().enumerate() {
        if g.is_space() || g.ch == '\t' || g.ch == story::RIGHT_INDENT_TAB {
            if let Some((_, k)) = best.take() {
                out.push(k);
            }
            continue;
        }
        // Only consider boundaries between complete clusters. Marks with len=0
        // are part of their base cluster, not word boundaries or insertion sites.
        let Some(n) = line.get(i + 1) else { continue };
        if n.byte == g.byte || !g.allow_kashidas || !n.allow_kashidas || !n.safe_tatweel_before {
            continue;
        }
        if g.face.id() != n.face.id() || g.face.glyph_for('\u{0640}') == 0 {
            continue;
        }
        if !joins_next(g.ch) || !joins_prev(n.ch) || (g.ch == '\u{0644}' && matches!(n.ch, '\u{0622}' | '\u{0623}' | '\u{0625}' | '\u{0627}')) {
            continue;
        }
        let letter = |p: &&Glyph, cluster: &Glyph| p.byte != cluster.byte && !is_arabic_mark(p.ch);
        let prev = line.get(..i).and_then(|l| l.iter().rev().find(|p| letter(p, g))).map(|p| p.ch);
        let next = line.get(i + 2..).and_then(|l| l.iter().find(|p| letter(p, n))).map(|p| p.ch);
        let Some(rank) = kashida_rank(prev, g.ch, n.ch, next) else { continue };
        if best.is_none_or(|(r, _)| rank <= r) {
            best = Some((rank, i));
        }
    }
    out.extend(best.map(|b| b.1));
    out
}

/// Bidi: put a laid-out line (glyphs in text order, `pens` their pen positions and then the end
/// position, `tracks` the tracking in their placed advances) into visual order from `start`,
/// cluster by cluster (Unicode Bidirectional Algorithm, rule L2).
fn reorder_visual(line: &[Glyph], out: &mut [PlacedGlyph], pens: &[f64], tracks: &[f64], start: f64, info: &unicode_bidi::BidiInfo<'_>) {
    use unicode_bidi::{BidiInfo, Level};
    // Clusters: runs of glyphs from the same source character.
    let mut units: Vec<std::ops::Range<usize>> = Vec::new();
    for i in 0..line.len() {
        match units.last_mut() {
            Some(u) if line[u.start].bidi_offset == line[i].bidi_offset && line[u.start].byte == line[i].byte => u.end = i + 1,
            _ => units.push(i..i + 1),
        }
    }
    let Some(first) = line.first() else { return };
    let Some(para) = info.paragraphs.iter().find(|p| p.range.contains(&first.bidi_offset)) else { return };
    let end = line.iter().map(|g| g.bidi_end).max().unwrap_or(first.bidi_end).min(para.range.end);
    let resolved = info.reordered_levels(para, first.bidi_offset..end);
    let levels: Vec<Level> = units.iter().map(|u| resolved.get(line[u.start].bidi_offset).copied().unwrap_or(para.level)).collect();
    let order = BidiInfo::reorder_visual(&levels);
    let width = |u: &std::ops::Range<usize>| pens[u.end] - pens[u.start];
    let mut cur = start;
    let mut shifts = vec![0.0; line.len()];
    // The glyph whose advance ends at `cur`: the last one of the cluster drawn there.
    let mut left: Option<usize> = None;
    for &k in &order {
        let u = &units[k];
        let rtl = levels[k].is_rtl();
        // Tracking is space after the character in reading order (#2884): right-to-left, that
        // is at its left. The space leaves the cluster's advance for the advance of whatever is
        // drawn left of it (at the start of the line, nothing), so advances stay end to end.
        let track: f64 = if rtl { u.clone().filter_map(|i| tracks.get(i)).sum() } else { 0.0 };
        if track != 0.0 {
            if let Some(o) = left.and_then(|l| out.get_mut(l)) {
                o.adv += track;
            }
            for i in u.clone() {
                out[i].adv -= tracks.get(i).copied().unwrap_or(0.0);
            }
            cur += track;
        }
        for i in u.clone() {
            shifts[i] = cur - pens[u.start];
            out[i].rtl = rtl;
        }
        cur += width(u) - track;
        left = u.end.checked_sub(1);
    }
    for (p, d) in out.iter_mut().zip(shifts) {
        p.x += d;
    }
}

/// How far past the end of its gap a leader glyph may reach and still be set. InDesign sets the
/// glyph when it overshoots by up to a tenth of a point (measured on Georgia 10 pt dots, dashes and
/// stars with the gap end moved in quarter-point steps: every tolerance from 0.05 to 0.1 matches
/// better than none, and 0.1 matches all 448 gaps; with a hundredth of a point 8 of them differ,
/// 3 of those single dots, so one-glyph leaders take the same tolerance). Measured at 10 pt only.
const LEADER_FIT_TOLERANCE: f64 = 0.1;

/// Fill a tab's gap with repeats of its leader, on a grid shared by all lines (so dots align).
fn tab_leader(tab: &Glyph, leader: &str, x: f64, w: f64, origin: f64, out: &mut Vec<PlacedGlyph>) {
    let glyphs: Vec<(u32, f64)> = leader
        .chars()
        .map(|c| {
            let gid = designcraft_fonts::first_glyph(&tab.face, &[c]);
            (gid, tab.face.advance(gid) * tab.sx)
        })
        .collect();
    let pw: f64 = glyphs.iter().map(|g| g.1).sum();
    if pw <= 0.01 {
        return;
    }
    // The leader's glyphs sit on the grid of whole repeats, and each one is set where it fits the
    // gap: a repeat cut by either end of the gap keeps the glyphs that are inside it.
    let mut at = origin + ((x - origin) / pw).floor() * pw;
    let end = x + w;
    let mut n = 0;
    while at < end && n < 2000 {
        for &(gid, adv) in &glyphs {
            let gx = at;
            at += adv;
            if gx < x - 0.01 || gx + adv > end + LEADER_FIT_TOLERANCE {
                continue;
            }
            out.push(PlacedGlyph {
                // The leader fills a tab, so it belongs to whatever that tab belongs to. Saying
                // `false` for the tab of a list label made the leader claim to be the
                // paragraph's own text while carrying the paragraph-start byte, so a PDF link
                // starting at the first text character swept the leader positions into its
                // rectangle (noted in review).
                list_label: tab.list_label,
                hidden_text: false,
                rendered_char: '\t',
                face: tab.face,
                gid,
                x: gx,
                y: -tab.shift + tab.dy,
                adv: 0.0,
                sx: tab.sx,
                sy: tab.sy,
                style: tab.style,
                byte: tab.byte,
                len: 0,
                generated_text: None,
                visible: true,
                upright: false,
                tcy: None,
                rtl: false,
                dx: 0.0,
            });
        }
        n += 1;
    }
}

/// Whether the gap after glyph `i` is inside a tate-chu-yoko group: its glyphs turn about one
/// centre ([`shape::collapse_tcy`]), so justification adds nothing between them. The gap after
/// the group's last glyph is an ordinary one.
fn inside_tcy_group(line: &[Glyph], i: usize) -> bool {
    line.get(i).is_some_and(|g| g.tcy.is_some()) && line.get(i + 1).is_some_and(|g| g.tcy.is_some())
}

/// Share `extra` points among word spaces, letter gaps and glyph scaling (see [`layout_line`]).
fn distribute(line: &[Glyph], spaces: &[usize], extra: f64, sp: &Spacing, add: &mut [f64], scale: &mut [f64]) {
    let stretch = extra >= 0.0;
    let word: Vec<f64> = spaces
        .iter()
        .map(|&i| {
            let g = &line[i];
            if !g.is_word_space() {
                0.0
            } else if stretch {
                g.space * (sp.word_max - sp.word_desired).max(0.0)
            } else {
                g.space * (sp.word_desired - sp.word_min).max(0.0)
            }
        })
        .collect();
    // Letter gaps: between visible glyphs (not after the line's last glyph).
    let last_box = line.iter().rposition(|g| !g.is_justify_space() && g.adv > 0.0).unwrap_or(0);
    let is_box = |i: usize, g: &Glyph| {
        i < last_box && !g.is_justify_space() && g.adv > 0.0 && (!g.locked_advance || g.break_after != Some(false)) && !inside_tcy_group(line, i)
    };
    let letter: Vec<f64> = line
        .iter()
        .enumerate()
        .map(|(i, g)| {
            if !is_box(i, g) {
                0.0
            } else if stretch {
                g.space * (sp.letter_max - sp.letter_desired).max(0.0)
            } else {
                g.space * (sp.letter_desired - sp.letter_min).max(0.0)
            }
        })
        .collect();
    let glyph: Vec<f64> = line
        .iter()
        .map(|g| {
            // A tate-chu-yoko glyph keeps its advance: scaling it would move the glyphs after it
            // in its group off their centre.
            if g.is_justify_space() || g.adv <= 0.0 || g.locked_advance || g.tcy.is_some() {
                0.0
            } else {
                let natural = g.adv / sp.glyph_desired.max(0.01);
                natural * if stretch { (sp.glyph_max - sp.glyph_desired).max(0.0) } else { (sp.glyph_desired - sp.glyph_min).max(0.0) }
            }
        })
        .collect();
    let (yw, yl, yg) = (word.iter().sum::<f64>(), letter.iter().sum::<f64>(), glyph.iter().sum::<f64>());
    let mut rem = extra.abs();
    let tw = rem.min(yw);
    rem -= tw;
    let tl = rem.min(yl);
    rem -= tl;
    let tg = rem.min(yg);
    rem -= tg;
    let sign = if stretch { 1.0 } else { -1.0 };
    // Stretch left over beyond every limit is shared equally by the word spaces (fixed-width spaces
    // keep their width), else by the letter gaps; shrink never goes past the minimums (that would
    // overlap glyphs), so an overfull line stays overfull.
    let elastic = spaces.iter().filter(|&&i| line[i].is_word_space()).count();
    let gaps = line.iter().enumerate().filter(|&(i, g)| is_box(i, g)).count();
    let (over, over_gap) = match (stretch && rem > 0.0, elastic, gaps) {
        (false, _, _) => (0.0, 0.0),
        (true, 0, 0) => (0.0, 0.0),
        (true, 0, n) => (0.0, rem / n as f64),
        (true, n, _) => (rem / n as f64, 0.0),
    };
    for (k, &i) in spaces.iter().enumerate() {
        let share = if yw > 1e-9 { tw * word[k] / yw } else { 0.0 };
        add[i] += sign * share + if line[i].is_word_space() { over } else { 0.0 };
    }
    if yl > 1e-9 && tl > 0.0 {
        for (i, l) in letter.iter().enumerate() {
            add[i] += sign * tl * l / yl;
        }
    }
    if over_gap > 0.0 {
        for (i, g) in line.iter().enumerate() {
            if is_box(i, g) {
                add[i] += over_gap;
            }
        }
    }
    if yg > 1e-9 && tg > 0.0 {
        for (i, gcap) in glyph.iter().enumerate() {
            if *gcap > 0.0 {
                let w = line[i].adv;
                scale[i] = (w + sign * tg * gcap / yg) / w;
            }
        }
    }
}

/// The paragraph settings for the lines after the `placed` line when it holds an Indent to Here
/// character (the last one, if several): the start-side indent reaches the character, measured
/// from the start edge of the line's segment `x0..x1`. Like the paragraph's own indents it then
/// applies from each later line's segment, so beside a text wrap it starts at the wrap's edge.
/// `None` when there is none or the indent is unchanged.
fn indent_here(placed: &[PlacedGlyph], pp: &designcraft_doc::ParaProps, x0: f64, x1: f64, rtl: bool) -> Option<designcraft_doc::ParaProps> {
    // The placed glyphs are in the line's order (bidi only moves them): the drop cap's, then a
    // list label's, which is set beside the drop cap, then the text's. A character in the drop
    // cap or the label counts too, and one in the label comes after one in the drop cap.
    let x = placed.iter().rev().find(|g| g.rendered_char == story::INDENT_HERE)?.x;
    let indent = if rtl { x1 - x } else { x - x0 };
    if !indent.is_finite() {
        return None;
    }
    let indent = indent.max(0.0);
    let current = if rtl { pp.right_indent } else { pp.left_indent };
    if (indent - current).abs() < 0.01 {
        return None;
    }
    let mut props = pp.clone();
    if rtl {
        props.right_indent = indent;
    } else {
        props.left_indent = indent;
    }
    Some(props)
}

fn place(g: &Glyph, x: f64) -> PlacedGlyph {
    let visible = !(g.ch == '\t'
        || g.ch == '\n'
        || breaker::is_forced(g.ch)
        || g.ch == story::INDENT_HERE
        || g.ch == story::RIGHT_INDENT_TAB
        || g.ch == story::TABLE_ANCHOR
        || g.ch == shape::SOFT_HYPHEN
        || g.ch == shape::HIDDEN);
    PlacedGlyph {
        // Hidden conditional text keeps its characters' bytes; its stand-in says it is hidden.
        rendered_char: if g.ch == shape::HIDDEN { shape::HIDDEN } else { g.rendered_char },
        face: g.face,
        gid: g.gid,
        x: x + g.dx,
        y: -g.shift + g.dy,
        adv: g.adv,
        sx: g.sx,
        sy: g.sy,
        style: g.style,
        byte: g.byte,
        len: g.len,
        generated_text: g.generated_text.clone(),
        visible,
        list_label: g.list_label,
        hidden_text: g.hidden_text,
        upright: g.upright,
        tcy: g.tcy,
        rtl: false,
        dx: g.dx,
    }
}

/// Drop caps are at most this many lines and characters (larger values are capped).
pub const MAX_DROP_CAP_LINES: u32 = 25;
pub const MAX_DROP_CAP_CHARS: u32 = 150;

/// The character-style ranges composition lays over paragraph `prange` of `text` under the
/// text's own formatting: its drop cap's, nested and GREP styles, in application order (a later
/// range wins where two set the same attribute). Nested line styles are left out: they follow
/// the composed lines.
pub fn paragraph_style_overlays(text: &str, prange: Range<usize>, pp: &ParaProps, vertical: bool) -> Vec<(Range<usize>, String)> {
    let drop_end = drop_cap_end(text, prange.clone(), pp, vertical);
    shape::style_overlays(text, prange, &pp.nested_styles, &pp.grep_styles, (drop_end, &pp.drop_cap_style))
}

/// Byte where paragraph `prange`'s drop cap ends: after its first `drop_cap_chars` characters
/// (code points, as InDesign counts them, spaces included), extended to the end of the grapheme
/// cluster they end in so a letter keeps its combining marks; all of them in a shorter paragraph.
/// `prange.start` when it has none: no lines or characters, or vertical text (which sets no drop
/// caps).
fn drop_cap_end(text: &str, prange: Range<usize>, pp: &ParaProps, vertical: bool) -> usize {
    use unicode_segmentation::UnicodeSegmentation as _;
    if vertical || pp.drop_cap_lines == 0 || pp.drop_cap_chars == 0 {
        return prange.start;
    }
    let Some(para) = text.get(prange.clone()) else { return prange.start };
    let para = para.trim_end_matches('\n');
    let n = pp.drop_cap_chars.min(MAX_DROP_CAP_CHARS) as usize;
    let end = para.char_indices().nth(n).map_or(para.len(), |(i, _)| i);
    prange.start + para.grapheme_indices(true).map(|(i, _)| i).find(|i| *i >= end).unwrap_or(para.len())
}

/// A paragraph's drop cap: its first glyphs, enlarged to reach down a number of lines.
struct DropCap {
    glyphs: Vec<Glyph>,
    /// Story byte it ends at.
    end: usize,
    /// The lines set beside it: as many as it drops, more when its marks hang into the lines below.
    lines: usize,
    /// Its advance.
    width: f64,
    /// How far its origin sits left of the indent: its first letter's left side bearing with
    /// Align Left Edge, else 0.
    lsb: f64,
    /// Its baseline below the first line's: one leading of the text after it (a grid step on a
    /// baseline grid) less than the lines it drops, wherever its last line is set.
    drop: f64,
    /// Its cap height as set (how far its top sits above its baseline).
    cap: f64,
    /// How far its marks reach below its baseline; 0 without marks there.
    below: f64,
}

/// Measure the top of the horizontal stroke at the glyph's centre so that serifs don't count.
fn drop_cap_stroke_top(outline: &designcraft_geom::kurbo::BezPath) -> Option<f64> {
    use designcraft_geom::kurbo::{Line, ParamCurve as _};

    let ink = designcraft_geom::Shape::bounding_box(outline);
    let x = (ink.x0 + ink.x1) / 2.0;
    let column = Line::new((x, ink.y0 - 1.0), (x, ink.y1 + 1.0));
    outline
        .segments()
        .flat_map(|seg| seg.intersect_line(column).into_iter().map(move |hit| seg.eval(hit.segment_t).y))
        .filter(|y| y.is_finite())
        .min_by(f64::total_cmp)
}

/// Take the drop cap (the glyphs before byte `end`) off the front of a paragraph's glyphs and scale
/// it so its cap height reaches from the first line's cap height down to line `lines`' baseline,
/// measured in the leading and cap height of the text after it: the size of a cap set at that text's
/// size. As in InDesign, a cap set larger (or smaller) is scaled by its size over that text's,
/// keeping its baseline, so it rises above the first line (or falls short of it). A one-line drop cap keeps its own
/// size when that is smaller. On a baseline grid of increment `grid`, lines are that many grid
/// steps apart. With `align_left` its first letter's ink starts at the indent (see [`DropCap::lsb`]); marks below it
/// also take the lines they reach beside it (see [`DropCap::lines`]). Tabs inside
/// it advance to the stops of `tabs` (stops and the start-side indent; in right-to-left paragraphs
/// both measured from the column's right edge). Spaces right after it join it at its size without
/// widening it. A CJK drop cap, which has no cap height, is sized by its ink instead.
#[allow(clippy::too_many_arguments)]
fn split_drop_cap(
    db: &ScopedFonts<'_>,
    glyphs: &mut Vec<Glyph>,
    end: usize,
    lines: u32,
    base_leading: f64,
    base_cap: f64,
    grid: Option<f64>,
    align_left: bool,
    tabs: (&[designcraft_doc::TabStop], f64),
) -> Option<DropCap> {
    let n = glyphs.iter().take_while(|g| g.byte < end).count();
    if n == 0 {
        return None;
    }
    let lines = lines.clamp(1, MAX_DROP_CAP_LINES) as usize;
    let mut dc: Vec<Glyph> = glyphs.drain(..n).collect();
    let spaces = glyphs.iter().take_while(|g| g.is_space()).count();
    let mut after: Vec<Glyph> = glyphs.drain(..spaces).collect();
    let end = after.last().map_or(end, |g| g.byte.saturating_add(g.len).max(end));
    let is_hebrew = |glyphs: &[Glyph]| glyphs.iter().find(|g| g.ch.is_alphabetic()).is_some_and(|g| g.ch.script() == unicode_script::Script::Hebrew);
    let hebrew = is_hebrew(&dc);
    let body_hebrew = is_hebrew(glyphs);
    // A glyph's Hebrew top-stroke height, if its face has a ה to measure.
    let stroke = |g: &Glyph| {
        let gid = g.face.glyph_for('ה');
        if gid == 0 {
            return None;
        }
        // Outlines are y-down in font units; cap heights are positive points.
        let outline = db.outline(g.face.get(), gid);
        if let Some(measured) = drop_cap_stroke_top(&outline).map(|y| -y * g.sy).filter(|h| h.is_finite() && *h > 0.0) {
            return Some(measured);
        }
        let ink = designcraft_geom::Shape::bounding_box(&*outline);
        let measured = -ink.y0 * g.sy;
        (measured.is_finite() && measured > 0.0).then_some(measured)
    };
    let height = |g: &Glyph, hebrew: bool| if hebrew { stroke(g).unwrap_or(g.cap) } else { g.cap };
    // The tallest glyph's height and point size. In a Hebrew run, glyphs from a face without ה
    // (such as a quote from a Latin-only font) don't count while another glyph can be measured.
    let tallest = |glyphs: &[Glyph], hebrew: bool| {
        let measured = hebrew && glyphs.iter().any(|g| stroke(g).is_some());
        glyphs.iter().filter(|g| !measured || stroke(g).is_some()).fold((0.0, 0.0), |(c, s), g| {
            let h = height(g, hebrew);
            if h > c { (h, g.size) } else { (c, s) }
        })
    };
    let body = glyphs.iter().find(|g| g.len > 0 && g.cap > 0.0);
    let reference = if body_hebrew { glyphs.iter().find(|g| g.len > 0 && g.cap > 0.0 && g.ch.is_alphabetic()).or(body) } else { body };
    let lead = body.map_or(base_leading, |g| g.leading);
    // The size ratio compares the drop cap with the glyph its height is measured on.
    let body_size = reference.map(|g| g.size);
    let cap = reference.map_or(base_cap, |g| height(g, body_hebrew));
    let lead = match grid.map(|inc| (lead / inc - 1e-6).ceil().max(1.0) * inc) {
        Some(pitch) if pitch.is_finite() && pitch > 0.0 => pitch,
        _ => lead,
    };
    let drop = (lines - 1) as f64 * lead;
    // The cap's tallest glyph sets its height; its point size over the body's scales the fit.
    let (own, own_size) = tallest(&dc, hebrew);
    let ratio = match body_size {
        Some(b) if b > 0.0 && own_size > 0.0 && (own_size / b).is_finite() => own_size / b,
        _ => 1.0,
    };
    // A CJK drop cap (Hangul, Han, kana) has no cap height: its ink runs above the cap line and
    // below the baseline. It's sized by its ink instead, ink to ink as a Latin cap is (the body's
    // capitals are inked from the cap line down to the baseline): from the ink top of the CJK text
    // after it down to that text's ink depth below line `lines`' baseline, and raised (or, inked
    // only above it, lowered) so its ink bottom sits there. The text's ink is measured on its
    // first CJK characters (up to 16) and stands for every line: line `lines` isn't set until the
    // cap's size is known, so a character deeper or shallower than the sample there doesn't move
    // the cap (body text of one font and size is inked alike). Spaces and punctuation (CJK punctuation too)
    // don't count, neither for whether it's CJK nor for its ink or the text's (a quote or a
    // bracket may reach past it); a letter or a digit that isn't CJK (Latin, fullwidth Ａ or １
    // too) makes it a mixed cap, sized by the cap height.
    let cjk = dc.iter().any(|g| cjk_drop_cap_char(g.ch)) && dc.iter().all(|g| g.len == 0 || cjk_drop_cap_char(g.ch) || !g.ch.is_alphanumeric());
    let (ink_top, ink_bottom) = if cjk { ink_extent(db, dc.iter().filter(|g| cjk_drop_cap_char(g.ch))) } else { (0.0, 0.0) };
    let (body_top, body_bottom) =
        if cjk { ink_extent(db, glyphs.iter().filter(|g| g.len > 0 && cjk_drop_cap_char(g.ch)).take(16)) } else { (0.0, 0.0) };
    // A one-line drop cap isn't enlarged (see below), so it stays on its baseline. A flat cap
    // (一, ー, 〜: ink under a third of an em tall) is a stroke, not a letter-sized shape: sized by
    // its ink it would be blown up to fill the drop, so it keeps the cap height.
    let tall = ink_top + ink_bottom > 0.0 && ink_top + ink_bottom >= own_size / 3.0;
    // Text inked only below its baseline has a negative top, but it has ink to measure.
    let by_ink = cjk && lines > 1 && tall && body_top + body_bottom > 0.0;
    let (own, target) = if by_ink { (ink_top + ink_bottom, drop + body_top + body_bottom) } else { (own, drop + cap) };
    let k = if own > 0.0 { target / own * ratio } else { 1.0 };
    let k = if lines == 1 { k.min(1.0) } else { k };
    let k = if k.is_finite() && k > 0.0 { k.min(1000.0) } else { 1.0 };
    let raise = if by_ink { ink_bottom * k - body_bottom } else { 0.0 };
    for g in dc.iter_mut().chain(after.iter_mut()) {
        g.adv *= k;
        g.track *= k;
        g.dx *= k;
        g.dy *= k;
        g.sx *= k;
        g.sy *= k;
        g.ascent *= k;
        g.typo_ascent *= k;
        g.descent *= k;
        g.cap *= k;
        g.xh *= k;
        g.size *= k;
        g.space *= k;
    }
    for g in &mut dc {
        g.dy -= raise;
    }
    // Its combining marks: glyphs with ink (not tabs or other controls) classed as marks by the
    // font, set without an advance, or, in a font that classes no glyphs (it may give marks an
    // advance), beside a wider glyph of their character. The shaper puts a right-to-left letter's
    // marks before it.
    let inks: Vec<designcraft_geom::Rect> = dc.iter().map(|g| designcraft_geom::Shape::bounding_box(&*db.outline(g.face.get(), g.gid))).collect();
    let mut marks = Vec::with_capacity(dc.len());
    for cluster in dc.chunk_by(|a, b| a.byte == b.byte && a.bidi_offset == b.bidi_offset) {
        // The cluster's base: its first widest glyph, leaving out glyphs of combining marks while another remains.
        let first_widest = |bases: bool| {
            let pick = |best: Option<(usize, f64)>, (i, g): (usize, &Glyph)| match best {
                Some((_, w)) if w >= g.adv => best,
                _ => Some((i, g.adv)),
            };
            let combining = |g: &Glyph| {
                g.face.char_for_glyph(g.gid).is_some_and(|c| {
                    unicode_properties::UnicodeGeneralCategory::general_category_group(c) == unicode_properties::GeneralCategoryGroup::Mark
                })
            };
            cluster.iter().enumerate().filter(|(_, g)| !bases || !combining(g)).fold(None, pick).map(|(i, _)| i)
        };
        let widest = first_widest(true).or_else(|| first_widest(false)).unwrap_or(0);
        for (i, g) in cluster.iter().enumerate() {
            let inked = inks.get(marks.len()).is_some_and(|r| r.height() > 0.0);
            marks.push(inked && (g.adv == 0.0 || g.face.glyph_is_mark(g.gid) || (i != widest && !g.face.has_glyph_classes())));
        }
    }
    let is_mark = |i: usize| marks.get(i).copied().unwrap_or(false);
    // Marks hanging below its baseline (Hebrew vowel points) reach the lines under it: every line
    // whose letters' tops they reach is set beside it too.
    let below = dc
        .iter()
        .zip(&inks)
        .enumerate()
        .filter(|(i, _)| is_mark(*i))
        .map(|(_, (g, ink))| -g.shift + g.dy + ink.y1 * g.sy)
        .filter(|y| y.is_finite())
        .fold(0.0, f64::max);
    let reach = ((drop + below + cap) / lead - 1e-6).ceil();
    let lines = if below > 0.0 && reach.is_finite() && reach > lines as f64 { (reach as usize).min(MAX_DROP_CAP_LINES as usize) } else { lines };
    // Align Left Edge measures the first letter, not a mark set before it; the advance of the
    // marks before the letter in its cluster moves it from the edge too.
    let letter = (0..dc.len()).find(|&i| !is_mark(i)).unwrap_or(0);
    let lsb = match dc.get(letter) {
        Some(g) if align_left => {
            let ink = designcraft_geom::Shape::bounding_box(&*db.outline(g.face.get(), g.gid));
            let before: f64 = dc
                .get(..letter)
                .unwrap_or_default()
                .iter()
                .rev()
                .take_while(|m| m.byte == g.byte && m.bidi_offset == g.bidi_offset)
                .map(|m| m.adv)
                .sum();
            let lsb = before + g.dx + ink.x0 * g.sx;
            if ink.width() > 0.0 && lsb.is_finite() { lsb } else { 0.0 }
        }
        _ => 0.0,
    };
    // Tabs advance to the paragraph's stops, measured from the column's start edge. Right to left,
    // its glyphs run from that (right) edge in this order (see `place_drop_cap`).
    let (stops, indent) = tabs;
    let mut x = indent - lsb;
    for i in 0..dc.len() {
        let tab = match dc.get(i) {
            Some(g) if g.ch == '\t' => Some(tab_advance(stops, indent, x, dc.get(i + 1..).unwrap_or_default()).0),
            _ => None,
        };
        if let (Some(w), Some(g)) = (tab, dc.get_mut(i)) {
            g.adv = w;
        }
        x += dc.get(i).map_or(0.0, |g| g.adv);
    }
    let width = dc.iter().map(|g| g.adv).sum();
    // Measured before the spaces join: in a Hebrew run a space whose face has ה would set the height.
    let cap = tallest(&dc, hebrew).0;
    dc.append(&mut after);
    // A CJK cap sized by its ink reaches its ink top above the baseline.
    let cap = if by_ink { own * k - body_bottom } else { cap };
    Some(DropCap { glyphs: dc, end, lines, width, drop, lsb, cap, below })
}

/// How far `glyphs`' ink reaches above and below the baseline, in points (the highest top and the
/// lowest bottom; glyphs without ink don't count). Both are signed: ink wholly above the baseline
/// has a negative bottom. (0, 0) when none has ink.
fn ink_extent<'g>(db: &ScopedFonts<'_>, glyphs: impl IntoIterator<Item = &'g Glyph>) -> (f64, f64) {
    glyphs
        .into_iter()
        .filter_map(|g| {
            let ink = designcraft_geom::Shape::bounding_box(&*db.outline(g.face.get(), g.gid));
            // Outlines are y-down: y0 is the top, y1 the bottom.
            let (t, b) = (-(g.dy + ink.y0 * g.sy), g.dy + ink.y1 * g.sy);
            (ink.height() > 0.0 && t.is_finite() && b.is_finite()).then_some((t, b))
        })
        .reduce(|(top, bottom), (t, b)| (top.max(t), bottom.max(b)))
        .unwrap_or((0.0, 0.0))
}

impl DropCap {
    /// How far the lines beside it are indented: to the end of its advance.
    fn indent(&self) -> f64 {
        self.width - self.lsb
    }
}

/// The drop cap's glyphs set from `at` (right to left: mirrored cluster by cluster, its first character on the right).
fn place_drop_cap(dc: &DropCap, at: f64, rtl: bool) -> Vec<PlacedGlyph> {
    let mut x = at;
    // Right to left, the edge the next letter ends at and the tracking of the letter before it in
    // reading order: that space is at its left (#2884), so in the advance of the letter drawn there.
    let mut right = at + dc.width;
    let mut carried = 0.0;
    let mut out = Vec::with_capacity(dc.glyphs.len());
    for cluster in dc.glyphs.chunk_by(|a, b| a.byte == b.byte && a.bidi_offset == b.bidi_offset) {
        let w: f64 = cluster.iter().map(|g| g.adv).sum();
        let track: f64 = cluster.iter().map(|g| g.track).sum();
        let (mut pen, adv) = if rtl {
            let adv = w - track + carried;
            carried = track;
            right -= adv;
            (right, adv)
        } else {
            (x, w)
        };
        for (i, g) in cluster.iter().enumerate() {
            let mut p = place(g, pen);
            // The cluster's first glyph takes the tracking moved to the left of the cluster.
            if i == 0 {
                p.adv = g.adv + adv - w;
            }
            p.y += dc.drop;
            p.rtl = rtl;
            out.push(p);
            pen += g.adv;
        }
        x += w;
    }
    out
}

/// The character attributes of a list label: the paragraph's, under the bullet's or number's
/// character style, in the bullet font.
fn label_chars(doc: &Document, pp: &ParaProps, base: &designcraft_doc::CharProps) -> designcraft_doc::CharProps {
    let bullets = pp.list_type == designcraft_doc::ListType::Bullets;
    let style = if bullets { &pp.bullet_char_style } else { &pp.number_char_style };
    let mut cp = if style.is_empty() || style == designcraft_doc::NO_CHAR_STYLE {
        base.clone()
    } else {
        doc.styles.resolve_char(base, &designcraft_doc::CharFormat { style: style.clone(), over: Default::default() })
    };
    if bullets && !pp.bullet_font.is_empty() {
        cp.font_family = pp.bullet_font.clone();
        if !pp.bullet_font_style.is_empty() {
            cp.font_style = pp.bullet_font_style.clone();
        }
    }
    cp
}

/// List alignment on a paragraph's first line: the label's first `n` glyphs (its text before the
/// tab) are centred on or end at the line start. Text after the label's tab stays at its stop;
/// without a tab the whole line moves with the label. Returns the line's end x.
fn align_label(placed: &mut [PlacedGlyph], n: usize, tab: bool, align: ListAlign, end_x: f64) -> f64 {
    let Some(label) = placed.get(..n).filter(|l| l.iter().all(|g| g.len == 0)) else { return end_x };
    let w: f64 = label.iter().map(|g| g.adv).sum();
    let dx = match align {
        ListAlign::Left => return end_x,
        ListAlign::Center => -w / 2.0,
        ListAlign::Right => -w,
    };
    let moved = if tab { n } else { placed.len() };
    for g in placed.iter_mut().take(moved) {
        g.x += dx;
    }
    if tab { end_x } else { end_x + dx }
}

/// Put generated `label` text before the paragraph's glyphs; returns how many glyphs it added.
fn prepend_label(
    db: &ScopedFonts<'_>,
    glyphs: &mut Vec<Glyph>,
    label: &str,
    at: usize,
    base: &designcraft_doc::CharProps,
    env: shape::TypeEnv,
    table: &mut StyleTable<'_>,
) -> usize {
    // Shape the label as a tiny standalone story so it uses the paragraph's base character style.
    let mut tmp = Story::new(StoryId(0));
    tmp.insert(0, label);
    let styles = designcraft_doc::Styles::default();
    let shaped = shape::shape_para(
        shape::ShapeInput {
            db,
            styles: &styles,
            story: &tmp,
            range: 0..label.len(),
            para_chars: base,
            auto_leading: env,
            sub: &SubstCtx::default(),
            nested: &[],
            grep: &[],
            lines: &[],
            drop_cap: (0, ""),
        },
        table,
    );
    let mut pre: Vec<Glyph> = shaped
        .glyphs
        .into_iter()
        .map(|mut g| {
            if g.generated_text.is_none() {
                g.generated_text = Some(label.get(g.byte..g.byte + g.len).unwrap_or("").into());
            }
            g.byte = at;
            g.len = 0;
            g
        })
        .collect();
    let n = pre.len();
    pre.append(glyphs);
    *glyphs = pre;
    n
}

type LimitsKey = (usize, usize, usize, bool);

/// Mark glyphs after which a hyphen may be inserted (dictionary/pattern points within the
/// paragraph's limits; words with discretionary hyphens break only there).
/// Whether a language (a name or locale code, see [`designcraft_doc::language_tag`]) uses the
/// English hyphenation and spelling dictionaries.
pub fn is_english(language: &str) -> bool {
    // InDesign's English names first: composition asks this for every run.
    language.starts_with("English") || designcraft_doc::language_tag(language).is_some_and(|t| designcraft_doc::language_subtag(t) == "en")
}

#[cfg(test)]
thread_local! {
    /// Stories [`runs_plain_english`] looked through on this thread.
    static PLAIN_ENGLISH_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether no run of `story` has a character style or a language other than English. It looks
/// at every run, so a composition asks it once (`compose_run` keeps the answer).
fn runs_plain_english(story: &designcraft_doc::Story) -> bool {
    #[cfg(test)]
    PLAIN_ENGLISH_SCANS.with(|n| n.set(n.get() + 1));
    story.runs().all(|(_, f)| f.over.language.as_deref().is_none_or(is_english) && f.style == designcraft_doc::story::NO_CHAR_STYLE)
}

/// The runs of a paragraph that hyphenate other than its default: each byte range with its
/// hyphenator (None: not hyphenated) and its word-list key ([`designcraft_doc::language_key`],
/// `*` for a language without one). The last entry covers everything (English, with the
/// paragraph's key), so text in no run before it hyphenates as English.
type RunLanguages = Vec<(Range<usize>, Option<hyphen::Lang>, String)>;

/// The [`RunLanguages`] of paragraph `prange`. English runs are listed only when `per_language`
/// asks for each run's key (the user dictionaries' exceptions differ by language); otherwise the
/// keys are all `*`. `plain_english` holds [`runs_plain_english`] for the story once a paragraph
/// has asked.
fn foreign_ranges(
    doc: &Document,
    story: &designcraft_doc::Story,
    prange: Range<usize>,
    base: &designcraft_doc::CharProps,
    plain_english: &OnceCell<bool>,
    per_language: bool,
) -> RunLanguages {
    let key = |language: &str| {
        if per_language { designcraft_doc::language_key(language).unwrap_or_else(|| "*".to_owned()) } else { "*".to_owned() }
    };
    let rest = (0..usize::MAX, Some(hyphen::Lang::English), key(&base.language));
    if !per_language && is_english(&base.language) && *plain_english.get_or_init(|| runs_plain_english(story)) {
        return vec![rest];
    }
    let mut runs: RunLanguages = story
        .runs()
        .filter(|(r, _)| r.start < prange.end && r.end > prange.start)
        .map(|(r, f)| (r, doc.styles.resolve_char(base, f).language.clone()))
        .filter(|(_, l)| per_language || !is_english(l))
        .map(|(r, l)| {
            let lang = if is_english(&l) { Some(hyphen::Lang::English) } else { hyphen::Lang::for_language(&l) };
            (r, lang, key(&l))
        })
        .collect();
    runs.push(rest);
    runs
}

/// The hyphenation exceptions a story composes with, per run language key
/// ([`Document::hyphenation_exceptions_for`]), each key's map built once per composition.
struct HyphenExceptions<'d> {
    doc: &'d Document,
    /// The one map every language uses, when no user dictionary exception is in play.
    uniform: Option<Arc<designcraft_doc::ExceptionMap>>,
    by_key: Mutex<HashMap<String, Arc<designcraft_doc::ExceptionMap>>>,
    /// The length in characters of the longest exception word with a literal `~` in it, 0 when
    /// there is none: words joined by `~` are looked up only that far.
    tilde_word_chars: usize,
}

impl<'d> HyphenExceptions<'d> {
    fn new(doc: &'d Document) -> Self {
        let uniform = (doc.settings.compose_using == designcraft_doc::ComposeUsing::Document || !doc.dictionaries.has_exceptions())
            .then(|| Arc::new(doc.hyphenation_exceptions_for("*")));
        let entries = doc.hyphenation_exceptions.iter().chain(doc.dictionaries.dictionaries.iter().flat_map(|d| d.exceptions.iter()));
        let tilde_word_chars = entries
            .map(|e| designcraft_doc::parse_hyphenation_exception(e, true).0)
            .filter(|w| w.contains('~'))
            .map(|w| w.chars().count())
            .max()
            .unwrap_or(0);
        HyphenExceptions { doc, uniform, by_key: Mutex::new(HashMap::new()), tilde_word_chars }
    }

    /// Whether the exceptions differ by language, so each run's key matters.
    fn per_language(&self) -> bool {
        self.uniform.is_none()
    }

    fn for_key(&self, key: &str) -> Arc<designcraft_doc::ExceptionMap> {
        if let Some(map) = &self.uniform {
            return map.clone();
        }
        let mut by_key = self.by_key.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(map) = by_key.get(key) {
            return map.clone();
        }
        let map = Arc::new(self.doc.hyphenation_exceptions_for(key));
        by_key.insert(key.to_owned(), map.clone());
        map
    }
}

/// Leave out the hyphenation points after the glyphs that end at story bytes `at`. A glyph
/// without bytes of its own (len 0) is part of the cluster before it and ends where that does.
fn suppress_hyphens(hy: &mut [u8], glyphs: &[Glyph], at: &[usize]) {
    if at.is_empty() {
        return;
    }
    let mut end = 0;
    for (h, g) in hy.iter_mut().zip(glyphs) {
        if g.len > 0 || end == 0 {
            end = g.byte + g.len;
        }
        if *h > 0 && at.contains(&end) {
            *h = 0;
        }
    }
}

/// Hyphenation points of `word`, remembered per set of limits: words repeat a lot. The points of
/// a word not seen yet are worked out without holding the cache's lock, so a long word in one
/// paragraph doesn't hold up hyphenation in others.
fn cached_hyphen_points(lim: &hyphen::Limits, lang: hyphen::Lang, word: &str) -> Arc<[usize]> {
    type Words = HashMap<(hyphen::Lang, Box<str>), Arc<[usize]>>;
    static CACHE: Mutex<Vec<(LimitsKey, Words)>> = Mutex::new(Vec::new());
    let key = (lim.min_word, lim.after_first, lim.before_last, lim.capitalized);
    let word_key = (lang, Box::<str>::from(word));
    {
        let guard = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pts) = guard.iter().find(|e| e.0 == key).and_then(|e| e.1.get(&word_key)) {
            return pts.clone();
        }
    }
    let pts: Arc<[usize]> = hyphen::hyphen_points_in(word, lim, lang).into();
    let mut guard = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let idx = match guard.iter().position(|e| e.0 == key) {
        Some(i) => i,
        None => {
            if guard.len() > 32 {
                guard.clear();
            }
            guard.push((key, HashMap::new()));
            guard.len() - 1
        }
    };
    let cache = &mut guard[idx].1;
    if cache.len() > 100_000 {
        cache.clear();
    }
    cache.insert(word_key, pts.clone());
    pts
}

fn hyphenation_points(
    text: &str,
    glyphs: &[Glyph],
    pp: &ParaProps,
    exceptions: &HyphenExceptions<'_>,
    foreign: &[(Range<usize>, Option<hyphen::Lang>, String)],
    korean: bool,
) -> Vec<u8> {
    let mut out = vec![0; glyphs.len()];
    if !pp.hyphenate {
        return out;
    }
    // Korean is set word by word and is not hyphenated (KLREQ). An ordinary Korean document
    // leaves the paragraph language at the default English, so the paragraph's own text decides
    // rather than its language setting (#1688).
    //
    // Decided by the caller, from the paragraph's glyphs *before* its drop cap is split off:
    // `split_drop_cap` takes those glyphs out of the vector, so classifying here lost the drop
    // cap's character -- 15 Hangul against 15 Latin became 14 against 15, and the paragraph
    // hyphenated its English. See `hyphen::korean_paragraph`.
    if korean {
        return out;
    }
    let lim = hyphen::Limits {
        min_word: pp.hyph_min_word as usize,
        after_first: pp.hyph_after_first as usize,
        before_last: pp.hyph_before_last as usize,
        capitalized: pp.hyph_capitalized,
    };
    // The token the last word run sat in, and whether it is kept whole (see below).
    let mut token: Option<(usize, usize, bool)> = None;
    let mut i = 0;
    while i < glyphs.len() {
        let item = |k: usize| glyphs.get(k).map(|g| (g.ch, g.len == 0, g.no_break));
        let Some(mut j) = hyphen::word_end(i, item) else {
            i += 1;
            continue;
        };
        // An exception can name a word with a literal tilde in it (`alpha\~be~tabet`): letters
        // joined by `~` are one word when the run's exceptions list it, else separate words.
        // Glyphs per character vary (ligatures, marks): twice the word's length bounds the scan.
        let joined = (exceptions.tilde_word_chars > 0)
            .then(|| hyphen::tilde_joined_end(j, i.saturating_add(exceptions.tilde_word_chars.saturating_mul(2)), item))
            .flatten();
        if let Some(joined) = joined {
            let a = glyphs[i].byte;
            let b = glyphs[i..joined].iter().map(|g| g.byte + g.len).max().unwrap_or(a);
            let key = foreign.iter().find(|(r, _, _)| r.contains(&a)).map_or("*", |(_, _, k)| k.as_str());
            if text.get(a..b).is_some_and(|w| exceptions.for_key(key).contains_key(&w.to_lowercase())) {
                j = joined;
            }
        }
        let discretionary = hyphen::discretionary(i, j, item);
        let (a, b) = (glyphs[i].byte, glyphs[i..j].iter().map(|g| g.byte + g.len).max().unwrap_or(glyphs[i].byte));
        if !discretionary && b > a && b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b) {
            let word = &text[a..b];
            // The whitespace-delimited token the word sits in: a Latin run with a Korean particle
            // on it ("News와") or inside an address is not a word to hyphenate (#1688). Found once
            // per token and reused for the word runs inside it: unspaced CJK text is one token
            // however many Latin words it holds, and scanning it again for each was quadratic.
            let keep = match token {
                Some((start, end, keep)) if start <= a && b <= end => keep,
                _ => {
                    let std::ops::Range { start, end } = hyphen::token_around(text, a..b);
                    let keep = hyphen::keep_whole(&text[start..end]);
                    token = Some((start, end, keep));
                    keep
                }
            };
            if keep {
                i = j.max(i + 1);
                continue;
            }
            // Do not hyphenate the paragraph's last word unless allowed.
            let is_last_word = !pp.hyph_last_word && glyphs[j..].iter().all(|g| !g.is_letter());
            let (lang, key) =
                foreign.iter().find(|(r, _, _)| r.contains(&a)).map_or((Some(hyphen::Lang::English), "*"), |(_, l, k)| (*l, k.as_str()));
            if !is_last_word && let Some(lang) = lang {
                // The exceptions for the run's language (Compose Using decides which lists).
                let exceptions = exceptions.for_key(key);
                let user = (!exceptions.is_empty()).then(|| exceptions.get(&word.to_lowercase())).flatten();
                // Pattern points all rank 1; exception points carry their own ranks.
                let (cached, ranked): (Arc<[usize]>, Vec<(usize, u8)>) = match user {
                    // Exceptions win over the patterns and the built-in list, with the paragraph
                    // limits applied to them as to pattern points.
                    Some(v) => {
                        let chars: Vec<char> = word.chars().collect();
                        let allowed = hyphen::within_limits(&chars, &lim, lang);
                        // Exception positions count chars of the lower-cased word: map them to
                        // the word's own chars (`İ` lower-cases to two). A position inside one
                        // char's lower-case form is no break.
                        let mut lower_starts = Vec::with_capacity(chars.len() + 1);
                        let mut lower = 0;
                        for c in &chars {
                            lower_starts.push(lower);
                            lower += c.to_lowercase().count();
                        }
                        lower_starts.push(lower);
                        let ranked: Vec<(usize, u8)> = v
                            .iter()
                            .filter_map(|&(p, rank)| lower_starts.binary_search(&p).ok().map(|k| (k, rank)))
                            .filter(|&(p, _)| allowed(p))
                            .collect();
                        (Arc::from([]), ranked)
                    }
                    None => (cached_hyphen_points(&lim, lang, word), Vec::new()),
                };
                if !cached.is_empty() || !ranked.is_empty() {
                    // char index p → byte → the last glyph of the cluster that ends at that byte.
                    // A cluster's first glyph owns its bytes and the glyphs after it (len 0) are
                    // the rest of it: a Devanagari syllable such as वि is drawn as the ि sign
                    // before the व, so the break goes after the last of them, not between them.
                    // Both indexed once per word: looking each point up by scanning was quadratic
                    // in a long word's length.
                    let char_bytes: Vec<usize> = word.char_indices().map(|(bi, _)| bi).collect();
                    let mut glyph_ending_at: HashMap<usize, usize> = HashMap::new();
                    for k in (i..j).filter(|&k| glyphs[k].len > 0) {
                        let last = (k + 1..j).take_while(|&m| glyphs[m].len == 0).last().unwrap_or(k);
                        glyph_ending_at.entry(glyphs[k].byte + glyphs[k].len).or_insert(last);
                    }
                    for (p, rank) in cached.iter().map(|&p| (p, 1)).chain(ranked) {
                        let byte = a + char_bytes.get(p).copied().unwrap_or(word.len());
                        if let Some(&k) = glyph_ending_at.get(&byte) {
                            out[k] = rank;
                        }
                    }
                }
            }
        }
        i = j.max(i + 1);
    }
    out
}

/// A paragraph rule drawn in `rect` (its length and weight) with its Type: the gap colour under
/// it, then the line, as dashes, dots, stripes, waves or hash marks. A pattern that can't be laid
/// out along the rule draws solid.
/// `(color, tint)` is the rule's (Text Color already resolved); `text`, the colour of the text
/// the rule goes with, for a gap in Text Color.
fn rule_decos(doc: &Document, r: &designcraft_doc::Rule, rect: Rect, (color, tint): (String, f32), text: &(String, f32)) -> Vec<Deco> {
    use designcraft_doc::StrokeType;
    let kind = doc.stroke_kind(&r.kind);
    let (w, len) = (rect.height(), rect.width());
    let mut out = Vec::new();
    if !matches!(kind, StrokeType::Solid) && r.gap_color != designcraft_color::swatch::NONE && w > 0.0 && len > 0.0 {
        let gap = if r.gap_color == designcraft_doc::TEXT_COLOR { text.0.clone() } else { r.gap_color.clone() };
        out.push(Deco { rect, color: gap, tint: r.gap_tint, ..Deco::default() });
    }
    let y = rect.center().y;
    let mut line = designcraft_geom::BezPath::new();
    line.move_to((rect.x0, y));
    line.line_to((rect.x1, y));
    let dashes = kind.dashes(w).filter(|p| StrokeType::expandable_dashes(p, len));
    let path = match (&kind, dashes) {
        (StrokeType::Dashed { .. }, Some(pattern)) => {
            let mut p = designcraft_geom::BezPath::new();
            let (mut x, mut k, mut on) = (rect.x0, 0, true);
            while x < rect.x1 {
                let step = pattern[k % pattern.len()];
                if on && step > 0.0 {
                    let r = Rect::new(x, rect.y0, (x + step).min(rect.x1), rect.y1);
                    p.extend(designcraft_geom::Shape::path_elements(&r, 0.1));
                }
                x += step;
                k += 1;
                on = !on;
            }
            Some(p)
        }
        (StrokeType::Dotted, _) if StrokeType::expandable_dashes(&[w, w], len) => {
            let mut p = designcraft_geom::BezPath::new();
            let mut x = rect.x0 + w / 2.0;
            while x <= rect.x1 - w / 2.0 + 1e-9 {
                p.extend(designcraft_geom::Shape::path_elements(&designcraft_geom::kurbo::Circle::new((x, y), w / 2.0), 0.1));
                x += 2.0 * w;
            }
            Some(p)
        }
        (k, _) => k.outline(&line, w, 0.05),
    };
    out.push(Deco { rect, color, tint, path, ..Deco::default() });
    out
}

/// The lowest last baseline of a column whose last line's descenders reach below `edge`, with the
/// lowest ink bottom among those columns, or negative infinity for both when no column's do.
fn lowest_held_baseline(lines: &[Line], edge: f64) -> (f64, f64) {
    let mut ends = vec![(f64::NEG_INFINITY, 0.0f64); lines.iter().map(|l| l.column as usize + 1).max().unwrap_or(1)];
    for l in lines {
        let e = &mut ends[l.column as usize];
        if l.baseline > e.0 + 1e-9 {
            *e = (l.baseline, l.descent.max(0.0));
        } else if (l.baseline - e.0).abs() <= 1e-9 {
            e.1 = e.1.max(l.descent.max(0.0));
        }
    }
    let held = ends.iter().filter(|&&(b, d)| b + d > edge + 1e-9);
    (held.clone().map(|e| e.0).fold(f64::NEG_INFINITY, f64::max), held.map(|e| e.0 + e.1).fold(f64::NEG_INFINITY, f64::max))
}

/// The bottom lines of the lines `idx` (in rows `rows`), by line: in each column, the lines no
/// lower line sits under. When a paragraph spans the columns, every column has one, not only the
/// last line in list order; in split sub-columns, each sub-column's last line is one, as the lines
/// of all of them share the frame column.
fn bottom_lines(lines: &[Line], idx: &[usize], rows: &[usize]) -> Vec<bool> {
    let mut by_col: Vec<Vec<(usize, usize)>> = vec![Vec::new(); lines.iter().map(|l| l.column as usize + 1).max().unwrap_or(1)];
    for (&i, &k) in idx.iter().zip(rows) {
        by_col[lines[i].column as usize].push((i, k));
    }
    let mut bottom = vec![false; lines.len()];
    for entries in &by_col {
        // The x ranges lower rows cover, merged; `row` holds the ranges of the row being tested.
        let mut covered: Vec<(f64, f64)> = Vec::new();
        let mut row: Vec<(f64, f64)> = Vec::new();
        let mut row_k = None;
        for &(i, k) in entries.iter().rev() {
            if row_k != Some(k) {
                covered.append(&mut row);
                covered.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut merged: Vec<(f64, f64)> = Vec::new();
                for &(a, z) in &covered {
                    match merged.last_mut() {
                        Some(m) if a <= m.1 => m.1 = m.1.max(z),
                        _ => merged.push((a, z)),
                    }
                }
                covered = merged;
                row_k = Some(k);
            }
            let l = &lines[i];
            bottom[i] = !covered.iter().any(|&(a, z)| l.x0 < z - 1e-6 && l.x1 > a + 1e-6);
            row.push((l.x0, l.x1));
        }
    }
    bottom
}

/// `spanned`: a paragraph spans the frame's columns, so the lines move together. `anchors`: the
/// story byte of each anchored object's mark, by object index.
/// `grid_aligns`: each paragraph's Align to Baseline Grid setting.
#[cfg(test)]
fn vertical_justify(
    ft: &mut FrameText,
    f: &FrameSpec,
    spanned: bool,
    notes: &designcraft_doc::FootnoteOptions,
    grid_aligns: &[GridAlign],
    anchors: &[usize],
) {
    vertical_justify_skip(ft, f, spanned, notes, grid_aligns, anchors, (&[], &[]));
}

fn vertical_justify_skip(
    ft: &mut FrameText,
    f: &FrameSpec,
    spanned: bool,
    notes: &designcraft_doc::FootnoteOptions,
    grid_aligns: &[GridAlign],
    anchors: &[usize],
    (skip, prior_shifts): (&[bool], &[f64]),
) {
    if ft.lines.is_empty() || f.opts.vertical_justification == VerticalJustification::Top {
        return;
    }
    if spanned && (f.opts.vertical_justification == VerticalJustification::Justify || skip.iter().any(|&s| s)) {
        return;
    }
    // The frame's bottom edge, with the bottom inset. A column whose last line Top already sets
    // with its descenders past it can't move down, and holds the last baseline of the other
    // columns no lower than its own, so the columns of a frame end on one baseline.
    let edge = f.area.y1 + if f.opts.inset[2].is_finite() { f.opts.inset[2] } else { 0.0 };
    let (held, held_ink) = lowest_held_baseline(&ft.lines, edge);
    // Per column (or all lines together).
    let ncols = if spanned { 1 } else { ft.columns.len().max(1) as u32 };
    for c in 0..ncols {
        if !spanned && skip.get(c as usize).copied().unwrap_or(false) {
            continue;
        }
        let (rooms, follow) = wrap_rooms(ft, f, c, spanned, anchors);
        let idx: Vec<usize> = ft.lines.iter().enumerate().filter(|(_, l)| spanned || l.column == c).map(|(i, _)| i).collect();
        if idx.is_empty() {
            continue;
        }
        let note_top = ft
            .notes
            .iter()
            .filter(|n| spanned || notes.span_columns || n.column == c)
            .map(|n| n.rect.y0 - notes.space_before)
            .fold(f64::INFINITY, f64::min);
        let limit = note_top.min(f.area.y1);
        let tables = ft.tables.iter().filter(|t| spanned || t.column == c).map(|t| t.rect.y1).fold(f64::NEG_INFINITY, f64::max);
        let last_baseline = idx.iter().map(|&i| ft.lines[i].baseline).fold(tables, f64::max);
        let ink_bottom = idx.iter().map(|&i| ft.lines[i].baseline + ft.lines[i].descent).fold(tables, f64::max);
        // Segments of one line (beside an object) share a row and move together.
        let rows: Vec<usize> = idx
            .iter()
            .scan((0usize, f64::NAN), |(row, prev), &i| {
                let b = ft.lines[i].baseline;
                if !prev.is_nan() && (b - *prev).abs() > 1e-9 {
                    *row += 1;
                }
                *prev = b;
                Some(*row)
            })
            .collect();
        let n = rows.last().copied().unwrap_or(0);
        // Lines aligned to the baseline grid move by whole grid steps, so they stay on the grid.
        // With Justify only the last row has to land on the grid (the first row doesn't move).
        let on_grid = |i: usize| {
            let line = &ft.lines[i];
            match grid_aligns.get(line.para) {
                Some(GridAlign::AllLines) => true,
                Some(GridAlign::FirstLineOnly) => line.first_in_para,
                _ => false,
            }
        };
        let center = f.opts.vertical_justification == VerticalJustification::Center;
        // A frame grid's lines move by whole rows, as a baseline grid's move by whole steps. A frame
        // grid comes first, as it does when the lines are placed.
        let rows_step = f.frame_grid.map(|rows| rows.pitch).filter(|p| *p > 0.0 && p.is_finite());
        let step = rows_step.or(f.countable_grid().map(|(_, inc)| inc)).filter(|_| match f.opts.vertical_justification {
            VerticalJustification::Justify => idx.iter().zip(&rows).any(|(&i, &k)| k == n && on_grid(i)),
            _ => idx.iter().any(|&i| on_grid(i)),
        });
        // The bottom of the text is the last baseline, as the top is the first baseline: the
        // descenders of the last line hang below it, into the bottom inset. With Bottom and
        // Justify they stay inside the frame when the text has room to move: above its bottom
        // edge and, in a shaped frame, inside its outline, so the last baseline stays above the
        // inset when the inset is smaller than the descent. When a column's last line is already
        // past the edge, every column's last baseline stops on that column's. A last line that
        // cannot move keeps its descenders where Top sets them, even past the edge. Above
        // footnotes, and in vertical frames, the descenders stay inside the text area, as when
        // the lines are fitted.
        // `space`: the room under the bottom of the text.
        let inside = f.vertical || note_top <= f.area.y1;
        let space = if inside { limit - ink_bottom } else { limit - last_baseline };
        // Lines that move by a frame grid's rows end on the last row that holds their em box, as
        // InDesign's do (observed): the descenders of that row may hang below the frame. A last
        // line that is off the rows keeps its descenders inside, whatever the lines above it.
        let on_rows = rows_step.is_some() && step.is_some() && idx.iter().zip(&rows).any(|(&i, &k)| k == n && on_grid(i));
        let last_inside = !inside && !on_rows && f.opts.vertical_justification != VerticalJustification::Center;
        let bare = f.outline.as_ref().filter(|_| last_inside).map(|o| o.without_inset());
        // Center and Bottom move the lines together: the nearest text wrap under them is the
        // bottom of the room they move down into, so the room is the least any line has before a
        // wrap stops it. Justify checks each row's room below.
        let space = match f.opts.vertical_justification {
            VerticalJustification::Justify => space,
            _ => idx.iter().map(|&i| rooms[i]).fold(space, f64::min),
        };
        let space = if !spanned && f.opts.vertical_justification == VerticalJustification::Center {
            let prior = prior_shifts.get(c as usize).copied().unwrap_or(0.0).max(0.0);
            (space - prior).max(0.0)
        } else {
            space
        };
        if space <= 0.0 {
            continue;
        }
        // The lowest the last row's ink may reach: on the held baseline, but no lower than the
        // frame's edge or the ink the held column already hangs to, so larger descenders in another
        // column don't go further past the edge than the held column's.
        let frame_bottom = if held.is_finite() {
            let desc = idx.iter().zip(&rows).filter(|&(_, &k)| k == n).map(|(&i, _)| ft.lines[i].descent.max(0.0)).fold(0.0, f64::max);
            (held + desc).min(edge.max(held_ink))
        } else {
            edge
        };
        let bottom = bottom_lines(&ft.lines, &idx, &rows);
        // Paragraph Spacing Limit: with Justify the space goes between paragraphs, up to the limit
        // each; what is left spreads over every line (all of it with no limit).
        let mut starts = vec![false; n + 1];
        for (&i, &k) in idx.iter().zip(&rows) {
            if k > 0 && ft.lines[i].first_in_para {
                starts[k] = true;
            }
        }
        let gaps = starts.iter().filter(|s| **s).count();
        let para_limit = f.opts.vj_paragraph_spacing_limit.max(0.0);
        // How far each row moves when the text takes `space` more room.
        let shifts = |space: f64| -> Vec<f64> {
            match f.opts.vertical_justification {
                VerticalJustification::Center => vec![space / 2.0; n + 1],
                VerticalJustification::Bottom => vec![space; n + 1],
                VerticalJustification::Justify if n > 0 => {
                    let para = if gaps > 0 && para_limit > 0.0 { (space / gaps as f64).min(para_limit) } else { 0.0 };
                    let per = (space - para * gaps as f64) / n as f64;
                    let mut shift = vec![0.0; n + 1];
                    for k in 1..=n {
                        shift[k] = shift[k - 1] + per + if starts[k] { para } else { 0.0 };
                    }
                    shift
                }
                _ => vec![0.0; n + 1],
            }
        };
        // Only the last row's descenders hang below the bottom of the text: an earlier line whose
        // ink reaches below the last baseline (tight leading) isn't moved past the text area.
        // In a shaped frame each moved line's slot stays inside the outline from its top down to
        // its baseline: a frame that narrows towards the bottom holds the text higher. An earlier
        // moved line's descenders may cross the outline; with Bottom and Justify the last row's
        // descenders stay inside it (they may reach into its inset), and above footnotes, and in
        // vertical frames, every line's do.
        let in_outline = |l: &Line, dy: f64, last: bool| match &f.outline {
            Some(o) => {
                let b = l.baseline + dy;
                let desc = if inside { l.descent.max(0.0) } else { 0.0 };
                let tol = 1e-6;
                let covers = |s: Vec<(f64, f64)>| s.iter().any(|&(a, z)| a <= l.x0 + tol && z >= l.x1 - tol);
                covers(o.intervals(l.x0, l.x1, (b - l.ascent).max(f.area.y0).min(b), b + desc))
                    && match bare.as_ref().filter(|_| last) {
                        Some(bare) => covers(bare.intervals(l.x0, l.x1, b, b + l.descent.max(0.0))),
                        None => true,
                    }
            }
            None => true,
        };
        // Each row moves no further than a text wrap under it allows. An object that moves with its
        // anchor's row (Justify) lets a later row move its room plus how far the object moves.
        let mut row_of = vec![None; ft.lines.len()];
        for (&i, &k) in idx.iter().zip(&rows) {
            row_of[i] = Some(k);
        }
        let follow: Vec<(usize, usize, f64, f64)> = follow
            .iter()
            .filter_map(|&(i, a, room, pin)| Some((row_of.get(i).copied().flatten()?, row_of.get(a).copied().flatten()?, room.max(0.0), pin)))
            .collect();
        // The object moves only once its anchor's row has moved `pin`.
        let clear = |shift: &[f64]| {
            idx.iter().zip(&rows).all(|(&i, &k)| shift[k] <= rooms[i].max(0.0) + 1e-9)
                && follow.iter().all(|&(k, m, room, pin)| shift[k] <= room + (shift[m] - pin).max(0.0) + 1e-9)
        };
        // The lowest lines are tested first: they are the ones a narrowing outline stops.
        let fits = |shift: &[f64]| {
            idx.iter().zip(&rows).rev().all(|(&i, &k)| {
                let l = &ft.lines[i];
                let ink = l.baseline + l.descent + shift[k];
                let below = if k == n { !last_inside || ink <= frame_bottom + 1e-9 } else { ink <= limit + 1e-9 };
                shift[k] <= 0.0 || (below && in_outline(l, shift[k], bottom[i]))
            }) && clear(shift)
        };
        // The room in 0..=`top` at which a moved line's band (from its top down to its baseline, or
        // to its descent where `inside`), widened by the outline's inset, or the last row's
        // descenders reach one of the outline's corner heights: between two of these each line's
        // fit changes only along the outline's straight edges. Empty when there are more than `MAX_BAND_BREAKS`
        // (the last row's descender breaks have a limit of their own, and are left out when over it).
        const MAX_BAND_BREAKS: usize = 256;
        let band_breaks = |o: &FrameOutline, top: f64| -> Vec<f64> {
            let corners = o.corner_heights();
            let d = o.inset();
            // Each row's shift is linear in the room, apart from Justify's turn where the space
            // between paragraphs reaches the Paragraph Spacing Limit.
            let mut knots = vec![0.0, top];
            let turn = gaps as f64 * para_limit;
            if f.opts.vertical_justification == VerticalJustification::Justify && turn > 0.0 && turn < top {
                knots.insert(1, turn);
            }
            let at: Vec<Vec<f64>> = knots.iter().map(|&c| shifts(c)).collect();
            // The room at which row `k`'s shift reaches `v`.
            let place = |v: f64, k: usize, sink: &mut Vec<f64>| {
                for (c, s) in knots.windows(2).zip(at.windows(2)) {
                    let (s0, s1) = (s[0][k], s[1][k]);
                    if s1 > s0 && v > s0 && v < s1 {
                        sink.push(c[0] + (v - s0) * (c[1] - c[0]) / (s1 - s0));
                    }
                }
            };
            // The breaks of the moved lines' bands, and apart from them the last row's descenders,
            // tested against the outline itself: each has its own limit, so the second kind doesn't
            // cost the first.
            let mut out = Vec::new();
            let mut ink_out = Vec::new();
            for (&i, &k) in idx.iter().zip(&rows) {
                let l = &ft.lines[i];
                let desc = if inside { l.descent.max(0.0) } else { 0.0 };
                let ink = (bare.is_some() && bottom[i]).then(|| l.baseline + l.descent.max(0.0));
                for &y in &corners {
                    for v in [y + d - (l.baseline - l.ascent), y - d - (l.baseline + desc)] {
                        place(v, k, &mut out);
                    }
                    if let Some(e) = ink {
                        place(y - e, k, &mut ink_out);
                    }
                    if out.len() > MAX_BAND_BREAKS {
                        return Vec::new();
                    }
                }
            }
            if ink_out.len() <= MAX_BAND_BREAKS {
                out.append(&mut ink_out);
            }
            out
        };
        // In a rectangular frame fit decreases monotonically as the shift grows. A shaped
        // frame can narrow and widen again, so scan from the largest shift before refining the
        // first fitting interval. The scan takes even steps, the band breaks and a room on each
        // side of every band break, so a band that fits over less room than one step is found
        // too. This also bounds the room used for baseline-grid quantization and preserves
        // clearance from fixed and anchor-following wraps.
        let most_room = |top: f64| -> f64 {
            if fits(&shifts(top)) {
                return top;
            }
            let (mut lo, mut hi) = if let Some(o) = &f.outline {
                let steps = top.ceil().clamp(64.0, 512.0) as usize;
                // Each try is marked when it is a band break; only the gaps next to a break get a
                // try in their middle.
                let mut marked: Vec<(f64, bool)> = (0..steps).map(|j| (top * j as f64 / steps as f64, false)).collect();
                marked.extend(band_breaks(o, top).into_iter().map(|c| (c, true)));
                marked.push((top, false));
                marked.sort_by(|a, b| a.0.total_cmp(&b.0));
                marked.dedup_by(|a, b| {
                    let same = (a.0 - b.0).abs() < 1e-9;
                    b.1 |= same && a.1;
                    same
                });
                let mut tries: Vec<f64> = marked.windows(2).filter(|w| w[0].1 || w[1].1).map(|w| (w[0].0 + w[1].0) / 2.0).collect();
                tries.extend(marked.iter().map(|m| m.0));
                tries.sort_by(f64::total_cmp);
                let mut found = (0.0, top);
                for w in tries.windows(2).rev() {
                    if fits(&shifts(w[0])) {
                        found = (w[0], w[1]);
                        break;
                    }
                }
                found
            } else {
                (0.0, top)
            };
            for _ in 0..60 {
                let mid = (lo + hi) / 2.0;
                if fits(&shifts(mid)) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        let shift = match step {
            None => shifts(most_room(space)),
            // A step so small that the room holds more steps than an f64 can count: the lines take
            // the room as they do without a grid, and stay within one step of a grid line.
            Some(inc) if !(space / inc).is_finite() => shifts(most_room(space)),
            Some(inc) => {
                // The room one grid step takes: Center moves the lines by half the room.
                let unit = if center { 2.0 * inc } else { inc };
                let room = most_room(if center { 2.0 * space } else { space });
                // The last baseline stays above the bottom of the text, and the rows above it fit.
                let most = (space / inc + 1e-9).floor().min((room / unit + 1e-9).floor()).max(0.0);
                // Bottom and Justify take the lowest grid line, Center the one nearest the middle.
                // In a frame grid Center counts the free rows and leaves the odd one after the
                // lines (InDesign, observed: 2 lines in 17 rows start on row 7, not 8).
                let middle = if rows_step.is_some() { ((space / inc + 1e-9).floor() / 2.0).floor() } else { (space / 2.0 / inc).round() };
                let target = if center { middle.min(most) } else { most };
                // A shaped frame can narrow and widen again, so the target step may not fit: take
                // the fitting step nearest it, up to `most` (the lower one on a tie, and no step
                // when that is as near), and leave the lines in place when none within
                // `MAX_GRID_TRIES` steps of it fits.
                const MAX_GRID_TRIES: usize = 512;
                let mut steps = 0.0;
                for d in 0..MAX_GRID_TRIES {
                    let (below, above) = (target - d as f64, target + d as f64);
                    if below <= 0.0 {
                        break;
                    }
                    if fits(&shifts(below * unit)) {
                        steps = below;
                        break;
                    }
                    if d > 0 && above <= most && fits(&shifts(above * unit)) {
                        steps = above;
                        break;
                    }
                }
                // With no step taken the lines stay put, even when Center's doubled step overflows.
                shifts(if steps > 0.0 { steps * unit } else { 0.0 })
            }
        };
        let before: Vec<f64> = idx.iter().map(|&i| ft.lines[i].baseline).collect();
        for (&i, &k) in idx.iter().zip(&rows) {
            ft.lines[i].baseline += shift[k];
        }
        // A drop cap moves with its line.
        for (&i, b) in idx.iter().zip(before) {
            let line = &mut ft.lines[i];
            let dy = line.baseline - b;
            if let Some(dc) = &mut line.drop_cap {
                dc.baseline += dy;
                dc.rect.y0 += dy;
                dc.rect.y1 += dy;
            }
        }
    }
}

struct WrapVjInput<'a, 'd> {
    doc: &'d Document,
    story: &'a Story,
    frames: &'a [FrameSpec],
    opts: &'a ComposeOptions,
    db: &'a FontDb,
    prep: &'a StoryPrep<'d>,
    out: &'a ComposedStory,
    init_notes: &'a Notes,
    snaps: &'a [Snapshot],
    note_snaps: &'a [(u32, Option<usize>, usize)],
    init_info: &'a [ParaInfo],
    span_paras: &'a [bool],
    split_paras: &'a [bool],
    grid_paras: &'a [GridAlign],
    styles_tab: &'a [RunStyle],
}

#[derive(Clone, Copy)]
struct TrialMetrics {
    first_baseline: f64,
    last_baseline: f64,
    slack: f64,
    wrap_room: f64,
}

const MAX_WRAP_VJ_TRIALS: usize = 256;
const MAX_WRAP_VJ_TRIAL_WORK: usize = 8_192;

struct TrialBudget {
    trials_left: usize,
    work_left: usize,
    exhausted: bool,
}

impl TrialBudget {
    fn new() -> Self {
        Self { trials_left: MAX_WRAP_VJ_TRIALS, work_left: MAX_WRAP_VJ_TRIAL_WORK, exhausted: false }
    }

    fn consume(&mut self, work: usize) -> bool {
        if self.exhausted || self.trials_left == 0 || self.work_left < work {
            self.exhausted = true;
            return false;
        }
        self.trials_left -= 1;
        self.work_left -= work;
        true
    }

    fn consume_extra(&mut self, extra: usize) -> bool {
        if self.exhausted || self.work_left < extra {
            self.exhausted = true;
            return false;
        }
        self.work_left -= extra;
        true
    }
}

struct ColTarget<'a> {
    fi: usize,
    col_idx: usize,
    spanned: bool,
    start_byte: usize,
    end_byte: usize,
    last_para: usize,
    trial_end_para: usize,
    last_para_end: usize,
    table_frags: Vec<(u64, usize, Vec<usize>)>,
    has_more_in_last_para: bool,
    grid_step: Option<f64>,
    edge: f64,
    held: f64,
    held_ink: f64,
    bare: Option<&'a FrameOutline>,
    balance_frames: usize,
}

struct EvalCtx<'a, 'd> {
    doc: &'d Document,
    story: &'a Story,
    frames: &'a [FrameSpec],
    opts: &'a ComposeOptions,
    db: &'a FontDb,
    prep: &'a StoryPrep<'d>,
    init_ft: &'a FrameText,
    grid_paras: &'a [GridAlign],
    anchors: &'a [usize],
    target: &'a ColTarget<'a>,
    trial_seed: Option<&'a TrialSeed<'a>>,
}

fn frame_needs_wrap_vj(f: &FrameSpec) -> bool {
    matches!(f.opts.vertical_justification, VerticalJustification::Bottom | VerticalJustification::Center)
        && f.opts.path.is_none()
        && f.exclusions.iter().any(|e| e.after.is_none() && matches!(e.mode, WrapMode::BoundingBox | WrapMode::Contour | WrapMode::JumpObject))
}

fn column_needs_wrap_vj(f: &FrameSpec, col: Rect, min_size: f64) -> bool {
    let sliver = min_size * 1.5;
    f.exclusions.iter().any(|e| {
        if e.after.is_some() {
            return false;
        }
        let r = e.rect;
        if !(r.x0 < col.x1 && r.x1 > col.x0 && r.y0 < col.y1 && r.y1 > col.y0) {
            return false;
        }
        match e.mode {
            WrapMode::None | WrapMode::JumpToNextColumn => false,
            WrapMode::JumpObject => r.y1 < col.y1,
            WrapMode::BoundingBox | WrapMode::Contour if e.contour.is_some() => true,
            WrapMode::BoundingBox | WrapMode::Contour => {
                if r.y0 <= col.y0 && r.y1 >= col.y1 {
                    false
                } else if r.y1 < col.y1 {
                    true
                } else {
                    let open_width = match e.side {
                        WrapSide::LeftSide => (r.x0 - col.x0).max(0.0),
                        WrapSide::RightSide => (col.x1 - r.x1).max(0.0),
                        WrapSide::LargestArea | WrapSide::BothSides | WrapSide::TowardsSpine | WrapSide::AwayFromSpine => {
                            (r.x0 - col.x0).max(col.x1 - r.x1).max(0.0)
                        }
                    };
                    open_width >= sliver && open_width > 1e-3
                }
            }
        }
    })
}

fn set_col_shift(top_shifts: &mut [Vec<f64>], fi: usize, col_idx: usize, spanned: bool, shift: f64) {
    if let Some(cols) = top_shifts.get_mut(fi) {
        if spanned {
            cols.fill(shift);
        } else if let Some(s) = cols.get_mut(col_idx) {
            *s = shift;
        }
    }
}

fn set_col_settled(settled: &mut [Vec<bool>], fi: usize, col_idx: usize, spanned: bool, value: bool) {
    if let Some(cols) = settled.get_mut(fi) {
        if spanned {
            cols.fill(value);
        } else if let Some(s) = cols.get_mut(col_idx) {
            *s = value;
        }
    }
}

fn tables_match_target(trial_ft: &FrameText, t: &ColTarget<'_>, t_last_para: &mut usize) -> bool {
    let mut t_tables = 0usize;
    for tb in trial_ft.tables.iter().filter(|tb| t.spanned || tb.column as usize == t.col_idx) {
        let Some((exp_id, exp_anchor, exp_rows)) = t.table_frags.get(t_tables) else {
            return false;
        };
        if tb.table != *exp_id
            || tb.anchor != *exp_anchor
            || tb.rows.len() != exp_rows.len()
            || !tb.rows.iter().zip(exp_rows).all(|(&(r, _, _), &er)| r == er)
        {
            return false;
        }
        t_tables += 1;
        if let Some(l) = trial_ft.lines.get(tb.line) {
            *t_last_para = (*t_last_para).max(l.para);
        }
    }
    t_tables == t.table_frags.len()
}

/// Returns `None` when `e` belongs to an unclamped own-story anchored object moving freely with
/// this column (skipped during Bottom/Center validation, matching `wrap_rooms`), or `Some(shift_y)`
/// giving the candidate vertical displacement from `e`'s previous-pass position (`0.0` for fixed
/// exclusions, `cand_y - prev_y` for `keep_within_column` anchor-relative objects).
fn exclusion_fixed_shift_y(f: &FrameSpec, ft: &FrameText, col_idx: usize, spanned: bool, anchors: &[usize], e: &Exclusion) -> Option<f64> {
    let Some(after) = e.after else {
        return Some(0.0);
    };
    let Some(o) = ft
        .objects
        .iter()
        .find(|o| anchors.get(o.index) == Some(&after) && ft.lines.get(o.line).is_some_and(|l| spanned || l.column as usize == col_idx))
    else {
        return Some(0.0);
    };
    match &o.object.position {
        designcraft_doc::AnchorPosition::Inline { .. } | designcraft_doc::AnchorPosition::AboveLine { .. } => None,
        designcraft_doc::AnchorPosition::Custom { y_relative, keep_within_column, y_offset, object_point, .. }
            if *y_relative == designcraft_doc::anchored::AnchorRelative::Anchor =>
        {
            if !keep_within_column {
                return None;
            }
            let l = ft.lines.get(o.line)?;
            let col = ft.columns.get(l.column as usize).copied().unwrap_or(f.area);
            let h = o.size.1;
            let ofy = [0.0, 0.5, 1.0][(*object_point / 3).min(2) as usize];
            let (lo, hi) = (col.y0, (col.y1 - h).max(col.y0));
            let place = |b: f64| b + y_offset - h * ofy;
            let cand_y = place(l.baseline).clamp(lo, hi);
            let prev_y = e.anchor_baseline.map_or(cand_y, |b| place(b).clamp(lo, hi));
            Some(if cand_y.is_finite() && prev_y.is_finite() { cand_y - prev_y } else { 0.0 })
        }
        designcraft_doc::AnchorPosition::Custom { .. } => Some(0.0),
    }
}

fn table_overlaps_fixed_wrap(ctx: &EvalCtx<'_, '_>, f: &FrameSpec, ft: &FrameText, tb: &TableFrag) -> bool {
    const EPS: f64 = 1e-6;
    let col = ft.columns.get(tb.column as usize).copied().unwrap_or(f.area);
    let col = Rect { x0: col.x0.min(tb.rect.x0), x1: col.x1.max(tb.rect.x1), ..col };
    let meets = |(a, b): (f64, f64)| a < tb.rect.x1 - EPS && b > tb.rect.x0 + EPS;
    let sided = |e: &Exclusion, (a, b): (f64, f64)| -> Option<(f64, f64)> {
        let r = e.rect;
        (a < col.x1 && b > col.x0).then_some(match e.side {
            WrapSide::LeftSide => (a, f64::INFINITY),
            WrapSide::RightSide => (f64::NEG_INFINITY, b),
            WrapSide::LargestArea if r.x0 - col.x0 >= col.x1 - r.x1 => (a, f64::INFINITY),
            WrapSide::LargestArea => (f64::NEG_INFINITY, b),
            WrapSide::BothSides | WrapSide::TowardsSpine | WrapSide::AwayFromSpine => (a, b),
        })
    };
    f.exclusions
        .iter()
        .filter(|e| e.wraps_line(tb.anchor))
        .filter_map(|e| exclusion_fixed_shift_y(f, ft, ctx.target.col_idx, ctx.target.spanned, ctx.anchors, e).map(|dy| (e, dy)))
        .any(|(ex, shift_y)| {
            let r = Rect { y0: ex.rect.y0 + shift_y, y1: ex.rect.y1 + shift_y, ..ex.rect };
            let overlaps_y = r.y0 < tb.rect.y1 - EPS && r.y1 > tb.rect.y0 + EPS;
            match ex.mode {
                WrapMode::None => false,
                WrapMode::JumpToNextColumn => tb.rect.y1 > r.y0 + EPS && r.x0 < col.x1 && r.x1 > col.x0,
                WrapMode::JumpObject => overlaps_y && r.x0 < col.x1 && r.x1 > col.x0,
                WrapMode::BoundingBox | WrapMode::Contour if overlaps_y => match &ex.contour {
                    Some(c) => c.band_spans(tb.rect.y0 - shift_y, tb.rect.y1 - shift_y).into_iter().any(|x| sided(ex, x).is_some_and(meets)),
                    None => sided(ex, (r.x0, r.x1)).is_some_and(meets),
                },
                WrapMode::BoundingBox | WrapMode::Contour => false,
            }
        })
}

fn eval_wrap_vj_shift(ctx: &EvalCtx<'_, '_>, top_shifts: &mut [Vec<f64>], budget: &mut TrialBudget, shift: f64) -> Option<TrialMetrics> {
    if !shift.is_finite() || shift < 0.0 {
        return None;
    }
    let t = ctx.target;
    let np = ctx.prep.para_ranges.len();
    let work_for = |seed: Option<&TrialSeed<'_>>| {
        let start_pi = seed.map_or(0, |s| s.start_pi);
        let trial_paras =
            if t.balance_frames == 0 { t.trial_end_para.saturating_sub(start_pi).saturating_add(1).min(np) } else { np.saturating_sub(start_pi) };
        let setup_work = (ctx.prep.total_cols.max(ctx.frames.len()) / 64)
            .saturating_add(ctx.story.notes.len() / 64)
            .saturating_add(start_pi / 256)
            .saturating_add(ctx.init_ft.notes.len());
        trial_paras.saturating_add(setup_work).max(1)
    };
    let seeded_work = work_for(ctx.trial_seed);
    if !budget.consume(seeded_work) {
        return None;
    }
    set_col_shift(top_shifts, t.fi, t.col_idx, t.spanned, shift);
    let run_trial = |seed: Option<&TrialSeed<'_>>| {
        compose_run(
            ctx.doc,
            ctx.story,
            ctx.frames,
            ctx.opts,
            ctx.db,
            ComposePass::Resolved {
                vj: &VjLayout { top_shifts, settled: &[], unshifted_heights: &[], trial_end_para: Some(t.trial_end_para), trial_seed: seed },
                prep: ctx.prep,
            },
        )
    };
    let (trial_out, _) = match run_trial(ctx.trial_seed) {
        Some(done) => done,
        None if ctx.trial_seed.is_some() => {
            let extra = work_for(None).saturating_sub(seeded_work);
            if extra > 0 && !budget.consume_extra(extra) {
                return None;
            }
            run_trial(None)?
        }
        None => return None,
    };
    let f = ctx.frames.get(t.fi)?;
    let trial_ft = trial_out.frames.get(t.fi)?;
    let t_idx: Vec<usize> = trial_ft.lines.iter().enumerate().filter(|(_, l)| t.spanned || l.column as usize == t.col_idx).map(|(i, _)| i).collect();
    let first_line = t_idx.first().and_then(|&i| trial_ft.lines.get(i))?;
    let t_start = first_line.range.start;
    let t_end = t_idx.iter().map(|&i| trial_ft.lines[i].range.end).max().unwrap_or(t_start);
    let mut t_last_para = t_idx.iter().map(|&i| trial_ft.lines[i].para).max().unwrap_or(0);
    if !tables_match_target(trial_ft, t, &mut t_last_para) || t_start != t.start_byte || t_end != t.end_byte || t_last_para != t.last_para {
        return None;
    }
    if !t.has_more_in_last_para {
        if !trial_out.overset_at.is_none_or(|b| b > t.last_para_end) {
            return None;
        }
        let after_col = |fj: usize, col: u32| fj > t.fi || (fj == t.fi && !t.spanned && col as usize > t.col_idx);
        let spilled = trial_out.frames.iter().enumerate().any(|(fj, frame_t)| {
            frame_t.lines.iter().any(|l| after_col(fj, l.column) && l.para <= t.last_para)
                || frame_t.tables.iter().any(|tb| after_col(fj, tb.column) && frame_t.lines.get(tb.line).is_some_and(|l| l.para <= t.last_para))
        });
        if spilled {
            return None;
        }
    }
    let notes = &ctx.doc.footnote_options;
    let note_top = trial_ft
        .notes
        .iter()
        .filter(|n| t.spanned || notes.span_columns || n.column as usize == t.col_idx)
        .map(|n| n.rect.y0 - notes.space_before)
        .fold(f64::INFINITY, f64::min);
    let limit = note_top.min(f.area.y1);
    let inside = f.vertical || note_top <= f.area.y1;
    let rows: Vec<usize> = t_idx
        .iter()
        .scan((0usize, f64::NAN), |(row, prev), &i| {
            let b = trial_ft.lines[i].baseline;
            if !prev.is_nan() && (b - *prev).abs() > 1e-9 {
                *row += 1;
            }
            *prev = b;
            Some(*row)
        })
        .collect();
    let n = rows.last().copied().unwrap_or(0);
    let rows_step = f.frame_grid.map(|rows| rows.pitch).filter(|p| *p > 0.0 && p.is_finite());
    let on_grid = |i: usize| {
        let line = &trial_ft.lines[i];
        match ctx.grid_paras.get(line.para) {
            Some(GridAlign::AllLines) => true,
            Some(GridAlign::FirstLineOnly) => line.first_in_para,
            _ => false,
        }
    };
    let on_rows = rows_step.is_some() && t.grid_step.is_some() && t_idx.iter().zip(&rows).any(|(&i, &k)| k == n && on_grid(i));
    let last_inside = !inside && !on_rows && f.opts.vertical_justification != VerticalJustification::Center;
    let bottom = bottom_lines(&trial_ft.lines, &t_idx, &rows);
    let frame_bottom = if t.held.is_finite() {
        let desc = t_idx.iter().zip(&rows).filter(|&(_, &k)| k == n).map(|(&i, _)| trial_ft.lines[i].descent.max(0.0)).fold(0.0, f64::max);
        (t.held + desc).min(t.edge.max(t.held_ink))
    } else {
        t.edge
    };
    let mut slack = f64::INFINITY;
    let mut last_baseline = f64::NEG_INFINITY;
    for (&i, &k) in t_idx.iter().zip(&rows) {
        let l = &trial_ft.lines[i];
        let ink = l.baseline + l.descent;
        last_baseline = last_baseline.max(l.baseline);
        if inside {
            if ink > limit + 1e-9 {
                return None;
            }
            slack = slack.min(limit - ink);
        } else if k == n {
            if l.baseline > limit + 1e-9 {
                return None;
            }
            slack = slack.min(limit - l.baseline);
            if last_inside {
                if ink > frame_bottom + 1e-9 {
                    return None;
                }
                slack = slack.min(frame_bottom - ink);
            }
        } else {
            if ink > limit + 1e-9 {
                return None;
            }
            slack = slack.min(limit - ink);
        }
        if last_inside
            && bottom[i]
            && let Some(b) = t.bare
        {
            let spans = b.intervals(l.x0, l.x1, l.baseline, l.baseline + l.descent.max(0.0));
            if !spans.iter().any(|&(a, z)| a <= l.x0 + 1e-6 && z >= l.x1 - 1e-6) {
                return None;
            }
        }
    }
    for tb in trial_ft.tables.iter().filter(|tb| t.spanned || tb.column as usize == t.col_idx) {
        if tb.rect.y1 > limit + 1e-9 || (shift > 0.0 && table_overlaps_fixed_wrap(ctx, f, trial_ft, tb)) {
            return None;
        }
        slack = slack.min(limit - tb.rect.y1);
        last_baseline = last_baseline.max(tb.rect.y1);
    }
    let first_baseline = first_line.baseline;
    if !(first_baseline.is_finite() && last_baseline.is_finite() && slack.is_finite()) {
        return None;
    }
    let wrap_room = if f.opts.vertical_justification == VerticalJustification::Center && t.grid_step.is_some() {
        let (rooms, _) = wrap_rooms(trial_ft, f, t.col_idx as u32, t.spanned, ctx.anchors);
        t_idx.iter().map(|&i| rooms[i]).fold(f64::INFINITY, f64::min)
    } else {
        f64::INFINITY
    };
    Some(TrialMetrics { first_baseline, last_baseline, slack: slack.max(0.0), wrap_room: wrap_room.max(0.0) })
}

fn build_trial_seed<'a>(
    input: &WrapVjInput<'a, '_>,
    top_shifts: &[Vec<f64>],
    fi: usize,
    c: usize,
    group_cols: bool,
    seed_whole_frame: bool,
    idx: &[usize],
) -> Option<TrialSeed<'a>> {
    let ft = input.out.frames.get(fi)?;
    let start_para = if seed_whole_frame {
        ft.lines.iter().map(|l| l.para).chain(ft.tables.iter().filter_map(|tb| ft.lines.get(tb.line).map(|l| l.para))).min()
    } else {
        idx.iter()
            .map(|&i| ft.lines[i].para)
            .chain(ft.tables.iter().filter(|tb| tb.column as usize == c).filter_map(|tb| ft.lines.get(tb.line).map(|l| l.para)))
            .min()
    };
    let mut start_pi = start_para.unwrap_or(0);
    while start_pi > 0 {
        if let Some(prev) = input.init_info.get(start_pi - 1) {
            let prev_in_target = if seed_whole_frame { prev.end.0 == fi } else { prev.end == (fi, c) };
            if prev.keep_with_next > 0 || prev_in_target {
                start_pi -= 1;
                continue;
            }
        }
        if let Some(snap) = input.snaps.get(start_pi) {
            if snap.cur.split.is_some() {
                start_pi = 0;
                break;
            }
            if snap.cur.fi == fi && snap.cur.band.para < start_pi {
                start_pi = snap.cur.band.para;
                continue;
            }
        }
        break;
    }
    if start_pi == 0 || input.init_info.len() < start_pi {
        return None;
    }
    let (snap, &note_snap) = (input.snaps.get(start_pi)?, input.note_snaps.get(start_pi)?);
    if snap.cur.split.is_some() {
        return None;
    }
    let seed_valid = if snap.cur.fi < fi {
        top_shifts.get(snap.cur.fi).is_some_and(|cols| cols.iter().all(|&s| s == 0.0))
    } else if snap.cur.fi == fi && !group_cols && snap.cur.col < c {
        top_shifts.get(fi).and_then(|cols| cols.get(snap.cur.col..c)).is_some_and(|cols| cols.iter().all(|&s| s == 0.0))
    } else {
        snap.cur.fi == fi && (group_cols || snap.cur.col == c)
    };
    seed_valid.then(|| TrialSeed {
        start_pi,
        snap,
        note_snap,
        init_frame: input.out.frames.get(snap.cur.fi),
        init_notes: input.init_notes,
        init_info: &input.init_info[..start_pi],
    })
}

fn mark_balanced_settled(settled: &mut [Vec<bool>], fi: usize, f: &FrameSpec, ft: &FrameText, cols: &[Rect], styles_tab: &[RunStyle]) {
    for (k, &col) in cols.iter().enumerate() {
        let col_min_size = ft
            .lines
            .iter()
            .filter(|l| l.column as usize == k)
            .flat_map(|l| l.glyphs.iter())
            .filter_map(|g| styles_tab.get(g.style as usize).map(|s| s.size))
            .filter(|s| s.is_finite() && *s > 0.0)
            .fold(f64::INFINITY, f64::min);
        let col_min_size = if col_min_size.is_finite() { col_min_size } else { 0.0 };
        if column_needs_wrap_vj(f, col, col_min_size) {
            set_col_settled(settled, fi, k, false, true);
        }
    }
}

fn resolve_wrap_vj(input: WrapVjInput<'_, '_>) -> Option<(Vec<Vec<f64>>, Vec<Vec<bool>>)> {
    let WrapVjInput {
        doc,
        story,
        frames,
        opts,
        db,
        prep,
        out,
        init_notes: _,
        snaps: _,
        note_snaps: _,
        init_info: _,
        span_paras,
        split_paras,
        grid_paras,
        styles_tab,
    } = input;
    let orig_cols = &prep.orig_cols;
    let mut top_shifts: Vec<Vec<f64>> = orig_cols.iter().map(|c| vec![0.0; c.len().max(1)]).collect();
    let mut settled: Vec<Vec<bool>> = orig_cols.iter().map(|c| vec![false; c.len().max(1)]).collect();
    let mut any_settled = false;
    let mut budget = TrialBudget::new();
    let para_ranges = &prep.para_ranges;
    let balance_frames = prep.balance_frames;
    'frames: for (fi, (f, ft)) in frames.iter().zip(&out.frames).enumerate() {
        if !frame_needs_wrap_vj(f) || ft.lines.is_empty() {
            continue;
        }
        let edge = f.area.y1 + if f.opts.inset[2].is_finite() { f.opts.inset[2] } else { 0.0 };
        let (held, held_ink) = lowest_held_baseline(&ft.lines, edge);
        let spanned = (ft.columns.len() > 1 && ft.lines.iter().any(|l| span_paras.get(l.para) == Some(&true)))
            || ft.lines.iter().any(|l| split_paras.get(l.para) == Some(&true));
        let balanced = !spanned && ft.columns.len() > 1 && f.opts.balance_columns;
        let group_cols = spanned || balanced;
        let ncols = if group_cols { 1 } else { orig_cols[fi].len().max(1) };
        let bare = f.outline.as_ref().filter(|_| f.opts.vertical_justification != VerticalJustification::Center).map(|o| o.without_inset());
        let frame_last_para =
            ft.lines.iter().map(|l| l.para).chain(ft.tables.iter().filter_map(|tb| ft.lines.get(tb.line).map(|l| l.para))).max().unwrap_or(0);
        let has_spanning_notes = !group_cols && orig_cols[fi].len() > 1 && doc.footnote_options.span_columns && !ft.notes.is_empty();
        let seed_whole_frame = group_cols || (!group_cols && orig_cols[fi].len() > 1 && doc.footnote_options.span_columns && !story.notes.is_empty());
        for c in 0..ncols {
            let idx: Vec<usize> = ft.lines.iter().enumerate().filter(|(_, l)| group_cols || l.column as usize == c).map(|(i, _)| i).collect();
            if idx.is_empty() {
                continue;
            }
            let min_size = idx
                .iter()
                .flat_map(|&i| ft.lines[i].glyphs.iter())
                .filter_map(|g| styles_tab.get(g.style as usize).map(|s| s.size))
                .filter(|s| s.is_finite() && *s > 0.0)
                .fold(f64::INFINITY, f64::min);
            let min_size = if min_size.is_finite() { min_size } else { 0.0 };
            let needs_reflow = if group_cols {
                orig_cols[fi].iter().any(|&col| column_needs_wrap_vj(f, col, min_size))
                    || orig_cols[fi].first().is_some_and(|&first_col| {
                        let mut last_para = None;
                        idx.iter().any(|&i| {
                            let p = ft.lines[i].para;
                            if last_para == Some(p) || span_paras.get(p) != Some(&true) {
                                return false;
                            }
                            last_para = Some(p);
                            story.paras.get(p).is_some_and(|para| {
                                let span = doc.styles.resolve_para(para).0.span_columns;
                                column_needs_wrap_vj(f, span_rect(&orig_cols[fi], first_col, span), min_size)
                            })
                        })
                    })
            } else {
                orig_cols[fi].get(c).is_some_and(|&col| column_needs_wrap_vj(f, col, min_size))
            };
            if !needs_reflow {
                continue;
            }
            let (col_y0, col_height) = if group_cols {
                (f.area.y0, f.area.height().max(0.0))
            } else {
                let Some(&col) = orig_cols[fi].get(c) else { continue };
                (col.y0, (col.y1 - col.y0).max(0.0))
            };
            if !col_y0.is_finite() || !col_height.is_finite() || col_height <= 0.0 {
                continue;
            }
            let start_byte = ft.lines[idx[0]].range.start;
            let end_byte = idx.iter().map(|&i| ft.lines[i].range.end).max().unwrap_or(start_byte);
            let mut last_para = idx.iter().map(|&i| ft.lines[i].para).max().unwrap_or(0);
            let mut table_frags = Vec::new();
            for tb in ft.tables.iter().filter(|tb| group_cols || tb.column as usize == c) {
                table_frags.push((tb.table, tb.anchor, tb.rows.iter().map(|&(r, _, _)| r).collect()));
                if let Some(l) = ft.lines.get(tb.line) {
                    last_para = last_para.max(l.para);
                }
            }
            let last_para_end = para_ranges.get(last_para).map_or(0, |r| r.end);
            let after_col = |fj: usize, col: u32| fj > fi || (fj == fi && !group_cols && col as usize > c);
            let overset_here = out.overset_at.is_some_and(|b| b <= last_para_end);
            let more_after = out.frames.iter().enumerate().any(|(fj, frame_t)| {
                frame_t.lines.iter().any(|l| after_col(fj, l.column) && l.para == last_para)
                    || frame_t.tables.iter().any(|tb| after_col(fj, tb.column) && frame_t.lines.get(tb.line).is_some_and(|l| l.para == last_para))
            });
            let has_more_in_last_para = overset_here || more_after;
            let next_visible_para = (!has_more_in_last_para)
                .then(|| ((last_para + 1)..para_ranges.len()).find(|&p| !prep.deleted.get(p).copied().unwrap_or(false)))
                .flatten();
            let trial_end_para = last_para.max(if has_spanning_notes { frame_last_para } else { 0 }).max(next_visible_para.unwrap_or(0));
            let top_first_baseline = ft.lines[idx[0]].baseline;
            let on_grid = |i: usize| {
                let line = &ft.lines[i];
                match grid_paras.get(line.para) {
                    Some(GridAlign::AllLines) => true,
                    Some(GridAlign::FirstLineOnly) => line.first_in_para,
                    _ => false,
                }
            };
            let rows_step = f.frame_grid.map(|rows| rows.pitch).filter(|p| *p > 0.0 && p.is_finite());
            let grid_step = rows_step.or(f.countable_grid().map(|(_, inc)| inc)).filter(|_| idx.iter().any(|&i| on_grid(i)));
            let anchors: &[usize] = if ft.objects.is_empty() { &[] } else { prep.anchors(story) };
            let trial_seed = build_trial_seed(&input, &top_shifts, fi, c, group_cols, seed_whole_frame, &idx);
            let target = ColTarget {
                fi,
                col_idx: c,
                spanned: group_cols,
                start_byte,
                end_byte,
                last_para,
                trial_end_para,
                last_para_end,
                table_frags,
                has_more_in_last_para,
                grid_step,
                edge,
                held,
                held_ink,
                bare: bare.as_ref(),
                balance_frames,
            };
            let ctx =
                EvalCtx { doc, story, frames, opts, db, prep, init_ft: ft, grid_paras, anchors, target: &target, trial_seed: trial_seed.as_ref() };
            let Some(m0) = eval_wrap_vj_shift(&ctx, &mut top_shifts, &mut budget, 0.0) else {
                set_col_shift(&mut top_shifts, fi, c, group_cols, 0.0);
                if budget.exhausted {
                    break 'frames;
                }
                continue;
            };
            let ascent_pad = (ft.lines[idx[0]].ascent - (top_first_baseline - col_y0)).max(0.0);
            let (max_shift, max_m) = find_max_wrap_vj_shift(&ctx, &mut top_shifts, &mut budget, f, (col_y0, col_height, ascent_pad), m0);
            if budget.exhausted {
                set_col_shift(&mut top_shifts, fi, c, group_cols, 0.0);
                break 'frames;
            }
            let chosen = match f.opts.vertical_justification {
                VerticalJustification::Bottom => max_shift,
                VerticalJustification::Center => {
                    choose_center_wrap_vj_shift(&ctx, &mut top_shifts, &mut budget, top_first_baseline, m0, (max_shift, max_m), grid_step)
                }
                _ => 0.0,
            };
            if budget.exhausted {
                set_col_shift(&mut top_shifts, fi, c, group_cols, 0.0);
                break 'frames;
            }
            set_col_shift(&mut top_shifts, fi, c, group_cols, chosen);
            if spanned {
                set_col_settled(&mut settled, fi, c, true, true);
            } else if balanced {
                mark_balanced_settled(&mut settled, fi, f, ft, &orig_cols[fi], styles_tab);
            } else {
                set_col_settled(&mut settled, fi, c, false, true);
            }
            any_settled = true;
        }
    }
    any_settled.then_some((top_shifts, settled))
}

const MAX_CONTOUR_SCAN_EDGES: usize = 16;

fn collect_contour_edges(c: &Contour, dy: f64, col_y0: f64, col_height: f64, min_s: f64, out: &mut Vec<(f64, bool, f64)>) {
    let y_off = if c.offset[1].is_finite() { c.offset[1] } else { 0.0 };
    let mut push = |y: f64, ring_bottom: bool, weight: f64| {
        let s = y + y_off + dy - col_y0;
        if s.is_finite() && s > min_s + 1e-7 && s < col_height - 1e-7 {
            out.push((s, ring_bottom, if weight.is_finite() { weight.max(0.0) } else { 0.0 }));
        }
    };
    let mut runs: Vec<(f64, f64, f64, f64)> = Vec::new();
    for ring in c.rings.iter().chain(&c.clip).chain(&c.graphic_clip) {
        runs.clear();
        let (mut min_x, mut max_x, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &p in ring {
            if !(p.x.is_finite() && p.y.is_finite()) {
                continue;
            }
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
            if let Some(last) = runs.last_mut().filter(|last| (p.y - last.0).abs() <= 1e-3 && (p.y - last.1).abs() <= 1e-3) {
                last.0 = last.0.min(p.y);
                last.1 = last.1.max(p.y);
                last.2 = last.2.min(p.x);
                last.3 = last.3.max(p.x);
            } else {
                runs.push((p.y, p.y, p.x, p.x));
            }
        }
        if max_y.is_finite() {
            push(max_y, true, (max_x - min_x).max(0.0));
        }
        if runs.len() >= 2
            && let (Some(&first), Some(&last)) = (runs.first(), runs.last())
            && first.1.max(last.1) - first.0.min(last.0) <= 1e-3
        {
            runs.pop();
            if let Some(first_mut) = runs.first_mut() {
                first_mut.0 = first_mut.0.min(last.0);
                first_mut.1 = first_mut.1.max(last.1);
                first_mut.2 = first_mut.2.min(last.2);
                first_mut.3 = first_mut.3.max(last.3);
            }
        }
        let m = runs.len();
        if m >= 2 {
            for i in 0..m {
                let (Some(&(y_min, y_max, x0, x1)), Some(&prev), Some(&next)) = (runs.get(i), runs.get((i + m - 1) % m), runs.get((i + 1) % m))
                else {
                    continue;
                };
                let width = (x1 - x0).max(0.0);
                let (cur_mid, prev_mid, next_mid) = (y_min + y_max, prev.0 + prev.1, next.0 + next.1);
                let is_local_max = prev_mid < cur_mid && next_mid < cur_mid;
                let is_local_min = prev_mid > cur_mid && next_mid > cur_mid;
                if width > 1e-3 || is_local_max || is_local_min {
                    let w = if width > 1e-3 { width } else { (prev.3.max(next.3).max(x1) - prev.2.min(next.2).min(x0)).max(0.0) };
                    push(y_max, false, w);
                }
            }
        }
    }
}

fn find_max_wrap_vj_shift(
    ctx: &EvalCtx<'_, '_>,
    top_shifts: &mut [Vec<f64>],
    budget: &mut TrialBudget,
    f: &FrameSpec,
    bounds: (f64, f64, f64),
    m0: TrialMetrics,
) -> (f64, TrialMetrics) {
    let (col_y0, col_height, ascent_pad) = bounds;
    let clear_below = |s: f64| {
        f.outline.is_none()
            && !f.exclusions.iter().any(|e| {
                exclusion_fixed_shift_y(f, ctx.init_ft, ctx.target.col_idx, ctx.target.spanned, ctx.anchors, e).is_some_and(|dy| {
                    let y1 = e.rect.y1.max(e.rect.y1 + dy);
                    e.contour.is_some() || (y1 > col_y0 + s && (e.after.is_some() || y1 < col_y0 + col_height - 1e-7))
                })
            })
    };
    let (mut best_s, mut best_m) = (0.0_f64, m0);
    let mut failed_hi: Option<f64> = None;
    for _ in 0..4 {
        if budget.exhausted || best_m.slack <= 1e-6 || best_s >= col_height - 1e-7 {
            break;
        }
        let cand = (best_s + best_m.slack).min(col_height);
        if let Some(cm) = eval_wrap_vj_shift(ctx, top_shifts, budget, cand) {
            best_s = cand;
            best_m = cm;
        } else {
            failed_hi = Some(cand);
            break;
        }
    }
    if budget.exhausted || (best_m.slack <= 1e-6 && clear_below(best_s)) {
        return (best_s, best_m);
    }
    let mut lo = best_s;
    let mut lo_m = best_m;
    let mut hi = failed_hi.unwrap_or(col_height);
    let mut found_top = best_s >= col_height - 1e-7;
    if !found_top && !clear_below(best_s) {
        let steps = if f.outline.is_some() || f.exclusions.iter().any(|e| e.contour.is_some()) { 16 } else { 8 };
        let mut scan: Vec<f64> = (0..=steps).map(|j| col_height * (j as f64 / steps as f64)).collect();
        let mut contour_edges: Vec<(f64, bool, f64)> = Vec::new();
        for (e, dy) in f
            .exclusions
            .iter()
            .filter_map(|e| exclusion_fixed_shift_y(f, ctx.init_ft, ctx.target.col_idx, ctx.target.spanned, ctx.anchors, e).map(|dy| (e, dy)))
            .take(32)
        {
            let bottom = e.rect.y1 + dy - col_y0;
            if bottom.is_finite() {
                scan.push(bottom.clamp(0.0, col_height));
                scan.push((bottom + 1e-3).clamp(0.0, col_height));
                if ascent_pad > 0.0 && ascent_pad.is_finite() {
                    scan.push((bottom + ascent_pad + 1e-3).clamp(0.0, col_height));
                }
            }
            if let Some(c) = &e.contour {
                collect_contour_edges(c, dy, col_y0, col_height, best_s, &mut contour_edges);
            }
        }
        if !contour_edges.is_empty() {
            contour_edges.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut dedup: Vec<(f64, bool, f64)> = Vec::with_capacity(contour_edges.len());
            for (s, ring_bottom, w) in contour_edges {
                if let Some(last) = dedup.last_mut().filter(|last| (s - last.0).abs() <= 1e-3) {
                    last.0 = last.0.max(s);
                    last.1 |= ring_bottom;
                    last.2 = last.2.max(w);
                } else {
                    dedup.push((s, ring_bottom, w));
                }
            }
            if dedup.len() > MAX_CONTOUR_SCAN_EDGES {
                dedup.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.total_cmp(&a.2)).then_with(|| b.0.total_cmp(&a.0)));
                dedup.truncate(MAX_CONTOUR_SCAN_EDGES);
            }
            for (s, _, _) in dedup {
                scan.push((s + 1e-3).clamp(0.0, col_height));
                if ascent_pad > 0.0 && ascent_pad.is_finite() {
                    scan.push((s + ascent_pad + 1e-3).clamp(0.0, col_height));
                }
            }
        }
        scan.push(best_s);
        scan.sort_by(f64::total_cmp);
        scan.dedup_by(|a, b| (*a - col_height).abs() > 1e-7 && (*a - *b).abs() < 1e-5);
        hi = col_height;
        for &s in scan.iter().rev() {
            if budget.exhausted || s <= best_s + 1e-7 {
                break;
            }
            if let Some(m) = eval_wrap_vj_shift(ctx, top_shifts, budget, s) {
                lo = s;
                lo_m = m;
                if (s - col_height).abs() <= 1e-7 {
                    found_top = true;
                }
                break;
            }
            hi = s;
        }
    }
    if budget.exhausted || found_top {
        return (lo, lo_m);
    }
    let mut try_slack = true;
    for _ in 0..36 {
        if budget.exhausted || hi - lo <= 1e-7 || (lo_m.slack <= 1e-6 && clear_below(lo)) {
            break;
        }
        let cand = if try_slack && lo_m.slack > 1e-6 && lo + lo_m.slack < hi - 1e-7 {
            try_slack = false;
            lo + lo_m.slack
        } else {
            (lo + hi) / 2.0
        };
        if let Some(m) = eval_wrap_vj_shift(ctx, top_shifts, budget, cand) {
            lo = cand;
            lo_m = m;
            try_slack = true;
        } else {
            hi = cand;
        }
    }
    (lo, lo_m)
}

fn choose_center_wrap_vj_shift(
    ctx: &EvalCtx<'_, '_>,
    top_shifts: &mut [Vec<f64>],
    budget: &mut TrialBudget,
    top_first_baseline: f64,
    m0: TrialMetrics,
    max: (f64, TrialMetrics),
    grid_step: Option<f64>,
) -> f64 {
    let (max_shift, max_m) = max;
    if max_shift <= 1e-7 {
        return 0.0;
    }
    let target_bottom = match grid_step {
        Some(inc) => {
            let gap = max_m.slack.min(max_m.wrap_room);
            if gap < inc { max_m.last_baseline + gap } else { max_m.last_baseline }
        }
        None => max_m.last_baseline,
    };
    let err = |m: TrialMetrics| (m.first_baseline - top_first_baseline).max(0.0) - (target_bottom - m.last_baseline);
    let e0 = err(m0);
    let e_max = err(max_m);
    let mut best = (0.0_f64, e0.abs());
    if e_max.abs() < best.1 - 1e-9 {
        best = (max_shift, e_max.abs());
    }
    let err_tol = 1e-7;
    let interval_tol = grid_step.map_or(1e-6, |inc| (inc * 0.05).max(1e-6));
    let coarse_tol = (max_shift / 128.0).clamp(0.05, 0.5);
    let min_probe_gap = max_shift / 8.0;
    let mut intervals: Vec<(f64, f64, Option<f64>, Option<f64>)> = vec![(0.0, max_shift, Some(e0), Some(e_max))];
    for _ in 0..24 {
        if budget.exhausted || best.1 <= err_tol {
            break;
        }
        intervals.retain(|&(lo, hi, _, _)| hi - lo > interval_tol);
        if intervals.is_empty() {
            break;
        }
        if let Some(inc) = grid_step
            && best.1 < inc - 1e-6
            && intervals.iter().all(|&(lo, hi, _, _)| hi - lo <= inc * 0.5)
        {
            break;
        }
        let pick = if let Some((i, _)) = intervals
            .iter()
            .enumerate()
            .filter(|&(_, &(lo, hi, _, _))| hi - lo > coarse_tol)
            .max_by(|a, b| (a.1.1 - a.1.0).total_cmp(&(b.1.1 - b.1.0)))
        {
            i
        } else {
            let score = |lo: f64, hi: f64, le: Option<f64>, he: Option<f64>| {
                if le.is_some() && he.is_some() {
                    0.0
                } else {
                    le.map(f64::abs).into_iter().chain(he.map(f64::abs)).fold(f64::INFINITY, f64::min) - 2.0 * (hi - lo)
                }
            };
            let Some((i, min_s)) =
                intervals.iter().enumerate().map(|(i, &(lo, hi, le, he))| (i, score(lo, hi, le, he))).min_by(|a, b| a.1.total_cmp(&b.1))
            else {
                break;
            };
            if min_s > best.1 + 1e-6 {
                break;
            }
            i
        };
        let (lo, hi, le, he) = intervals.swap_remove(pick);
        let mid = match (le, he) {
            (Some(le_v), Some(he_v)) if le_v < 0.0 && he_v > 0.0 => lo + (hi - lo) * (-le_v / (he_v - le_v)).clamp(0.05, 0.95),
            _ => (lo + hi) / 2.0,
        };
        if !(mid > lo && mid < hi) {
            continue;
        }
        match eval_wrap_vj_shift(ctx, top_shifts, budget, mid) {
            Some(m) => {
                let e = err(m);
                let ae = e.abs();
                if ae < best.1 - 1e-9 || ((ae - best.1).abs() <= 1e-9 && mid < best.0) {
                    best = (mid, ae);
                }
                if ae <= err_tol {
                    break;
                }
                if e < 0.0 {
                    if hi - mid > interval_tol {
                        intervals.push((mid, hi, Some(e), he));
                    }
                } else if mid - lo > interval_tol {
                    intervals.push((lo, mid, le, Some(e)));
                }
            }
            None => {
                if mid - lo > interval_tol && (le.is_some() || (intervals.len() < 4 && mid - lo >= min_probe_gap)) {
                    intervals.push((lo, mid, le, None));
                }
                if hi - mid > interval_tol && (he.is_some() || (intervals.len() < 4 && hi - mid >= min_probe_gap)) {
                    intervals.push((mid, hi, None, he));
                }
            }
        }
    }
    if !budget.exhausted
        && let Some(inc) = grid_step
    {
        for (cand, prefer_tie) in [((best.0 - inc).max(0.0), true), ((best.0 + inc).min(max_shift), false)] {
            if budget.exhausted {
                break;
            }
            if (cand - best.0).abs() > 1e-7
                && let Some(m) = eval_wrap_vj_shift(ctx, top_shifts, budget, cand)
            {
                let ae = err(m).abs();
                if ae < best.1 - 1e-9 || (prefer_tie && (ae - best.1).abs() <= 1e-9 && cand < best.0) {
                    best = (cand, ae);
                }
            }
        }
    }
    best.0
}

/// How far each line of column `c` (every column when `spanned`) may move down before a text
/// wrap stops it, by index in `ft.lines` (infinite without one); a table fragment's room counts
/// for its line. No line moves into a wrap under its slot. As when lines are set around a wrap, a
/// line's band runs from its top to its baseline, so a baseline may come down to a wrap's top; a
/// table fragment stops with its bottom there. A wrap without a contour counts by its bounding
/// box. Beside or under a contour, the line moves down only as far as its band stays clear of the
/// contour on its way down (to 0.01 pt). Only wraps that reach into a line's column (or the
/// columns it spans) count, as when the lines are set. An anchored object that moves with the
/// lines being justified (inline, above the line, or positioned from its anchor) is skipped,
/// except under Justify, where it moves with the row of its anchor's line: its wrap is taken where
/// the object sits before the lines move, and its rooms go in the second list as (line, anchor's
/// line, room, pin), so a line moves down at most the room plus how far the anchor's row moves
/// past `pin`. An object positioned from its anchor and kept within its column moves with its
/// anchor's row until it stops at the column's bottom, so in every mode a line moves down at most
/// the room under it plus the distance the object can move. Held at the column's top, the object
/// moves only after its anchor's row has moved `pin` (0 for the other objects), and until then a
/// line keeps the whole room. Justify keeps the first row in place, so its room stays infinite. `anchors` holds the story byte of each anchored object's mark, by object index.
fn wrap_rooms(ft: &FrameText, f: &FrameSpec, c: u32, spanned: bool, anchors: &[usize]) -> (Vec<f64>, Vec<(usize, usize, f64, f64)>) {
    const EPS: f64 = 1e-6;
    // One-sided wraps also block the column on the other side of the object: the x-range wrap
    // `e` keeps text out of in column `col`, from the object's x-range `a..b` there (None when that
    // range misses the column).
    let sided = |e: &Exclusion, col: Rect, (a, b): (f64, f64)| -> Option<(f64, f64)> {
        let r = e.rect;
        (a < col.x1 && b > col.x0).then_some(match e.side {
            WrapSide::LeftSide => (a, f64::INFINITY),
            WrapSide::RightSide => (f64::NEG_INFINITY, b),
            WrapSide::LargestArea if r.x0 - col.x0 >= col.x1 - r.x1 => (a, f64::INFINITY),
            WrapSide::LargestArea => (f64::NEG_INFINITY, b),
            WrapSide::BothSides | WrapSide::TowardsSpine | WrapSide::AwayFromSpine => (a, b),
        })
    };
    // The x-range a wrap under the text keeps it out of in column `col`; None when text may stay beside it.
    let blocked = |e: &Exclusion, col: Rect| -> Option<(f64, f64)> {
        let r = e.rect;
        match e.mode {
            WrapMode::None => None,
            WrapMode::JumpObject | WrapMode::JumpToNextColumn => (r.x0 < col.x1 && r.x1 > col.x0).then_some((f64::NEG_INFINITY, f64::INFINITY)),
            WrapMode::BoundingBox | WrapMode::Contour => sided(e, col, (r.x0, r.x1)),
        }
    };
    let in_col = |k: u32| spanned || k == c;
    let justify = f.opts.vertical_justification == VerticalJustification::Justify;
    // The object whose mark is at each story byte, placed on one of these lines (the first one
    // listed).
    let mut by_anchor = HashMap::new();
    for o in ft.objects.iter().filter(|o| ft.lines.get(o.line).is_some_and(|l| in_col(l.column))) {
        if let Some(&a) = anchors.get(o.index) {
            by_anchor.entry(a).or_insert(o);
        }
    }
    // An own-story anchored object whose anchor is on one of these lines and whose position
    // follows its line moves with the text: the index in `ft.lines` of its anchor's line, how
    // much lower the object was when the wrap was taken (an earlier pass placed the object after
    // moving the lines), and, for one kept within its column, how far its line moves before the
    // object leaves the column's top and how far the object then moves before it stops at the
    // column's bottom (none and infinite for the others).
    let moves_with_text = |e: &Exclusion| -> Option<(usize, f64, f64, f64)> {
        let o = *by_anchor.get(&e.after?)?;
        let l = ft.lines.get(o.line)?;
        let now = l.baseline;
        let dy = e.anchor_baseline.map_or(0.0, |b| b - now);
        match &o.object.position {
            designcraft_doc::AnchorPosition::Inline { .. } | designcraft_doc::AnchorPosition::AboveLine { .. } => {
                Some((o.line, dy, 0.0, f64::INFINITY))
            }
            designcraft_doc::AnchorPosition::Custom { y_relative, keep_within_column, y_offset, object_point, .. }
                if *y_relative == designcraft_doc::anchored::AnchorRelative::Anchor =>
            {
                if !keep_within_column {
                    return Some((o.line, dy, 0.0, f64::INFINITY));
                }
                // Placed as the lines' final positions place it: from its anchor's baseline,
                // held between the column's top and bottom.
                let col = ft.columns.get(l.column as usize).copied().unwrap_or(f.area);
                let h = o.size.1;
                let ofy = [0.0, 0.5, 1.0][(*object_point / 3).min(2) as usize];
                let (lo, hi) = (col.y0, (col.y1 - h).max(col.y0));
                let place = |b: f64| b + y_offset - h * ofy;
                let raw = place(now);
                let y = raw.clamp(lo, hi);
                let then = e.anchor_baseline.map_or(y, |b| place(b).clamp(lo, hi));
                Some((o.line, then - y, (lo - raw).max(0.0), (hi - y).max(0.0)))
            }
            designcraft_doc::AnchorPosition::Custom { .. } => None,
        }
    };
    // Each wrap's object is looked up once, not for every line.
    let moving: Vec<Option<(usize, f64, f64, f64)>> = f.exclusions.iter().map(moves_with_text).collect();
    // Justify keeps the first row (its segments and a table on them) in place, so wraps under it
    // set no limit.
    let first = ft.lines.iter().find(|l| in_col(l.column)).map(|l| l.baseline);
    let fixed = |line: usize| justify && ft.lines.get(line).zip(first).is_some_and(|(l, b)| (l.baseline - b).abs() <= 1e-9);
    // (line, story byte, column, slot x-range, top, bottom) of each line (its band runs from its
    // top to its baseline) and table fragment.
    let lines = ft
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| in_col(l.column))
        .map(|(i, l)| (i, l.range.start, l.column, l.x0, l.x1, l.baseline - l.ascent, l.baseline));
    let tables = ft.tables.iter().filter(|t| in_col(t.column)).map(|t| (t.line, t.anchor, t.column, t.rect.x0, t.rect.x1, t.rect.y0, t.rect.y1));
    let mut rooms = vec![f64::INFINITY; ft.lines.len()];
    let mut follow = Vec::new();
    for (line, start, k, x0, x1, top, bottom) in lines.chain(tables) {
        let Some(&before) = rooms.get(line) else { continue };
        if fixed(line) {
            continue;
        }
        let mut room = before;
        // A line that spans columns reaches past its own column.
        let col = ft.columns.get(k as usize).copied().unwrap_or(f.area);
        let col = Rect { x0: col.x0.min(x0), x1: col.x1.max(x1), ..col };
        let meets = |(a, b): (f64, f64)| a < x1 - EPS && b > x0 + EPS;
        for (e, &anchor) in f.exclusions.iter().zip(&moving).filter(|(e, _)| e.wraps_line(start)) {
            // Center and Bottom move every row as far: only an object kept within its column, which
            // can stop at the column's edges, holds the lines back.
            if anchor.is_some_and(|(_, _, _, slack)| slack == f64::INFINITY) && !justify {
                continue;
            }
            // The wrap where its object sits before the lines move (moved up by `dy`), and how
            // far it lets this line move down (relative to its anchor's row for an object that
            // moves with the text).
            let dy = anchor.map_or(0.0, |(_, dy, _, _)| dy);
            let cap = if anchor.is_some() { f64::INFINITY } else { room };
            let mut room_e = f64::INFINITY;
            let r = Rect { y0: e.rect.y0 - dy, y1: e.rect.y1 - dy, ..e.rect };
            if let (WrapMode::BoundingBox | WrapMode::Contour, Some(contour)) = (e.mode, &e.contour)
                && r.y1 > top
                && sided(e, col, (r.x0, r.x1)).is_some_and(meets)
            {
                // A contour beside or under this line whose box reaches the line's slot (the
                // contour stays inside its box). Moved down by `d`, the line's band sweeps from its
                // top to its baseline plus `d`; the parts of the contour there only grow with `d`,
                // so the furthest clear move is found by bisection to 0.01 pt. As when the line is
                // set, the gaps between parts of the contour stay open.
                let hits = |d: f64| contour.band_spans(top + dy, bottom + d + dy).into_iter().any(|x| sided(e, col, x).is_some_and(meets));
                let (mut lo, mut hi) = ((r.y0 - bottom).max(0.0), (r.y1 - top).min(f.area.y1 - bottom).min(cap));
                if lo < hi && hits(hi) {
                    if hits(lo) {
                        hi = lo;
                    }
                    for _ in 0..64 {
                        if hi - lo <= 0.01 {
                            break;
                        }
                        let mid = (lo + hi) / 2.0;
                        if hits(mid) {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    }
                    room_e = lo;
                }
            } else if r.y0 >= bottom - EPS {
                // A wrap at or under this line.
                if blocked(e, col).is_some_and(meets) {
                    room_e = r.y0 - bottom;
                }
            }
            match anchor {
                // An object kept within its column moves once its line has moved `pin` (to leave
                // the column's top) and stops after moving `slack` (at the column's bottom).
                Some((a, _, pin, slack)) if room_e.is_finite() => {
                    if room_e >= pin {
                        if justify {
                            follow.push((line, a, room_e, pin));
                        }
                        room = room.min(room_e + slack);
                    } else {
                        room = room.min(room_e);
                    }
                }
                Some(_) => {}
                None => room = room.min(room_e),
            }
        }
        rooms[line] = room;
    }
    (rooms, follow)
}

// ---------- caret and hit testing (Type tool) ----------

/// Two stacked glyphs this far apart in `y` sit on different rows (warichu).
const ROW_Y: f64 = 0.25;

/// (ascent, descent) of `g` in points, both positive.
fn glyph_extents(g: &PlacedGlyph) -> (f64, f64) {
    let (asc, desc) = g.face.vertical_metrics();
    let sy = g.sy.abs();
    (asc * sy, desc * sy)
}

fn x_span(g: &PlacedGlyph) -> (f64, f64) {
    (g.x.min(g.x + g.adv), g.x.max(g.x + g.adv))
}

fn x_ranges_overlap(a: &PlacedGlyph, b: &PlacedGlyph) -> bool {
    let (a0, a1) = x_span(a);
    let (b0, b1) = x_span(b);
    a0 < b1 - 0.2 && b0 < a1 - 0.2
}

fn line_glyphs(l: &Line) -> Vec<&PlacedGlyph> {
    l.glyphs.iter().filter(|g| g.len > 0).collect()
}

/// `g` shares its x with another glyph on a different baseline (a stacked warichu row).
fn on_stacked_row(glyphs: &[&PlacedGlyph], g: &PlacedGlyph) -> bool {
    glyphs.iter().any(|o| (o.y - g.y).abs() > ROW_Y && x_ranges_overlap(o, g))
}

fn line_has_stacked_rows(l: &Line) -> bool {
    let glyphs = line_glyphs(l);
    glyphs.iter().any(|g| on_stacked_row(&glyphs, g))
}

/// The glyph `caret_x` anchors `pos` to, if the caret is not the line end.
fn caret_anchor(l: &Line, pos: usize) -> Option<&PlacedGlyph> {
    for g in l.glyphs.iter().filter(|g| g.len > 0) {
        if pos >= g.byte && pos < g.byte + g.len {
            return Some(g);
        }
        if g.byte >= pos {
            return Some(g);
        }
    }
    None
}

/// Baseline an underline or strikethrough uses. Warichu follows the small line; everything else
/// stays on the parent baseline (a baseline shift does not move the rule).
pub fn rule_baseline(style: &RunStyle, line: &Line, g: &PlacedGlyph) -> f64 {
    if style.warichu { line.baseline + g.y } else { line.baseline }
}

fn band_quad(x0: f64, x1: f64, top: f64, bot: f64) -> [Point; 4] {
    [Point::new(x0, top), Point::new(x1, top), Point::new(x1, bot), Point::new(x0, bot)]
}

/// The glyphs of line `l` in the selected range `s..e`, by index. A cluster's other glyphs (subscripts,
/// marks, and in right-to-left text the base that follows its first mark) carry no length of their
/// own but belong to it; generated ones (a list label, a line-end hyphen) are never selected.
fn selected_cluster_glyphs(l: &Line, s: usize, e: usize) -> impl Iterator<Item = usize> {
    // The byte of the cluster being walked, once its first glyph has been found.
    let mut cluster = None;
    l.glyphs.iter().enumerate().filter_map(move |(i, g)| {
        cluster = if g.len > 0 { Some(g.byte) } else { cluster.filter(|byte| *byte == g.byte) };
        (g.byte >= s && g.byte < e && cluster == Some(g.byte)).then_some(i)
    })
}

/// Highlight rectangles for bytes `s..e` on `l`. `past_end` extends the line-end caret when the
/// selection continues onto the next line. Stacked rows (warichu) each get their own band.
pub fn highlight_quads(l: &Line, s: usize, e: usize, past_end: bool) -> Vec<[Point; 4]> {
    let selected: Vec<&PlacedGlyph> = l.glyphs.iter().filter(|g| g.len > 0 && g.byte >= s && g.byte < e).collect();
    let stacked = selected.iter().any(|g| on_stacked_row(&selected, g));
    if stacked {
        let mut items: Vec<(f64, f64, f64, f64, f64)> = selected
            .iter()
            .map(|g| {
                let (asc, desc) = glyph_extents(g);
                let (x0, x1) = x_span(g);
                let y = l.baseline + g.y;
                (g.y, x0, x1, y - asc, y + desc)
            })
            .collect();
        items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut quads = Vec::new();
        let mut cur: Option<(f64, f64, f64, f64, f64)> = None;
        for (y, x0, x1, top, bot) in items {
            match cur {
                Some(c) if (c.0 - y).abs() <= ROW_Y && x0 <= c.2 + 0.5 => {
                    cur = Some((c.0, c.1, c.2.max(x1), c.3.min(top), c.4.max(bot)));
                }
                Some(c) => {
                    quads.push(band_quad(c.1, c.2, c.3, c.4));
                    cur = Some((y, x0, x1, top, bot));
                }
                None => cur = Some((y, x0, x1, top, bot)),
            }
        }
        if let Some(c) = cur {
            quads.push(band_quad(c.1, c.2, c.3, c.4));
        }
        if past_end {
            quads.push(band_quad(l.end_x, l.end_x + 3.0, l.baseline - l.ascent, l.baseline + l.descent));
        }
        return quads;
    }
    let top = l.baseline - l.ascent;
    let bot = l.baseline + l.descent;
    if l.glyphs.iter().any(|g| g.rtl) {
        // By every glyph of a cluster: the first may be a mark with no advance of its own. Selected
        // text is one band unless other text lies between: joined letters needn't touch, and a
        // selection across a change of direction lands in separate places.
        let chosen: std::collections::HashSet<usize> = selected_cluster_glyphs(l, s, e).collect();
        let others: Vec<f64> = l
            .glyphs
            .iter()
            .enumerate()
            .filter(|(i, g)| !chosen.contains(i) && g.visible && g.adv > 0.0 && g.byte < l.range.end)
            .map(|(_, g)| g.x + g.adv / 2.0)
            .collect();
        let mut spans: Vec<(f64, f64)> = chosen.iter().filter_map(|i| l.glyphs.get(*i)).map(|g| (g.x, g.x + g.adv)).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for (a, b) in spans {
            match merged.last_mut() {
                Some(m) if !others.iter().any(|x| *x > m.1 && *x < a) => m.1 = m.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        return merged.into_iter().map(|(a, b)| band_quad(a, b, top, bot)).collect();
    }
    let x0 = caret_x(l, s);
    let x1 = if past_end { l.end_x.max(x0 + 3.0) } else { caret_x(l, e) };
    vec![band_quad(x0, x1, top, bot)]
}

/// Caret geometry for story byte `pos`: (frame index, x, baseline, ascent, descent).
/// A stacked warichu row reports that row's baseline and em, not the parent line's.
pub fn caret(cs: &ComposedStory, pos: usize) -> Option<(usize, f64, f64, f64, f64)> {
    caret_held(cs, pos, false)
}

/// [`caret`], except that with `held` a caret at a soft line break stays on the line that ends
/// there instead of moving to the start of the next one (End put it there).
pub fn caret_held(cs: &ComposedStory, pos: usize, held: bool) -> Option<(usize, f64, f64, f64, f64)> {
    let held_line = held
        .then(|| {
            cs.frames
                .iter()
                .enumerate()
                .find_map(|(fi, ft)| ft.lines.iter().find(|l| l.range.end == pos && l.range.start < pos && !l.last_in_para).map(|l| (fi, l)))
        })
        .flatten();
    let (fi, l) = held_line.or_else(|| caret_line(cs, pos))?;
    // In the drop cap the caret is as tall as it.
    if let Some(dc) = l.drop_cap
        && pos < dc.end
    {
        return Some((fi, caret_x(l, pos), dc.baseline, dc.baseline - dc.rect.y0, l.descent));
    }
    let x = caret_x(l, pos);
    let glyphs = line_glyphs(l);
    let metrics = caret_anchor(l, pos).filter(|g| on_stacked_row(&glyphs, g)).map(|g| {
        let (asc, desc) = glyph_extents(g);
        (l.baseline + g.y, asc, desc)
    });
    let (bl, asc, desc) = metrics.unwrap_or((l.baseline, l.ascent, l.descent));
    Some((fi, x, bl, asc, desc))
}

/// The line the caret at `pos` is drawn on (and its frame index).
fn caret_line(cs: &ComposedStory, pos: usize) -> Option<(usize, &Line)> {
    let mut best: Option<(usize, &Line)> = None;
    for (fi, ft) in cs.frames.iter().enumerate() {
        for l in &ft.lines {
            if pos >= l.range.start && pos <= l.range.end {
                // Prefer the line where pos is not at its end (except the last line of a paragraph).
                let at_end = pos == l.range.end && !l.last_in_para;
                if best.is_none() || !at_end {
                    best = Some((fi, l));
                    if !at_end {
                        break;
                    }
                }
            }
        }
        if best.is_some_and(|(_, l)| pos < l.range.end || l.last_in_para) {
            break;
        }
    }
    best
}

/// The caret's x on line `l` for story byte `pos` (bidi-aware).
pub fn caret_x(l: &Line, pos: usize) -> f64 {
    for g in &l.glyphs {
        if g.len > 0 && pos >= g.byte && pos < g.byte + g.len {
            // Inside a multi-char cluster (ligature): interpolate.
            let t = (pos - g.byte) as f64 / g.len as f64;
            return if g.rtl { g.x + g.adv * (1.0 - t) } else { g.x + g.adv * t };
        }
        if g.len > 0 && g.byte >= pos {
            return if g.rtl { g.x + g.adv } else { g.x };
        }
    }
    match l.glyphs.iter().rev().find(|g| g.len > 0) {
        Some(g) if g.rtl => g.x,
        // After the spaces that end the line.
        Some(g) if !g.visible && g.x >= l.end_x - 1e-9 => g.x + g.adv,
        _ => l.end_x,
    }
}

/// Caret positions on a line with their x, for lines with right-to-left text.
fn caret_stops(l: &Line) -> Vec<(usize, f64)> {
    let mut ps: Vec<usize> = l.glyphs.iter().filter(|g| g.len > 0).flat_map(|g| [g.byte, g.byte + g.len]).collect();
    ps.extend([l.range.start, l.range.end]);
    ps.sort_unstable();
    ps.dedup();
    ps.into_iter().filter(|p| l.range.contains(p) || *p == l.range.end).map(|p| (p, caret_x(l, p))).collect()
}

/// Bidi caret movement: the position one step to the left (or right) of `pos` on its line as
/// drawn. `None` when the line has no right-to-left text or `pos` is at that side's edge of the
/// line: then move in text order ([`line_rtl`] says which way that runs).
pub fn visual_step(cs: &ComposedStory, pos: usize, left: bool) -> Option<usize> {
    let (_, l) = caret_line(cs, pos)?;
    if !l.glyphs.iter().any(|g| g.rtl) {
        return None;
    }
    let x = caret_x(l, pos);
    let stops = caret_stops(l);
    let side = |s: &&(usize, f64)| if left { s.1 < x - 0.01 } else { s.1 > x + 0.01 };
    let pick = stops.iter().filter(side);
    if left { pick.max_by(|a, b| a.1.total_cmp(&b.1)) } else { pick.min_by(|a, b| a.1.total_cmp(&b.1)) }.map(|s| s.0)
}

/// Does the line at `pos` start (in text order) with right-to-left text?
pub fn line_rtl(cs: &ComposedStory, pos: usize) -> bool {
    caret_line(cs, pos).and_then(|(_, l)| l.glyphs.iter().find(|g| g.len > 0)).is_some_and(|g| g.rtl)
}

/// The line of frame `ft` closest to point `p` vertically (within its column), then horizontally
/// (segments of a line beside an object share its baseline).
fn hit_line(ft: &FrameText, p: Point) -> Option<&Line> {
    let x_dist = |l: &Line| (l.x0 - p.x).max(p.x - l.x1).max(0.0);
    ft.lines
        .iter()
        .filter(|l| p.x >= l.x0 - 20.0 && p.x <= l.x1 + 20.0 || ft.columns.len() <= 1)
        .min_by(|a, b| line_dist(a, p.y).total_cmp(&line_dist(b, p.y)).then(x_dist(a).total_cmp(&x_dist(b))))
        .or_else(|| ft.lines.first())
}

/// Story byte of the character drawn under point `p` (frame inner space) in frame `fi`: the
/// glyph whose advance spans `p.x` on the closest line, else the one nearest it. For selecting
/// the word (or the spaces) under a double click; [`hit`] finds a caret position instead.
pub fn hit_char(cs: &ComposedStory, fi: usize, p: Point) -> Option<usize> {
    let ft = cs.frames.get(fi)?;
    let Some(l) = hit_line(ft, p) else { return Some(ft.range.start) };
    let dist = |g: &&PlacedGlyph| {
        let (a, b) = (g.x.min(g.x + g.adv), g.x.max(g.x + g.adv));
        if p.x < a {
            a - p.x
        } else if p.x >= b {
            p.x - b
        } else {
            0.0
        }
    };
    // On a drop cap (it reaches down beside the lines after its own): its character under `p`.
    for dl in &ft.lines {
        let Some(dc) = dl.drop_cap.filter(|dc| dc.rect.contains(p)) else { continue };
        return dl.glyphs.iter().filter(|g| g.len > 0 && g.byte < dc.end).min_by(|a, b| dist(a).total_cmp(&dist(b))).map(|g| g.byte);
    }
    let under = l.glyphs.iter().filter(|g| g.len > 0).min_by(|a, b| dist(a).total_cmp(&dist(b)));
    Some(under.map_or(l.range.start, |g| g.byte))
}

/// Story byte nearest to point `p` (frame inner space) in frame `fi`.
pub fn hit(cs: &ComposedStory, fi: usize, p: Point) -> Option<usize> {
    let ft = cs.frames.get(fi)?;
    if ft.lines.is_empty() {
        return Some(ft.range.start);
    }
    // On a drop cap (it reaches down beside the lines after its own): the nearest caret position in it.
    for l in &ft.lines {
        let Some(dc) = l.drop_cap.filter(|dc| dc.rect.contains(p)) else { continue };
        return l
            .glyphs
            .iter()
            .filter(|g| g.len > 0 && g.byte < dc.end)
            .flat_map(|g| [g.byte, g.byte + g.len])
            .min_by(|a, b| (caret_x(l, *a) - p.x).abs().total_cmp(&(caret_x(l, *b) - p.x).abs()));
    }
    let l = hit_line(ft, p)?;
    if l.glyphs.iter().any(|g| g.rtl) {
        // Bidi: the caret position drawn nearest the point.
        return caret_stops(l).into_iter().min_by(|a, b| (a.1 - p.x).abs().total_cmp(&(b.1 - p.x).abs())).map(|s| s.0);
    }
    if line_has_stacked_rows(l) {
        return Some(hit_stacked(l, p));
    }
    let mut best = l.range.start;
    let mut prev_mid = f64::NEG_INFINITY;
    for g in l.glyphs.iter().filter(|g| g.len > 0) {
        let mid = g.x + g.adv / 2.0;
        if p.x < mid && p.x >= prev_mid {
            return Some(g.byte);
        }
        prev_mid = mid;
        best = g.byte + g.len;
    }
    // After the last glyph: line end (before the paragraph separator / break).
    Some(if l.last_in_para { l.range.end } else { best.min(l.range.end) })
}

fn line_dist(l: &Line, y: f64) -> f64 {
    let top = l.baseline - l.ascent;
    let bot = l.baseline + l.descent;
    if y < top {
        top - y
    } else if y > bot {
        y - bot
    } else {
        0.0
    }
}

fn glyph_contains(l: &Line, g: &PlacedGlyph, p: Point) -> bool {
    let (x0, x1) = x_span(g);
    if p.x < x0 - 0.01 || p.x > x1 + 0.01 {
        return false;
    }
    let (asc, desc) = glyph_extents(g);
    let y = l.baseline + g.y;
    p.y >= y - asc && p.y <= y + desc
}

/// Midpoint walk over `glyphs` (visual order). Past the last glyph yields the byte after it, or
/// the line end when that glyph closes the line.
fn hit_sorted(l: &Line, mut glyphs: Vec<&PlacedGlyph>, p_x: f64) -> usize {
    glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
    let last_byte = l.glyphs.iter().rev().find(|g| g.len > 0).map(|g| g.byte);
    let mut best = l.range.start;
    let mut prev_mid = f64::NEG_INFINITY;
    let mut saw_last = false;
    for g in &glyphs {
        if last_byte == Some(g.byte) {
            saw_last = true;
        }
        let mid = g.x + g.adv / 2.0;
        if p_x < mid && p_x >= prev_mid {
            return g.byte;
        }
        if mid > prev_mid {
            prev_mid = mid;
        }
        best = g.byte + g.len;
    }
    if glyphs.is_empty() {
        return if l.last_in_para { l.range.end } else { l.range.start };
    }
    if saw_last && l.last_in_para { l.range.end } else { best.min(l.range.end) }
}

fn hit_stacked(l: &Line, p: Point) -> usize {
    let glyphs = line_glyphs(l);
    let stacked = |g: &PlacedGlyph| on_stacked_row(&glyphs, g);
    let mut containing: Vec<&PlacedGlyph> = glyphs.iter().copied().filter(|g| glyph_contains(l, g, p)).collect();
    containing.sort_by(|a, b| {
        let da = (l.baseline + a.y - p.y).abs();
        let db = (l.baseline + b.y - p.y).abs();
        da.total_cmp(&db).then(b.x.total_cmp(&a.x))
    });
    if let Some(g) = containing.first() {
        let y = g.y;
        let row: Vec<&PlacedGlyph> = if stacked(g) {
            glyphs.iter().copied().filter(|o| (o.y - y).abs() <= ROW_Y).collect()
        } else {
            glyphs.iter().copied().filter(|o| !stacked(o)).collect()
        };
        return hit_sorted(l, row, p.x);
    }
    // Between the rows, or in the line box beside them: the nearest row under this x, else the
    // glyphs that are not part of the stack (the text after the note).
    let mut best: Option<(f64, f64)> = None;
    for g in glyphs.iter().copied().filter(|g| stacked(g)) {
        let (x0, x1) = glyphs.iter().copied().filter(|o| (o.y - g.y).abs() <= ROW_Y).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), o| {
            let (u, v) = x_span(o);
            (a.min(u), b.max(v))
        });
        if p.x < x0 - 1.0 || p.x > x1 + 1.0 {
            continue;
        }
        let dist = (l.baseline + g.y - p.y).abs();
        if best.is_none_or(|(d, _)| dist < d) {
            best = Some((dist, g.y));
        }
    }
    if let Some((_, y)) = best {
        let row = glyphs.iter().copied().filter(|o| (o.y - y).abs() <= ROW_Y).collect();
        return hit_sorted(l, row, p.x);
    }
    let rest = glyphs.iter().copied().filter(|g| !on_stacked_row(&glyphs, g)).collect();
    hit_sorted(l, rest, p.x)
}

/// Baseline of the stacked row above (`up`) or below the caret at `(x, caret_y)` on `l`.
/// `None` when the caret is not over a stack, or that side has no further row.
pub fn adjacent_row(l: &Line, x: f64, caret_y: f64, up: bool) -> Option<f64> {
    let glyphs = line_glyphs(l);
    let mut rows: Vec<(f64, f64, f64)> = Vec::new();
    for g in glyphs.iter().copied().filter(|g| on_stacked_row(&glyphs, g)) {
        let y = l.baseline + g.y;
        if rows.iter().any(|r| (r.0 - y).abs() <= ROW_Y) {
            continue;
        }
        let (x0, x1) =
            glyphs.iter().copied().filter(|o| (l.baseline + o.y - y).abs() <= ROW_Y).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), o| {
                let (u, v) = x_span(o);
                (a.min(u), b.max(v))
            });
        rows.push((y, x0, x1));
    }
    // The right edge belongs to the following character, so a caret parked there does not
    // count as still inside the note.
    let over = |r: &(f64, f64, f64)| x >= r.1 - 0.01 && x < r.2 - 0.01;
    let candidates = rows.iter().filter(|r| over(r)).filter(|r| if up { r.0 < caret_y - ROW_Y } else { r.0 > caret_y + ROW_Y });
    if up { candidates.map(|r| r.0).max_by(f64::total_cmp) } else { candidates.map(|r| r.0).min_by(f64::total_cmp) }
}

#[cfg(test)]
mod tests;

/// Type on a path: between the composed line (x along it, y as composed) and the frame's path
/// space, as `path_glyphs` places the glyphs.
pub struct PathTextMap {
    warp: designcraft_geom::warp::PathWarp,
    start: f64,
    /// Line y that sits on the path (the alignment), and the line's baseline.
    on: f64,
    baseline: f64,
}

impl PathTextMap {
    /// The map of `item` (type on a path) for its composed frame `ft`; None for other frames.
    pub fn new(item: &designcraft_doc::Item, ft: &FrameText) -> Option<Self> {
        let pt = item.text_frame()?.options.path.as_ref()?;
        Some(Self::on_path(&item.path.to_bezpath(), pt, ft))
    }

    /// The map of the composed frame `ft` laid on `path` (in frame space) with options `pt`.
    pub fn on_path(path: &designcraft_geom::BezPath, pt: &designcraft_doc::PathType, ft: &FrameText) -> Self {
        let warp = designcraft_geom::warp::PathWarp::new(path, pt.flip);
        let (on, baseline) = match ft.lines.first() {
            Some(l) => (
                match pt.align {
                    designcraft_doc::PathAlign::Baseline => l.baseline,
                    designcraft_doc::PathAlign::Ascender => l.baseline - l.ascent,
                    designcraft_doc::PathAlign::Descender => l.baseline + l.descent,
                    designcraft_doc::PathAlign::Center => l.baseline - (l.ascent - l.descent) / 2.0,
                },
                l.baseline,
            ),
            None => (0.0, 0.0),
        };
        PathTextMap { warp, start: pt.start, on, baseline }
    }

    /// The transform that carries the composed line around line x `x` onto the path: x along the
    /// path, turned with the path's direction there. None past the path's end.
    pub fn place(&self, x: f64) -> Option<designcraft_geom::Affine> {
        let (q, a) = self.warp.at(self.start + x)?;
        Some(
            designcraft_geom::Affine::translate(q.to_vec2())
                * designcraft_geom::Affine::rotate(a)
                * designcraft_geom::Affine::translate((-x, -self.on)),
        )
    }

    /// A point of the composed line, on the path: along it by x, across it by y.
    pub fn to_path(&self, p: Point) -> Point {
        match self.warp.at(self.start + p.x) {
            Some((q, a)) => q + designcraft_geom::Vec2::new(-a.sin(), a.cos()) * (p.y - self.on),
            None => p,
        }
    }

    /// A point of the path space, on the composed line: how far along the path its nearest point
    /// is, at the baseline (for hit testing).
    pub fn to_line(&self, p: Point) -> Point {
        Point::new(self.warp.nearest(p) - self.start, self.baseline)
    }
}

/// Each visible glyph of a type-on-a-path frame placed on the path: its outline in frame space
/// (grouped by run style).
pub fn path_glyphs(
    cs: &ComposedStory,
    ft: &FrameText,
    path: &designcraft_geom::BezPath,
    pt: &designcraft_doc::PathType,
) -> Vec<(u32, designcraft_geom::BezPath)> {
    let db = designcraft_fonts::FontDb::global();
    let warp = designcraft_geom::warp::PathWarp::new(path, pt.flip);
    let mut runs: Vec<(u32, designcraft_geom::BezPath)> = Vec::new();
    for l in &ft.lines {
        // The part of the type that sits on the path.
        let on = match pt.align {
            designcraft_doc::PathAlign::Baseline => l.baseline,
            designcraft_doc::PathAlign::Ascender => l.baseline - l.ascent,
            designcraft_doc::PathAlign::Descender => l.baseline + l.descent,
            designcraft_doc::PathAlign::Center => l.baseline - (l.ascent - l.descent) / 2.0,
        };
        for g in l.glyphs.iter().filter(|g| g.visible) {
            let outline = db.outline(&g.face, g.gid);
            if outline.elements().is_empty() {
                continue;
            }
            let style = &cs.styles[g.style as usize];
            let mid = g.x + g.adv / 2.0;
            let Some((p, a)) = warp.at(pt.start + mid) else { continue };
            let place = designcraft_geom::Affine::translate(p.to_vec2())
                * designcraft_geom::Affine::rotate(a)
                * designcraft_geom::Affine::translate((-mid, -on));
            let skew = if style.skew != 0.0 {
                designcraft_geom::Affine::new([1.0, 0.0, -style.skew.to_radians().tan(), 1.0, 0.0, 0.0])
            } else {
                designcraft_geom::Affine::IDENTITY
            };
            let shatai = style.shatai_xf(g, l.baseline).unwrap_or(designcraft_geom::Affine::IDENTITY);
            let m = place
                * shatai
                * designcraft_geom::Affine::translate((g.x, l.baseline + g.y))
                * skew
                * designcraft_geom::Affine::scale_non_uniform(g.sx, g.sy);
            let k = match runs.iter().position(|r| r.0 == g.style) {
                Some(k) => k,
                None => {
                    runs.push((g.style, designcraft_geom::BezPath::new()));
                    runs.len() - 1
                }
            };
            let bp = &mut runs[k].1;
            bp.extend((m * outline.as_ref().clone()).elements().iter().copied());
        }
    }
    runs
}

#[cfg(test)]
mod column_allocation_safety_tests {
    use super::*;

    fn frame(kind: designcraft_doc::ColumnsKind) -> FrameSpec {
        FrameSpec {
            id: ItemId(1),
            area: Rect::new(0., 0., 300., 100.),
            opts: TextFrameOptions { columns: 217, columns_kind: kind, column_width: 20., gutter: 12., ..Default::default() },
            vertical: false,
            exclusions: vec![],
            page_name: None,
            section_marker: None,
            page: None,
            parent: false,
            grid: None,
            frame_grid: None,
            left_page: false,
            right_page: false,
            page_rect: None,
            outline: None,
        }
    }
    fn check(kind: designcraft_doc::ColumnsKind) {
        let mut f = frame(kind);
        // Fail safely at a small boundary before exercising hostile native options.
        assert_eq!(f.columns().len(), 216);
        f.opts.columns = u32::MAX;
        assert_eq!(f.columns().len(), 216);
        f.opts.columns = 0;
        assert_eq!(f.columns().len(), 1);
        f.opts.columns = 2;
        let expected = if kind == designcraft_doc::ColumnsKind::FixedWidth {
            vec![Rect::new(0., 0., 20., 100.), Rect::new(32., 0., 52., 100.)]
        } else {
            vec![Rect::new(0., 0., 144., 100.), Rect::new(156., 0., 300., 100.)]
        };
        assert_eq!(f.columns(), expected);
    }
    #[test]
    fn column_allocation_caps_equal_width_frame_count() {
        check(designcraft_doc::ColumnsKind::FixedNumber);
    }
    #[test]
    fn column_allocation_caps_fixed_width_frame_count() {
        check(designcraft_doc::ColumnsKind::FixedWidth);
    }
}
