//! Table layout: a table anchored in a story is laid out at its anchor paragraph.
//!
//! Columns keep their widths, and a table wider than the text column overflows it on the far
//! side, as in InDesign; each cell's story is composed into its cell (insets applied) with the
//! regular composer; a row is as tall as its tallest single-row cell (or its fixed height); rows
//! that don't fit continue in the next column / frame, repeating header (and footer) rows. Rows
//! tied together by row spans never split.

use std::collections::HashMap;
use std::sync::Arc;

use designcraft_doc::{
    Align, Break, Cell, CellStroke, Document, ItemId, ParaProps, RowHeightMode, StartParagraph, StrokeOrder, Table, TextFrameOptions,
    VerticalJustification,
};
use designcraft_geom::{Affine, Point, Rect};

use crate::{Above, Band, ComposeOptions, ComposedStory, Cursor, Deco, DecoRole, FrameSpec, Line};

/// A cell placed in a frame (frame inner space).
#[derive(Clone, Debug)]
pub struct PlacedCell {
    pub row: usize,
    pub col: usize,
    pub rect: Rect,
    /// Fill swatch and tint (cell fill or alternating fill).
    pub fill: Option<(String, f32)>,
    /// Overprint Fill, for the cell's own fill only (an alternating fill doesn't overprint).
    pub fill_overprint: bool,
    /// Gradient angle (degrees) of the cell's own fill; the gradient spans the table fragment's
    /// rect, turned about its centre. `None` is 0°.
    pub fill_angle: Option<f64>,
    /// Where the cell's composed text (its frame 0, in content space) sits in the frame: the
    /// point its top left maps to (see [`PlacedCell::text_xf`]).
    pub origin: Point,
    /// How far the text is turned, clockwise in degrees: 0, 90, 180 or 270. At 90 and 270 its
    /// lines run along the cell's height and stack across its width.
    pub rotation: u16,
    pub text: Arc<ComposedStory>,
    /// The cell's story text (exporters map glyphs back to text).
    pub source: Arc<str>,
    /// Inset content box: the cell's insets for text (baselines fit here; descenders may enter
    /// the bottom inset), its graphic insets for a graphic.
    pub clip: Rect,
    pub overset: bool,
    /// Clip Contents to Cell: the contents are clipped to `rect`; otherwise they may overhang it.
    pub clip_contents: bool,
    /// A header/footer row repeated in a continuation fragment.
    pub repeated: bool,
    /// Graphic cell content (drawn at `clip`'s top left).
    pub graphic: Option<designcraft_doc::Graphic>,
    /// The cell's diagonal lines (Cell Options › Diagonal Lines), corner to corner of `rect`.
    pub diagonals: Vec<StrokeSeg>,
    /// Whether the diagonals are drawn over the cell's contents (otherwise under them).
    pub diagonals_in_front: bool,
}

impl PlacedCell {
    /// The cell's composed text space (x along the line, y down across the lines) → frame inner
    /// space. It turns the text about `origin`, so at 90 the first line is at the right and the
    /// lines read downward, at 270 the first line is at the left and they read upward, and at 180
    /// the text is upside down.
    pub fn text_xf(&self) -> Affine {
        let (x, y) = (self.origin.x, self.origin.y);
        Affine::new(match self.rotation {
            90 => [0.0, 1.0, -1.0, 0.0, x, y],
            180 => [-1.0, 0.0, 0.0, -1.0, x, y],
            270 => [0.0, -1.0, 1.0, 0.0, x, y],
            _ => [1.0, 0.0, 0.0, 1.0, x, y],
        })
    }

    /// The caret at byte `pos` of the cell's text as a line from its top to its bottom, in its
    /// table's space: frame inner space for a table in the frame's text, the container cell's text
    /// space for a nested one ([`FoundCell::xf`] maps that into the frame). It runs across the
    /// turned line in turned text. A position that isn't composed
    /// (overset) gets a caret at the text's start.
    pub fn caret_line(&self, pos: usize) -> (Point, Point) {
        let (x, bl, a, d) = text_caret(&self.text, pos);
        let m = self.text_xf();
        (m * Point::new(x, bl - a), m * Point::new(x, bl + d))
    }
}

/// The caret at byte `pos` of a cell's composed text, in its own space: (x, baseline, ascent,
/// descent). An overset position gets a caret at the text's start.
fn text_caret(text: &ComposedStory, pos: usize) -> (f64, f64, f64, f64) {
    crate::caret(text, pos).map_or((0.0, 10.0, 9.0, 3.0), |(_, x, bl, a, d)| (x, bl, a, d))
}

/// Where a cell's text space starts (its top left) in the content box `clip`, turned by `rotation`
/// and moved `dy` across the lines by vertical justification: the first line goes against the
/// side the text starts from.
fn text_origin(clip: Rect, rotation: u16, dy: f64) -> Point {
    match rotation {
        90 => Point::new(clip.x1 - dy, clip.y0),
        180 => Point::new(clip.x1, clip.y1 - dy),
        270 => Point::new(clip.x0 + dy, clip.y1),
        _ => Point::new(clip.x0, clip.y0 + dy),
    }
}

/// The quarter turn a cell's text is set at, clockwise in degrees: 0, 90, 180 or 270. A graphic
/// cell has no text to turn.
fn text_rotation(cell: &Cell) -> u16 {
    if cell.graphic.is_some() || !cell.rotation.is_finite() {
        return 0;
    }
    (((cell.rotation.rem_euclid(360.0) / 90.0).round() as u16) % 4) * 90
}

/// The inset on the side where a cell's text depth ends (below its last line): the bottom, the
/// left at 90, the top at 180 and the right at 270.
fn trailing_inset(cell: &Cell) -> f64 {
    let [top, left, bottom, right] = cell.insets;
    match text_rotation(cell) {
        90 => left,
        180 => top,
        270 => right,
        _ => bottom,
    }
}

/// Text turned 90 or 270: its lines run along the rows the cell spans.
fn runs_across_rows(cell: &Cell) -> bool {
    text_rotation(cell) % 180 == 90
}

/// The length the longest line of `cs` (a cell's text) needs: its text and its paragraph's
/// indents. Turned text grows its rows by this.
fn longest_line(doc: &Document, story: &designcraft_doc::Story, cs: &ComposedStory) -> f64 {
    let Some(f) = cs.frames.first() else { return 0.0 };
    f.lines
        .iter()
        .map(|l| {
            let start = l.glyphs.iter().map(|g| g.x).reduce(f64::min).unwrap_or(l.x0);
            let (pp, _) = story.paras.get(l.para).map(|p| doc.styles.resolve_para(p)).unwrap_or_default();
            let indent = pp.left_indent + pp.right_indent + if l.first_in_para { pp.first_line_indent } else { 0.0 };
            (l.end_x - start).max(0.0) + indent.max(0.0)
        })
        .filter(|w| w.is_finite())
        .fold(0.0, f64::max)
}

/// Justify: the lines of a cell's text spread over `room` more depth. The first line stays, the
/// last moves by all of it. Each paragraph start takes up to `limit` (Paragraph Spacing Limit) of
/// it and the rest goes evenly between all the lines, as in a justified frame. What sits on a line
/// moves with it: anchored objects positioned from their anchor and nested tables. A rule above
/// moves with its paragraph's first line and a rule below with its last; shading and borders
/// stretch over their paragraphs' lines (see [`Spread`]). Objects positioned against the frame,
/// column, margin or page stay. Footnotes, the separator and the frame's other decorations move
/// by `room`, keeping their gap below the last line. Text with fewer than two lines, or no room,
/// stays as set (Top).
fn justified(lay: &CellLayout, room: f64, limit: f64) -> Arc<ComposedStory> {
    let n = lay.text.frames.first().map_or(0, |f| f.lines.len());
    if n < 2 || room.partial_cmp(&0.01) != Some(std::cmp::Ordering::Greater) {
        return lay.text.clone();
    }
    let mut t = (*lay.text).clone();
    let Some(frame) = t.frames.first_mut() else { return lay.text.clone() };
    let starts: Vec<bool> = frame.lines.iter().enumerate().map(|(k, l)| k > 0 && l.first_in_para).collect();
    let gaps = starts.iter().filter(|s| **s).count();
    let limit = if limit.is_finite() { limit.max(0.0) } else { 0.0 };
    let para = if gaps > 0 && limit > 0.0 { (room / gaps as f64).min(limit) } else { 0.0 };
    let per = (room - para * gaps as f64) / (n - 1) as f64;
    let mut shift = vec![0.0; n];
    for k in 1..n {
        shift[k] = shift[k - 1] + per + if starts[k] { para } else { 0.0 };
    }
    let at = |k: usize| shift.get(k).copied().unwrap_or(0.0);
    for (l, dy) in frame.lines.iter_mut().zip(&shift) {
        l.baseline += dy;
        if let Some(dc) = &mut l.drop_cap {
            dc.baseline += dy;
            dc.rect.y0 += dy;
            dc.rect.y1 += dy;
        }
    }
    for o in &mut frame.objects {
        let follows = match &o.object.position {
            designcraft_doc::AnchorPosition::Custom { y_relative, .. } => *y_relative == designcraft_doc::anchored::AnchorRelative::Anchor,
            _ => true,
        };
        if follows {
            o.origin.y += at(o.line);
        }
    }
    for table in &mut frame.tables {
        table.shift(at(table.line));
    }
    let lines = &frame.lines;
    for d in &mut frame.decos {
        let spread = match &d.paras {
            Some(paras) => Spread::of(lines, &shift, paras),
            None => Some(Spread { top: room, bottom: room, from: 0.0, to: 0.0 }),
        };
        if let Some(spread) = spread {
            spread.apply(d);
        }
    }
    for note in &mut frame.notes {
        note.origin.y += room;
        note.rect = note.rect + designcraft_geom::Vec2::new(0.0, room);
    }
    Arc::new(t)
}

/// How a paragraph decoration follows its lines (Justify spreads them, an overset cut ends them):
/// its paragraphs' first line moves down by `top` and their last by `bottom`; `from` and `to` are
/// those lines' baselines before the move.
pub(crate) struct Spread {
    top: f64,
    bottom: f64,
    from: f64,
    to: f64,
}

impl Spread {
    /// The spread of the decorations of paragraphs `paras`, from `lines` already moved by `shift`.
    /// `None` when none of their lines is in the frame.
    pub(crate) fn of(lines: &[Line], shift: &[f64], paras: &std::ops::Range<usize>) -> Option<Spread> {
        let mut on = lines.iter().zip(shift).filter(|(l, _)| paras.contains(&l.para));
        let (first, &top) = on.next()?;
        let (last, &bottom) = on.next_back().unwrap_or((first, &top));
        Some(Spread { top, bottom, from: first.baseline - top, to: last.baseline - bottom })
    }

    /// Where depth `y` of a box goes: what is above the first line's baseline moves with that
    /// line, what is below the last line's baseline moves with that line, and what lies between
    /// stretches evenly. A box's top edge and corners stay as drawn, and its sides and fill
    /// reach from the first line to the last.
    fn y(&self, y: f64) -> f64 {
        let span = self.to - self.from;
        let t = if span > 1e-9 {
            ((y - self.from) / span).clamp(0.0, 1.0)
        } else if y <= self.from {
            0.0
        } else {
            1.0
        };
        y + self.top + (self.bottom - self.top) * t
    }

    /// Move decoration `d`: a rule with its line, a box (shading, a border or its edges) stretched
    /// over its lines.
    pub(crate) fn apply(&self, d: &mut Deco) {
        let dy = match d.role {
            DecoRole::RuleAbove => self.top,
            DecoRole::RuleBelow => self.bottom,
            DecoRole::Box => return self.stretch(d),
        };
        if let Some(path) = &mut d.path {
            path.apply_affine(Affine::translate((0.0, dy)));
        }
        d.rect = d.rect + designcraft_geom::Vec2::new(0.0, dy);
    }

    /// Stretch box decoration `d` (its outline, or its rect) through [`Spread::y`].
    fn stretch(&self, d: &mut Deco) {
        if let Some(path) = &mut d.path {
            self.map_path(path);
        }
        (d.rect.y0, d.rect.y1) = (self.y(d.rect.y0), self.y(d.rect.y1));
    }

    /// Every point of `path` through [`Spread::y`].
    fn map_path(&self, path: &mut designcraft_geom::BezPath) {
        use designcraft_geom::PathEl;
        let map = |p: &mut Point| p.y = self.y(p.y);
        for el in path.elements_mut() {
            match el {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => map(p),
                PathEl::QuadTo(a, p) => {
                    map(a);
                    map(p);
                }
                PathEl::CurveTo(a, b, p) => {
                    map(a);
                    map(b);
                    map(p);
                }
                PathEl::ClosePath => {}
            }
        }
    }
}

/// One cell edge (or the table border) to stroke.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeSeg {
    pub a: Point,
    pub b: Point,
    pub stroke: CellStroke,
}

/// The part of a table shown in one text column.
#[derive(Clone, Debug)]
pub struct TableFrag {
    pub table: u64,
    /// Story byte of the anchor character.
    pub anchor: usize,
    pub column: u32,
    pub rect: Rect,
    pub cells: Vec<PlacedCell>,
    /// The table rows in the fragment, each with its top and bottom; repeated header and footer
    /// rows are left out.
    pub rows: Vec<(usize, f64, f64)>,
    /// Repeated header and footer rows in the fragment, each with its top and bottom.
    pub repeated_rows: Vec<(usize, f64, f64)>,
    pub strokes: Vec<StrokeSeg>,
    /// Non-printing cell boundaries without a visible border stroke (`weight <= 0`, NaN, or `[None]` swatch), in frame inner space.
    pub gridlines: Vec<(Point, Point)>,
    /// Index of the fragment's (glyph-less) line in the frame's lines.
    pub line: usize,
    pub first: bool,
    pub last: bool,
}

impl TableFrag {
    /// The ends of `s`, each moved outwards by half the weight where it is a corner of the
    /// fragment. Edge types drawn as butt-ended fills (stripes, wavy, hash, the gap colour)
    /// then close the table's corners as square-capped solid edges do.
    pub fn corner_capped(&self, s: &StrokeSeg) -> (Point, Point) {
        let d = s.b - s.a;
        let len = d.hypot();
        let half = s.stroke.weight / 2.0;
        if !(len > 0.0 && half.is_finite() && half > 0.0) {
            return (s.a, s.b);
        }
        let r = self.rect;
        let near = |v: f64, edge: f64| (v - edge).abs() < 1e-6;
        let corner = |p: Point| (near(p.x, r.x0) || near(p.x, r.x1)) && (near(p.y, r.y0) || near(p.y, r.y1));
        let out = d * (half / len);
        (if corner(s.a) { s.a - out } else { s.a }, if corner(s.b) { s.b + out } else { s.b })
    }

    pub(crate) fn shift(&mut self, dy: f64) {
        if dy == 0.0 {
            return;
        }
        let v = designcraft_geom::Vec2::new(0.0, dy);
        self.rect = self.rect + v;
        for c in &mut self.cells {
            c.rect = c.rect + v;
            c.clip = c.clip + v;
            c.origin += v;
            for s in &mut c.diagonals {
                s.a += v;
                s.b += v;
            }
        }
        for r in &mut self.rows {
            r.1 += dy;
            r.2 += dy;
        }
        for r in &mut self.repeated_rows {
            r.1 += dy;
            r.2 += dy;
        }
        for s in &mut self.strokes {
            s.a += v;
            s.b += v;
        }
        for (a, b) in &mut self.gridlines {
            *a += v;
            *b += v;
        }
    }

    /// Make this fragment's occurrence of `rows` the editable one (not repeated).
    fn unrepeat(&mut self, rows: std::ops::Range<usize>) {
        for c in self.cells.iter_mut().filter(|c| rows.contains(&c.row)) {
            c.repeated = false;
        }
        let (moved, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.repeated_rows).into_iter().partition(|r| rows.contains(&r.0));
        self.repeated_rows = kept;
        self.rows.extend(moved);
    }

    /// The placed cell owning grid position (row, col), if it is in this fragment.
    pub fn cell(&self, row: usize, col: usize) -> Option<&PlacedCell> {
        self.cells.iter().find(|c| c.row == row && c.col == col)
    }
}

struct CellLayout {
    text: Arc<ComposedStory>,
    /// The height the cell needs: its lines' ink, objects, decorations and notes. Grows the row.
    content_h: f64,
    /// The height vertical justification measures from. It leaves out which letters the cell
    /// holds (the font's descent stands in for the ink), so cells of one font, size and insets
    /// share a baseline whatever their glyphs, unless the ink reaches deeper still.
    align_h: f64,
    line_heights: Vec<f64>,
}

/// Cell text fits by its baseline, while its ink and inline objects must still remain inside the
/// physical cell. The inset below the text ([`trailing_inset`]) can contain ordinary descenders; adding both the inset and
/// the full descent unnecessarily grows every row. The ink counts, not the font's descent: a
/// font with a deep descent (many Arabic fonts) grows no row its letters don't reach, as in
/// InDesign.
struct CellLineExtent {
    baseline: f64,
    bottom: f64,
    /// The same extent with the font's descent in place of the ink, for vertical justification.
    align_bottom: f64,
}

impl CellLineExtent {
    fn fit_height(&self, bottom_inset: f64) -> f64 {
        self.baseline.max(self.bottom - bottom_inset)
    }

    fn align_height(&self, bottom_inset: f64) -> f64 {
        self.baseline.max(self.align_bottom - bottom_inset)
    }
}

/// How far line `l`'s drawn glyphs reach below its baseline (0 when none does): their outlines
/// as drawn (scaled, shatai applied) with the stroke outside them, and the underline and
/// strikethrough bars of their runs (`styles`, the composed story's).
///
/// Every term is a distance below the baseline in the frame's y-down space, so they compare:
/// a glyph's `y` is its offset from the line's baseline (y-down, as the renderer places it at
/// `baseline + y`), its outline is in font units y-down ([`designcraft_fonts::FontDb::outline`]),
/// scaled to the frame by `sy`; a bar's rect is in frame space, so the baseline is subtracted.
/// A glyph with no outline (a space, an empty glyph) has no ink of its own, but an underlined or
/// struck space still adds its bar, and so does a tab, which draws nothing but carries its run's
/// bars across its width ([`crate::PlacedGlyph::spans_rules`] is true for any visible glyph).
fn ink_depth(l: &crate::Line, styles: &[crate::RunStyle]) -> f64 {
    l.glyphs
        .iter()
        .filter(|g| g.spans_rules())
        .map(|g| {
            let style = styles.get(g.style as usize);
            let letter = if g.visible { letter_depth(l, g, style) } else { f64::NEG_INFINITY };
            let bars = style.map_or(f64::NEG_INFINITY, |st| {
                st.rules(g.x, g.x + g.adv, crate::rule_baseline(st, l, g)).map(|(_, r)| r.y1 - l.baseline).fold(f64::NEG_INFINITY, f64::max)
            });
            letter.max(bars)
        })
        // Glyphs with neither ink nor bars stay at NEG_INFINITY; NaN from a degenerate scale too.
        .filter(|d| d.is_finite())
        .fold(0.0, f64::max)
}

/// How far glyph `g`'s outline reaches below the baseline as the renderer draws it: scaled by
/// `sx`/`sy`, turned by its run's shatai, and with the visible part of its stroke outside it
/// (half the weight, all of it when the stroke goes behind the fill at double width; both export
/// and screen join strokes round). Skew is part of the transform: alone it moves no ink down, but
/// shatai's turn is applied after it and carries the skewed x into y. `NEG_INFINITY` when it has
/// no outline.
fn letter_depth(l: &crate::Line, g: &crate::PlacedGlyph, style: Option<&crate::RunStyle>) -> f64 {
    let outline = designcraft_fonts::FontDb::global().outline(g.face.get(), g.gid);
    if outline.elements().is_empty() {
        return f64::NEG_INFINITY;
    }
    let skew = match style {
        Some(st) if st.skew != 0.0 => designcraft_geom::Affine::new([1.0, 0.0, -st.skew.to_radians().tan(), 1.0, 0.0, 0.0]),
        _ => designcraft_geom::Affine::IDENTITY,
    };
    let place = designcraft_geom::Affine::translate((g.x, l.baseline + g.y)) * skew * designcraft_geom::Affine::scale_non_uniform(g.sx, g.sy);
    let bottom = match style.and_then(|st| st.shatai_xf(g, l.baseline)) {
        Some(shatai) => designcraft_geom::Shape::bounding_box(&(shatai * place * (*outline).clone())).y1,
        // The lower edge whichever way `sy` scales the outline.
        None => place.transform_rect_bbox(designcraft_geom::Shape::bounding_box(&*outline)).y1,
    };
    let stroke = style
        .filter(|st| st.stroke != designcraft_color::swatch::NONE && st.stroke_weight > 0.0)
        .map_or(0.0, |st| if st.stroke_behind_fill { st.stroke_weight } else { st.stroke_weight / 2.0 });
    bottom + stroke - l.baseline
}

