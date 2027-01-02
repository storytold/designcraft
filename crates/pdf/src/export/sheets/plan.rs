//! The sheets of paper a print job's pages go on: paper, orientation, scale, position, tiles and thumbnails.
//!
//! [`plan_sheets`] is arithmetic only. What it returns is drawn by [`export_sheets`](super::export_sheets) and listed by
//! `file.printLayout`, so both agree. Points, top-left origin, y down.

use designcraft_geom::{Affine, Point, Rect, Vec2};

use super::poster::{PosterError, PosterGrid};
use super::{TOLERANCE, place_on_paper};

/// The longest side of a sheet, the most a PDF page may have.
pub const MAX_SHEET_SIDE: f64 = 14_400.0;
/// The most sheets one page is tiled onto.
pub const MAX_TILES: usize = 1024;
/// The most sheets a job with tiles may have.
pub const MAX_SHEETS: usize = 10_240;
/// How many thumbnails a sheet may hold.
pub const THUMBNAIL_COUNTS: [u8; 8] = [2, 4, 6, 9, 12, 16, 20, 25];
/// The space between two thumbnails.
const GUTTER: f64 = 12.0;

/// One page of the job's PDF, in points from its top left corner.
#[derive(Clone, Debug, PartialEq)]
pub struct PageBox {
    /// The MediaBox's width and height.
    pub size: [f64; 2],
    /// The TrimBox, before the page is turned over.
    pub trim: Rect,
    /// What must not be cut off, the bleed or the marks, before the page is turned over.
    pub printed: Rect,
    /// The page is turned over left to right, top to bottom.
    pub flip: [bool; 2],
    /// Where a manual tile starts, from the trim's top left corner.
    pub zero: [f64; 2],
}

impl PageBox {
    /// From the page as laid out to the page as its PDF shows it, turned over within its box.
    pub fn turned_over(&self) -> Affine {
        let side = |axis: usize| if self.flip[axis] { (-1.0, self.size[axis]) } else { (1.0, 0.0) };
        let ((a, e), (d, f)) = (side(0), side(1));
        Affine::new([a, 0.0, 0.0, d, e, f])
    }
}

/// The paper of a job.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Paper {
    /// Each page has paper of its own size.
    #[default]
    Page,
    /// Paper of this width and height, as the printer names it.
    Size([f64; 2]),
    Custom(CustomPaper),
}

/// A paper size of the user's own. `None`: the size that holds the largest page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CustomPaper {
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// The strip left blank along the left edge: the page stands in the area right of it.
    pub offset: f64,
    /// Blank paper fed after each page, added to the height.
    pub gap: f64,
    /// The sheet and what is on it are turned a quarter clockwise.
    pub transverse: bool,
}

/// Which way the sheet stands. The content is never turned a quarter by it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orient {
    /// As the job's first page; paper of the user's own size stays as given.
    #[default]
    Auto,
    Portrait,
    Landscape,
    /// Upside down.
    ReversePortrait,
    ReverseLandscape,
}

impl Orient {
    fn landscape(self) -> Option<bool> {
        match self {
            Self::Auto => None,
            Self::Portrait | Self::ReversePortrait => Some(false),
            Self::Landscape | Self::ReverseLandscape => Some(true),
        }
    }

    fn reversed(self) -> bool {
        matches!(self, Self::ReversePortrait | Self::ReverseLandscape)
    }
}

/// Where a page stands on its sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Position {
    #[default]
    Center,
    /// In the corner of the area that prints.
    TopLeft,
    /// Centred between the sides, at the top.
    CenterHorizontally,
    /// Centred between top and bottom, at the left.
    CenterVertically,
}

/// How large the pages print.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ScaleMode {
    /// Shrunk to the area that prints, never enlarged.
    #[default]
    Fit,
    Percent {
        width: f64,
        height: f64,
    },
}

/// How a page larger than its sheet is spread over several. `overlap` is what neighbouring sheets share at least.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tile {
    #[default]
    Off,
    /// From the page's top left corner; the last sheets are filled only in part.
    Auto { overlap: f64 },
    /// The same number of sheets, sharing more, so that the last ones end at the page's edges.
    Justified { overlap: f64 },
    /// One sheet, which starts at [`PageBox::zero`].
    Manual,
}

