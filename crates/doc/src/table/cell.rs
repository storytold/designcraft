use super::{Deserialize, FirstBaseline, ParaFormat, Serialize, Story, StoryId, StrokeType, VerticalJustification};
use crate::StartParagraph;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RowHeightMode {
    /// Grows with the content (the height is a minimum).
    #[default]
    AtLeast,
    Exactly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RowKind {
    Header,
    #[default]
    Body,
    Footer,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Row {
    pub height: f64,
    pub mode: RowHeightMode,
    pub kind: RowKind,
    /// Keep Options › Start Row: where the row starts (the next column, frame or page).
    #[serde(skip_serializing_if = "is_anywhere")]
    pub start: StartParagraph,
    /// Keep Options › Keep with Next Row: the row breaks to another column only with the next.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keep_with_next: bool,
    /// Cell Options › Rows and Columns › Maximum: the most an At Least row grows to.
    #[serde(skip_serializing_if = "is_default_max")]
    pub max_height: f64,
}

/// The maximum height of a growing row unless a document sets another.
pub const DEFAULT_MAX_ROW_HEIGHT: f64 = 600.0;

fn is_default_max(v: &f64) -> bool {
    *v == DEFAULT_MAX_ROW_HEIGHT
}

fn is_anywhere(s: &StartParagraph) -> bool {
    *s == StartParagraph::Anywhere
}

impl Default for Row {
    fn default() -> Self {
        Row {
            height: 3.0,
            mode: RowHeightMode::AtLeast,
            kind: RowKind::Body,
            start: StartParagraph::Anywhere,
            keep_with_next: false,
            max_height: DEFAULT_MAX_ROW_HEIGHT,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub width: f64,
}

/// One cell edge or the table border.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CellStroke {
    pub weight: f64,
    pub color: String,
    pub tint: f32,
    pub kind: StrokeType,
    /// Painted in the gaps of dashed, dotted and striped types.
    #[serde(skip_serializing_if = "is_no_swatch")]
    pub gap_color: String,
    #[serde(skip_serializing_if = "is_full")]
    pub gap_tint: f32,
    /// Overprint Stroke.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub overprint: bool,
    /// Overprint Gap.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gap_overprint: bool,
}

fn is_no_swatch(s: &str) -> bool {
    s == designcraft_color::swatch::NONE
}

fn is_full(t: &f32) -> bool {
    *t == 1.0
}

impl Default for CellStroke {
    fn default() -> Self {
        CellStroke {
            weight: 1.0,
            color: designcraft_color::swatch::BLACK.into(),
            tint: 1.0,
            kind: StrokeType::Solid,
            gap_color: designcraft_color::swatch::NONE.into(),
            gap_tint: 1.0,
            overprint: false,
            gap_overprint: false,
        }
    }
}

/// Cell Options › Diagonal Lines: the diagonals drawn across a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiagonalLines {
    #[default]
    None,
    /// From the top left corner to the bottom right corner.
    TopLeft,
    /// From the top right corner to the bottom left corner.
    TopRight,
    /// Both diagonals.
    Crossed,
}

/// A cell's diagonal lines, their stroke, and whether they are drawn in front of the cell's
/// contents (Draw › Diagonal In Front) or behind them (Content In Front).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CellDiagonal {
    pub lines: DiagonalLines,
    pub stroke: CellStroke,
    pub in_front: bool,
}

impl Default for CellDiagonal {
    fn default() -> Self {
        CellDiagonal { lines: DiagonalLines::None, stroke: CellStroke::default(), in_front: true }
    }
}

impl CellDiagonal {
    pub fn is_default(&self) -> bool {
        *self == CellDiagonal::default()
    }

    /// The diagonals' ends in the cell rectangle `r`, as (start, end) pairs.
    pub fn segments(&self, r: designcraft_geom::Rect) -> Vec<(designcraft_geom::Point, designcraft_geom::Point)> {
        use designcraft_geom::Point;
        let down = (Point::new(r.x0, r.y0), Point::new(r.x1, r.y1));
        let up = (Point::new(r.x1, r.y0), Point::new(r.x0, r.y1));
        match self.lines {
            DiagonalLines::None => vec![],
            DiagonalLines::TopLeft => vec![down],
            DiagonalLines::TopRight => vec![up],
            DiagonalLines::Crossed => vec![down, up],
        }
    }
}

impl CellStroke {
    pub fn none() -> Self {
        CellStroke { weight: 0.0, ..Default::default() }
    }
    pub fn is_visible(&self) -> bool {
        self.weight > 0.0 && self.color != designcraft_color::swatch::NONE
    }
}

/// Table-level alternating row/column strokes. Retained independently of cell formatting
/// so an explicit cell style or local edge continues to take precedence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AltStrokes {
    pub first: u32,
    pub next: u32,
    pub first_stroke: CellStroke,
    pub next_stroke: CellStroke,
    pub skip_first: u32,
    pub skip_last: u32,
}