/// Does a cell's text show something of the page it is set on: a page number (this page's, the
/// next or the previous), a section marker or a text variable, in the cell, its footnotes and
/// endnotes, or a table inside it?
fn shows_its_page(text: &designcraft_doc::Story) -> bool {
    use designcraft_doc::story::{NEXT_PAGE_NUMBER, PAGE_NUMBER, PREV_PAGE_NUMBER, SECTION_MARKER};
    fn any(st: &designcraft_doc::Story, depth: usize) -> bool {
        st.text.contains([PAGE_NUMBER, NEXT_PAGE_NUMBER, PREV_PAGE_NUMBER, SECTION_MARKER])
            || (depth < 32
                && (st.tables.values().flat_map(|t| &t.cells).any(|c| any(&c.text, depth + 1))
                    || st.notes.iter().chain(&st.endnotes).any(|n| any(&n.text, depth + 1))))
    }
    any(text, 0) || crate::vars::has_vars(text)
}

/// Whether frames `a` and `b` show the same page to the text set in them, on the same side of the
/// spread (see [`compose_cell`]).
fn same_page(a: &FrameSpec, b: &FrameSpec) -> bool {
    a.page == b.page
        && a.parent == b.parent
        && a.page_name == b.page_name
        && a.section_marker == b.section_marker
        && a.left_page == b.left_page
        && a.right_page == b.right_page
}

/// Compose a cell story at width `w` (content space, top-left at the origin). `host` is the frame
/// the table is set in: the cell takes its page side, and its page numbers, section markers and
/// text variables show the host's page as the host's own text does (a story composed for a page,
/// a parent item, still shows the page in `opts`).
fn compose_cell(doc: &Document, cell: &Cell, w: f64, opts: &ComposeOptions, host: &FrameSpec) -> CellLayout {
    // The host's page reaches the cell's markers and variables through the options, not the
    // measuring frame: a frame with a page would let a Next Odd or Even Page start move the cell's
    // text on past its only frame.
    let paged;
    let opts = match host.page {
        Some(page) if opts.page.is_none() => {
            paged = ComposeOptions { page: Some(page), ..opts.clone() };
            &paged
        }
        _ => opts,
    };
    let mut spec = FrameSpec {
        id: ItemId(0),
        area: Rect::new(0.0, 0.0, w.max(1.0), 1.0e6),
        opts: TextFrameOptions { first_baseline: cell.first_baseline, first_baseline_min: cell.first_baseline_min, ..TextFrameOptions::default() },
        vertical: false,
        exclusions: vec![],
        outline: None,
        page_name: host.page_name.clone(),
        section_marker: host.section_marker.clone(),
        page: None,
        parent: host.parent,
        grid: None,
        frame_grid: None,
        left_page: host.left_page,
        right_page: host.right_page,
        page_rect: None,
    };
    let mut cs = crate::compose(doc, &cell.text, std::slice::from_ref(&spec), opts);
    // The measuring frame is deliberately tall. Recompose at the actual content height so
    // cell-local footnotes sit inside the row rather than at the measuring frame's bottom.
    if let Some(frame) = cs.frames.first().filter(|f| !f.notes.is_empty()) {
        // The body is measured by the font's descent, not the ink: the composer's own fit test
        // keeps a line with a footnote above the notes by its full descent, so a frame cut to
        // the ink would drop a later line and its note.
        let body = frame.lines.iter().map(|l| l.baseline + l.descent).fold(0.0, f64::max);
        let note_top = frame.notes.first().map_or(spec.area.y1, |n| n.rect.y0);
        spec.area.y1 = body + doc.footnote_options.space_before + (spec.area.y1 - note_top);
        cs = crate::compose(doc, &cell.text, std::slice::from_ref(&spec), opts);
    }
    let (line_heights, align_h): (Vec<f64>, f64) = cs
        .frames
        .first()
        .map(|f| {
            // Each line's extent comes from the ink of its glyphs and bars (`ink_depth`), with the
            // font's descent alongside for vertical justification.
            let mut extents: Vec<_> = f
                .lines
                .iter()
                .map(|l| CellLineExtent { baseline: l.baseline, bottom: l.baseline + ink_depth(l, &cs.styles), align_bottom: l.baseline + l.descent })
                .collect();
            // Include the final geometry of in-flow objects too, but leave custom anchors out of
            // text flow.
            for object in &f.objects {
                if cell.text.objects.get(object.index).is_some_and(|o| !matches!(o.position, designcraft_doc::AnchorPosition::Custom { .. }))
                    && let Some(extent) = extents.get_mut(object.line)
                {
                    let bottom = object.origin.y + object.size.1;
                    extent.bottom = extent.bottom.max(bottom);
                    extent.align_bottom = extent.align_bottom.max(bottom);
                }
            }
            // Paragraph shading, borders and rules are drawn too (shading and borders reach the
            // font's descent): each counts with the deepest line of its own paragraphs above its
            // bottom edge, or their first line (a rule above them). A rule above a later
            // paragraph is never charged to the line before it, so cutting the text where that
            // paragraph doesn't fit keeps the line. Frame-level decorations (the footnote
            // separator) belong to no line: the notes' height covers them below.
            let mut by_para: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
            for (i, l) in f.lines.iter().enumerate() {
                by_para.entry(l.para).or_default().push(i);
            }
            for deco in &f.decos {
                let y = deco.rect.y1;
                // Shading that has no colour is never drawn (the renderer skips it).
                if !y.is_finite() || doc.resolve_color(&deco.color, deco.tint).is_none() {
                    continue;
                }
                let Some(paras) = deco.paras.as_ref().filter(|p| p.start < p.end) else { continue };
                let mut deepest = None;
                let mut first = None;
                for lines in by_para.range(paras.clone()).map(|(_, v)| v) {
                    if let Some(&i) = lines.first() {
                        first = Some(first.map_or(i, |f: usize| f.min(i)));
                    }
                    if let Some(&i) = lines.iter().rev().find(|&&i| f.lines[i].baseline <= y) {
                        deepest = Some(deepest.map_or(i, |d: usize| d.max(i)));
                    }
                }
                if let Some(extent) = deepest.or(first).and_then(|i| extents.get_mut(i)) {
                    extent.bottom = extent.bottom.max(y);
                    extent.align_bottom = extent.align_bottom.max(y);
                }
                // A cut after an earlier line of a box ends the box there with its reach below the
                // text (`trim_cut_decos`), so that line is charged the bottom the box gets then.
                if deco.role == DecoRole::Box {
                    let on: Vec<usize> = by_para.range(paras.clone()).flat_map(|(_, v)| v.iter().copied()).collect();
                    if let (Some(&first), Some((&last, kept))) = (on.first(), on.split_last()) {
                        let (from, to) = (f.lines[first].baseline, f.lines[last].baseline);
                        for &k in kept {
                            let cut = Spread { top: 0.0, bottom: f.lines[k].baseline - to, from, to }.y(y);
                            if let Some(extent) = extents.get_mut(k) {
                                extent.bottom = extent.bottom.max(cut);
                            }
                        }
                    }
                }
            }
            let trailing = trailing_inset(cell);
            let align = extents.iter().map(|e| e.align_height(trailing)).fold(0.0, f64::max);
            (extents.iter().map(|e| e.fit_height(trailing)).collect(), align)
        })
        .unwrap_or_default();
    // Check all lines: a large descender or lowered inline object on an earlier line can
    // extend below the final baseline when leading is fixed. The notes' height covers the
    // footnote separator, which sits above the first note.
    let note_bottom = cs.frames.first().map_or(0.0, |f| {
        let separator = if f.notes.is_empty() {
            None
        } else {
            f.decos.iter().filter(|d| d.paras.is_none() && doc.resolve_color(&d.color, d.tint).is_some()).map(|d| d.rect.y1).reduce(f64::max)
        };
        f.notes.iter().map(|n| n.rect.y1).chain(separator.filter(|y| y.is_finite())).fold(0.0, f64::max)
    });
    let content_h = line_heights.iter().copied().fold(note_bottom, f64::max);
    CellLayout { text: Arc::new(cs), content_h, align_h: align_h.max(note_bottom), line_heights }
}

/// Turned (90 or 270) text, composed along rows as tall as they may grow, becomes one block as long
/// as its longest line when every row it spans is At Least, and needs nothing in a fixed row.
fn measure_turned(doc: &Document, table: &Table, layouts: &mut [Option<CellLayout>]) {
    let (nr, nc) = (table.nrows(), table.ncols());
    for (i, lay) in layouts.iter_mut().enumerate() {
        let cell = &table.cells[i];
        let Some(l) = lay.as_mut().filter(|_| runs_across_rows(cell)) else { continue };
        let end = (i / nc + cell.row_span.max(1) as usize).min(nr);
        let grows = table.rows[i / nc..end].iter().all(|row| row.mode == RowHeightMode::AtLeast);
        // A hair over the line, so the line set again at exactly this length still fits.
        let h = if grows { longest_line(doc, &cell.text, &l.text) + 0.01 } else { 0.0 };
        // One block as long as the line: the row-height rules see it as a single line.
        (l.content_h, l.align_h, l.line_heights) = (h, h, if h > 0.0 { vec![h] } else { vec![] });
    }
}

/// Row-spanning cells grow the last At Least row they span, up to its maximum, then the At Least
/// rows above it in turn.
fn grow_spanned_rows(table: &Table, owners: &[(usize, usize)], need: &dyn Fn(usize, usize) -> f64, heights: &mut [f64]) {
    let (nr, nc) = (table.nrows(), table.ncols());
    for r in 0..nr {
        for c in 0..nc {
            let cell = &table.cells[r * nc + c];
            if owners[r * nc + c] != (r, c) || cell.row_span <= 1 {
                continue;
            }
            let end = (r + cell.row_span as usize).min(nr);
            let have: f64 = heights[r..end].iter().sum();
            grow_rows(table, r..end, need(r, c) - have, heights);
        }
    }
}

/// Add `short` to the At Least rows of `rows`, last first, each up to its maximum.
fn grow_rows(table: &Table, rows: std::ops::Range<usize>, mut short: f64, heights: &mut [f64]) {
    for i in rows.rev().filter(|&i| table.rows[i].mode == RowHeightMode::AtLeast) {
        if short.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return;
        }
        let add = (row_max(&table.rows[i]) - heights[i]).max(0.0).min(short);
        heights[i] += add;
        short -= add;
    }
}

/// Whether `mode` breaks between a fragment in frame `here` and its neighbour in frame `other`
/// (None: it has none), so the header rows (neighbour before) or footer rows (after) show. A frame
/// without a page (pasteboard, parent page) is a page of its own.
fn parted(frames: &[FrameSpec], mode: Break, here: usize, other: Option<usize>) -> bool {
    match (mode, other) {
        (Break::EveryColumn, _) | (_, None) => true,
        (Break::OncePerFrame, Some(other)) => other != here,
        (Break::OncePerPage, Some(other)) => other != here && !(frames[here].page.is_some() && same_page(&frames[here], &frames[other])),
    }
}

/// Whether a table fragment in frame `fi` shows the header rows: the first fragment unless Skip
/// First hides them; a later one when they repeat and the break mode parts it from the fragment
/// before (in frame `prev_fi`).
fn header_shows(o: &designcraft_doc::TableOptions, frames: &[FrameSpec], first: bool, fi: usize, prev_fi: Option<usize>) -> bool {
    if first { !o.skip_first_header } else { o.repeat_header && parted(frames, o.header_break, fi, prev_fi) }
}

/// `rows` when they show in a fragment, else none.
fn shown(on: bool, rows: std::ops::Range<usize>) -> std::ops::Range<usize> {
    if on { rows } else { rows.start..rows.start }
}

/// Make `rows` editable in the table fragment `at` (frame, fragment index) of `out`.
fn unrepeat_at(out: &mut ComposedStory, at: Option<(usize, usize)>, rows: std::ops::Range<usize>) {
    if let Some(frag) = at.and_then(|(fi, i)| out.frames.get_mut(fi)?.tables.get_mut(i)) {
        frag.unrepeat(rows);
    }
}

/// Whether a table fragment in the cursor's column that does not end the body shows the footer
/// rows. Its neighbour is where the table continues: the next column, or where the Start Row
/// option `to` of the row after the fragment moves it (with the document, for page parity), past
/// columns too short for the next fragment: `body` high, plus `header` where the header rows
/// show there. A table set across the columns (`spans`) goes on in the next frame, not the next
/// column of a frame with several.
fn footer_shows(
    o: &designcraft_doc::TableOptions,
    frames: &[FrameSpec],
    cols: &[Vec<Rect>],
    cur: &Cursor,
    to: Option<(StartParagraph, &Document)>,
    (header, body): (f64, f64),
    spans: bool,
) -> bool {
    let spans_in = |c: &Cursor| spans && cols[c.fi].len() > 1;
    o.repeat_footer
        && (o.footer_break == Break::EveryColumn || {
            let mut next = cur.clone();
            match to {
                Some((start, doc)) => next.start(start, cols, frames, doc),
                None => {
                    let spans = spans_in(&next);
                    next_place(&mut next, cols, spans)
                }
            }
            // A column too short for the next rows takes no fragment: the table goes on past it.
            let short = |c: &Cursor| {
                let need = body + if header_shows(o, frames, false, c.fi, Some(cur.fi)) { header } else { 0.0 };
                cols[c.fi].get(c.col.min(cols[c.fi].len().saturating_sub(1))).is_none_or(|&r| c.clip(r).height() + 0.01 < need)
            };
            while skip_path_frames(&mut next, frames) && !parted(frames, o.footer_break, cur.fi, Some(next.fi)) && short(&next) {
                let spans = spans_in(&next);
                next_place(&mut next, cols, spans);
            }
            parted(frames, o.footer_break, cur.fi, (next.fi < frames.len()).then_some(next.fi))
        })
}

/// The depth of the last footer rows `footer` below rows ending at `end`: theirs when `end` ends
/// the body, else none.
fn closing(end: usize, body_end: usize, footer: f64) -> f64 {
    if end == body_end { footer } else { 0.0 }
}

/// The height of a table set whole in one fragment, which shows no header rows with Skip First
/// and no footer rows with Skip Last.
fn whole_shown_height(heights: &[f64], header: usize, body_end: usize, o: &designcraft_doc::TableOptions) -> f64 {
    let start = if o.skip_first_header { header } else { 0 };
    let end = if o.skip_last_footer { body_end } else { heights.len() };
    heights[start..end].iter().sum()
}

/// Row groups that must stay together: end (exclusive) of the group starting at each row.
fn row_groups(table: &Table, owners: &[(usize, usize)]) -> Vec<usize> {
    let (nr, nc) = (table.nrows(), table.ncols());
    let is_owner = |r: usize, c: usize| owners[r * nc + c] == (r, c);
    let mut group_end: Vec<usize> = (0..nr).map(|r| r + 1).collect();
    let mut r = 0;
    while r < nr {
        let mut e = r + 1;
        let mut i = r;
        while i < e {
            for c in 0..nc {
                if is_owner(i, c) {
                    e = e.max((i + table.cells[i * nc + c].row_span.max(1) as usize).min(nr));
                }
            }
            i += 1;
        }
        for g in group_end.iter_mut().take(e).skip(r) {
            *g = e;
        }
        r = e;
    }
    group_end
}