/// How a job's pages go on paper.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetSetup {
    pub paper: Paper,
    pub orientation: Orient,
    /// Not used by fitted pages, tiles and thumbnails.
    pub position: Position,
    pub scale: ScaleMode,
    /// Only with [`ScaleMode::Percent`].
    pub tile: Tile,
    /// How many pages each sheet shows in small, one of [`THUMBNAIL_COUNTS`]. `scale` and `tile` are not used then.
    pub thumbnails: Option<u8>,
    /// The edges the printer can't print on: left, top, right, bottom. Those of the paper as it is named, and for a custom
    /// size those of the sheet as it is sent. Ones that leave nothing of the paper are not used.
    pub margins: [f64; 4],
    /// An automatic side of a custom size holds the page alone, and `margins` are taken from it.
    pub tight: bool,
    /// Thumbnails run from right to left.
    pub right_to_left: bool,
}

/// A page, or the part of it, on a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// The page's index in the PDF.
    pub page: usize,
    /// From the page to the sheet.
    pub matrix: Affine,
    /// The part of the sheet it may show in.
    pub clip: Rect,
    /// The column and row of a tile, from 0.
    pub tile: Option<(usize, usize)>,
    /// The line around a thumbnail.
    pub outline: Option<Rect>,
}

/// One sheet of paper.
#[derive(Clone, Debug, PartialEq)]
pub struct PaperSheet {
    pub size: [f64; 2],
    /// The area that prints.
    pub area: Rect,
    pub cells: Vec<Cell>,
    /// The columns and rows of the tiles this sheet is one of. The sheets of one page follow each other, along each row and
    /// then down.
    pub grid: Option<(usize, usize)>,
}

/// The sheets of a job, in the order they print.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetPlan {
    pub sheets: Vec<PaperSheet>,
    /// What the user should know, each text once.
    pub warnings: Vec<String>,
    /// The smallest and largest scale of pages shrunk to fit, 1 for a page at its own size.
    pub fit: Option<(f64, f64)>,
}

impl SheetPlan {
    fn warn(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !self.warnings.contains(&text) {
            self.warnings.push(text);
        }
    }
}

/// Why a job has no sheets.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SheetError {
    #[error("`tile.overlap` must be less than half the shorter side of the tile")]
    Overlap,
    #[error("tiling would need {0:.0} sheets; the limit is {max}", max = MAX_TILES)]
    Tiles(f64),
    #[error("tiling would need more than {max} sheets for this job; print fewer pages", max = MAX_SHEETS)]
    Sheets,
    #[error("the sheet would be {0:.0} × {1:.0} pt; a side is at most {max} pt", max = MAX_SHEET_SIDE)]
    Size(f64, f64),
    #[error("the paper is too small for {0} thumbnails")]
    Thumbnails(u8),
    #[error("`paper.offset` leaves no room for the page on the paper")]
    Offset,
    #[error("a page has no size")]
    Page,
}

/// The sheets `pages`, the pages of one job in print order, go on.
pub fn plan_sheets(pages: &[PageBox], setup: &SheetSetup) -> Result<SheetPlan, SheetError> {
    let Some(first) = pages.first() else { return Ok(SheetPlan::default()) };
    if pages.iter().flat_map(|page| page.size).any(|side| !side.is_finite() || side <= 0.0) {
        return Err(SheetError::Page);
    }
    let largest = [0, 1].map(|axis| pages.iter().map(|page| page.size[axis]).fold(0.0, f64::max));
    let planner = Planner { pages, setup, first, largest };
    match setup.thumbnails {
        Some(per_sheet) => planner.thumbnails(per_sheet),
        None => planner.pages(),
    }
}

struct Planner<'a> {
    pages: &'a [PageBox],
    setup: &'a SheetSetup,
    first: &'a PageBox,
    /// The width of the widest page and the height of the tallest.
    largest: [f64; 2],
}

/// A sheet as it is read, before it is turned for the printer.
struct Frame {
    /// Without the gap.
    size: [f64; 2],
    /// The area that prints.
    area: Rect,
    offset: f64,
    gap: f64,
    /// Upside down for the printer.
    half: bool,
    /// Turned a quarter clockwise for the printer, after `half`.
    quarter: bool,
}

impl Frame {
    /// The area pages, tiles and thumbnails stand in: what prints, right of the offset.
    fn content_area(&self) -> Rect {
        Rect { x0: self.area.x0 + self.offset, ..self.area }
    }