impl Default for AltStrokes {
    fn default() -> Self {
        Self {
            first: 0,
            next: 0,
            first_stroke: CellStroke::default(),
            next_stroke: CellStroke { weight: 0.25, ..Default::default() },
            skip_first: 0,
            skip_last: 0,
        }
    }
}

impl AltStrokes {
    /// The stroke this pattern gives grid line `i` of the `n` lines it can govern (body row `i`'s
    /// bottom line, or logical column `i`'s end line: one line fewer than body rows or columns, so
    /// the skips count from both ends alike), as [`AltFills::fill_for`] picks a fill.
    /// `None` leaves the line to the cells; an invisible stroke still governs it (drawn as nothing).
    pub fn stroke_for(&self, i: usize, n: usize) -> Option<&CellStroke> {
        let (sf, sl) = (self.skip_first as usize, self.skip_last as usize);
        let period = u64::from(self.first) + u64::from(self.next);
        if period == 0 || i < sf || i >= n.saturating_sub(sl) {
            return None;
        }
        let k = (i - sf) as u64 % period;
        Some(if k < u64::from(self.first) { &self.first_stroke } else { &self.next_stroke })
    }
}

fn no_flags(flags: &[bool; 4]) -> bool {
    !flags.iter().any(|v| *v)
}

fn no_priorities(priorities: &[i32; 4]) -> bool {
    priorities.iter().all(|v| *v == 0)
}

fn one() -> u32 {
    1
}

fn full() -> f32 {
    1.0
}

fn no_fill() -> String {
    designcraft_color::swatch::NONE.into()
}

fn is_ascent(f: &FirstBaseline) -> bool {
    *f == FirstBaseline::Ascent
}

fn is_zero_min(v: &f64) -> bool {
    *v == 0.0
}

fn default_insets() -> [f64; 4] {
    [4.0; 4]
}

fn yes() -> bool {
    true
}