/// Lay out `table` (anchored at byte `anchor` of paragraph `pi`) from the cursor. Returns false
/// when it doesn't fit the remaining frames (overset). `first_row_met` is the (frame, column) a
/// Keep with Next chain was sent on to with the first body row: that row's start option is met
/// there, below the chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn place_table(
    doc: &Document,
    table: &Table,
    anchor: usize,
    pi: usize,
    pp: &ParaProps,
    frames: &[FrameSpec],
    cols: &[Vec<Rect>],
    cur: &mut Cursor,
    out: &mut ComposedStory,
    notes: &mut crate::notes::Notes,
    opts: &ComposeOptions,
    list_starts: &[Option<Arc<designcraft_doc::numbering::ListCounters>>],
    first_row_met: Option<(usize, usize)>,
) -> bool {
    if cur.fi >= frames.len() || table.nrows() == 0 || table.ncols() == 0 || !skip_path_frames(cur, frames) {
        return false;
    }
    // A table in a paragraph set across the columns spans them, as text does: it goes below the
    // deepest of the columns above it, moves on to the next frame, and the columns below start
    // under it.
    let spanning = crate::spans_columns(pp);
    let spans_in = |cur: &Cursor| spanning && cols[cur.fi].len() > 1;
    let col_rect = |cur: &Cursor| {
        let base = cols[cur.fi][cur.col.min(cols[cur.fi].len() - 1)];
        let col = cur.clip(base);
        // A spanning table isn't held to the balanced bottom of the columns above it.
        if spans_in(cur) { crate::span_rect(&cols[cur.fi], Rect::new(col.x0, col.y0, col.x1, base.y1), pp.span_columns) } else { col }
    };
    go_below_band(cur, out, pp, spans_in(cur));
    let mut col = col_rect(cur);
    // Column widths as set: a table wider than the measure overflows it, as in InDesign, instead
    // of being scaled down to fit, which wrapped text that fits its column, and in a row of fixed
    // height clipped it (#2171). The alignment below then starts it at the left indent.
    let widths: Vec<f64> = table.columns.iter().map(|c| c.width).collect();
    let total_w: f64 = widths.iter().sum();
    // Where the table starts in a column: indented, and centred or right-aligned in the measure;
    // and whether it is pinned to the start because it is wider than the measure.
    let offset_in = |col: Rect| -> (f64, bool) {
        let avail = (col.width() - pp.left_indent - pp.right_indent).max(1.0);
        let align_off = match pp.align {
            Align::Center | Align::CenterJustified => (avail - total_w) / 2.0,
            Align::Right | Align::RightJustified => avail - total_w,
            _ => 0.0,
        };
        (pp.left_indent + align_off.max(0.0), align_off < 0.0)
    };
    let (mut x_off, mut pinned_to_start) = offset_in(col);
    let mut colx = vec![0.0; widths.len() + 1];
    for (i, w) in widths.iter().enumerate() {
        colx[i + 1] = colx[i] + w;
    }
    let (nr, nc) = (table.nrows(), table.ncols());
    let owners = table.owners();
    let is_owner = |r: usize, c: usize| owners[r * nc + c] == (r, c);
    let cell_opts = ComposeOptions { cell: true, table_depth: opts.table_depth + 1, ..opts.clone() };
    // A cell's named lists continue from where the cells before it left them.
    let cell_opts_of = |i: usize| -> ComposeOptions { ComposeOptions { list_starts: list_starts.get(i).cloned().flatten(), ..cell_opts.clone() } };
    let cell_w = |r: usize, c: usize| {
        let cell = &table.cells[r * nc + c];
        let cs = (cell.col_span.max(1) as usize).min(nc - c);
        let insets = if cell.graphic.is_some() { cell.graphic_box_insets() } else { cell.insets };
        colx[c + cs] - colx[c] - insets[1] - insets[3]
    };
    // The length of a cell's lines: its content box's width, or for text turned a quarter (90 or
    // 270) its height across the rows it spans, each row as tall as `row_h` says.
    let cell_len = |r: usize, c: usize, row_h: &dyn Fn(usize) -> f64| -> f64 {
        let cell = &table.cells[r * nc + c];
        if !runs_across_rows(cell) {
            return cell_w(r, c);
        }
        let end = (r + cell.row_span.max(1) as usize).min(nr);
        (r..end).map(row_h).sum::<f64>() - cell.insets[0] - cell.insets[2]
    };
    // Compose every owner cell, for the page side of the frame it is set in.
    let compose_all = |host: &FrameSpec, row_h: &dyn Fn(usize) -> f64| -> Vec<Option<CellLayout>> {
        let mut layouts: Vec<Option<CellLayout>> = Vec::with_capacity(nr * nc);
        for r in 0..nr {
            for c in 0..nc {
                if !is_owner(r, c) {
                    layouts.push(None);
                    continue;
                }
                layouts.push(Some(compose_cell(doc, &table.cells[r * nc + c], cell_len(r, c, row_h), &cell_opts_of(r * nc + c), host)));
            }
        }
        layouts
    };
    let mut host = &frames[cur.fi];
    // Turned text is measured along rows as tall as they may grow. Its row need is its longest
    // line when every row it spans is At Least; in a fixed row it needs nothing.
    let tallest = |i: usize| match table.rows[i].mode {
        RowHeightMode::Exactly => table.rows[i].height.max(0.0),
        RowHeightMode::AtLeast => row_max(&table.rows[i]),
    };
    let mut layouts = compose_all(host, &tallest);
    measure_turned(doc, table, &mut layouts);
    // A fragment set on another page than the host's (the table moved on, or broke across a page)
    // sets its cells that show their page again, in the frame it is set in, unless the story is
    // composed for a page. The rows keep the heights measured in the host.
    let paged: Vec<bool> = (0..nr * nc).map(|i| layouts[i].is_some() && shows_its_page(&table.cells[i].text)).collect();
    let any_paged = opts.page.is_none() && paged.contains(&true);
    // Row heights.
    let need = |r: usize, c: usize| -> f64 {
        let cell = &table.cells[r * nc + c];
        if let Some(g) = &cell.graphic {
            let ins = cell.graphic_box_insets();
            return ins[0] + graphic_depth(g).max(0.0) + ins[2];
        }
        layouts[r * nc + c].as_ref().map_or(0.0, |l| l.content_h) + cell.insets[0] + cell.insets[2]
    };
    let mut heights: Vec<f64> = table
        .rows
        .iter()
        .enumerate()
        .map(|(r, row)| match row.mode {
            RowHeightMode::Exactly => row.height.max(0.0),
            RowHeightMode::AtLeast => {
                let m = row_max(row);
                let fits = |c: usize| {
                    let cell = &table.cells[r * nc + c];
                    let lay = layouts[r * nc + c].as_ref().filter(|_| cell.graphic.is_none());
                    capped_need(need(r, c), lay, cell.insets[0] + cell.insets[2], m)
                };
                let content = (0..nc).filter(|&c| is_owner(r, c) && table.cells[r * nc + c].row_span <= 1).map(fits).fold(0.0, f64::max);
                content.max(row.height).min(m)
            }
        })
        .collect();
    grow_spanned_rows(table, &owners, &need, &mut heights);
    // Turned text is set again along the rows as tall as they now are.
    let final_h = |i: usize| heights[i];
    let turned: Vec<usize> = (0..nr * nc).filter(|&i| layouts[i].is_some() && runs_across_rows(&table.cells[i])).collect();
    for i in turned {
        layouts[i] = Some(compose_cell(doc, &table.cells[i], cell_len(i / nc, i % nc, &final_h), &cell_opts_of(i), host));
    }
    let group_end = row_groups(table, &owners);
    let header = table.header_rows();
    let footer = table.footer_rows();
    let body_end = nr - footer;
    // A row set to start in the next column starts in the next frame in a table set across the
    // columns, as the table's paragraph does: its columns are the frame's.
    let starts: Vec<StartParagraph> = row_starts(table, opts.table_depth)
        .into_iter()
        .map(|s| if spanning && s == StartParagraph::NextColumn { StartParagraph::NextFrame } else { s })
        .collect();
    let keep_end = keep_groups(table, &starts, &group_end, body_end);
    let sum = |a: usize, b: usize| heights[a..b].iter().sum::<f64>();
    let footer_h = sum(body_end, nr);
    let o = &table.options;
    // InDesign measures Space Before from the previous line's baseline (the descenders may hang
    // into it), as it measures text after the table from the table's bottom.
    let mut y = match cur.last_baseline {
        // A table's space after does not carry into a table directly below it (only the next table's
        // space before counts). Sub-columns above the table may end on different baselines: it
        // starts at the lowest.
        Some(b) => lowest_baseline(out, cur, b) + if cur.after_table { 0.0 } else { cur.pending } + o.space_before,
        None => col.y0,
    };
    // Table rows do not add story footnotes; cell-local notes are composed separately.
    let column_reserve = |notes: &mut crate::notes::Notes, cur: &Cursor, col: Rect| {
        let note_w = notes.area(&cols[cur.fi], cur.col).map_or(col.width(), |a| a.width());
        let column = crate::notes::NoteColumn { frame_index: cur.fi, column_index: cur.col, width: note_w, frame: &frames[cur.fi] };
        notes.reserve(doc, column, &[], opts)
    };
    let mut reserve = column_reserve(notes, cur, col);
    // A keep-all anchor makes a table atomic: it moves to the first following column (in any
    // frame) that holds it whole, at the widths composed for this column (a narrower column
    // would need the table recomposed). When none does, it splits from here, as other tables do.
    let whole_height = whole_shown_height(&heights, header, body_end, o);
    if pp.keep_all_lines && y + whole_height > col.y1 - reserve + 0.01 {
        let here = cur.clone();
        let mut found = None;
        while found.is_none() {
            next_place(cur, cols, spans_in(cur));
            if !skip_path_frames(cur, frames) {
                break;
            }
            let c = col_rect(cur);
            let c_reserve = column_reserve(notes, cur, c);
            if c.y0 + whole_height <= c.y1 - c_reserve + 0.01 && pp.left_indent + total_w + pp.right_indent <= c.width() + 0.01 {
                found = Some((c, c_reserve));
            }
        }
        match found {
            Some((c, c_reserve)) => {
                col = c;
                reserve = c_reserve;
                y = c.y0;
                // The table sits in this column: its offset is this column's, and its cells are
                // set for the page (and side of the spine) of the frame it landed in.
                (x_off, pinned_to_start) = offset_in(c);
                if !same_page(host, &frames[cur.fi]) {
                    host = &frames[cur.fi];
                    layouts = compose_all(host, &final_h);
                }
            }
            None => *cur = here,
        }
    }
    let relaid_for = |cur: &Cursor, rows: &[(usize, f64, bool)]| -> HashMap<usize, CellLayout> {
        let frame = &frames[cur.fi];
        if !any_paged || same_page(host, frame) {
            return HashMap::new();
        }
        let mut out = HashMap::new();
        for &(r, _, _) in rows {
            for c in (0..nc).filter(|&c| paged[r * nc + c]) {
                out.entry(r * nc + c)
                    .or_insert_with(|| compose_cell(doc, &table.cells[r * nc + c], cell_len(r, c, &final_h), &cell_opts_of(r * nc + c), frame));
            }
        }
        out
    };
    let mut frag_rows: Vec<(usize, f64, bool)> = Vec::new(); // (row, y, repeated)
    let mut first_frag = true;
    let mut body_placed = 0usize;
    let mut top = y;
    let place_rows = |rows: std::ops::Range<usize>, y: &mut f64, repeated: bool, frag_rows: &mut Vec<(usize, f64, bool)>| {
        for r in rows {
            frag_rows.push((r, *y, repeated));
            *y += heights[r];
        }
    };
    let footer_in = |cur: &Cursor| footer_shows(o, frames, cols, cur, None, (0.0, 0.0), spanning);
    // The fragment that ends the body shows the footer rows unless Skip Last hides them.
    let last_footer_h = if o.skip_last_footer { 0.0 } else { footer_h };
    // The footer rows of a fragment that ends before body row `next` (else the column's own
    // prediction, `here`). The next fragment holds at least row `next`'s group, below the header
    // rows where they repeat there, and above the last footer rows when the group ends the body.
    // (No `if` or `match` here: `place_table` is at its complexity limit.)
    let need = |next: usize| {
        let end = group_end[next].min(body_end);
        (sum(0, header), sum(next, end) + closing(end, body_end, last_footer_h))
    };
    let footer_before = |cur: &Cursor, next: usize, here: bool| {
        starts.get(next).filter(|_| next < body_end).map_or(here, |&start| {
            let to = (start != StartParagraph::Anywhere).then_some((start, doc));
            footer_shows(o, frames, cols, cur, to, need(next), spanning)
        })
    };
    // The footer depth a fragment ending before row `end` keeps room for.
    let footer_room = |cur: &Cursor, end: usize, here: bool| {
        if end == body_end {
            last_footer_h
        } else if footer_before(cur, end, here) {
            footer_h
        } else {
            0.0
        }
    };
    // The frame of the last emitted fragment; whether one showed the header rows; where the last
    // footer rows of a fragment that does not end the body went (frame, fragment index).
    let mut prev_fi: Option<usize> = None;
    let mut header_shown = false;
    let mut last_footer: Option<(usize, usize)> = None;
    let mut header_here = !o.skip_first_header;
    place_rows(shown(header_here, 0..header), &mut y, false, &mut frag_rows);
    let mut footer_here = footer_in(cur);
    let mut r = header;
    let mut forced: Option<StartParagraph> = None;
    let mut loose = 0;
    let mut started = None;
    loop {
        let bottom = col.y1 - reserve;
        let mut met_here = false;
        if r >= body_end {
            // A table with no body rows still has to fit its header and footer rows inside the column.
            if y + last_footer_h <= bottom + 0.01 {
                break;
            }
        } else {
            // Below a spanning paragraph the column starts under it (`col.y0`), with that
            // paragraph's baseline still the last one, so only the position tells a column top.
            let at_col_top = (top - col.y0).abs() < 1e-6;
            // A row its start option has just moved needs no further move.
            let met = started == Some(r) || (r == header && first_row_met == Some((cur.fi, cur.col)));
            forced = forced.or(row_start(starts[r], body_placed == 0 && at_col_top, cur, frames, doc).filter(|_| !met));
            met_here = met;
            let room = bottom - (col.y0 + if header_here { sum(0, header) } else { 0.0 });
            // A run is only judged against an empty column once it is at the top of one that its row
            // start doesn't still move on from.
            let at_top = body_placed == 0 && at_col_top && forced.is_none();
            // A kept run is judged with the footer rows that would close it.
            let kept = keep_end[r].min(body_end);
            let ge = next_group(&heights, r, (kept, group_end[r].min(body_end)), room - footer_room(cur, kept, footer_here), at_top, &mut loose);
            let gh = sum(r, ge);
            // Room is kept for the footer rows only where they show.
            let need_footer = footer_room(cur, ge, footer_here);
            if forced.is_none() && y + gh + need_footer <= bottom + 0.01 {
                place_rows(r..ge, &mut y, false, &mut frag_rows);
                body_placed += 1;
                r = ge;
                continue;
            }
        }
        // Continue in the next column / frame.
        if body_placed > 0 {
            footer_here = footer_before(cur, r, footer_here);
            if footer_here {
                place_rows(body_end..nr, &mut y, true, &mut frag_rows);
            }
            let relaid = relaid_for(cur, &frag_rows);
            emit(
                table,
                anchor,
                pi,
                &frag_rows,
                &heights,
                &colx,
                (col.x0 + x_off, pinned_to_start),
                top,
                y,
                first_frag,
                false,
                (&layouts, &relaid),
                &owners,
                cur,
                col,
                out,
            );
            if footer_here && footer > 0 {
                last_footer = Some((cur.fi, out.frames[cur.fi].tables.len() - 1));
            }
            header_shown |= header_here && header > 0;
            prev_fi = Some(cur.fi);
            first_frag = false;
        }
        if move_on(cur, forced.take(), met_here.then(|| starts[r]), spans_in(cur), (cols, frames, doc)) {
            started = Some(r);
        }
        if !land(cur, started.filter(|&s| s == r).map(|_| starts[r]), frames, doc) {
            // Overset: the last footer rows shown are the ones to edit.
            unrepeat_at(out, last_footer, body_end..nr);
            return false;
        }
        col = col_rect(cur);
        // A row its start option moved aligns in the column it moved to, as a table kept whole
        // does (no `if`: `place_table` is at its complexity limit).
        (x_off, pinned_to_start) = (started == Some(r)).then_some(col).map_or((x_off, pinned_to_start), offset_in);
        reserve = column_reserve(notes, cur, col);
        y = col.y0;
        top = y;
        frag_rows.clear();
        body_placed = 0;
        // Headers: the first fragment's header moves along with it; later fragments repeat it
        // where the break mode says. The first one shown is the one to edit.
        header_here = header_shows(o, frames, first_frag, cur.fi, prev_fi);
        place_rows(shown(header_here, 0..header), &mut y, header_shown, &mut frag_rows);
        footer_here = footer_in(cur);
    }
    place_rows(shown(!o.skip_last_footer, body_end..nr), &mut y, false, &mut frag_rows);
    let relaid = relaid_for(cur, &frag_rows);
    emit(
        table,
        anchor,
        pi,
        &frag_rows,
        &heights,
        &colx,
        (col.x0 + x_off, pinned_to_start),
        top,
        y,
        first_frag,
        true,
        (&layouts, &relaid),
        &owners,
        cur,
        col,
        out,
    );
    // With Skip Last the footer rows' last shown occurrence is the one to edit.
    if o.skip_last_footer {
        unrepeat_at(out, last_footer, body_end..nr);
    }
    cur.last_baseline = Some(y);
    cur.last_descent = 0.0;
    cur.after_table = true;
    cur.pending = o.space_after;
    start_band_below(cur, out, pp, pi, y, spans_in(cur));
    true
}

/// The lowest baseline above a table that follows baseline `b` in the cursor's column: sub-columns
/// (Split Columns) above it end on baselines of their own, and the last one set need not be the
/// lowest.
fn lowest_baseline(out: &ComposedStory, cur: &Cursor, b: f64) -> f64 {
    let above = out.frames[cur.fi].lines.get(cur.band.line0..).unwrap_or_default();
    above.iter().filter(|l| l.column as usize == cur.col).map(|l| l.baseline).fold(b, f64::max)
}

/// A spanning table (`spans`) goes below the deepest of the columns above it, in the first column.
fn go_below_band(cur: &mut Cursor, out: &ComposedStory, pp: &ParaProps, spans: bool) {
    if !spans {
        return;
    }
    // A table's space after does not carry into a table directly below it; the spanning
    // paragraph's own space before, added here, does.
    if std::mem::take(&mut cur.after_table) {
        cur.pending = 0.0;
    }
    // The table starts at the lowest baseline in the columns, as any table after text does. A
    // table's line has its baseline at its bottom, so this clears a table above too, even where
    // text in another column reaches lower with its descenders.
    let lowest = out.frames[cur.fi].lines.get(cur.band.line0..).unwrap_or_default().iter().map(|l| l.baseline).reduce(f64::max);
    match lowest {
        Some(baseline) => {
            cur.col = 0;
            cur.last_baseline = Some(baseline);
            cur.last_descent = 0.0;
            // As for spanning text: the space before a span adds to the space after the text above.
            cur.pending += pp.space_before.max(pp.span_space_before);
        }
        // Right below another span (its band still empty): the paragraph's own space before.
        None if cur.last_baseline.is_some() => cur.pending += pp.space_before,
        None => {}
    }
}

/// The columns below a spanning table (`spans`; paragraph `pi`, ending at `y`) start under it. As
/// for spanning text, they all start the larger of the paragraph's space after and its span space
/// after below it (plus the table's own space after); the paragraph's space after is added to
/// this column's pending space once the table is placed.
fn start_band_below(cur: &mut Cursor, out: &ComposedStory, pp: &ParaProps, pi: usize, y: f64, spans: bool) {
    if !spans {
        return;
    }
    let after = pp.space_after.max(pp.span_space_after);
    cur.pending += after - pp.space_after;
    let above = Above {
        top: y,
        baseline: y,
        descent: 0.0,
        reference: cur.last_reference,
        aki_below: None,
        ruby_below: None,
        pending: cur.pending + pp.space_after,
        grid_next: None,
    };
    cur.band = Band { para: pi + 1, line0: out.frames[cur.fi].lines.len(), above: Some(above), tail: None };
}

/// Moves a table on from a column that doesn't hold it: to the next column, or to the next frame
/// for a table set across the columns (`spans`).
fn next_place(cur: &mut Cursor, cols: &[Vec<Rect>], spans: bool) {
    if spans {
        cur.next_frame();
    } else {
        cur.next_column(cols);
    }
}

/// Type on a path sets one line along the path, so a table never goes there: the cursor moves on
/// to the next frame that is not on a path. False when no frame is left.
fn skip_path_frames(cur: &mut Cursor, frames: &[FrameSpec]) -> bool {
    while frames.get(cur.fi).is_some_and(|f| !f.opts.holds_tables()) {
        cur.next_frame();
    }
    cur.fi < frames.len()
}

/// [`skip_path_frames`] for a row whose start was met (`met`, that option): past a path frame it
/// still has to start on a page of the asked parity, so the two moves repeat until both hold.
fn land(cur: &mut Cursor, met: Option<StartParagraph>, frames: &[FrameSpec], doc: &Document) -> bool {
    loop {
        if !skip_path_frames(cur, frames) {
            return false;
        }
        let Some(start) = met else { return true };
        let at = cur.fi;
        cur.start_at_top(start, frames, doc);
        if cur.fi == at {
            return true;
        }
    }
}

/// Moves on from a column the next row didn't fit: as its start option asks (`forced`), else to
/// the next column, or the next frame for a table set across the columns (`spans`). A row whose
/// start was already met (`met`, that option) still has to start on a page of the asked parity
/// there, not on whatever frame comes next; past that, its start stays met. Returns whether the
/// row's start is met where the cursor lands.
fn move_on(
    cur: &mut Cursor,
    forced: Option<StartParagraph>,
    met: Option<StartParagraph>,
    spans: bool,
    (cols, frames, doc): (&[Vec<Rect>], &[FrameSpec], &Document),
) -> bool {
    if let Some(start) = forced {
        cur.start(start, cols, frames, doc);
        return true;
    }
    next_place(cur, cols, spans);
    if let Some(start) = met {
        cur.start_at_top(start, frames, doc);
    }
    met.is_some()
}

/// Start Row: where a row must begin, unless it already begins there: at the top of a column
/// (`at_top`) for Next Column, and of the frame, the page, or a page of that parity for the others.
fn row_start(start: StartParagraph, at_top: bool, cur: &Cursor, frames: &[FrameSpec], doc: &Document) -> Option<StartParagraph> {
    let page = |fi: usize| frames.get(fi).and_then(|f| f.page);
    let frame_top = at_top && cur.col == 0;
    let page_top = frame_top && (cur.fi == 0 || page(cur.fi).is_none() || page(cur.fi - 1) != page(cur.fi));
    let odd = page(cur.fi).map(|p| doc.page_number(p) % 2 == 1);
    let there = match start {
        StartParagraph::Anywhere => true,
        StartParagraph::NextColumn => at_top,
        StartParagraph::NextFrame => frame_top,
        StartParagraph::NextPage => page_top,
        StartParagraph::NextOddPage => page_top && odd != Some(false),
        StartParagraph::NextEvenPage => page_top && odd != Some(true),
    };
    (!there).then_some(start)
}

/// The end of the rows placed together from row `r`: the rows kept with it (`kept`) when they
/// fit `room` (an empty column's), else those its merged cells hold together (`held`). A kept run
/// that can't fit an empty column breaks as if not kept (up to `loose`), as in InDesign: the run
/// fills the column rather than moving its later rows on. That is judged only at the top of a
/// column (`at_top`); elsewhere a run that doesn't fit moves on whole and is judged against the
/// column it lands in.
fn next_group(heights: &[f64], r: usize, (kept, held): (usize, usize), room: f64, at_top: bool, loose: &mut usize) -> usize {
    let (kept, held) = (kept.max(r + 1), held.max(r + 1));
    if r < *loose {
        return held;
    }
    if !at_top || heights[r..kept].iter().sum::<f64>() <= room + 0.01 {
        return kept;
    }
    *loose = kept;
    held
}

/// Each row's Start Row as layout applies it. Only a table anchored in a story's own text
/// (`table_depth` 0) moves rows to another column or frame: a nested table is set inside its
/// cell, so a start option there, set before or read from a file, does nothing.
fn row_starts(table: &Table, table_depth: usize) -> Vec<StartParagraph> {
    table.rows.iter().map(|row| if table_depth == 0 { row.start } else { StartParagraph::Anywhere }).collect()
}

/// Keep with Next Row: where each row's group ends when the rows kept with the next stay with
/// it (`group_end`: the groups merged cells hold together). A row moves on to the next column
/// only with the rows after it; unlike merged cells, InDesign lets go of the keep when the rows
/// can't fit an empty column.
fn keep_groups(table: &Table, starts: &[StartParagraph], group_end: &[usize], body_end: usize) -> Vec<usize> {
    let mut keep_end = group_end.to_vec();
    for r in (0..body_end).rev() {
        let e = group_end[r];
        // A row with a start option ends the kept run before it, so it can start where it asks.
        if e < body_end && table.rows[e - 1].keep_with_next && starts[e] == StartParagraph::Anywhere {
            keep_end[r] = keep_end[e];
        }
    }
    keep_end
}

/// How far a cell's graphic reaches below the top of its content box.
fn graphic_depth(g: &designcraft_doc::Graphic) -> f64 {
    g.xf.transform_rect_bbox(Rect::new(0.0, 0.0, g.size.0, g.size.1)).y1
}