    fn finish(&self, cells: Vec<Cell>, grid: Option<(usize, usize)>) -> PaperSheet {
        let [w, h] = self.size;
        let mut turn = if self.half { Affine::new([-1.0, 0.0, 0.0, -1.0, w, h]) } else { Affine::IDENTITY };
        let mut size = [w, h + self.gap];
        if self.quarter {
            turn = Affine::new([0.0, 1.0, -1.0, 0.0, h, 0.0]) * turn;
            size = [h + self.gap, w];
        }
        let rect = |r: Rect| turn.transform_rect_bbox(r);
        let cells = cells.into_iter().map(|cell| Cell { matrix: turn * cell.matrix, clip: rect(cell.clip), outline: cell.outline.map(rect), ..cell });
        PaperSheet { size, area: rect(self.area), cells: cells.collect(), grid }
    }

    /// Which sides of `printed` (on this sheet) are cut off, in words.
    fn cut_sides(&self, printed: Rect) -> Option<String> {
        let area = self.content_area();
        let sides = [
            ("left", printed.x0 < area.x0 - TOLERANCE),
            ("right", printed.x1 > area.x1 + TOLERANCE),
            ("top", printed.y0 < area.y0 - TOLERANCE),
            ("bottom", printed.y1 > area.y1 + TOLERANCE),
        ];
        let cut: Vec<&str> = sides.into_iter().filter_map(|(side, cut)| cut.then_some(side)).collect();
        let named = match cut.as_slice() {
            [] => return None,
            [one] => format!("the {one} side is cut off"),
            [some @ .., last] => format!("the {} and {last} sides are cut off", some.join(", ")),
        };
        let wide = printed.width() > area.width() + TOLERANCE;
        let tall = printed.height() > area.height() + TOLERANCE;
        Some(match (wide, tall) {
            (true, true) => format!("the page is larger than the sheet; {named}"),
            (true, false) => format!("the page is wider than the sheet; {named}"),
            (false, true) => format!("the page is taller than the sheet; {named}"),
            (false, false) => format!("the page runs off the sheet; {named}"),
        })
    }
}