fn is_true(v: &bool) -> bool {
    *v
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cell {
    #[serde(default = "one")]
    pub row_span: u32,
    #[serde(default = "one")]
    pub col_span: u32,
    /// Cell content (a frameless story).
    pub text: Story,
    #[serde(default = "no_fill")]
    pub fill: String,
    #[serde(default = "full")]
    pub fill_tint: f32,
    /// Cell Options › Strokes and Fills › Overprint Fill.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fill_overprint: bool,
    /// Gradient angle in degrees when `fill` is a gradient swatch; `None` draws at 0°.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient_angle: Option<f64>,
    /// Top, left, bottom, right.
    #[serde(default = "default_insets")]
    pub insets: [f64; 4],
    #[serde(default)]
    pub vj: VerticalJustification,
    /// Cell Options › Text › Paragraph Spacing Limit (pt): the most Justify adds between
    /// paragraphs before it spreads the lines.
    #[serde(default, skip_serializing_if = "is_zero_min")]
    pub paragraph_spacing_limit: f64,
    /// Cell Options › Text › Clip Contents to Cell: a text cell's ink is clipped to the cell.
    #[serde(default, skip_serializing_if = "is_false")]
    pub clip_text: bool,
    /// Cell Options › Graphics › Clip Contents to Cell: a graphic cell's image is clipped to the cell.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub clip_graphic: bool,
    /// Cell Options › Graphics › Cell Insets (top, left, bottom, right); `None` follows `insets`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphic_insets: Option<[f64; 4]>,
    /// Cell Options › Text › First Baseline: how far the first line's baseline sits below the
    /// top inset (IDML `FirstBaselineOffset`), and its minimum (`MinimumFirstBaselineOffset`).
    #[serde(default, skip_serializing_if = "is_ascent")]
    pub first_baseline: FirstBaseline,
    #[serde(default, skip_serializing_if = "is_zero_min")]
    pub first_baseline_min: f64,
    /// Text rotation in degrees, clockwise: 0, 90, 180 or 270.
    #[serde(default)]
    pub rotation: f64,
    /// Edge strokes: top, left, bottom, right.
    #[serde(default)]
    pub strokes: [CellStroke; 4],
    /// Explicit cell-edge formatting takes precedence over the table border, in the same
    /// top, left, bottom, right order as `strokes`. Older documents keep their table border.
    #[serde(default)]
    pub border_overrides: [bool; 4],
    /// Whether an edge has supplied cell/style attributes, independently of perimeter priority.
    #[serde(default, skip_serializing_if = "no_flags")]
    pub stroke_defined: [bool; 4],
    /// IDML edge-conflict priorities, in top, left, bottom, right order.
    #[serde(default, skip_serializing_if = "no_priorities")]
    pub stroke_priorities: [i32; 4],
    /// Applied cell style ("" = [None]): the style applied to the cell itself when
    /// `style_direct`, else the winning region style its table style gives it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub style: String,
    /// `style` was applied to the cell itself, not given by its table style's regions. Set by a
    /// cell style apply, by a file that applies the style to the cell, and by breaking the link to
    /// the table style. A cell that moves to another region or is copied keeps it, and a new cell
    /// formatted like its neighbour (a new row or column, a split) has the neighbour's.
    #[serde(default, skip_serializing_if = "is_false")]
    pub style_direct: bool,
    /// Graphic cell: an image in the cell instead of text (its `xf` maps into the cell's
    /// content box, origin at the box's top left).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphic: Option<crate::Graphic>,
    /// Cell Options › Diagonal Lines.
    #[serde(default, skip_serializing_if = "CellDiagonal::is_default")]
    pub diagonal: CellDiagonal,
    /// Break Link to Style: the cell takes no formatting from its table style's region styles,
    /// so edits of those styles leave it alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unlinked: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            row_span: 1,
            col_span: 1,
            text: Story::new(StoryId(0)),
            fill: no_fill(),
            fill_tint: 1.0,
            fill_overprint: false,
            gradient_angle: None,
            insets: default_insets(),
            vj: VerticalJustification::Top,
            paragraph_spacing_limit: 0.0,
            clip_text: false,
            clip_graphic: true,
            graphic_insets: None,
            first_baseline: FirstBaseline::Ascent,
            first_baseline_min: 0.0,
            rotation: 0.0,
            strokes: Default::default(),
            border_overrides: [false; 4],
            stroke_priorities: [0; 4],
            stroke_defined: [false; 4],
            style: String::new(),
            style_direct: false,
            graphic: None,
            diagonal: CellDiagonal::default(),
            unlinked: false,
        }
    }
}

impl Cell {
    pub fn with_text(text: &str, para: ParaFormat) -> Cell {
        Cell { text: Story::with_text(StoryId(0), text, para), ..Default::default() }
    }

    /// The cell style applied to this cell itself, if any (see [`Cell::style_direct`]).
    pub fn direct_style(&self) -> Option<&str> {
        (self.style_direct && !self.style.is_empty() && self.style != crate::NO_CELL_STYLE).then_some(self.style.as_str())
    }