/// A graphic deeper than its content box is overset, unless it fills the box (Fill crops by design).
fn graphic_overset(g: &designcraft_doc::Graphic, box_h: f64) -> bool {
    g.auto_fit != designcraft_doc::Fitting::FillProportionally && graphic_depth(g) > box_h + 0.01
}

/// The most an At Least row grows to: its maximum, or its height when that is larger.
fn row_max(row: &designcraft_doc::Row) -> f64 {
    row.max_height.max(row.height)
}

/// What a single-row cell adds to its row's height under the row maximum `max`: all of `need`
/// when it fits, else the tallest prefix of whole lines that fits (the lines `clip_overset`
/// keeps), else `max`. `pad` is the cell's top and bottom insets.
fn capped_need(need: f64, lay: Option<&CellLayout>, pad: f64, max: f64) -> f64 {
    if need <= max {
        return need;
    }
    let lines = lay.map_or(&[][..], |l| &l.line_heights[..]);
    lines.iter().map(|h| h + pad).take_while(|h| *h <= max + 0.01).reduce(f64::max).map_or(max, |h| h.min(max))
}

/// A cell's text cut to the lines that fit `clip_height`, with where the overset text begins.
/// Uses the same baseline/bounds test as auto-growth, and retains a prefix: overset text cannot
/// reappear after a line that did not fit.
fn clip_overset(lay: &CellLayout, clip_height: f64) -> Arc<ComposedStory> {
    let Some(f) = lay.text.frames.first() else { return lay.text.clone() };
    let keep = lay.line_heights.iter().take_while(|h| **h <= clip_height + 0.01).count();
    let overset_at = f.lines.get(keep).map(|l| l.range.start);
    let mut t = (*lay.text).clone();
    if let Some(frame) = t.frames.first_mut() {
        frame.lines.truncate(keep);
        frame.objects.retain(|o| o.line < keep);
        frame.tables.retain(|table| table.line < keep);
        // The rules, shading and borders of paragraphs that are all overset go with them, those
        // of a paragraph the cut splits end at its last line kept, and the footnote separator (a
        // frame-level decoration) goes when every note does.
        let had_notes = !frame.notes.is_empty();
        frame.notes.retain(|note| keep > 0 && note.rect.y1 <= clip_height + 0.01);
        let separator = !had_notes || !frame.notes.is_empty();
        let shown: std::collections::BTreeSet<usize> = frame.lines.iter().map(|l| l.para).collect();
        frame.decos.retain(|d| d.paras.as_ref().map_or(separator, |paras| paras.start < paras.end && shown.range(paras.clone()).next().is_some()));
        trim_cut_decos(&mut frame.decos, &f.lines, keep);
        frame.range.end = frame.lines.last().map_or(frame.range.start, |l| l.range.end);
    }
    if let Some(at) = overset_at {
        t.overset_at = Some(at);
    }
    Arc::new(t)
}

/// The decorations of paragraphs that the cut before line `keep` (of `lines`, the lines before the
/// cut) splits: a box (shading, a border) ends at the last line kept, its bottom moving up with
/// it, and a rule below goes with the paragraph's overset end.
fn trim_cut_decos(decos: &mut Vec<Deco>, lines: &[Line], keep: usize) {
    decos.retain_mut(|d| {
        let Some(paras) = &d.paras else { return true };
        let on: Vec<(usize, &Line)> = lines.iter().enumerate().filter(|(_, l)| paras.contains(&l.para)).collect();
        let (Some(&(_, first)), Some(&(last_k, last))) = (on.first(), on.last()) else { return true };
        let Some(&(kept_k, kept)) = on.iter().rev().find(|(k, _)| *k < keep) else { return true };
        if kept_k == last_k {
            return true;
        }
        match d.role {
            DecoRole::RuleAbove => true,
            DecoRole::RuleBelow => false,
            DecoRole::Box => {
                Spread { top: 0.0, bottom: kept.baseline - last.baseline, from: first.baseline, to: last.baseline }.apply(d);
                true
            }
        }
    });
}

/// Build one fragment from its rows and push it (with its glyph-less line) to the current frame.
/// `layouts` are the cells as composed in the table's host, and those set again for this
/// fragment's page (by cell index).
#[allow(clippy::too_many_arguments)]
fn emit(
    table: &Table,
    anchor: usize,
    pi: usize,
    rows: &[(usize, f64, bool)],
    heights: &[f64],
    colx: &[f64],
    (x0, pinned_to_start): (f64, bool),
    top: f64,
    bottom: f64,
    first: bool,
    last: bool,
    (layouts, relaid): (&[Option<CellLayout>], &HashMap<usize, CellLayout>),
    owners: &[(usize, usize)],
    cur: &Cursor,
    col: Rect,
    out: &mut ComposedStory,
) {
    let nc = table.ncols();
    // Each row's top (its first occurrence in the fragment), indexed once: looking it up per cell
    // by scanning the rows was quadratic in a fragment's row count.
    let mut row_top: HashMap<usize, f64> = HashMap::with_capacity(rows.len());
    for &(r, y, _) in rows {
        row_top.entry(r).or_insert(y);
    }
    let ry = |r: usize| row_top.get(&r).copied();
    let mut cells = Vec::new();
    let right = x0 + colx[nc];
    for &(r, y, repeated) in rows {
        for c in 0..nc {
            if owners[r * nc + c] != (r, c) {
                continue;
            }
            let cell = &table.cells[r * nc + c];
            let cs = (cell.col_span.max(1) as usize).min(nc - c);
            let rs = (cell.row_span.max(1) as usize).min(table.nrows() - r);
            let last_row = r + rs - 1;
            let y1 = ry(last_row).map_or(y + heights[r], |ly| ly + heights[last_row]);
            let rect = if table.options.direction == designcraft_doc::TextDirection::RightToLeft {
                Rect::new(right - colx[c + cs], y, right - colx[c], y1)
            } else {
                Rect::new(x0 + colx[c], y, x0 + colx[c + cs], y1)
            };
            let fill = table.drawn_fill(r, c).map(|(s, t)| (s.to_string(), t));
            let Some(lay) = relaid.get(&(r * nc + c)).or_else(|| layouts.get(r * nc + c).and_then(Option::as_ref)) else { continue };
            let insets = if cell.graphic.is_some() { cell.graphic_box_insets() } else { cell.insets };
            let clip = Rect::new(rect.x0 + insets[1], rect.y0 + insets[0], rect.x1 - insets[3], rect.y1 - insets[2]);
            // Text turned a quarter stacks its lines across the cell's width.
            let rotation = text_rotation(cell);
            let depth = if rotation % 180 == 90 { clip.width() } else { clip.height() };
            let space = depth - lay.content_h;
            // Justify by the font-based height, not the ink: cells of one font share a baseline.
            // The ink counts when it reaches deeper, so it never hangs out of the cell.
            let space_align = depth - lay.align_h.max(lay.content_h);
            let dy = match cell.vj {
                VerticalJustification::Center if space_align > 0.0 => space_align / 2.0,
                VerticalJustification::Bottom if space_align > 0.0 => space_align,
                _ => 0.0,
            };
            let overset = space < -0.01 || lay.text.is_overset();
            let text = match cell.vj {
                _ if overset => clip_overset(lay, depth),
                VerticalJustification::Justify => justified(lay, space, cell.paragraph_spacing_limit),
                _ => lay.text.clone(),
            };
            let overset = cell.graphic.as_ref().map_or(overset, |g| graphic_overset(g, clip.height()));
            // An overset graphic is clipped to the cell whatever its option says.
            let clip_contents = if cell.graphic.is_some() { cell.clip_graphic || overset } else { cell.clip_text };
            cells.push(PlacedCell {
                row: r,
                col: c,
                rect,
                fill,
                fill_overprint: cell.has_fill() && cell.fill_overprint,
                fill_angle: cell.gradient_angle.filter(|_| cell.has_fill()),
                origin: text_origin(clip, rotation, dy),
                rotation,
                text,
                source: Arc::from(cell.text.text.as_str()),
                clip,
                overset,
                clip_contents,
                repeated,
                graphic: cell.graphic.clone(),
                diagonals: cell
                    .diagonal
                    .segments(rect)
                    .into_iter()
                    .filter(|_| cell.diagonal.stroke.is_visible())
                    .map(|(a, b)| StrokeSeg { a, b, stroke: cell.diagonal.stroke.clone() })
                    .collect(),
                diagonals_in_front: cell.diagonal.in_front,
            });
        }
    }
    let (strokes, gridlines) = fragment_strokes(table, rows, heights, colx, x0, bottom, owners);
    let ft = &mut out.frames[cur.fi];
    let line = ft.lines.len();
    let h = bottom - top;
    ft.lines.push(Line {
        column: cur.col as u32,
        baseline: bottom,
        x0: col.x0,
        x1: col.x1,
        ascent: h,
        descent: 0.0,
        leading: h,
        range: anchor..anchor + designcraft_doc::TABLE_ANCHOR.len_utf8(),
        para: pi,
        glyphs: vec![],
        hyphenated: false,
        first_in_para: first,
        last_in_para: last,
        end_x: right,
        spacing: 1.0,
        hj: 0,
        keep_violation: false,
        drop_cap: None,
        pinned_to_start,
        cap_indent: 0.0,
    });
    ft.tables.push(TableFrag {
        table: table.id,
        anchor,
        column: cur.col as u32,
        rect: Rect::new(x0, top, right, bottom),
        cells,
        rows: rows.iter().filter(|r| !r.2).map(|&(r, y, _)| (r, y, y + heights[r])).collect(),
        repeated_rows: rows.iter().filter(|r| r.2).map(|&(r, y, _)| (r, y, y + heights[r])).collect(),
        strokes,
        gridlines,
        line,
        first,
        last,
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgeSource {
    Cell((usize, usize), usize),
    TablePattern,
}

/// Resolve a shared edge before dropping invisible strokes: a higher-priority None is
/// meaningful and must be allowed to suppress the other cell's visible edge.
fn boundary_stroke<'a>(
    table: &'a Table,
    before: Option<((usize, usize), &'a Cell)>,
    after: Option<((usize, usize), &'a Cell)>,
    before_side: usize,
    after_side: usize,
    pattern: Option<&'a CellStroke>,
) -> Option<(&'a CellStroke, i32, EdgeSource)> {
    let supplied = |cell: &Cell, side: usize| cell.stroke_defined[side] || cell.border_overrides[side] || cell.stroke_priorities[side] != 0;
    // Formatting the edge actually has (a cell style's or a local rule, or a native override). A priority
    // alone isn't a rule: an IDML cell without stroke attributes on a side shares its neighbour's stroke
    // there (InDesign shows the neighbour's on both cells), so its 1 pt default never wins against one.
    let formatted = |cell: &Cell, side: usize| cell.stroke_defined[side] || (cell.border_overrides[side] && cell.stroke_priorities[side] == 0);
    let priority_only = |cell: &Cell, side: usize| !cell.stroke_defined[side] && cell.stroke_priorities[side] != 0;
    let rank =
        |cell: &Cell, side: usize| (cell.stroke_priorities[side], formatted(cell, side), formatted(cell, side) && cell.strokes[side].is_visible());
    let (owner, cell, side, outer) = match (before, after) {
        (Some((ao, a)), Some((bo, b))) => {
            // Table patterns supply missing interior edges; cell styles and local edits
            // retain precedence, including explicit zero/None. Perimeter rules never enter
            // this branch.
            if !supplied(a, before_side)
                && !supplied(b, after_side)
                && let Some(stroke) = pattern
            {
                return Some((stroke, 0, EdgeSource::TablePattern));
            }
            // Adobe IDML specification, Cell attributes (pp. 237-240): higher numeric
            // edge priority means higher drawing priority. Equal-priority conflicts are
            // unspecified: prefer supplied formatting, then a visible supplied rule.
            // Metadata-free native / legacy cells retain lower/right top/left ownership,
            // including explicit None already stored there by older native editing code.
            if priority_only(b, after_side) && formatted(a, before_side) {
                (ao, a, before_side, false)
            } else if priority_only(a, before_side) && formatted(b, after_side) {
                (bo, b, after_side, false)
            } else if rank(a, before_side) > rank(b, after_side) {
                (ao, a, before_side, false)
            } else {
                (bo, b, after_side, false)
            }
        }
        (Some((owner, a)), None) => (owner, a, before_side, true),
        (None, Some((owner, b))) => (owner, b, after_side, true),
        (None, None) => return None,
    };
    if outer && !cell.border_overrides[side] {
        Some((table.options.border_for(side), 0, EdgeSource::Cell(owner, side)))
    } else {
        Some((&cell.strokes[side], cell.stroke_priorities[side], EdgeSource::Cell(owner, side)))
    }
}

/// The table's alternating row stroke for the line between source rows `above` and `below`:
/// only a line between two consecutive body rows is governed, body row `i` (0 = first body
/// row) governing the line below it, counted table-wide so a split table keeps alternating.
/// There is one governable line fewer than body rows, so Skip Last 1 frees the line above the
/// last body row as Skip First 1 frees the line below the first.
fn row_pattern_stroke(table: &Table, above: usize, below: usize) -> Option<&CellStroke> {
    let body = table.body_rows();
    if above.checked_add(1) != Some(below) || !body.contains(&above) || !body.contains(&below) {
        return None;
    }
    table.options.row_strokes.as_ref()?.stroke_for(above - body.start, body.len().saturating_sub(1))
}

/// The table's alternating column stroke for logical column boundary `boundary` (0 = start),
/// in every row: logical column `j` governs its end line. The perimeter is never governed.
fn column_pattern_stroke(table: &Table, boundary: usize) -> Option<&CellStroke> {
    let n = table.ncols();
    if boundary == 0 || boundary >= n {
        return None;
    }
    table.options.column_strokes.as_ref()?.stroke_for(boundary - 1, n - 1)
}

/// One stretch of a cell side, against one neighbouring cell or the outside of the table.
#[derive(Clone, Copy, Debug)]
pub struct SideStroke<'a> {
    /// The neighbouring owner cell; `None` on the table's perimeter.
    pub neighbor: Option<(usize, usize)>,
    /// The grid line it lies on: a row boundary (0 = top) for top and bottom sides, a logical
    /// column boundary (0 = start) for left and right sides.
    pub boundary: usize,
    /// The stroke drawn there.
    pub stroke: &'a CellStroke,
}

/// The strokes drawn along side `side` (top, left, bottom, right; physical) of the owner cell
/// at `(r, c)`, one per neighbouring cell, resolved as rendering resolves them: the winning
/// copy of a shared edge, the table's row or column pattern where neither cell supplies the
/// edge, and the table border on unoverridden perimeter edges. `owners` is [`Table::owners`].
pub fn cell_side_strokes<'a>(table: &'a Table, owners: &[(usize, usize)], (r, c): (usize, usize), side: usize) -> Vec<SideStroke<'a>> {
    let Some(cell) = table.cell(r, c) else { return Vec::new() };
    let (nr, nc) = (table.nrows(), table.ncols());
    let rtl = table.options.direction == designcraft_doc::TextDirection::RightToLeft;
    let end_row = r.saturating_add(cell.row_span.max(1) as usize).min(nr);
    let end_col = c.saturating_add(cell.col_span.max(1) as usize).min(nc);
    let owner = |rr: usize, cc: usize| {
        if rr >= nr || cc >= nc {
            return None;
        }
        let &(orr, occ) = owners.get(rr.checked_mul(nc)?.checked_add(cc)?)?;
        Some(((orr, occ), table.cell(orr, occ)?))
    };
    let me = Some(((r, c), cell));
    let mut out = Vec::new();
    match side {
        0 | 2 => {
            let boundary = if side == 0 { r } else { end_row };
            let above = boundary.checked_sub(1);
            let pattern = above.and_then(|a| row_pattern_stroke(table, a, boundary));
            for cc in c..end_col {
                let other = if side == 0 { above.and_then(|a| owner(a, cc)) } else { owner(boundary, cc) };
                let (a, b) = if side == 0 { (other, me) } else { (me, other) };
                if let Some((stroke, _, _)) = boundary_stroke(table, a, b, 2, 0, pattern) {
                    out.push(SideStroke { neighbor: other.map(|o| o.0), boundary, stroke });
                }
            }
        }
        1 | 3 => {
            // Physical left is the logical start in left-to-right tables.
            let start = (side == 1) != rtl;
            let (boundary, other_col) = if start { (c, c.checked_sub(1)) } else { (end_col, Some(end_col)) };
            let pattern = column_pattern_stroke(table, boundary);
            for rr in r..end_row {
                let other = other_col.and_then(|oc| owner(rr, oc));
                let (left, right) = if side == 1 { (other, me) } else { (me, other) };
                if let Some((stroke, _, _)) = boundary_stroke(table, left, right, 3, 1, pattern) {
                    out.push(SideStroke { neighbor: other.map(|o| o.0), boundary, stroke });
                }
            }
        }
        _ => {}
    }
    out
}

/// Keep an unchanged winning cell edge continuous across different losing neighbors. In
/// particular, splitting a merged dashed edge would restart its dash phase at every cell.
fn push_boundary_stroke(
    strokes: &mut Vec<(StrokeSeg, i32)>,
    previous: &mut Option<EdgeSource>,
    a: Point,
    b: Point,
    edge: Option<(&CellStroke, i32, EdgeSource)>,
) {
    let Some((stroke, priority, source)) = edge.filter(|(s, _, _)| s.is_visible()) else {
        *previous = None;
        return;
    };
    if *previous == Some(source)
        && let Some((last, last_priority)) = strokes.last_mut()
        && last.b == a
        && last.stroke == *stroke
        && *last_priority == priority
    {
        last.b = b;
    } else {
        strokes.push((StrokeSeg { a, b, stroke: stroke.clone() }, priority));
    }
    *previous = Some(source);
}

fn norm_coord(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

fn partition_axes(segs: &[(Point, Point)]) -> (Vec<(f64, f64, f64)>, Vec<(f64, f64, f64)>, Vec<(Point, Point)>) {
    let mut horiz = Vec::new();
    let mut vert = Vec::new();
    let mut other = Vec::new();
    for &(a, b) in segs {
        if !a.x.is_finite() || !a.y.is_finite() || !b.x.is_finite() || !b.y.is_finite() || a == b {
            continue;
        }
        if a.y == b.y {
            horiz.push((norm_coord(a.y), norm_coord(a.x.min(b.x)), norm_coord(a.x.max(b.x))));
        } else if a.x == b.x {
            vert.push((norm_coord(a.x), norm_coord(a.y.min(b.y)), norm_coord(a.y.max(b.y))));
        } else {
            other.push((a, b));
        }
    }
    (horiz, vert, other)
}

fn merge_axis(runs: &mut [(f64, f64, f64)]) -> Vec<(f64, f64, f64)> {
    runs.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)).then_with(|| a.2.total_cmp(&b.2)));
    let mut out: Vec<(f64, f64, f64)> = Vec::with_capacity(runs.len());
    for &(fixed, start, end) in runs.iter() {
        if let Some(last) = out.last_mut()
            && last.0 == fixed
            && start <= last.2
        {
            last.2 = last.2.max(end);
        } else {
            out.push((fixed, start, end));
        }
    }
    out
}

fn subtract_axis(guides: Vec<(f64, f64, f64)>, occ: &[(f64, f64, f64)]) -> Vec<(f64, f64, f64)> {
    if occ.is_empty() {
        return guides;
    }
    let mut out = Vec::with_capacity(guides.len());
    let mut j = 0;
    for (fixed, start, end) in guides {
        while let Some(&(o_fixed, _, o_end)) = occ.get(j) {
            match o_fixed.total_cmp(&fixed) {
                std::cmp::Ordering::Less => j += 1,
                std::cmp::Ordering::Equal if o_end <= start => j += 1,
                _ => break,
            }
        }
        let mut cur = start;
        while let Some(&(o_fixed, o_start, o_end)) = occ.get(j) {
            if o_fixed != fixed || o_start >= end {
                break;
            }
            if o_start > cur {
                out.push((fixed, cur, o_start));
            }
            cur = cur.max(o_end);
            if cur >= end {
                break;
            }
            j += 1;
        }
        if cur < end {
            out.push((fixed, cur, end));
        }
    }
    out
}

/// Normalize, merge coincident/overlapping/touching axis-aligned gridline spans, and drop zero-length runs.
pub fn coalesce_gridlines(segs: &mut Vec<(Point, Point)>) {
    let (mut horiz, mut vert, other) = partition_axes(segs);
    segs.clear();
    segs.extend(merge_axis(&mut horiz).into_iter().map(|(y, x0, x1)| (Point::new(x0, y), Point::new(x1, y))));
    segs.extend(merge_axis(&mut vert).into_iter().map(|(x, y0, y1)| (Point::new(x, y0), Point::new(x, y1))));
    segs.extend(other);
}