impl Planner<'_> {
    fn scale(&self) -> Option<[f64; 2]> {
        match self.setup.scale {
            ScaleMode::Fit => None,
            ScaleMode::Percent { width, height } => Some([width / 100.0, height / 100.0]),
        }
    }

    /// The sheet of `page`; `landscape` overrides which way it stands.
    fn frame(&self, page: &PageBox, landscape: Option<bool>) -> Result<Frame, SheetError> {
        let mut margins = self.setup.margins.map(|edge| if edge.is_finite() { edge.max(0.0) } else { 0.0 });
        let [x, y] = if self.setup.thumbnails.is_none() { self.scale().unwrap_or([1.0; 2]) } else { [1.0; 2] };
        let (paper, custom) = match &self.setup.paper {
            Paper::Page => ([page.size[0] * x, page.size[1] * y], None),
            Paper::Size(size) => (*size, None),
            Paper::Custom(custom) => {
                margins = edges_as_read(margins, custom);
                let [left, top, right, bottom] = if self.setup.tight { [0.0; 4] } else { margins };
                let width = custom.width.unwrap_or(self.largest[0] * x + custom.offset + left + right);
                let height = custom.height.unwrap_or(self.largest[1] * y + top + bottom);
                ([width, height], Some(custom))
            }
        };
        let auto = || matches!(self.setup.paper, Paper::Size(_)).then(|| wide(self.first));
        let landscape = landscape.or(self.setup.orientation.landscape()).or_else(auto);
        let (short, long) = (paper[0].min(paper[1]), paper[0].max(paper[1]));
        let size = match landscape {
            Some(true) => [long, short],
            Some(false) => [short, long],
            None => paper,
        };
        // A sheet of a custom size is the paper itself, however it stands.
        let mut edges = if size == paper || custom.is_some() { margins } else { turned_margins(margins, size[0] > size[1]) };
        let half = self.setup.orientation.reversed();
        if half {
            let [left, top, right, bottom] = edges;
            edges = [right, bottom, left, top];
        }
        let whole = Rect::new(0.0, 0.0, size[0], size[1]);
        let area = Rect::new(edges[0], edges[1], size[0] - edges[2], size[1] - edges[3]);
        let area = if area.x1 > area.x0 && area.y1 > area.y0 { area } else { whole };
        let (offset, gap, quarter) = custom.map_or((0.0, 0.0, false), |custom| (custom.offset, custom.gap, custom.transverse));
        if !matches!(self.setup.paper, Paper::Size(_)) && (size[0].max(size[1] + gap) > MAX_SHEET_SIDE || size[0].min(size[1]) <= 0.0) {
            return Err(SheetError::Size(size[0], size[1] + gap));
        }
        if offset > 0.0 && area.width() - offset <= TOLERANCE {
            return Err(SheetError::Offset);
        }
        Ok(Frame { size, area, offset, gap, half, quarter })
    }

    /// A sheet for each page, or several for a tiled one.
    fn pages(&self) -> Result<SheetPlan, SheetError> {
        let mut plan = SheetPlan::default();
        if matches!(self.setup.paper, Paper::Size(_))
            && self.setup.orientation == Orient::Auto
            && self.pages.iter().any(|page| wide(page) != wide(self.first))
        {
            plan.warn("the pages differ in orientation; the first one decides how the sheets stand");
        }
        for (index, page) in self.pages.iter().enumerate() {
            let frame = self.frame(page, None)?;
            match self.scale() {
                None => {
                    let sheet = self.fitted(&frame, index, page, &mut plan);
                    plan.sheets.push(sheet);
                }
                Some(scale) => {
                    if !self.tiles(&frame, index, page, scale, &mut plan)? {
                        let sheet = self.placed(&frame, index, page, scale, &mut plan);
                        plan.sheets.push(sheet);
                    }
                }
            }
        }
        Ok(plan)
    }

    /// `page` shrunk to the area it stands in, in its middle.
    fn fitted(&self, frame: &Frame, index: usize, page: &PageBox, plan: &mut SheetPlan) -> PaperSheet {
        let area = frame.content_area();
        let placed = place_on_paper((page.size[0], page.size[1]), Some((area.width(), area.height())), true);
        let (least, most) = plan.fit.unwrap_or((placed.scale, placed.scale));
        plan.fit = Some((least.min(placed.scale), most.max(placed.scale)));
        match self.setup.orientation.landscape() {
            Some(true) if !wide(page) && page.size[1] > area.height() + TOLERANCE => {
                plan.warn("the page is taller than the landscape sheet; it is fitted");
            }
            Some(false) if wide(page) && page.size[0] > area.width() + TOLERANCE => {
                plan.warn("the page is wider than the portrait sheet; it is fitted");
            }
            _ => {}
        }
        let at = area.origin().to_vec2() + placed.at;
        single(frame, index, page, Affine::translate(at) * Affine::scale(placed.scale), plan)
    }

    /// `page` at its scale and position, cut at the area pages stand in.
    fn placed(&self, frame: &Frame, index: usize, page: &PageBox, [x, y]: [f64; 2], plan: &mut SheetPlan) -> PaperSheet {
        let area = frame.content_area();
        let content = [page.size[0] * x, page.size[1] * y];
        let tiled = self.setup.tile != Tile::Off;
        // In the middle of the paper, as a printer centres a page. A size of the user's own was made for what is on it, and
        // beside tiled pages one that fits stands where none of it is cut.
        let of_area = tiled || matches!(self.setup.paper, Paper::Custom(_));
        let middle = if of_area { area.center() } else { Point::new(frame.size[0] / 2.0, frame.size[1] / 2.0) };
        let (centred_x, centred_y) = (middle.x - content[0] / 2.0, middle.y - content[1] / 2.0);
        let at = match if tiled { Position::Center } else { self.setup.position } {
            Position::Center => [centred_x, centred_y],
            Position::TopLeft => [area.x0, area.y0],
            Position::CenterHorizontally => [centred_x, area.y0],
            Position::CenterVertically => [area.x0, centred_y],
        };
        let at = Affine::translate((at[0], at[1]));
        single(frame, index, page, at * Affine::scale_non_uniform(x, y), plan)
    }

    /// Adds the tiles of `page` to `plan`; false when it isn't tiled, as it fits on the sheet.
    fn tiles(&self, frame: &Frame, index: usize, page: &PageBox, [x, y]: [f64; 2], plan: &mut SheetPlan) -> Result<bool, SheetError> {
        let (area, content) = (frame.content_area(), [page.size[0] * x, page.size[1] * y]);
        let tile = [area.width(), area.height()];
        let (overlap, justified) = match self.setup.tile {
            Tile::Off => return Ok(false),
            Tile::Auto { overlap } => (overlap, false),
            Tile::Justified { overlap } => (overlap, true),
            Tile::Manual => (0.0, false),
        };
        // Refused also where no page needs tiles, so the answer doesn't depend on the pages.
        if !overlap.is_finite() || overlap < 0.0 || overlap * 2.0 >= tile[0].min(tile[1]) {
            return Err(SheetError::Overlap);
        }
        if content[0] <= tile[0] + TOLERANCE && content[1] <= tile[1] + TOLERANCE {
            return Ok(false);
        }
        let cell = |start: [f64; 2], at: (usize, usize)| Cell {
            page: index,
            matrix: Affine::translate((area.x0 - start[0], area.y0 - start[1])) * Affine::scale_non_uniform(x, y),
            clip: area,
            tile: Some(at),
            outline: None,
        };
        if self.setup.tile == Tile::Manual {
            let start = manual_start(page, [x, y], tile);
            let printed = page.turned_over().transform_rect_bbox(page.printed);
            let printed = Rect::new(printed.x0 * x, printed.y0 * y, printed.x1 * x, printed.y1 * y);
            let shown = printed.intersect(Rect::new(start[0], start[1], start[0] + tile[0], start[1] + tile[1]));
            if shown.width() <= TOLERANCE || shown.height() <= TOLERANCE {
                plan.warn("the tile at the zero point is outside the page");
            } else if starts_outside(page) {
                plan.warn("the tile at the zero point starts outside the page");
            }
            plan.sheets.push(frame.finish(vec![cell(start, (0, 0))], Some((1, 1))));
            return Ok(true);
        }
        // A side a rounding error longer than the tile is as long as the tile.
        let extent = [0, 1].map(|axis| if content[axis] <= tile[axis] + TOLERANCE { content[axis].min(tile[axis]) } else { content[axis] });
        let grid =
            if justified { PosterGrid::justified(extent, tile, overlap, MAX_TILES) } else { PosterGrid::new(extent, tile, overlap, None, MAX_TILES) };
        let grid = grid.map_err(|why| match why {
            PosterError::Geometry => SheetError::Page,
            PosterError::Overlap => SheetError::Overlap,
            PosterError::SheetLimit => {
                SheetError::Tiles((0..2).map(|axis| ((extent[axis] - overlap) / (tile[axis] - overlap)).ceil().max(1.0)).product())
            }
        })?;
        let (columns, rows) = (grid.columns, grid.rows);
        if plan.sheets.len() + columns * rows > MAX_SHEETS {
            return Err(SheetError::Sheets);
        }
        for row in 0..rows {
            for column in 0..columns {
                plan.sheets.push(frame.finish(vec![cell(grid.offset(column, row), (column, row))], Some((columns, rows))));
            }
        }
        Ok(true)
    }

    /// Several pages on each sheet, in the grid and on the sheet standing the way that shows them largest.
    fn thumbnails(&self, per_sheet: u8) -> Result<SheetPlan, SheetError> {
        let stands = match (&self.setup.paper, self.setup.orientation.landscape()) {
            (_, Some(landscape)) => vec![Some(landscape)],
            (Paper::Custom(_), None) => vec![None],
            (Paper::Page | Paper::Size(_), None) => vec![Some(wide(self.first)), Some(!wide(self.first))],
        };
        let mut best: Option<(f64, Frame, (usize, usize), [f64; 2])> = None;
        for landscape in stands {
            for (columns, rows) in grids(per_sheet) {
                let frame = self.frame(self.first, landscape)?;
                let side = |length: f64, count: usize| (length - GUTTER * (count - 1) as f64) / count as f64;
                let cell = [side(frame.content_area().width(), columns), side(frame.content_area().height(), rows)];
                if cell[0] <= 0.0 || cell[1] <= 0.0 {
                    continue;
                }
                // The page that comes out smallest decides.
                let scale = self.pages.iter().map(|page| fit(page.size, cell)).fold(1.0, f64::min);
                if best.as_ref().is_none_or(|(before, ..)| scale > before + 1e-9) {
                    best = Some((scale, frame, (columns, rows), cell));
                }
            }
        }
        let Some((_, frame, (columns, _), cell)) = best else { return Err(SheetError::Thumbnails(per_sheet)) };
        let mut plan = SheetPlan::default();
        let area = frame.content_area();
        let pages: Vec<(usize, &PageBox)> = self.pages.iter().enumerate().collect();
        for on_sheet in pages.chunks(usize::from(per_sheet.max(1))) {
            let cells = on_sheet.iter().enumerate().map(|(at, (index, page))| {
                let (column, row) = (at % columns, at / columns);
                let column = if self.setup.right_to_left { columns - 1 - column } else { column };
                let corner = Vec2::new(area.x0 + column as f64 * (cell[0] + GUTTER), area.y0 + row as f64 * (cell[1] + GUTTER));
                let scale = fit(page.size, cell);
                let size = [page.size[0] * scale, page.size[1] * scale];
                let at = corner + Vec2::new((cell[0] - size[0]) / 2.0, (cell[1] - size[1]) / 2.0);
                let shown = Rect::from_origin_size(at.to_point(), (size[0], size[1]));
                Cell { page: *index, matrix: Affine::translate(at) * Affine::scale(scale), clip: shown, tile: None, outline: Some(shown) }
            });
            plan.sheets.push(frame.finish(cells.collect(), None));
        }
        Ok(plan)
    }
}