    /// Sets `style` to `name` ("" or [None]: no style), applied to the cell itself when `direct`,
    /// else given by its regions.
    pub fn set_style(&mut self, name: &str, direct: bool) {
        self.style = if name == crate::NO_CELL_STYLE { String::new() } else { name.to_string() };
        self.style_direct = direct && !self.style.is_empty();
    }
    /// A cell with this cell's formatting, its style and whether that is direct included, and no
    /// text (split and merged cells).
    pub fn blank_like(&self) -> Cell {
        let mut c = Cell { row_span: 1, col_span: 1, ..self.clone() };
        let para = self.text.paras.first().cloned().map(|p| ParaFormat { table: None, caption_of: None, ..p }).unwrap_or_default();
        let fmt = self.text.chars.first().map(|r| r.format.clone()).unwrap_or_default();
        c.text = Story::new(StoryId(0));
        c.text.paras[0] = para;
        c.text.chars[0].format = fmt;
        c
    }
    /// A new cell with this cell's formatting and no text (new rows / columns), linked to its
    /// table style's region styles. A direct style of this cell is the new one's too.
    pub fn new_like(&self) -> Cell {
        Cell { unlinked: false, ..self.blank_like() }
    }
    pub fn has_fill(&self) -> bool {
        self.fill != designcraft_color::swatch::NONE
    }
    /// The insets of a graphic cell's content box (top, left, bottom, right).
    pub fn graphic_box_insets(&self) -> [f64; 4] {
        self.graphic_insets.unwrap_or(self.insets)
    }
}

/// Table → Table Options → Fills (alternating pattern).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AltFills {
    pub first: u32,
    pub first_color: String,
    pub first_tint: f32,
    pub next: u32,
    pub next_color: String,
    pub next_tint: f32,
    pub skip_first: u32,
    pub skip_last: u32,
}

impl Default for AltFills {
    fn default() -> Self {
        AltFills {
            first: 1,
            first_color: designcraft_color::swatch::BLACK.into(),
            first_tint: 0.2,
            next: 1,
            next_color: designcraft_color::swatch::NONE.into(),
            next_tint: 1.0,
            skip_first: 0,
            skip_last: 0,
        }
    }
}