/// Subtract spans occupied by visible `occluders` from coincident `gridlines`, keeping any uncovered sub-spans.
pub fn subtract_gridline_spans(gridlines: &mut Vec<(Point, Point)>, occluders: &[(Point, Point)]) {
    if gridlines.is_empty() || occluders.is_empty() {
        return;
    }
    let (mut occ_h, mut occ_v, _) = partition_axes(occluders);
    let occ_h = merge_axis(&mut occ_h);
    let occ_v = merge_axis(&mut occ_v);
    let (mut horiz, mut vert, other) = partition_axes(gridlines);
    let horiz = subtract_axis(merge_axis(&mut horiz), &occ_h);
    let vert = subtract_axis(merge_axis(&mut vert), &occ_v);
    gridlines.clear();
    gridlines.extend(horiz.into_iter().map(|(y, x0, x1)| (Point::new(x0, y), Point::new(x1, y))));
    gridlines.extend(vert.into_iter().map(|(x, y0, y1)| (Point::new(x, y0), Point::new(x, y1))));
    gridlines.extend(other);
}

/// Visit each displayed grid boundary once, including boundaries between repeated headers /
/// footers and nonadjacent source body rows. Interior lines within a merged owner are omitted.
fn fragment_strokes(
    table: &Table,
    rows: &[(usize, f64, bool)],
    heights: &[f64],
    colx: &[f64],
    x0: f64,
    bottom: f64,
    owners: &[(usize, usize)],
) -> (Vec<StrokeSeg>, Vec<(Point, Point)>) {
    let nc = table.ncols();
    let right = x0 + colx.last().copied().unwrap_or(0.0);
    let rtl = table.options.direction == designcraft_doc::TextDirection::RightToLeft;
    let owner = |r: usize, c: usize| {
        let &(r, c) = owners.get(r.checked_mul(nc)?.checked_add(c)?)?;
        Some(((r, c), table.cell(r, c)?))
    };
    let x = |c: usize| colx.get(c).map(|&offset| if rtl { right - offset } else { x0 + offset });
    let mut strokes = Vec::new();
    let mut gridlines = Vec::new();
    for boundary in 0..=rows.len() {
        let before = boundary.checked_sub(1).and_then(|r| rows.get(r));
        let after = rows.get(boundary);
        let y = after.map_or(bottom, |row| row.1);
        let pattern = before.zip(after).and_then(|(above, below)| row_pattern_stroke(table, above.0, below.0));
        let mut previous = None;
        for physical_col in 0..nc {
            let c = if rtl { nc - physical_col - 1 } else { physical_col };
            let above = before.and_then(|row| owner(row.0, c));
            let below = after.and_then(|row| owner(row.0, c));
            let pair = (above.map(|v| v.0), below.map(|v| v.0));
            if pair.0 == pair.1 {
                previous = None;
                continue;
            }
            let (Some(a), Some(b)) = (x(c), x(c + 1)) else {
                previous = None;
                continue;
            };
            let (p0, p1) = (Point::new(a.min(b), y), Point::new(a.max(b), y));
            let edge = boundary_stroke(table, above, below, 2, 0, pattern);
            push_boundary_stroke(&mut strokes, &mut previous, p0, p1, edge);
            if edge.is_none_or(|(s, _, _)| !s.is_visible()) {
                gridlines.push((p0, p1));
            }
        }
    }
    let row_segments = strokes.len();
    for boundary in 0..=nc {
        let Some(x) = x(boundary) else { continue };
        let pattern = column_pattern_stroke(table, boundary);
        let mut previous = None;
        for &(r, y, _) in rows {
            let before = boundary.checked_sub(1).and_then(|c| owner(r, c));
            let after = (boundary < nc).then(|| owner(r, boundary)).flatten();
            let (left, right) = if rtl { (after, before) } else { (before, after) };
            let pair = (left.map(|v| v.0), right.map(|v| v.0));
            if pair.0 == pair.1 {
                previous = None;
                continue;
            }
            let Some(&height) = heights.get(r) else {
                previous = None;
                continue;
            };
            let (p0, p1) = (Point::new(x, y), Point::new(x, y + height));
            let edge = boundary_stroke(table, left, right, 3, 1, pattern);
            push_boundary_stroke(&mut strokes, &mut previous, p0, p1, edge);
            if edge.is_none_or(|(s, _, _)| !s.is_visible()) {
                gridlines.push((p0, p1));
            }
        }
    }
    // Shared edges have a single winner; at crossings the stroke priority decides first, then the
    // table's stroke drawing order. Later segments draw on top; the sort is stable.
    let order = table.options.stroke_order;
    let mut keyed: Vec<_> =
        strokes.into_iter().enumerate().map(|(i, (seg, priority))| (stroke_order_key(order, i < row_segments, &seg.stroke), priority, seg)).collect();
    keyed.sort_by_key(|&(key, priority, _)| (priority, key));
    let strokes: Vec<StrokeSeg> = keyed.into_iter().map(|(_, _, seg)| seg).collect();
    if !gridlines.is_empty() {
        if strokes.is_empty() {
            coalesce_gridlines(&mut gridlines);
        } else {
            let occluders: Vec<_> = strokes.iter().map(|s| (s.a, s.b)).collect();
            subtract_gridline_spans(&mut gridlines, &occluders);
        }
    }
    (strokes, gridlines)
}

/// Where a segment draws among segments of equal stroke priority: higher keys draw later, on top.
fn stroke_order_key(order: StrokeOrder, row: bool, stroke: &CellStroke) -> (i64, u8) {
    let columns_last = u8::from(!row);
    match order {
        StrokeOrder::ColumnsInFront => (0, columns_last),
        StrokeOrder::RowsInFront | StrokeOrder::Legacy => (0, u8::from(row)),
        // Weight in 1/1000 pt, so near-equal weights from unit conversion compare equal.
        StrokeOrder::BestJoins => ((stroke.weight * 1000.0).round() as i64, columns_last),
    }
}

// ---------- hit testing and carets in cells ----------

/// The cell under `p` (frame inner space) in frame `fi`: (table, row, col, story byte in the cell).
/// Repeated header and footer cells are locked and left out; [`hit_repeated_cell`] finds them.
pub fn hit_cell(cs: &ComposedStory, fi: usize, p: Point) -> Option<(u64, usize, usize, usize)> {
    hit_cell_with(cs, fi, p, crate::hit)
}

/// [`hit_cell`] with the hit test for the cell's text: [`crate::hit`] (caret position) or
/// [`crate::hit_char`] (character under the point).
///
/// The innermost cell under `p` wins, and a nested table counts only where it shows: the part
/// outside its container cell is clipped, so a point there hits the cell drawn there instead.
pub fn hit_cell_with(
    cs: &ComposedStory,
    fi: usize,
    p: Point,
    hit: fn(&ComposedStory, usize, Point) -> Option<usize>,
) -> Option<(u64, usize, usize, usize)> {
    hit_in_frame(cs, fi, p, hit, 0)
}

fn hit_in_frame(
    cs: &ComposedStory,
    fi: usize,
    p: Point,
    hit: fn(&ComposedStory, usize, Point) -> Option<usize>,
    depth: usize,
) -> Option<(u64, usize, usize, usize)> {
    let ft = cs.frames.get(fi)?;
    for t in &ft.tables {
        if !t.rect.contains(p) {
            continue;
        }
        for c in t.cells.iter().filter(|c| !c.repeated) {
            if c.rect.contains(p) {
                let local = c.text_xf().inverse() * p;
                if depth < designcraft_doc::TABLE_LOOKUP_DEPTH
                    && c.graphic.is_none()
                    && c.text.frames.first().is_some_and(|f| !f.tables.is_empty())
                    && let Some(inner) = hit_in_frame(&c.text, 0, local, hit, depth + 1)
                {
                    return Some(inner);
                }
                let b = hit(&c.text, 0, local).unwrap_or(0);
                return Some((t.table, c.row, c.col, b));
            }
        }
    }
    None
}

/// The repeated header or footer cell under `p` (frame inner space) in frame `fi`: (table, row,
/// col). Its text is edited only where the row first (header) or last (footer) shows.
pub fn hit_repeated_cell(cs: &ComposedStory, fi: usize, p: Point) -> Option<(u64, usize, usize)> {
    let ft = cs.frames.get(fi)?;
    ft.tables
        .iter()
        .filter(|t| t.rect.contains(p))
        .find_map(|t| t.cells.iter().find(|c| c.repeated && c.rect.contains(p)).map(|c| (t.table, c.row, c.col)))
}

/// `p` moved up or down into the nearest row of its fragment that is not repeated, for a drag
/// that reaches a repeated header or footer row. `None` when no repeated cell is under `p` or
/// the fragment has no other row.
pub fn off_repeated_row(cs: &ComposedStory, fi: usize, p: Point) -> Option<Point> {
    let ft = cs.frames.get(fi)?;
    let t = ft.tables.iter().find(|t| t.rect.contains(p) && t.cells.iter().any(|c| c.repeated && c.rect.contains(p)))?;
    let dist = |&(_, top, bottom): &(usize, f64, f64)| if p.y < top { top - p.y } else { p.y - bottom };
    let &(_, top, bottom) = t.rows.iter().filter(|r| r.2 > r.1).min_by(|a, b| dist(a).total_cmp(&dist(b)))?;
    // Inside the band, not on its edge, so the hit lands in that row's cell.
    let inset = ((bottom - top) / 2.0).min(1.0);
    Some(Point::new(p.x, p.y.clamp(top + inset, bottom - inset)))
}

/// A row or column border under the pointer, found by [`hit_border`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BorderHit {
    pub table: u64,
    /// `true`: a column border (dragged horizontally); `false`: a row border.
    pub column: bool,
    /// The row above / logical column before the border. The last index is the table's
    /// bottom or end edge.
    pub index: usize,
    /// The column border is the physical left edge of its column (a right-to-left table), so
    /// dragging left widens it.
    pub mirrored: bool,
}

/// The row or column border within `tol` of `p` (frame inner space) in frame `fi`, nearest
/// first. Only borders that resize something count: inner borders and the bottom and end
/// edges. `tables` holds the story's tables (for cell spans).
pub fn hit_border(cs: &ComposedStory, fi: usize, tables: &std::collections::BTreeMap<u64, Arc<Table>>, p: Point, tol: f64) -> Option<BorderHit> {
    if !(tol.is_finite() && p.x.is_finite() && p.y.is_finite()) {
        return None;
    }
    let ft = cs.frames.get(fi)?;
    let mut best: Option<(f64, BorderHit)> = None;
    let mut offer = |d: f64, hit: BorderHit| {
        if d <= tol && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, hit));
        }
    };
    for t in &ft.tables {
        if !t.rect.inflate(tol, tol).contains(p) {
            continue;
        }
        let Some(table) = tables.get(&t.table) else { continue };
        let rtl = table.options.direction == designcraft_doc::TextDirection::RightToLeft;
        for c in &t.cells {
            let Some(cell) = table.cell(c.row, c.col) else { continue };
            let last_col = c.col.saturating_add((cell.col_span.max(1) - 1) as usize);
            let last_row = c.row.saturating_add((cell.row_span.max(1) - 1) as usize);
            if (c.rect.y0..=c.rect.y1).contains(&p.y) {
                let x = if rtl { c.rect.x0 } else { c.rect.x1 };
                offer((p.x - x).abs(), BorderHit { table: t.table, column: true, index: last_col, mirrored: rtl });
            }
            if (c.rect.x0..=c.rect.x1).contains(&p.x) {
                offer((p.y - c.rect.y1).abs(), BorderHit { table: t.table, column: false, index: last_row, mirrored: false });
            }
        }
    }
    best.map(|(_, h)| h)
}

/// A table's lower-end corner under the pointer, found by [`hit_table_corner`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CornerHit {
    pub table: u64,
    /// The corner is the lower left (a right-to-left table), so dragging left widens the table.
    pub mirrored: bool,
}

/// The lower-end corner (lower right, lower left in a right-to-left table) within `tol` of `p`
/// (frame inner space) in frame `fi`, nearest first. Only a table laid out in one fragment has
/// one; a table split across frames or columns keeps its bottom and end edges.
pub fn hit_table_corner(
    cs: &ComposedStory,
    fi: usize,
    tables: &std::collections::BTreeMap<u64, Arc<Table>>,
    p: Point,
    tol: f64,
) -> Option<CornerHit> {
    if !(tol.is_finite() && p.x.is_finite() && p.y.is_finite()) {
        return None;
    }
    let ft = cs.frames.get(fi)?;
    let mut best: Option<(f64, CornerHit)> = None;
    for t in ft.tables.iter().filter(|t| t.first && t.last) {
        let Some(table) = tables.get(&t.table) else { continue };
        let rtl = table.options.direction == designcraft_doc::TextDirection::RightToLeft;
        let x = if rtl { t.rect.x0 } else { t.rect.x1 };
        let d = (p.x - x).hypot(p.y - t.rect.y1);
        if d <= tol && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, CornerHit { table: t.table, mirrored: rtl }));
        }
    }
    best.map(|(_, h)| h)
}

/// What a click on a table's outer edge selects, found by [`hit_table_edge`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableEdge {
    /// The table's top edge above logical column `0..ncols`.
    Column(usize),
    /// The table's start edge beside logical row `0..nrows` (left in LTR, right in RTL).
    Row(usize),
    /// The table's top-start corner (top-left in LTR, top-right in RTL): selects the whole table.
    Table,
}

/// A table's selection edge under the pointer, found by [`hit_table_edge`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableEdgeHit {
    pub table: u64,
    pub edge: TableEdge,
    /// `true` in a right-to-left table (start edge is physical right).
    pub rtl: bool,
    /// Fragment bounds in frame inner space.
    pub rect: Rect,
}

/// Logical column index (`0..ncols`) at frame-inner `x` across a table fragment's `rect`.
/// When `clamp` is true, positions outside `rect` clamp to the first or last logical column.
pub fn table_column_at_x(table: &Table, rect: Rect, x: f64, clamp: bool) -> Option<usize> {
    let nc = table.ncols();
    if nc == 0 || !x.is_finite() || !rect.x0.is_finite() || !rect.x1.is_finite() {
        return None;
    }
    let rtl = table.options.direction == designcraft_doc::TextDirection::RightToLeft;
    let from_start = if rtl { rect.x1 - x } else { x - rect.x0 };
    if !clamp && (from_start < 0.0 || from_start > rect.width()) {
        return None;
    }
    let mut acc = 0.0;
    for (i, col) in table.columns.iter().enumerate() {
        acc += col.width;
        if from_start < acc {
            return Some(i);
        }
    }
    Some(nc - 1)
}

/// Logical row index (`0..nrows`) at frame-inner `y` within `frag` (including repeated header and
/// footer rows). When `clamp` is true, positions outside `frag.rect` clamp to its top or bottom row.
pub fn table_row_at_y(frag: &TableFrag, y: f64, clamp: bool) -> Option<usize> {
    if !y.is_finite() || !frag.rect.y0.is_finite() || !frag.rect.y1.is_finite() || frag.rect.y0 > frag.rect.y1 {
        return None;
    }
    if !clamp && (y < frag.rect.y0 || y > frag.rect.y1) {
        return None;
    }
    let y = y.clamp(frag.rect.y0, frag.rect.y1);
    let bands = || frag.rows.iter().chain(&frag.repeated_rows);
    if let Some(&(r, _, _)) = bands().find(|&&(_, top, bottom)| y >= top && y < bottom) {
        return Some(r);
    }
    bands().filter(|&&(_, top, bottom)| y >= top && y <= bottom).max_by(|a, b| a.2.total_cmp(&b.2)).map(|&(r, _, _)| r)
}

/// The table selection edge (top edge for a column, start edge for a row, top-start corner for the
/// table) within `tol` of `p` (frame inner space) in frame `fi`, nearest first.
pub fn hit_table_edge(
    cs: &ComposedStory,
    fi: usize,
    tables: &std::collections::BTreeMap<u64, Arc<Table>>,
    p: Point,
    tol: f64,
) -> Option<TableEdgeHit> {
    if !(tol.is_finite() && tol > 0.0 && p.x.is_finite() && p.y.is_finite()) {
        return None;
    }
    let ft = cs.frames.get(fi)?;
    let mut best: Option<(f64, TableEdgeHit)> = None;
    let mut offer = |d: f64, hit: TableEdgeHit| {
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, hit));
        }
    };
    for (ti, t) in ft.tables.iter().enumerate() {
        if !t.rect.inflate(tol, tol).contains(p) || t.rect.width() <= 0.0 || t.rect.height() <= 0.0 {
            continue;
        }
        let in_t = t.rect.contains(p);
        if ft.tables.iter().enumerate().any(|(oi, o)| oi != ti && o.rect.contains(p) && (!in_t || oi > ti)) {
            continue;
        }
        let Some(table) = tables.get(&t.table) else { continue };
        if table.nrows() == 0 || table.ncols() == 0 {
            continue;
        }
        let rtl = table.options.direction == designcraft_doc::TextDirection::RightToLeft;
        let top_row_h = t
            .rows
            .iter()
            .chain(&t.repeated_rows)
            .find(|(_, top, _)| (*top - t.rect.y0).abs() <= 0.01)
            .map(|(_, top, bottom)| bottom - top)
            .unwrap_or_else(|| t.rect.height());
        let start_col_w = table.columns.first().map_or(0.0, |c| c.width);
        let inner_y = (tol * 0.75).min((top_row_h * 0.25).max(0.0));
        let inner_x = (tol * 0.75).min((start_col_w * 0.25).max(0.0));
        let on_top = p.y >= t.rect.y0 - tol && p.y <= t.rect.y0 + inner_y;
        let start_x = if rtl { t.rect.x1 } else { t.rect.x0 };
        let on_start = if rtl { p.x >= start_x - inner_x && p.x <= start_x + tol } else { p.x >= start_x - tol && p.x <= start_x + inner_x };
        match (on_top, on_start) {
            (true, true) => {
                offer((p.x - start_x).hypot(p.y - t.rect.y0), TableEdgeHit { table: t.table, edge: TableEdge::Table, rtl, rect: t.rect });
            }
            (true, false) => {
                if let Some(col) = table_column_at_x(table, t.rect, p.x, false) {
                    offer((p.y - t.rect.y0).abs(), TableEdgeHit { table: t.table, edge: TableEdge::Column(col), rtl, rect: t.rect });
                }
            }
            (false, true) => {
                if let Some(row) = table_row_at_y(t, p.y, false) {
                    offer((p.x - start_x).abs(), TableEdgeHit { table: t.table, edge: TableEdge::Row(row), rtl, rect: t.rect });
                }
            }
            (false, false) => {}
        }
    }
    best.map(|(_, h)| h)
}

/// A placed cell found by address, with where it lies in its frame.
#[derive(Clone, Copy, Debug)]
pub struct FoundCell<'a> {
    /// Index of the frame the cell's outermost table is in.
    pub frame: usize,
    pub frag: &'a TableFrag,
    pub cell: &'a PlacedCell,
    /// Maps the fragment's and the cell's own coordinates (its table's container space) into
    /// frame inner space. The identity for a cell of a table in the frame's text; for a cell of
    /// a nested table, the product of its container cells' [`PlacedCell::text_xf`], so it turns
    /// with turned container text.
    pub xf: Affine,
    /// The part of the frame where the cell shows: `None` for a cell of a table in the frame's
    /// text, else the intersection of the container cells' rectangles (frame inner space). Text
    /// turns only in quarter turns, so each rectangle stays axis-aligned in the frame.
    pub clip: Option<Rect>,
}

impl FoundCell<'_> {
    /// Where the cell's text sits in frame inner space.
    pub fn origin(&self) -> Point {
        self.xf * self.cell.origin
    }

    /// The cell's composed text space → frame inner space.
    pub fn text_xf(&self) -> Affine {
        self.xf * self.cell.text_xf()
    }

    /// The cell's rectangle in frame inner space.
    pub fn rect(&self) -> Rect {
        self.xf.transform_rect_bbox(self.cell.rect)
    }

    /// Does part of the cell lie outside the container cells that show it (a nested table wider
    /// than its container cell)? A cell of a table in the frame's text is never clipped.
    pub fn is_clipped(&self) -> bool {
        const EPS: f64 = 1e-6;
        self.clip.is_some_and(|k| {
            let r = self.rect();
            r.x0 < k.x0 - EPS || r.x1 > k.x1 + EPS || r.y0 < k.y0 - EPS || r.y1 > k.y1 + EPS
        })
    }
}

/// The cell at (`row`, `col`) of table `table`, anywhere in the frames' tables or in tables
/// nested in their cells. The first non-repeated placement wins, else the first.
pub fn find_cell_placed(cs: &ComposedStory, table: u64, row: usize, col: usize) -> Option<FoundCell<'_>> {
    let mut found = None;
    for (fi, ft) in cs.frames.iter().enumerate() {
        if search_cell(ft, (table, row, col), Within { frame: fi, xf: Affine::IDENTITY, clip: None, depth: 0, repeated: false }, &mut found) {
            break;
        }
    }
    found
}