/// The sheet with `page` alone on it, and a warning for what of it is cut off.
fn single(frame: &Frame, index: usize, page: &PageBox, matrix: Affine, plan: &mut SheetPlan) -> PaperSheet {
    let printed = (matrix * page.turned_over()).transform_rect_bbox(page.printed);
    if let Some(cut) = frame.cut_sides(printed) {
        plan.warn(cut);
    }
    frame.finish(vec![Cell { page: index, matrix, clip: frame.content_area(), tile: None, outline: None }], None)
}

/// Whether the page is wider than tall.
fn wide(page: &PageBox) -> bool {
    page.size[0] > page.size[1] + TOLERANCE
}

/// The scale that shrinks `size` into `cell`; 1 when it fits.
fn fit(size: [f64; 2], cell: [f64; 2]) -> f64 {
    (cell[0] / size[0]).min(cell[1] / size[1]).min(1.0)
}

/// The columns and rows `count` thumbnails stand in: as square as they come, both ways round, more columns first.
fn grids(count: u8) -> Vec<(usize, usize)> {
    let count = usize::from(count.max(1));
    let short = (1..=count).take_while(|side| side * side <= count).filter(|side| count.is_multiple_of(*side)).last().unwrap_or(1);
    let long = count / short;
    if short == long { vec![(short, long)] } else { vec![(long, short), (short, long)] }
}