impl AltFills {
    /// Fill for the `i`-th of `n` body rows/columns, if the pattern paints it.
    pub fn fill_for(&self, i: usize, n: usize) -> Option<(&str, f32)> {
        let (sf, sl) = (self.skip_first as usize, self.skip_last as usize);
        if i < sf || i >= n.saturating_sub(sl) {
            return None;
        }
        let period = (u64::from(self.first) + u64::from(self.next)).max(1);
        let k = (i - sf) as u64 % period;
        let (c, t) = if k < u64::from(self.first) { (&self.first_color, self.first_tint) } else { (&self.next_color, self.next_tint) };
        (c != designcraft_color::swatch::NONE).then_some((c.as_str(), t))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TableOptions {
    /// Logical column zero is drawn at the right edge for RTL tables.
    pub direction: crate::TextDirection,
    /// Outer border (overrides the outer cell edges).
    pub border: CellStroke,
    /// Per-side borders; absent sides use the legacy uniform `border`.
    #[serde(skip_serializing_if = "no_borders")]
    pub borders: [Option<CellStroke>; 4],
    pub space_before: f64,
    pub space_after: f64,
    /// Header rows repeat at the top of every text column / frame the table continues into.
    pub repeat_header: bool,
    pub repeat_footer: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt_rows: Option<AltFills>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt_cols: Option<AltFills>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_strokes: Option<AltStrokes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column_strokes: Option<AltStrokes>,
    /// Which continuation fragments repeat the header rows (when `repeat_header` is set).
    #[serde(skip_serializing_if = "Break::is_every_column")]
    pub header_break: Break,
    /// Which continuation fragments repeat the footer rows (when `repeat_footer` is set).
    #[serde(skip_serializing_if = "Break::is_every_column")]
    pub footer_break: Break,
    /// The header rows do not show in the table's first fragment.
    #[serde(skip_serializing_if = "is_false")]
    pub skip_first_header: bool,
    /// The footer rows do not show in the table's last fragment.
    #[serde(skip_serializing_if = "is_false")]
    pub skip_last_footer: bool,
    /// Columns at the `header_cols_side` edge that are row headers (export structure only).
    #[serde(rename = "headerColumns", skip_serializing_if = "is_zero")]
    pub header_cols: u32,
    #[serde(rename = "headerColumnsSide", skip_serializing_if = "HeaderSide::is_left")]
    pub header_cols_side: HeaderSide,
    /// Absent in a file reads as `ColumnsInFront`, the order tables drew in before the option existed;
    /// new tables take `BestJoins` from [`TableOptions::default`].
    #[serde(default = "StrokeOrder::legacy_default", skip_serializing_if = "StrokeOrder::is_legacy_default")]
    pub stroke_order: StrokeOrder,
    /// Where the paragraphs flagged with `ParaFormat::caption_of` sit relative to the anchor paragraph.
    #[serde(skip_serializing_if = "CaptionPosition::is_after")]
    pub caption_position: CaptionPosition,
    /// Fit to Frame Width (DesignCraft only; IDML has no equivalent): the columns are drawn scaled in proportion to
    /// fill the text column, wider or narrower, so the table follows its frame. The widths set are the proportions.
    #[serde(skip_serializing_if = "is_false")]
    pub fit_to_frame: bool,
}

/// Which continuation fragments of a table repeat its header or footer rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Break {
    /// Every fragment (every text column the table continues into).
    #[default]
    EveryColumn,
    /// Headers: the first fragment in each frame; footers: the last one.
    OncePerFrame,
    /// Headers: the first fragment on each page; footers: the last one.
    OncePerPage,
}

impl Break {
    fn is_every_column(&self) -> bool {
        *self == Break::EveryColumn
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HeaderSide {
    #[default]
    Left,
    Right,
}

impl HeaderSide {
    fn is_left(&self) -> bool {
        *self == HeaderSide::Left
    }
}

/// Which strokes draw on top where row and column strokes cross.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StrokeOrder {
    /// The heavier stroke on top; equal weights as `ColumnsInFront`.
    #[default]
    BestJoins,
    RowsInFront,
    ColumnsInFront,
    /// Draws as `RowsInFront`; kept apart so it round-trips through IDML.
    Legacy,
}

impl StrokeOrder {
    fn legacy_default() -> Self {
        StrokeOrder::ColumnsInFront
    }
    fn is_legacy_default(&self) -> bool {
        *self == StrokeOrder::ColumnsInFront
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptionPosition {
    Before,
    #[default]
    After,
}

impl CaptionPosition {
    fn is_after(&self) -> bool {
        *self == CaptionPosition::After
    }
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn no_borders(borders: &[Option<CellStroke>; 4]) -> bool {
    borders.iter().all(Option::is_none)
}

impl TableOptions {
    pub fn border_for(&self, side: usize) -> &CellStroke {
        self.borders.get(side).and_then(Option::as_ref).unwrap_or(&self.border)
    }
}

impl Default for TableOptions {
    fn default() -> Self {
        TableOptions {
            direction: crate::TextDirection::LeftToRight,
            border: CellStroke::default(),
            borders: Default::default(),
            space_before: 4.0,
            space_after: -4.0,
            repeat_header: true,
            repeat_footer: true,
            alt_rows: None,
            alt_cols: None,
            row_strokes: None,
            column_strokes: None,
            header_break: Break::EveryColumn,
            footer_break: Break::EveryColumn,
            skip_first_header: false,
            skip_last_footer: false,
            header_cols: 0,
            header_cols_side: HeaderSide::Left,
            stroke_order: StrokeOrder::BestJoins,
            caption_position: CaptionPosition::After,
            fit_to_frame: false,
        }
    }
}