/// Where a nested frame text sits during [`search_cell`].
#[derive(Clone, Copy)]
struct Within {
    frame: usize,
    /// The frame text's space → frame inner space.
    xf: Affine,
    clip: Option<Rect>,
    depth: usize,
    /// A container cell is a repeated header or footer cell, so every cell in it is too.
    repeated: bool,
}

/// The placement of the text nested in cell `c`, whose table sits at `xf` with `clip` (see
/// [`FoundCell`]): the cell's text space → frame inner space, and the part of the frame where
/// that text shows.
fn nested_in(c: &PlacedCell, xf: Affine, clip: Option<Rect>) -> (Affine, Option<Rect>) {
    let shown = xf.transform_rect_bbox(c.rect);
    (xf * c.text_xf(), Some(clip.map_or(shown, |k| k.intersect(shown))))
}

/// Depth-first search of `ft`'s tables for a cell; true once a non-repeated placement is found.
fn search_cell<'a>(ft: &'a crate::FrameText, (table, row, col): (u64, usize, usize), at: Within, found: &mut Option<FoundCell<'a>>) -> bool {
    let Within { frame, xf, clip, depth, repeated } = at;
    for t in &ft.tables {
        if t.table == table
            && let Some(cell) = t.cell(row, col)
        {
            let hit = FoundCell { frame, frag: t, cell, xf, clip };
            if !cell.repeated && !repeated {
                *found = Some(hit);
                return true;
            }
            found.get_or_insert(hit);
        }
        if depth >= designcraft_doc::TABLE_LOOKUP_DEPTH {
            continue;
        }
        for c in &t.cells {
            let Some(inner) = c.text.frames.first().filter(|f| c.graphic.is_none() && !f.tables.is_empty()) else { continue };
            let (xf, clip) = nested_in(c, xf, clip);
            let at = Within { frame, xf, clip, depth: depth + 1, repeated: repeated || c.repeated };
            if search_cell(inner, (table, row, col), at, found) {
                return true;
            }
        }
    }
    false
}

/// Every fragment of table `table` in `ft`, nested ones included, each with the map from its
/// own coordinates into frame inner space and the part of the frame where it shows (see
/// [`FoundCell`]).
pub fn placed_table_frags(ft: &crate::FrameText, table: u64) -> Vec<(&TableFrag, Affine, Option<Rect>)> {
    placed_table_frags_repeat(ft, table).into_iter().map(|(t, xf, clip, _)| (t, xf, clip)).collect()
}