/// The margins (left, top, right, bottom) of a sheet that lies a quarter turned on paper with the margins given. A landscape
/// sheet lies anticlockwise on portrait paper, a portrait one clockwise on landscape paper, as craft-print turns them.
pub fn turned_margins([left, top, right, bottom]: [f64; 4], landscape: bool) -> [f64; 4] {
    if landscape { [bottom, left, top, right] } else { [top, right, bottom, left] }
}

/// The margins (left, top, right, bottom) of a sheet of `custom` as it is sent, as the edges of what is on it, before the sheet
/// is turned for a transverse size. The gap takes what the printer leaves of the end it lies at.
fn edges_as_read([left, top, right, bottom]: [f64; 4], custom: &CustomPaper) -> [f64; 4] {
    let beside_gap = |edge: f64| (edge - custom.gap).max(0.0);
    if custom.transverse { [top, beside_gap(right), bottom, left] } else { [left, top, right, beside_gap(bottom)] }
}

/// Where the tile at the zero point starts on the scaled page. A page turned over shows the part it would show otherwise,
/// turned over.
fn manual_start(page: &PageBox, scale: [f64; 2], tile: [f64; 2]) -> [f64; 2] {
    let corner = [page.trim.x0, page.trim.y0];
    [0, 1].map(|axis| {
        let start = (corner[axis] + page.zero[axis]) * scale[axis];
        if page.flip[axis] { page.size[axis] * scale[axis] - start - tile[axis] } else { start }
    })
}

/// Whether the zero point is left of or above the page.
fn starts_outside(page: &PageBox) -> bool {
    page.trim.x0 + page.zero[0] < -TOLERANCE || page.trim.y0 + page.zero[1] < -TOLERANCE
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
