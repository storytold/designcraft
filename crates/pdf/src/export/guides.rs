//! Guides and the baseline grid drawn over a page, as the canvas shows them ([`crate::PrintedGuides`]).

use designcraft_doc::{Guide, Orientation};
use designcraft_geom::Point;

use super::common::{device, to_path};
use super::*;
use crate::PrintedGuides;

/// The weight of every line, in points on the sheet.
const WEIGHT: f32 = 0.25;

/// A line over a page, in spread space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuideLine {
    pub from: Point,
    pub to: Point,
    pub color: [u8; 3],
    /// A liquid guide.
    pub dashed: bool,
}

/// The lines `which` asks for on page `pi` of spread `si`, back to front: the baseline grid, the margins and columns, then
/// the ruler guides. Every line is inside the page; a guide that misses it has none. A spread guide crosses every page of its
/// spread, whichever page keeps it.
pub fn page_guide_lines(doc: &Document, si: usize, pi: usize, which: PrintedGuides) -> Vec<GuideLine> {
    let Some(spread) = doc.spreads.get(si) else { return Vec::new() };
    let Some(page) = spread.pages.get(pi) else { return Vec::new() };
    let area = page.bounds();
    let mut out = Vec::new();
    let mut add = |vertical: bool, at: f64, (from, to): (f64, f64), color: [u8; 3], dashed: bool| {
        let (from, to) = if vertical { (Point::new(at, from), Point::new(at, to)) } else { (Point::new(from, at), Point::new(to, at)) };
        // False for a position that is no number, too.
        let on_page = if vertical { (area.x0..=area.x1).contains(&at) } else { (area.y0..=area.y1).contains(&at) };
        if on_page {
            out.push(GuideLine { from, to, color, dashed });
        }
    };
    if which.baseline_grid {
        let grid = &doc.settings.baseline_grid;
        for y in grid.lines(page) {
            add(false, area.y0 + y, (area.x0, area.x1), grid.color, false);
        }
    }
    if !which.rulers {
        return out;
    }
    let (margins, color) = (page.margin_rect().intersect(area), doc.settings.margin_color);
    for x in [margins.x0, margins.x1] {
        add(true, x, (margins.y0, margins.y1), color, false);
    }
    for y in [margins.y0, margins.y1] {
        add(false, y, (margins.x0, margins.x1), color, false);
    }
    let columns = page.column_rects();
    for pair in columns.windows(2) {
        for x in [pair[0].x1, pair[1].x0] {
            add(true, x, (margins.y0, margins.y1), doc.settings.column_color, false);
        }
    }
    for (i, holder) in spread.pages.iter().enumerate() {
        // A parent page shows no guides of the parent it is based on, laid out for print or not.
        let inherited: Vec<Guide> = if doc.is_laid_parent(si) { Vec::new() } else { doc.parent_guides(holder).collect() };
        for guide in holder.guides.iter().chain(&inherited).filter(|g| (i == pi || g.spread) && g.visible_in(doc)) {
            let vertical = guide.orientation == Orientation::Vertical;
            let span = if vertical { (area.y0, area.y1) } else { (area.x0, area.x1) };
            add(vertical, guide.position, span, designcraft_doc::RULER_GUIDE_COLOR, guide.liquid);
        }
    }
    out
}

impl Exporter<'_> {
    /// Draws the guides the export asks for on page `pi` of spread `si`, which goes on its sheet at `scale`; the lines keep
    /// their weight there.
    pub(super) fn guides(&mut self, s: &mut Surface, si: usize, pi: usize, scale: f64) {
        let lines = page_guide_lines(self.doc, si, pi, self.opts.guides);
        let Some(page) = self.doc.spreads.get(si).and_then(|sp| sp.pages.get(pi)).filter(|_| !lines.is_empty()) else { return };
        let Some(clip) = to_path(&page.bounds().to_path(0.1)) else { return };
        s.push_clip_path(&clip, &FillRule::NonZero);
        s.set_fill(None);
        let on_sheet = |points: f32| points / scale as f32;
        for line in lines {
            let mut path = BezPath::new();
            path.move_to(line.from);
            path.line_to(line.to);
            let Some(path) = to_path(&path) else { continue };
            let [r, g, b] = line.color.map(|c| f32::from(c) / 255.0);
            let color = device(&Color::rgb(r, g, b), self.color_out());
            let dash = line.dashed.then(|| StrokeDash { array: vec![on_sheet(6.0), on_sheet(3.0)], offset: 0.0 });
            s.set_stroke(Some(Stroke { paint: color.into(), width: on_sheet(WEIGHT), dash, ..Default::default() }));
            s.draw_path(&path);
        }
        s.set_stroke(None);
        s.pop();
    }
}