/// [`placed_table_frags`], each with whether the fragment is drawn inside a repeated header or
/// footer cell of an enclosing table, which makes it a repeat too.
pub fn placed_table_frags_repeat(ft: &crate::FrameText, table: u64) -> Vec<(&TableFrag, Affine, Option<Rect>, bool)> {
    fn walk<'a>(
        ft: &'a crate::FrameText,
        table: u64,
        at: (Affine, Option<Rect>, bool),
        depth: usize,
        out: &mut Vec<(&'a TableFrag, Affine, Option<Rect>, bool)>,
    ) {
        let (xf, clip, repeated) = at;
        for t in &ft.tables {
            if t.table == table {
                out.push((t, xf, clip, repeated));
            }
            if depth >= designcraft_doc::TABLE_LOOKUP_DEPTH {
                continue;
            }
            for c in &t.cells {
                let Some(inner) = c.text.frames.first().filter(|f| c.graphic.is_none() && !f.tables.is_empty()) else { continue };
                let (xf, clip) = nested_in(c, xf, clip);
                walk(inner, table, (xf, clip, repeated || c.repeated), depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(ft, table, (Affine::IDENTITY, None, false), 0, &mut out);
    out
}

/// Frame index and placed cell for a cell address (the first, non-repeated occurrence), also
/// in nested tables. The cell's own coordinates are those of its table's container; see
/// [`find_cell_placed`] for where it lies in the frame.
pub fn find_cell(cs: &ComposedStory, table: u64, row: usize, col: usize) -> Option<(usize, &TableFrag, &PlacedCell)> {
    find_cell_placed(cs, table, row, col).map(|f| (f.frame, f.frag, f.cell))
}

/// Caret geometry for byte `pos` of a cell's story: (frame index, x, baseline, ascent, descent),
/// with (x, baseline) in frame inner space. Ascent and descent run along the text's own up
/// direction, which is turned in turned text: [`PlacedCell::caret_line`] gives the caret as drawn.
/// For a cell of a nested table it lies in the container cell's rectangle only where the cell
/// shows; see [`find_cell_placed`]'s `clip`.
pub fn cell_caret(cs: &ComposedStory, table: u64, row: usize, col: usize, pos: usize) -> Option<(usize, f64, f64, f64, f64)> {
    let f = find_cell_placed(cs, table, row, col)?;
    let (x, bl, a, d) = text_caret(&f.cell.text, pos);
    let p = f.text_xf() * Point::new(x, bl);
    Some((f.frame, p.x, p.y, a, d))
}

#[cfg(test)]
mod height_tests {
    use super::*;
    use designcraft_doc::{AnchorPosition, AnchoredObject, CellRange, LayerId, ParaFormat, Position, SpreadRef, build::NewDocument};

    fn text_cell(text: &str, bottom: f64) -> Cell {
        let mut cell = Cell::with_text(text, ParaFormat::default());
        cell.insets = [8.5, 4.0, bottom, 4.0];
        cell.text.format_chars(0..cell.text.len(), |f| {
            f.over.font_family = Some("Source Sans 3".into());
            f.over.font_style = Some("Regular".into());
            f.over.size = Some(11.0);
        });
        cell
    }

    fn measure(cell: &Cell, width: f64) -> CellLayout {
        let mut doc = Document::new(&NewDocument::default());
        let layer = doc.default_layer();
        let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 200.0), layer, "", ParaFormat::default()).unwrap();
        let host = crate::frame_specs(&doc, sid).remove(0);
        compose_cell(&doc, cell, width, &ComposeOptions::default(), &host)
    }

    fn compose_table(table: Table, height: f64) -> ComposedStory {
        let mut doc = Document::new(&NewDocument::default());
        let layer = doc.default_layer();
        let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, height), layer, "", ParaFormat::default()).unwrap();
        doc.story_mut(sid).unwrap().insert_table(0, table);
        crate::compose_story(&doc, sid, &ComposeOptions::default())
    }

    fn single_table(cell: Cell) -> Table {
        let mut table = Table::new(77, 1, 1, 0, 0, 100.0);
        table.cells[0] = cell;
        table
    }

    fn object(position: AnchorPosition) -> AnchoredObject {
        let path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, 12.0, 30.0));
        AnchoredObject::new(designcraft_doc::Item::new(ItemId(0), LayerId(0), designcraft_doc::Shape::Rectangle, path), position)
    }

    #[test]
    fn cell_first_baseline_option_sets_the_first_line_and_the_row_height() {
        // Cell Options › Text › First Baseline: Cap Height sets the first line by the cap height,
        // not the typographic ascent, so a row sized for one line of caps keeps its height.
        let ascent = text_cell("Hd", 4.0);
        let mut cap = ascent.clone();
        cap.first_baseline = designcraft_doc::FirstBaseline::CapHeight;
        let (a, c) = (measure(&ascent, 92.0), measure(&cap, 92.0));
        let (la, lc) = (&a.text.frames[0].lines[0], &c.text.frames[0].lines[0]);
        assert!(lc.baseline < la.baseline, "cap height {} should sit above ascent {}", lc.baseline, la.baseline);
        assert!(c.content_h < a.content_h);
        let mut fixed = ascent.clone();
        fixed.first_baseline = designcraft_doc::FirstBaseline::Fixed;
        fixed.first_baseline_min = 6.0;
        assert!((measure(&fixed, 92.0).text.frames[0].lines[0].baseline - 6.0).abs() < 1e-6);
    }

    #[test]
    fn cell_bottom_inset_contains_descenders_without_growing_every_row() {
        let cell = text_cell("gyp", 8.5);
        let layout = measure(&cell, 92.0);
        let line = &layout.text.frames[0].lines[0];
        assert!(line.descent > 0.0 && line.descent < cell.insets[2]);
        let expected = cell.insets[0] + line.baseline + cell.insets[2];
        let composed = compose_table(single_table(cell), 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!((placed.rect.height() - expected).abs() < 1e-6);
        assert!(!placed.overset);
        assert_eq!(placed.text.frames[0].lines.len(), 1);
        assert!(placed.origin.y + line.baseline + line.descent <= placed.rect.y1);
        // The shared frame composer keeps its full typographic height for non-cell users.
        assert!((layout.text.frames[0].content_height - line.baseline - line.descent).abs() < 1e-6);
    }

    #[test]
    fn baseline_sized_rows_fit_the_frame_without_losing_the_final_rows() {
        let cell = text_cell("gyp", 8.5);
        let layout = measure(&cell, 92.0);
        let row_height = 17.0 + layout.text.frames[0].lines[0].baseline;
        let mut table = Table::new(77, 16, 1, 1, 0, 100.0);
        table.cells.fill(cell);
        let composed = compose_table(table, 17.0 * row_height + 25.0);
        assert!(!composed.is_overset());
        let fragment = &composed.frames[0].tables[0];
        assert_eq!(fragment.cells.len(), 17);
        assert!(fragment.cell(16, 0).is_some());
        assert!((fragment.rect.height() - 17.0 * row_height).abs() < 1e-6);
    }

    #[test]
    fn multiline_cells_keep_leading_and_paragraph_spacing() {
        let mut cell = text_cell("gyp\njqp", 8.5);
        cell.text.format_paras(0..3, |p| p.para.space_after = Some(6.0));
        let layout = measure(&cell, 92.0);
        let lines = &layout.text.frames[0].lines;
        assert_eq!(lines.len(), 2);
        assert!((lines[1].baseline - lines[0].baseline - lines[1].leading - 6.0).abs() < 1e-6);
        let expected = 17.0 + lines[1].baseline;
        let composed = compose_table(single_table(cell), 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert_eq!(placed.text.frames[0].lines.len(), 2);
        assert!((placed.rect.height() - expected).abs() < 1e-6);
        let wrapped = measure(&text_cell("gyp gyp gyp gyp gyp gyp gyp gyp", 8.5), 30.0);
        assert!(wrapped.text.frames[0].lines.len() > 2);
        assert!((wrapped.content_h - wrapped.text.frames[0].lines.last().unwrap().baseline).abs() < 1e-6);
    }

    /// A font's descent doesn't grow a row its letters don't reach (deep Arabic descents, an
    /// "x" without a descender): only the ink must stay inside the cell, as in InDesign.
    #[test]
    fn the_ink_not_the_font_descent_must_fit_the_cell() {
        let cell = text_cell("xxx", 0.0);
        let layout = measure(&cell, 92.0);
        let line = &layout.text.frames[0].lines[0];
        assert!(line.descent > 1.0 && ink_depth(line, &[]) < 0.5, "{} {}", line.descent, ink_depth(line, &[]));
        let composed = compose_table(single_table(cell.clone()), 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!((placed.rect.height() - (cell.insets[0] + line.baseline + ink_depth(line, &[]))).abs() < 1e-6);
    }

    /// An underline below the letters stays inside the cell, like the ink: it is drawn, so it
    /// counts with the glyphs (a cell measured by its letters alone let the bar hang out).
    #[test]
    fn an_underline_stays_inside_the_cell() {
        let mut cell = text_cell("xxx", 0.0);
        cell.text.format_chars(0..cell.text.len(), |f| f.over.underline = Some(true));
        let composed = compose_table(single_table(cell), 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        let line = &placed.text.frames[0].lines[0];
        let rule = &placed.text.styles[line.glyphs[0].style as usize].underline_rule;
        let bar = line.baseline + rule.offset + rule.weight / 2.0;
        assert!(bar > line.baseline + ink_depth(line, &[]), "the bar is below the letters");
        assert!(
            placed.origin.y + bar <= placed.rect.y1 + 1e-6,
            "the underline at {} hangs out of the cell ending at {}",
            placed.origin.y + bar,
            placed.rect.y1
        );
    }

    /// Paragraph shading reaches the font's descent, below the letters: it stays inside the cell
    /// too.
    #[test]
    fn paragraph_shading_stays_inside_the_cell() {
        let mut cell = text_cell("xxx", 0.0);
        cell.text.format_paras(0..cell.text.len(), |p| p.para.shading_on = Some(true));
        let composed = compose_table(single_table(cell), 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        let ft = &placed.text.frames[0];
        let line = &ft.lines[0];
        let shading = ft.decos.iter().map(|d| d.rect.y1).fold(f64::NEG_INFINITY, f64::max);
        assert!(shading > line.baseline + ink_depth(line, &[]), "the shading reaches below the letters");
        assert!(
            placed.origin.y + shading <= placed.rect.y1 + 1e-6,
            "the shading at {} hangs out of the cell ending at {}",
            placed.origin.y + shading,
            placed.rect.y1
        );
    }

    /// An underlined tab draws no ink but its bar: the bar stays inside the cell too.
    #[test]
    fn an_underlined_tab_stays_inside_the_cell() {
        let mut cell = text_cell("x\tx", 0.0);
        cell.text.format_chars(1..2, |f| f.over.underline = Some(true));
        let layout = measure(&cell, 92.0);
        let line = &layout.text.frames[0].lines[0];
        let tab = line.glyphs.iter().find(|g| g.rendered_char == '\t').unwrap();
        assert!(!tab.visible && tab.spans_rules());
        let rule = &layout.text.styles[tab.style as usize].underline_rule;
        let bar = line.baseline + rule.offset + rule.weight / 2.0;
        assert!(bar > line.baseline + ink_depth(line, &[]), "the bar is below the letters");
        assert!(line.baseline + ink_depth(line, &layout.text.styles) >= bar - 1e-6, "the tab's bar counts");
        let composed = compose_table(single_table(cell), 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!(
            placed.origin.y + bar <= placed.rect.y1 + 1e-6,
            "the bar at {} hangs out of the cell ending at {}",
            placed.origin.y + bar,
            placed.rect.y1
        );
    }

    /// A stroke reaches outside the letters, half its weight (all of it behind the fill): it
    /// counts with their ink.
    #[test]
    fn a_stroke_counts_with_the_ink() {
        let depth = |behind: bool| {
            let mut cell = text_cell("xxx", 0.0);
            cell.text.format_chars(0..3, |f| {
                f.over.stroke = Some("[Black]".into());
                f.over.stroke_weight = Some(4.0);
                f.over.stroke_behind_fill = Some(behind);
            });
            let layout = measure(&cell, 92.0);
            let line = &layout.text.frames[0].lines[0];
            (ink_depth(line, &[]), ink_depth(line, &layout.text.styles))
        };
        let (plain, straddling) = depth(false);
        assert!((straddling - plain - 2.0).abs() < 1e-6, "{plain} {straddling}");
        let (plain, behind) = depth(true);
        assert!((behind - plain - 4.0).abs() < 1e-6, "{plain} {behind}");
    }

    /// Shatai compresses the letters about their em box centre, which can take the corner of a
    /// flat-bottomed letter below the baseline, and turns the skewed letter, so a skewed
    /// descender's x reaches its y: the depth is that of the outline as the renderer draws it.
    #[test]
    fn shatai_ink_counts_as_drawn() {
        let depth = |text: &str, skew: f64| {
            let mut cell = text_cell(text, 0.0);
            cell.text.format_chars(0..text.len(), |f| {
                f.over.size = Some(72.0);
                f.over.shatai_magnification = Some(40.0);
                f.over.shatai_angle = Some(60.0);
                f.over.skew = Some(skew);
            });
            let layout = measure(&cell, 92.0);
            let line = &layout.text.frames[0].lines[0];
            let styles = &layout.text.styles;
            // As drawn: the glyph is skewed and scaled at its place, then shatai turns it.
            let drawn = line
                .glyphs
                .iter()
                .filter(|g| g.visible)
                .map(|g| {
                    let st = &styles[g.style as usize];
                    let outline = designcraft_fonts::FontDb::global().outline(g.face.get(), g.gid);
                    let tan = st.skew.to_radians().tan();
                    let a = designcraft_geom::Affine::translate((g.x, line.baseline + g.y))
                        * designcraft_geom::Affine::new([1.0, 0.0, -tan, 1.0, 0.0, 0.0])
                        * designcraft_geom::Affine::scale_non_uniform(g.sx, g.sy);
                    designcraft_geom::Shape::bounding_box(&(st.shatai_xf(g, line.baseline).unwrap() * a * (*outline).clone())).y1 - line.baseline
                })
                .fold(f64::NEG_INFINITY, f64::max);
            (drawn, ink_depth(line, &[]), ink_depth(line, styles))
        };
        let (drawn, unturned, measured) = depth("WW", 0.0);
        assert!(drawn > unturned + 0.1, "the shatai takes the ink lower: {drawn} {unturned}");
        assert!((measured - drawn).abs() < 1e-6, "{measured} {drawn}");
        let (straight, _, _) = depth("gy", 0.0);
        let (drawn, _, measured) = depth("gy", 15.0);
        assert!((drawn - straight).abs() > 0.1, "the skewed x reaches y through the shatai: {straight} {drawn}");
        assert!((measured - drawn).abs() < 1e-6, "skewed: {measured} {drawn}");
    }

    /// A rule above a later paragraph is drawn between the lines but belongs to that paragraph:
    /// it counts with that paragraph's first line, not the line above it, so an exact-height row
    /// that fits the first line keeps it, and the rule goes with its overset paragraph.
    #[test]
    fn a_rule_above_an_overset_paragraph_keeps_the_line_above_it() {
        let mut cell = text_cell("xxx\nxxx", 0.0);
        let second = cell.text.text.find('\n').unwrap() + 1;
        let rule = designcraft_doc::Rule { on: true, weight: 1.0, offset: 12.0, ..Default::default() };
        cell.text.format_paras(second..cell.text.len(), |p| p.para.rule_above = Some(rule.clone()));
        let layout = measure(&cell, 92.0);
        let ft = &layout.text.frames[0];
        let first = &ft.lines[0];
        let rule_bottom =
            ft.decos.iter().map(|d| d.rect.y1).filter(|y| *y > first.baseline && *y < ft.lines[1].baseline).fold(f64::NEG_INFINITY, f64::max);
        assert!(rule_bottom.is_finite() && rule_bottom > layout.line_heights[0], "the rule reaches below the first line's fit");
        let mut table = single_table(cell.clone());
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = cell.insets[0] + (layout.line_heights[0] + rule_bottom) / 2.0;
        let composed = compose_table(table, 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!(placed.overset);
        let shown = &placed.text.frames[0];
        assert_eq!(shown.lines.len(), 1, "the first line fits and stays");
        assert!(
            shown.decos.iter().all(|d| d.rect.y1 <= first.baseline + 1e-6 || d.rect.y1 >= ft.lines[1].baseline),
            "the overset paragraph's rule goes with it"
        );
    }

    /// A rule above a later paragraph is drawn between the lines: it counts with its own
    /// paragraph, which grows nothing that paragraph's lines don't, so the row keeps its height
    /// and the rule stays inside the cell.
    #[test]
    fn a_rule_above_a_later_paragraph_counts_with_its_paragraph() {
        let plain = text_cell("xxx\nxxx", 0.0);
        let mut ruled = plain.clone();
        let second = ruled.text.text.find('\n').unwrap() + 1;
        let rule = designcraft_doc::Rule { on: true, weight: 1.0, offset: 12.0, ..Default::default() };
        ruled.text.format_paras(second..ruled.text.len(), |p| p.para.rule_above = Some(rule.clone()));
        let layout = measure(&ruled, 92.0);
        let ft = &layout.text.frames[0];
        let (first, last) = (&ft.lines[0], &ft.lines[1]);
        let rule_bottom = ft.decos.iter().map(|d| d.rect.y1).filter(|y| *y > first.baseline && *y < last.baseline).fold(f64::NEG_INFINITY, f64::max);
        assert!(rule_bottom.is_finite(), "the rule is drawn between the lines: {:?}", ft.decos.iter().map(|d| d.rect).collect::<Vec<_>>());
        assert_eq!(layout.line_heights[0], measure(&plain, 92.0).line_heights[0], "the rule counts with its own paragraph, not the first line");
        let height = |cell: Cell| compose_table(single_table(cell), 200.0).frames[0].tables[0].cell(0, 0).unwrap().rect.height();
        assert!((height(ruled.clone()) - height(plain)).abs() < 1e-6, "the row keeps its height");
        let composed = compose_table(single_table(ruled), 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!(placed.origin.y + rule_bottom <= placed.rect.y1 + 1e-6 && !placed.overset);
    }

    /// The terms of [`ink_depth`] compare: a glyph's `y` is relative to the baseline and its
    /// outline is y-down, so text lowered by a baseline shift reaches that much deeper, and a
    /// glyph without a descender reaches (almost) nowhere below the baseline.
    #[test]
    fn ink_depth_follows_a_baseline_shift() {
        let depth = |shift: f64| {
            let mut cell = text_cell("ggg", 0.0);
            cell.text.format_chars(0..3, |f| f.over.baseline_shift = Some(shift));
            let layout = measure(&cell, 92.0);
            ink_depth(&layout.text.frames[0].lines[0], &layout.text.styles)
        };
        let (plain, lowered) = (depth(0.0), depth(-3.0));
        assert!(plain > 1.0, "a g reaches below the baseline: {plain}");
        assert!((lowered - plain - 3.0).abs() < 1e-6, "{plain} {lowered}");
        let layout = measure(&text_cell("x x", 0.0), 92.0);
        assert!(ink_depth(&layout.text.frames[0].lines[0], &layout.text.styles) < 0.5, "a space adds no ink");
    }

    /// A footnote separator belongs to the notes, not to the last body line: with room for the
    /// text but not the note, an exact-height cell keeps the line.
    #[test]
    fn the_footnote_separator_does_not_overset_the_last_line() {
        let mut doc = Document::new(&NewDocument::default());
        doc.footnote_options.space_before = 6.0;
        let mut cell = text_cell("Reference.", 0.0);
        cell.text.insert_note(10, "A note that needs room.", ParaFormat::default());
        let layer = doc.default_layer();
        let (_, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 200.0), layer, "", ParaFormat::default()).unwrap();
        let host = crate::frame_specs(&doc, sid).remove(0);
        let layout = compose_cell(&doc, &cell, 92.0, &ComposeOptions::default(), &host);
        let ft = &layout.text.frames[0];
        assert!(!ft.notes.is_empty() && ft.decos.iter().any(|d| d.paras.is_none()), "the cell has a note and its separator");
        let line = &ft.lines[0];
        assert!(layout.line_heights[0] < line.baseline + 1.0, "the separator is not charged to the line: {}", layout.line_heights[0]);
        let clipped = clip_overset(&layout, layout.line_heights[0] + 0.5);
        assert_eq!(clipped.frames[0].lines.len(), 1, "the line that fits is kept");
    }

    /// Cells of one font and size share a baseline under bottom and centre alignment, whatever
    /// letters they hold.
    #[test]
    fn aligned_cells_share_a_baseline_whatever_their_letters() {
        for vj in [VerticalJustification::Bottom, VerticalJustification::Center] {
            let baseline = |text: &str| {
                let mut cell = text_cell(text, 4.0);
                cell.text.format_chars(0..text.len(), |f| f.over.size = Some(24.0));
                cell.vj = vj;
                let mut table = single_table(cell);
                table.rows[0].mode = RowHeightMode::Exactly;
                table.rows[0].height = 60.0;
                let composed = compose_table(table, 200.0);
                let placed = composed.frames[0].tables[0].cell(0, 0).unwrap().clone();
                placed.origin.y + placed.text.frames[0].lines[0].baseline
            };
            let (plain, descending) = (baseline("xxx"), baseline("gyp"));
            assert!((plain - descending).abs() < 1e-6, "{vj:?}: {plain} {descending}");
        }
    }

    /// Shading with no colour is never drawn, so it grows no row.
    #[test]
    fn shading_without_a_colour_grows_nothing() {
        let height = |colour: Option<&str>| {
            let mut cell = text_cell("xxx", 0.0);
            cell.text.format_paras(0..cell.text.len(), |p| {
                p.para.shading_on = Some(true);
                if let Some(c) = colour {
                    p.para.shading_color = Some(c.into());
                }
            });
            measure(&cell, 92.0).content_h
        };
        let (none, black) = (height(Some("[None]")), height(Some("[Black]")));
        assert!(none < black, "{none} {black}");
    }

    /// A later line that carries a footnote stays in an auto-height cell: the recompose frame
    /// leaves the composer's own fit test room for the line's descent above the notes.
    #[test]
    fn a_later_line_with_a_footnote_stays_in_the_cell() {
        let mut cell = text_cell("First line\nReference.", 4.0);
        let end = cell.text.len();
        cell.text.insert_note(end, "Cell footnote.", ParaFormat::default());
        let layout = measure(&cell, 92.0);
        let ft = &layout.text.frames[0];
        assert_eq!((ft.lines.len(), ft.notes.len()), (2, 1));
        assert!(!layout.text.is_overset());
    }

    #[test]
    fn small_insets_still_contain_descenders_and_shifted_text() {
        for bottom in [0.0, 1.0] {
            for (shift, position) in [(0.0, Position::Normal), (-15.0, Position::Normal), (0.0, Position::Superscript), (0.0, Position::Subscript)] {
                let mut cell = text_cell("gyp", bottom);
                cell.text.format_chars(0..3, |f| {
                    f.over.baseline_shift = Some(shift);
                    f.over.position = Some(position);
                });
                let layout = measure(&cell, 92.0);
                let line = &layout.text.frames[0].lines[0];
                let ink = ink_depth(line, &[]);
                let expected = cell.insets[0] + line.baseline + bottom.max(ink);
                let composed = compose_table(single_table(cell), 200.0);
                let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
                assert!((placed.rect.height() - expected).abs() < 1e-6);
                assert!(placed.origin.y + line.baseline + ink <= placed.rect.y1 + 1e-6);
                assert!(!placed.overset);
            }
        }
    }

    #[test]
    fn exact_height_uses_the_same_fit_rule_and_keeps_only_a_prefix() {
        let cell = text_cell("gyp\njqp", 8.5);
        let layout = measure(&cell, 92.0);
        let first_height = 17.0 + layout.text.frames[0].lines[0].baseline;
        let full_height = 17.0 + layout.text.frames[0].lines[1].baseline;
        for (height, count, overset) in [(full_height, 2, false), (first_height, 1, true), (first_height - 1.0, 0, true)] {
            let mut table = single_table(cell.clone());
            table.rows[0].mode = RowHeightMode::Exactly;
            table.rows[0].height = height;
            let composed = compose_table(table, 200.0);
            let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
            assert!((placed.rect.height() - height).abs() < 1e-6);
            assert_eq!(placed.overset, overset);
            assert_eq!(placed.text.frames[0].lines.len(), count);
            if overset {
                assert_eq!(placed.text.overset_at, Some(layout.text.frames[0].lines[count].range.start));
            }
        }
    }

    #[test]
    fn exact_height_cannot_fit_a_descender_outside_the_physical_cell() {
        let cell = text_cell("gyp", 0.0);
        let layout = measure(&cell, 92.0);
        let line = &layout.text.frames[0].lines[0];
        let mut table = single_table(cell);
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = 8.5 + line.baseline + ink_depth(line, &[]) / 2.0;
        let composed = compose_table(table, 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!(placed.overset);
        assert!(placed.text.frames[0].lines.is_empty());
    }

    #[test]
    fn earlier_lowered_line_controls_height_and_cannot_be_skipped_on_overset() {
        let mut cell = text_cell("gyp\njqp", 8.5);
        cell.text.format_chars(0..cell.text.len(), |f| f.over.leading = Some(designcraft_doc::Leading::Points(6.0)));
        cell.text.format_chars(0..3, |f| f.over.baseline_shift = Some(-30.0));
        let layout = measure(&cell, 92.0);
        let lines = &layout.text.frames[0].lines;
        assert_eq!(lines.len(), 2);
        let deep_bottom = lines[0].baseline + ink_depth(&lines[0], &[]);
        assert!(deep_bottom > lines[1].baseline + ink_depth(&lines[1], &[]) + 8.5);
        let composed = compose_table(single_table(cell.clone()), 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!((placed.rect.height() - 8.5 - deep_bottom).abs() < 1e-6);
        assert!(!placed.overset);

        let mut table = single_table(cell);
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = 17.0 + lines[1].baseline;
        let composed = compose_table(table, 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!(placed.overset);
        assert!(placed.text.frames[0].lines.is_empty(), "a later fitting line cannot reappear after the first line oversets");
    }

    #[test]
    fn empty_and_trailing_empty_paragraphs_keep_their_baseline_height() {
        for text in ["", "gyp\n", "gyp\n\n"] {
            let cell = text_cell(text, 8.5);
            let layout = measure(&cell, 92.0);
            let lines = &layout.text.frames[0].lines;
            assert_eq!(lines.len(), text.matches('\n').count() + 1);
            assert!(lines.last().unwrap().glyphs.is_empty());
            let expected = 17.0 + lines.last().unwrap().baseline;
            let composed = compose_table(single_table(cell), 200.0);
            let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
            assert!((placed.rect.height() - expected).abs() < 1e-6);
            assert_eq!(placed.text.frames[0].lines.len(), lines.len());
            assert!(!placed.overset);
        }
    }

    #[test]
    fn vertical_alignment_uses_baseline_fit_without_losing_descenders() {
        for bottom in [0.0, 8.5] {
            for (vj, expected_shift) in
                [(VerticalJustification::Top, 0.0), (VerticalJustification::Center, 10.0), (VerticalJustification::Bottom, 20.0)]
            {
                let mut cell = text_cell("gyp", bottom);
                cell.vj = vj;
                let layout = measure(&cell, 92.0);
                let required = cell.insets[0] + layout.align_h + bottom;
                let mut table = single_table(cell);
                table.rows[0].mode = RowHeightMode::Exactly;
                table.rows[0].height = required + 20.0;
                let composed = compose_table(table, 200.0);
                let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
                let line = &placed.text.frames[0].lines[0];
                assert!((placed.origin.y - placed.clip.y0 - expected_shift).abs() < 1e-6);
                assert!(placed.origin.y + line.baseline + ink_depth(line, &[]) <= placed.rect.y1 + 1e-6);
                assert!(!placed.overset);
            }
        }
    }

    #[test]
    fn row_spans_grow_to_the_same_baseline_and_physical_bounds() {
        let cell = text_cell("gyp\njqp\ngyp", 8.5);
        let layout = measure(&cell, 92.0);
        let expected = 17.0 + layout.text.frames[0].lines.last().unwrap().baseline;
        let mut table = Table::new(77, 2, 1, 0, 0, 100.0);
        table.merge(CellRange::new(0, 0, 1, 0)).unwrap();
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = 3.0;
        table.cells[0] = Cell { row_span: 2, ..cell };
        let composed = compose_table(table, 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!((placed.rect.height() - expected).abs() < 1e-6);
        assert_eq!(placed.text.frames[0].lines.len(), 3);
        assert!(!placed.overset);
    }

    #[test]
    fn lowered_inline_objects_are_contained_but_custom_anchors_stay_out_of_flow() {
        let mut cell = text_cell("gyp", 8.5);
        cell.text.insert_object(0, object(AnchorPosition::Inline { y_offset: -40.0 }));
        let composed = compose_table(single_table(cell), 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        let object = &placed.text.frames[0].objects[0];
        assert!((placed.origin.y + object.origin.y + object.size.1 - placed.rect.y1).abs() < 1e-6);
        assert!(!placed.overset);

        let mut cell = text_cell("gyp", 8.5);
        let original = measure(&cell, 92.0).content_h;
        cell.text.insert_object(
            0,
            self::object(AnchorPosition::Custom {
                x_relative: Default::default(),
                y_relative: Default::default(),
                x_offset: 0.0,
                y_offset: 100.0,
                object_point: 0,
                ref_point: 0,
                keep_within_column: false,
                spine_relative: false,
            }),
        );
        assert!((measure(&cell, 92.0).content_h - original).abs() < 1e-6);
    }

    #[test]
    fn overset_lines_cannot_leave_visible_objects_or_nested_tables_behind() {
        let plain = text_cell("gyp", 8.5);
        let first_height = 17.0 + measure(&plain, 92.0).text.frames[0].lines[0].baseline;
        for nested in [false, true] {
            let mut cell = text_cell("gyp\nHidden", 8.5);
            if nested {
                cell.text.insert_table(4, single_table(text_cell("nested", 8.5)));
            } else {
                cell.text.insert_object(4, object(AnchorPosition::Inline { y_offset: 0.0 }));
            }
            let mut table = single_table(cell);
            table.rows[0].mode = RowHeightMode::Exactly;
            table.rows[0].height = first_height;
            let composed = compose_table(table, 200.0);
            let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
            assert!(placed.overset);
            assert_eq!(placed.text.frames[0].lines.len(), 1);
            assert!(placed.text.frames[0].objects.is_empty());
            assert!(placed.text.frames[0].tables.is_empty());
        }
    }

    /// A table wider than its frame keeps its column widths and overflows the frame, as in
    /// InDesign. It used to be scaled down to the frame, so a number that fits its column wrapped,
    /// and in a row of fixed height all but its first line was clipped: `-33.859.395` became `-`
    /// in the PDF (#2171).
    #[test]
    fn a_table_wider_than_its_frame_keeps_its_column_widths() {
        let number = "-1.234.567.890";
        let cell = text_cell(number, 8.5);
        let one_line = measure(&cell, 112.0);
        assert_eq!(one_line.text.frames[0].lines.len(), 1, "the number fits its 120 pt column");
        assert!(measure(&cell, 200.0 / 3.0 - 8.0).text.frames[0].lines.len() > 1, "and not a third of the 200 pt frame");
        let mut table = Table::new(77, 1, 3, 0, 0, 360.0);
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = one_line.content_h + 17.0;
        table.cells[2] = cell;
        let composed = compose_table(table, 200.0);
        let frag = &composed.frames[0].tables[0];
        for c in 0..3 {
            let rect = frag.cell(0, c).unwrap().rect;
            assert!((rect.width() - 120.0).abs() < 1e-6, "column {c} keeps its width: {rect:?}");
            assert!((rect.x0 - 120.0 * c as f64).abs() < 1e-6, "column {c} starts after the others: {rect:?}");
        }
        assert!(frag.cell(0, 2).unwrap().rect.x1 > 200.0, "the table overflows the 200 pt frame");
        let placed = frag.cell(0, 2).unwrap();
        assert!(!placed.overset, "the number is not clipped");
        assert_eq!(placed.text.frames[0].lines.len(), 1, "the number is on one line");
    }

    #[test]
    fn footer_rows_never_overflow_the_frame() {
        for repeat_footer in [false, true] {
            // Single body row (70 pt) fits alone in a 100 pt frame, but body + footer (110 pt) does not.
            let mut table = Table::new(77, 1, 1, 0, 1, 100.0);
            table.options.repeat_footer = repeat_footer;
            table.rows[0].mode = RowHeightMode::Exactly;
            table.rows[0].height = 70.0;
            table.rows[1].mode = RowHeightMode::Exactly;
            table.rows[1].height = 40.0;
            let composed = compose_table(table, 100.0);
            assert!(composed.is_overset(), "repeat_footer={repeat_footer}: body+footer taller than frame must overset");
            assert!(
                composed.frames[0].tables.is_empty(),
                "repeat_footer={repeat_footer}: must not emit rows past the frame bottom: {:?}",
                composed.frames[0].tables.first().map(|t| t.rect)
            );
        }

        // Multiple body rows with repeating footer: first body row fits alone, but adding the
        // repeated footer exceeds the frame.
        let mut table = Table::new(78, 2, 1, 0, 1, 100.0);
        table.options.repeat_footer = true;
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = 70.0;
        table.rows[1].mode = RowHeightMode::Exactly;
        table.rows[1].height = 70.0;
        table.rows[2].mode = RowHeightMode::Exactly;
        table.rows[2].height = 40.0;
        let composed = compose_table(table, 100.0);
        assert!(composed.is_overset());
        assert!(
            composed.frames[0].tables.is_empty(),
            "repeating footer must not overflow the frame: {:?}",
            composed.frames[0].tables.first().map(|t| t.rect)
        );

        // Threaded frames: when frame 0 is too short for body + footer, the table flows to frame 1.
        let mut doc = Document::new(&NewDocument::default());
        let layer = doc.default_layer();
        let (f1, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 100.0), layer, "", ParaFormat::default()).unwrap();
        let (f2, _) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 150.0, 200.0, 350.0), layer, "", ParaFormat::default()).unwrap();
        doc.thread(f1, f2).unwrap();
        let mut table = Table::new(79, 1, 1, 0, 1, 100.0);
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = 70.0;
        table.rows[1].mode = RowHeightMode::Exactly;
        table.rows[1].height = 40.0;
        doc.story_mut(sid).unwrap().insert_table(0, table);
        let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
        assert!(!composed.is_overset());
        assert!(composed.frames[0].tables.is_empty());
        assert_eq!(composed.frames[1].tables.len(), 1);
        assert!(composed.frames[1].tables[0].rect.y1 <= 350.0 + 0.01);

        // Non-repeating footer: frame 0 takes a body row without reserving footer space, and
        // frame 1 takes the final body row plus the footer.
        let mut doc = Document::new(&NewDocument::default());
        let layer = doc.default_layer();
        let (f1, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 100.0), layer, "", ParaFormat::default()).unwrap();
        let (f2, _) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 150.0, 200.0, 250.0), layer, "", ParaFormat::default()).unwrap();
        doc.thread(f1, f2).unwrap();
        let mut table = Table::new(80, 2, 1, 0, 1, 100.0);
        table.options.repeat_footer = false;
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = 70.0;
        table.rows[1].mode = RowHeightMode::Exactly;
        table.rows[1].height = 20.0;
        table.rows[2].mode = RowHeightMode::Exactly;
        table.rows[2].height = 30.0;
        doc.story_mut(sid).unwrap().insert_table(0, table);
        let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
        assert!(!composed.is_overset());
        assert_eq!(composed.frames[0].tables.len(), 1);
        assert!(composed.frames[0].tables[0].rect.y1 <= 100.0 + 0.01);
        assert!(composed.frames[0].tables[0].cell(2, 0).is_none());
        assert_eq!(composed.frames[1].tables.len(), 1);
        assert!(composed.frames[1].tables[0].rect.y1 <= 250.0 + 0.01);
        assert!(composed.frames[1].tables[0].cell(1, 0).is_some());
        assert!(composed.frames[1].tables[0].cell(2, 0).is_some());
    }

    #[test]
    fn header_and_footer_only_table_never_overflows_the_frame() {
        let mut table = Table::new(81, 2, 1, 0, 0, 100.0);
        table.rows[0].kind = designcraft_doc::RowKind::Header;
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = 70.0;
        table.rows[1].kind = designcraft_doc::RowKind::Footer;
        table.rows[1].mode = RowHeightMode::Exactly;
        table.rows[1].height = 50.0;

        let composed = compose_table(table.clone(), 100.0);
        assert!(composed.is_overset(), "header+footer table taller than frame must overset");
        assert!(
            composed.frames[0].tables.is_empty(),
            "must not emit header/footer rows past the frame bottom: {:?}",
            composed.frames[0].tables.first().map(|t| t.rect)
        );

        let mut doc = Document::new(&NewDocument::default());
        let layer = doc.default_layer();
        let (f1, sid) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 0.0, 200.0, 100.0), layer, "", ParaFormat::default()).unwrap();
        let (f2, _) = doc.add_text_frame(SpreadRef::Doc(0), Rect::new(0.0, 150.0, 200.0, 350.0), layer, "", ParaFormat::default()).unwrap();
        doc.thread(f1, f2).unwrap();
        doc.story_mut(sid).unwrap().insert_table(0, table);
        let composed = crate::compose_story(&doc, sid, &ComposeOptions::default());
        assert!(!composed.is_overset());
        assert!(composed.frames[0].tables.is_empty());
        assert_eq!(composed.frames[1].tables.len(), 1);
        assert!(composed.frames[1].tables[0].rect.y1 <= 350.0 + 0.01);
    }

    #[test]
    fn overset_exact_cell_hides_overflowing_cell_footnotes() {
        let mut cell = text_cell("Reference.", 4.0);
        cell.text.insert_note(5, "Cell footnote that does not fit.", ParaFormat::default());
        let full = measure(&cell, 92.0);
        assert_eq!(full.text.frames[0].notes.len(), 1);
        let mut table = single_table(cell);
        table.rows[0].mode = RowHeightMode::Exactly;
        table.rows[0].height = 24.0;
        let composed = compose_table(table, 200.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!(placed.overset);
        assert!(placed.text.frames[0].notes.is_empty(), "overset cell footnote must not extend below the cell");
    }

    /// A table of two cells whose first holds a nested table wider than the cell: the nested
    /// table's second column lies over the outer table's second cell.
    fn nested_wider_than_its_cell() -> ComposedStory {
        let mut inner = Table::new(78, 1, 2, 0, 0, 180.0);
        inner.cells[0] = text_cell("a", 4.0);
        inner.cells[1] = text_cell("b", 4.0);
        let mut outer = Table::new(77, 1, 2, 0, 0, 200.0);
        outer.cells[0] = text_cell("x", 4.0);
        outer.cells[0].text.insert_table(0, inner);
        outer.cells[1] = text_cell("y", 4.0);
        compose_table(outer, 400.0)
    }

    #[test]
    fn the_hidden_part_of_a_nested_table_is_not_hit() {
        let cs = nested_wider_than_its_cell();
        let outer = &cs.frames[0].tables[0];
        let container = outer.cell(0, 0).unwrap();
        let nested = &container.text.frames[0].tables[0];
        let to_frame = |p: Point| p + container.origin.to_vec2();
        let hidden = to_frame(nested.cell(0, 1).unwrap().rect.center());
        let shown = to_frame(nested.cell(0, 0).unwrap().rect.center());
        assert!(hidden.x > container.rect.x1, "the nested table must overflow its cell");
        assert!(outer.cell(0, 1).unwrap().rect.contains(hidden));
        let at = |p: Point| hit_cell(&cs, 0, p).map(|(t, r, c, _)| (t, r, c));
        assert_eq!(at(hidden), Some((77, 0, 1)));
        assert_eq!(at(shown), Some((78, 0, 0)));
    }

    #[test]
    fn a_nested_cell_s_caret_lies_in_its_container() {
        let cs = nested_wider_than_its_cell();
        let container = cs.frames[0].tables[0].cell(0, 0).unwrap().rect;
        assert!(find_cell(&cs, 78, 0, 1).is_some(), "the nested cell is found");
        assert!(find_cell_placed(&cs, 78, 0, 1).unwrap().is_clipped());
        assert!(!find_cell_placed(&cs, 78, 0, 0).unwrap().is_clipped());
        let (_, x, baseline, ..) = cell_caret(&cs, 78, 0, 0, 0).unwrap();
        assert!(container.contains(Point::new(x, baseline)), "caret ({x}, {baseline}) outside {container:?}");
    }

    /// A table nested in a cell whose text is turned 90 turns with that text: its cells are hit
    /// and get their caret where they are drawn.
    #[test]
    fn a_table_nested_in_turned_text_is_found_where_it_is_drawn() {
        let mut inner = Table::new(78, 1, 2, 0, 0, 40.0);
        inner.cells[0] = text_cell("a", 4.0);
        inner.cells[1] = text_cell("b", 4.0);
        let mut outer = single_table(text_cell("x", 4.0));
        outer.cells[0].rotation = 90.0;
        outer.cells[0].text.insert_table(0, inner);
        let cs = compose_table(outer, 400.0);
        let container = cs.frames[0].tables[0].cell(0, 0).unwrap();
        let nested = &container.text.frames[0].tables[0];
        let drawn = |c: usize| container.text_xf().transform_rect_bbox(nested.cell(0, c).unwrap().rect);
        let (a, b) = (drawn(0), drawn(1));
        assert!(a.center().y < b.center().y, "the nested row runs down the turned cell");
        assert!(container.rect.contains(a.center()) && container.rect.contains(b.center()), "{a:?} {b:?} outside {:?}", container.rect);
        let at = |p: Point| hit_cell(&cs, 0, p).map(|(t, r, c, _)| (t, r, c));
        assert_eq!(at(a.center()), Some((78, 0, 0)));
        assert_eq!(at(b.center()), Some((78, 0, 1)));
        assert!(!find_cell_placed(&cs, 78, 0, 1).unwrap().is_clipped(), "the nested cell shows whole");
        let (_, x, baseline, ..) = cell_caret(&cs, 78, 0, 1, 0).unwrap();
        let caret = Point::new(x, baseline);
        assert!(container.rect.contains(caret) && b.contains(caret), "caret {caret:?} outside {b:?}");
    }

    /// In a turned cell each upright space mark is centred on where its space is drawn: the
    /// middle of its advance, raised to the middle of the mark along the text's own up.
    #[test]
    fn a_turned_cell_s_space_marks_are_centred_on_their_spaces() {
        use crate::hidden::{MARK_MIDDLE_EM, MarkKind, frame_marks};
        for rotation in [90.0, 180.0, 270.0] {
            let mut table = single_table(text_cell("a b c", 4.0));
            table.cells[0].rotation = rotation;
            let cs = compose_table(table, 400.0);
            let cell = cs.frames[0].tables[0].cell(0, 0).unwrap();
            let marks = frame_marks("\u{FFFC}", &cs.frames[0]);
            let dots: Vec<_> = marks.iter().filter(|m| m.kind == MarkKind::Dot).collect();
            assert_eq!(dots.len(), 2, "{marks:?}");
            for d in dots {
                let (l, g) = cell.text.frames[0]
                    .lines
                    .iter()
                    .find_map(|l| l.glyphs.iter().find(|g| g.byte == d.byte && g.len > 0).map(|g| (l, g)))
                    .expect("the space's glyph");
                assert!(g.adv > 0.0, "{g:?}");
                let rise = MARK_MIDDLE_EM * d.em;
                let drawn = cell.text_xf() * Point::new(g.x + g.adv / 2.0, l.baseline + g.y - rise);
                let mid = Point::new(d.x + d.adv / 2.0, d.baseline - rise);
                assert!((mid - drawn).hypot() < 1e-6, "turned {rotation}: the mark's middle {mid:?} is off its space's middle {drawn:?}");
            }
        }
    }

    /// In a turned cell the tint of generated text runs along the turned text, from where its
    /// first glyph is drawn to where its last one ends.
    #[test]
    fn a_turned_cell_s_generated_text_tint_runs_along_the_text() {
        use crate::hidden::{MarkKind, frame_marks};
        for rotation in [90.0, 180.0, 270.0] {
            let mut table = single_table(text_cell(&format!("Page {} here", designcraft_doc::story::PAGE_NUMBER), 4.0));
            table.cells[0].rotation = rotation;
            let cs = compose_table(table, 400.0);
            let cell = cs.frames[0].tables[0].cell(0, 0).unwrap();
            let marks = frame_marks("\u{FFFC}", &cs.frames[0]);
            let tint = marks.iter().find(|m| m.kind == MarkKind::Tint).unwrap_or_else(|| panic!("{marks:?}"));
            let (l, run): (_, Vec<_>) = cell.text.frames[0]
                .lines
                .iter()
                .find_map(|l| {
                    let run: Vec<_> = l.glyphs.iter().filter(|g| g.byte == tint.byte).collect();
                    (!run.is_empty()).then_some((l, run))
                })
                .expect("the generated glyphs");
            let (first, last) = (run[0], run[run.len() - 1]);
            assert!(last.x + last.adv - first.x > 1.0, "the page number has width");
            let start = cell.text_xf() * Point::new(first.x, l.baseline + first.y);
            let end = cell.text_xf() * Point::new(last.x + last.adv, l.baseline + last.y);
            let (s, e) = tint.span();
            assert!((s - start).hypot() < 1e-6, "turned {rotation}: the tint starts at {s:?}, its text at {start:?}");
            assert!((e - end).hypot() < 1e-6, "turned {rotation}: the tint ends at {e:?}, its text at {end:?}");
        }
    }

    /// An At Least row stops at its maximum on a whole line, and nothing of the cut cell, its
    /// footnote and the separator included, is drawn below the row (#3187's regression).
    #[test]
    fn a_maximum_height_caps_the_row_and_oversets_the_cell() {
        let text = (1..=50).map(|i| format!("Line {i}")).collect::<Vec<_>>().join("\n");
        let mut cell = text_cell(&text, 4.0);
        cell.text.insert_note(4, "Cell footnote.", ParaFormat::default());
        let full = measure(&cell, 92.0);
        let pad = cell.insets[0] + cell.insets[2];
        let max = 120.0;
        assert!(full.content_h + pad > max);
        let mut table = single_table(cell);
        table.rows[0].max_height = max;
        let composed = compose_table(table, 1000.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        let kept = placed.text.frames[0].lines.len();
        assert!(placed.rect.height() <= max + 1e-6, "the row is not taller than its maximum");
        assert!(kept > 0 && pad + full.line_heights[kept] > max, "one more line would pass the maximum");
        assert!(placed.overset);
        let frame = &placed.text.frames[0];
        let drawn = frame.notes.iter().map(|n| n.rect.y1).chain(frame.decos.iter().map(|d| d.rect.y1)).filter(|y| y.is_finite());
        for y1 in drawn {
            assert!(placed.origin.y + y1 <= placed.rect.y1 + 0.01, "nothing is drawn below the row");
        }
    }

    /// A row maximum that cuts a shaded paragraph ends its shading at the last line kept, inside
    /// the cell, and its rule below goes with the overset end.
    #[test]
    fn a_maximum_that_cuts_a_paragraph_ends_its_shading_in_the_cell() {
        let text = (1..=50).map(|i| format!("Line {i}")).collect::<Vec<_>>().join("\u{2028}");
        let mut cell = text_cell(&text, 4.0);
        let below = designcraft_doc::Rule { on: true, weight: 1.0, offset: 2.0, ..Default::default() };
        cell.text.format_paras(0..cell.text.len(), |p| {
            p.para.shading_on = Some(true);
            p.para.rule_below = Some(below.clone());
        });
        let mut table = single_table(cell);
        table.rows[0].max_height = 120.0;
        let composed = compose_table(table, 1000.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!(placed.overset);
        let frame = &placed.text.frames[0];
        let shading = frame.decos.iter().find(|d| d.role == DecoRole::Box).expect("the shading of the lines kept");
        let last = frame.lines.last().unwrap();
        assert!(shading.rect.y1 >= last.baseline, "it reaches the last line kept");
        assert!(placed.origin.y + shading.rect.y1 <= placed.rect.y1 + 0.01, "and ends inside the cell");
        assert!(frame.decos.iter().all(|d| d.role != DecoRole::RuleBelow), "the rule below is overset with the paragraph's end");
    }

    /// Shading that reaches far below its text keeps that reach below the last line a row maximum
    /// keeps, so the lines kept leave room for it.
    #[test]
    fn a_cut_paragraph_s_shading_offset_stays_inside_the_capped_row() {
        let text = (1..=50).map(|i| format!("Line {i}")).collect::<Vec<_>>().join("\u{2028}");
        let mut cell = text_cell(&text, 4.0);
        cell.text.format_paras(0..cell.text.len(), |p| {
            p.para.shading_on = Some(true);
            p.para.shading_offsets = Some([0.0, 0.0, 40.0, 0.0]);
        });
        let mut table = single_table(cell);
        table.rows[0].max_height = 120.0;
        let composed = compose_table(table, 1000.0);
        let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
        assert!(placed.overset);
        let frame = &placed.text.frames[0];
        assert!(!frame.lines.is_empty(), "some lines are kept");
        let shading = frame.decos.iter().find(|d| d.role == DecoRole::Box).expect("the shading of the lines kept");
        assert!(placed.origin.y + shading.rect.y1 <= placed.rect.y1 + 0.01, "the shading ends inside the row");
    }

    #[test]
    fn a_graphic_cell_oversets_a_short_exact_row_unless_it_fills() {
        for (fit, overset) in [(designcraft_doc::Fitting::FitProportionally, true), (designcraft_doc::Fitting::FillProportionally, false)] {
            let mut cell = text_cell("", 4.0);
            cell.graphic = Some(designcraft_doc::Graphic {
                layer_options: None,
                asset: designcraft_doc::AssetId(1),
                size: (80.0, 60.0),
                xf: designcraft_geom::Affine::IDENTITY,
                clip: None,
                auto_fit: fit,
                fit_align: 4,
                crop: [0.0; 4],
                wrap: Default::default(),
                fill: Default::default(),
                transparency: Default::default(),
                color: None,
            });
            let mut table = single_table(cell);
            table.rows[0].mode = RowHeightMode::Exactly;
            table.rows[0].height = 30.0;
            let composed = compose_table(table, 1000.0);
            let placed = composed.frames[0].tables[0].cell(0, 0).unwrap();
            assert!(placed.clip.height() < 60.0, "the row is shorter than the graphic");
            assert_eq!(placed.overset, overset, "{fit:?}");
        }
    }

    /// A one-cell table's cell as placed, with `vj`, `limit` (Paragraph Spacing Limit) and `edit`
    /// applied, in a row 300 pt tall.
    fn justify_cell(text: &str, vj: VerticalJustification, limit: f64, edit: impl Fn(&mut Cell)) -> PlacedCell {
        let mut cell = text_cell(text, 4.0);
        cell.vj = vj;
        cell.paragraph_spacing_limit = limit;
        edit(&mut cell);
        let mut table = single_table(cell);
        table.rows[0].height = 300.0;
        compose_table(table, 600.0).frames[0].tables[0].cell(0, 0).unwrap().clone()
    }

    #[test]
    fn justify_spreads_lines_down_to_the_cell_bottom() {
        // Two lines of one paragraph (a forced line break), then a second paragraph.
        let text = "one\u{2028}two\nthree";
        let baselines = |c: &PlacedCell| c.text.frames[0].lines.iter().map(|l| c.origin.y + l.baseline).collect::<Vec<_>>();
        let top = justify_cell(text, VerticalJustification::Top, 0.0, |_| {});
        let even = justify_cell(text, VerticalJustification::Justify, 0.0, |_| {});
        let (t, e) = (baselines(&top), baselines(&even));
        let last = even.text.frames[0].lines.last().unwrap();
        let ink = even.origin.y + last.baseline + ink_depth(last, &even.text.styles);
        assert!(e[2] > t[2] + 1.0, "the last line moves down");
        assert!(e[2] <= even.clip.y1 + 0.01 && ink <= even.rect.y1 + 0.01, "and ends inside the cell's content box");
        assert!(((e[1] - e[0]) - (e[2] - e[1])).abs() < 0.01, "with no limit the gaps are equal");
        let limited = baselines(&justify_cell(text, VerticalJustification::Justify, 12.0, |_| {}));
        assert!(limited[2] - limited[1] > limited[1] - limited[0] + 1.0, "with a limit the paragraph gap is wider than the line gap");
    }

    /// Justify moves a rule above with its paragraph's first line and a rule below with its last,
    /// and a (path-drawn) border stretches from the first line to the last.
    #[test]
    fn justify_moves_rules_with_their_lines_and_stretches_the_border() {
        use designcraft_geom::corners::{Corner, CornerShape};
        let decorate = |cell: &mut Cell| {
            let above = designcraft_doc::Rule { on: true, weight: 1.0, offset: 16.0, ..Default::default() };
            let below = designcraft_doc::Rule { on: true, weight: 1.0, offset: 4.0, ..Default::default() };
            let rounded = [Corner { shape: CornerShape::Rounded, size: 3.0 }; 4];
            cell.text.format_paras(0..cell.text.len(), |p| {
                p.para.rule_above = Some(above.clone());
                p.para.rule_below = Some(below.clone());
                p.para.border_on = Some(true);
                p.para.border_weights = Some([1.0; 4]);
                p.para.border_corners = Some(rounded);
            });
        };
        let text = "one\u{2028}two\u{2028}three";
        let top = justify_cell(text, VerticalJustification::Top, 0.0, decorate);
        let just = justify_cell(text, VerticalJustification::Justify, 0.0, decorate);
        let (tf, jf) = (&top.text.frames[0], &just.text.frames[0]);
        let deco = |f: &crate::FrameText, role: DecoRole| f.decos.iter().find(|d| d.role == role).expect("decoration").clone();
        let (first, last) = (jf.lines.first().unwrap(), jf.lines.last().unwrap());
        let moved = last.baseline - tf.lines.last().unwrap().baseline;
        assert!(moved > 1.0, "the last line moves down");

        let (ta, ja) = (deco(tf, DecoRole::RuleAbove).rect, deco(jf, DecoRole::RuleAbove).rect);
        assert!((ja.y0 - ta.y0).abs() < 1e-6 && (ja.height() - ta.height()).abs() < 1e-6, "the rule above stays with the first line");
        assert!(ja.y1 <= first.baseline - first.ascent + 1e-6, "above it");

        let (tb, jb) = (deco(tf, DecoRole::RuleBelow).rect, deco(jf, DecoRole::RuleBelow).rect);
        assert!(((jb.y0 - tb.y0) - moved).abs() < 1e-6, "the rule below moves with the last line");
        assert!((jb.height() - tb.height()).abs() < 1e-6, "and keeps its weight");
        assert!(jb.y0 > last.baseline, "below it");

        let border = deco(jf, DecoRole::Box);
        let outline = designcraft_geom::kurbo::Shape::bounding_box(border.path.as_ref().expect("a rounded border is drawn as a path"));
        for r in [border.rect, outline] {
            assert!(
                r.y0 < first.baseline - first.ascent && r.y1 > last.baseline + last.descent,
                "the border spans the first line to the last: {r:?}"
            );
        }
        assert!(outline.height() > deco(tf, DecoRole::Box).rect.height() + 1.0, "it is taller than set at the top");
    }

    #[test]
    fn justify_moves_inline_content_with_its_line_only() {
        let fill = |cell: &mut Cell| {
            let end = cell.text.len();
            cell.text.insert_note(end, "Note.", ParaFormat::default());
            cell.text.insert_table(4, single_table(text_cell("nested", 4.0)));
            cell.text.insert_object(
                0,
                object(AnchorPosition::Custom {
                    x_relative: Default::default(),
                    y_relative: designcraft_doc::anchored::AnchorRelative::TextFrame,
                    x_offset: 0.0,
                    y_offset: 0.0,
                    object_point: 0,
                    ref_point: 0,
                    keep_within_column: false,
                    spine_relative: false,
                }),
            );
        };
        let top = justify_cell("one\ntwo\nthree", VerticalJustification::Top, 0.0, fill);
        let just = justify_cell("one\ntwo\nthree", VerticalJustification::Justify, 0.0, fill);
        let (tf, jf) = (&top.text.frames[0], &just.text.frames[0]);
        let line = jf.tables[0].line;
        let moved = jf.lines[line].baseline - tf.lines[line].baseline;
        assert!(moved > 1.0 && ((jf.tables[0].rect.y0 - tf.tables[0].rect.y0) - moved).abs() < 1e-6, "the nested table moves with its line");
        assert!((jf.objects[0].origin.y - tf.objects[0].origin.y).abs() < 1e-6, "a frame-relative object stays");
        let gap = |f: &crate::FrameText| f.notes[0].rect.y0 - f.lines.last().unwrap().baseline;
        assert!(gap(jf) > 0.0 && (gap(jf) - gap(tf)).abs() < 1e-6, "the notes stay below the last line");
    }

    /// Text turned 270 reads up the cell. Its At Least row grows to hold the line, as upright
    /// text grows its row (owner, 19 Dec), and text deeper than the column is overset.
    #[test]
    fn turned_text_runs_across_the_row() {
        let turned = |text: &str, vj: VerticalJustification| {
            let mut cell = text_cell(text, 4.0);
            cell.rotation = 270.0;
            cell.vj = vj;
            let mut table = single_table(cell);
            table.rows[0].height = 3.0;
            let composed = compose_table(table, 600.0);
            (composed.frames[0].tables[0].cell(0, 0).unwrap().clone(), composed)
        };
        let (placed, composed) = turned("Turned", VerticalJustification::Top);
        let line = &placed.text.frames[0].lines[0];
        let at = |g: &crate::PlacedGlyph| placed.text_xf() * Point::new(g.x, line.baseline);
        assert!(at(&line.glyphs[0]).y > at(line.glyphs.last().unwrap()).y + 1.0, "the first glyph sits below the last");
        assert!(!placed.overset && placed.rect.height() > 20.0 && line.end_x <= placed.clip.height() + 0.01, "the row grows to hold the line");
        let g = &line.glyphs[2];
        let p = placed.text_xf() * Point::new(g.x + g.adv / 2.0, line.baseline - line.ascent / 2.0);
        assert_eq!(hit_cell_with(&composed, 0, p, crate::hit_char).map(|h| h.3), Some(g.byte), "a hit finds the turned glyph");

        let deep = (1..=20).map(|i| i.to_string()).collect::<Vec<_>>().join("\n");
        assert!(turned(&deep, VerticalJustification::Top).0.overset, "text deeper than the column's width is overset");

        let (centred, _) = turned("Turned", VerticalJustification::Center);
        let lay = measure(&text_cell("Turned", 4.0), centred.clip.height());
        let middle = centred.origin.x + lay.align_h.max(lay.content_h) / 2.0;
        assert!((middle - centred.clip.center().x).abs() < 0.01, "Center centres the lines across the column");
    }
}

#[cfg(test)]
mod border_tests;
