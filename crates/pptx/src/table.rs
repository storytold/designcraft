//! Table fragments as native PowerPoint tables: the grid from the cells' edges, merged cells as
//! spans, fills, edges as cell borders, and each cell's composed text.

use designcraft_compose::{FrameText, PlacedCell, StrokeSeg, TableFrag};
use designcraft_doc::StrokeType;
use designcraft_geom::Affine;

use crate::slide::{Exporter, box_of};

/// Sorted distinct values (within 0.25 pt).
fn edges(mut v: Vec<f64>) -> Vec<f64> {
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| (*a - *b).abs() < 0.25);
    v
}

/// The grid line nearest `x` (the first of two equally near).
fn index(edges: &[f64], x: f64) -> usize {
    if !x.is_finite() {
        return edges.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map_or(0, |(i, _)| i);
    }
    // `edges` is sorted: the nearest is one of the two around `x`.
    let at = edges.partition_point(|e| *e < x);
    match (at.checked_sub(1).and_then(|i| edges.get(i)), edges.get(at)) {
        (Some(lo), Some(hi)) if x - lo > hi - x => at,
        (Some(_), _) => at - 1,
        _ => at.min(edges.len().saturating_sub(1)),
    }
}

pub fn tables(ex: &mut Exporter, ft: &FrameText, m: Affine, k: f64, opacity: f32) {
    for t in &ft.tables {
        table(ex, t, m, k, opacity);
    }
}

/// The tolerance (pt) within which a segment lies on a line.
const ON_LINE: f64 = 0.75;

/// One orientation's segments, by the line they lie on and the interval they cover.
#[derive(Default)]
struct Lines {
    /// Per line bucket (`floor(line / ON_LINE)`): the segments on it.
    buckets: std::collections::HashMap<i64, Bucket>,
}

/// The segments of one line bucket as an implicit interval tree: the entries sorted by interval
/// start, the node of a range its middle entry, so a lookup skips every subtree whose intervals
/// all end before the side starts (`reach`) or all start after it ends (the sort order). A long
/// segment beside many short ones then costs the sides it doesn't touch nothing.
struct Bucket {
    /// (interval start, interval end, segment index), sorted by start.
    entries: Vec<(f64, f64, usize)>,
    /// The largest interval end in the subtree whose node is the entry at the same index.
    reach: Vec<f64>,
}

impl Bucket {
    fn build(entries: Vec<(f64, f64, usize)>) -> Self {
        // The largest end in `lo..hi`, written into `reach` at the range's node.
        fn fill(entries: &[(f64, f64, usize)], reach: &mut [f64], lo: usize, hi: usize) -> f64 {
            if lo >= hi {
                return f64::NEG_INFINITY;
            }
            let mid = lo + (hi - lo) / 2;
            let most = entries.get(mid).map_or(f64::NEG_INFINITY, |e| e.1).max(fill(entries, reach, lo, mid)).max(fill(entries, reach, mid + 1, hi));
            if let Some(slot) = reach.get_mut(mid) {
                *slot = most;
            }
            most
        }
        let mut reach = vec![f64::NEG_INFINITY; entries.len()];
        fill(&entries, &mut reach, 0, entries.len());
        Bucket { entries, reach }
    }

    /// Pushes onto `out` the segment indices of the entries that start before `hi` and end after `lo`.
    fn near(&self, lo: f64, hi: f64, out: &mut Vec<usize>) {
        let mut ranges = vec![(0, self.entries.len())];
        while let Some((l, h)) = ranges.pop() {
            if l >= h {
                continue;
            }
            let mid = l + (h - l) / 2;
            let (Some(&(start, end, i)), Some(&reach)) = (self.entries.get(mid), self.reach.get(mid)) else { continue };
            // Every interval of this subtree is over before `lo`.
            if reach <= lo {
                continue;
            }
            ranges.push((l, mid));
            // The entries from the node on start at or after it: none of them overlaps once it starts past `hi`.
            if start < hi {
                if end > lo {
                    out.push(i);
                }
                ranges.push((mid + 1, h));
            }
        }
    }
}

impl Lines {
    fn build(mut entries: Vec<(i64, f64, f64, usize)>) -> Self {
        entries.sort_by(|p, q| p.0.cmp(&q.0).then(p.1.total_cmp(&q.1)));
        let mut lists: std::collections::HashMap<i64, Vec<(f64, f64, usize)>> = std::collections::HashMap::new();
        for (bucket, lo, hi, i) in entries {
            lists.entry(bucket).or_default().push((lo, hi, i));
        }
        Lines { buckets: lists.into_iter().map(|(bucket, list)| (bucket, Bucket::build(list))).collect() }
    }

    /// The segments that can lie on `line` and overlap `lo..hi`, in no particular order.
    fn near(&self, line: f64, lo: f64, hi: f64) -> Vec<usize> {
        let bucket = (line / ON_LINE).floor() as i64;
        let mut out = Vec::new();
        for b in bucket.saturating_sub(1)..=bucket.saturating_add(1) {
            if let Some(list) = self.buckets.get(&b) {
                list.near(lo, hi, &mut out);
            }
        }
        out
    }
}

/// A table's stroke segments by the line they lie on and the interval they cover, so the sides of
/// each cell don't search them all (cost per side ~ the segments that can touch it).
struct EdgeIndex<'a> {
    strokes: &'a [StrokeSeg],
    vertical: Lines,
    horizontal: Lines,
}

impl<'a> EdgeIndex<'a> {
    fn new(strokes: &'a [StrokeSeg]) -> Self {
        let (mut v, mut h) = (Vec::new(), Vec::new());
        for (i, s) in strokes.iter().enumerate() {
            let (ylo, yhi) = (s.a.y.min(s.b.y), s.a.y.max(s.b.y));
            let (xlo, xhi) = (s.a.x.min(s.b.x), s.a.x.max(s.b.x));
            if s.a.x.is_finite() && !ylo.is_nan() && !yhi.is_nan() {
                v.push(((s.a.x / ON_LINE).floor() as i64, ylo, yhi, i));
            }
            if s.a.y.is_finite() && !xlo.is_nan() && !xhi.is_nan() {
                h.push(((s.a.y / ON_LINE).floor() as i64, xlo, xhi, i));
            }
        }
        EdgeIndex { strokes, vertical: Lines::build(v), horizontal: Lines::build(h) }
    }

    /// The stroke along one side of a cell (`a`-`b`), if the segments on that line cover most of it
    /// (a merged cell's side is drawn in pieces, one per grid cell).
    fn stroke(&self, a: (f64, f64), b: (f64, f64)) -> Option<&'a StrokeSeg> {
        let vertical = (a.0 - b.0).abs() < 0.25;
        let (lo, hi) = if vertical { (a.1, b.1) } else { (a.0, b.0) };
        let (lines, line) = if vertical { (&self.vertical, a.0) } else { (&self.horizontal, a.1) };
        let mut near = lines.near(line, lo.min(hi), lo.max(hi));
        // Back in the segments' own order: the first one on the line is the one that shows.
        near.sort_unstable();
        near.dedup();
        let mut covered = 0.0;
        let mut first = None;
        for s in near.into_iter().filter_map(|i| self.strokes.get(i)) {
            let (on, s0, s1) = if vertical {
                ((s.a.x - a.0).abs() < ON_LINE && (s.b.x - a.0).abs() < ON_LINE, s.a.y.min(s.b.y), s.a.y.max(s.b.y))
            } else {
                ((s.a.y - a.1).abs() < ON_LINE && (s.b.y - a.1).abs() < ON_LINE, s.a.x.min(s.b.x), s.a.x.max(s.b.x))
            };
            let overlap = s1.min(hi) - s0.max(lo);
            if on && overlap > 0.0 {
                covered += overlap;
                first.get_or_insert(s);
            }
        }
        first.filter(|_| covered > 0.5 * (hi - lo))
    }
}

fn model_border(ex: &Exporter, s: Option<&StrokeSeg>, k: f64, opacity: f32) -> craft_pptx::Line {
    let Some(stroke) = s.filter(|s| s.stroke.weight > 0.0) else { return craft_pptx::Line::none() };
    let Some(color) = ex.model_color(&stroke.stroke.color, stroke.stroke.tint, opacity) else { return craft_pptx::Line::none() };
    let mut line = craft_pptx::Line::solid(color, stroke.stroke.weight * k);
    line.cap = Some(craft_pptx::style::LineCap::Flat);
    // The pattern items use, not the fixed `dash` preset, so a dashed edge matches the PDF.
    let st = &stroke.stroke;
    let kind = ex.doc.stroke_kind(&st.kind);
    line.dash = if let Some(mut pattern) = kind.dashes(st.weight).filter(|p| st.weight > 0.0 && p.len() <= designcraft_doc::MAX_DASH_ENTRIES) {
        if pattern.len() % 2 == 1 {
            pattern.extend(pattern.clone());
        }
        let pairs =
            pattern.chunks(2).filter_map(|pair| pair.first().zip(pair.get(1))).map(|(dash, gap)| (*dash / st.weight, *gap / st.weight)).collect();
        Some(craft_pptx::style::Dash::Custom { pattern: pairs })
    } else if matches!(kind, StrokeType::Dotted) {
        Some(craft_pptx::style::Dash::Preset { name: "sysDot".into() })
    } else {
        None
    };
    line
}

fn model_cell_text(ex: &mut Exporter, c: &PlacedCell, k: f64, opacity: f32) -> (craft_pptx::TextBody, [f64; 4]) {
    let Some(frame) = c.text.frames.first() else {
        let mut text = craft_pptx::TextBody::from_text("");
        if let Some(paragraph) = text.paragraphs.first_mut() {
            paragraph.end_props.lang = Some("en-US".into());
        }
        return (text, [0.0; 4]);
    };
    let segments = crate::text::segments(ex, &c.text, frame, &c.source, &[]);
    let mut all = segments.first().cloned().unwrap_or_default();
    for segment in segments.iter().skip(1) {
        all.lines.extend(segment.lines.iter().cloned());
        all.x1 = all.x1.max(segment.x1);
    }
    if all.lines.is_empty() {
        let mut text = craft_pptx::TextBody::from_text("");
        if let Some(paragraph) = text.paragraphs.first_mut() {
            paragraph.end_props.lang = Some("en-US".into());
        }
        return (text, [0.0; 4]);
    }
    let bounds = crate::text::seg_rect(&all);
    let bounds = c.text_xf().transform_rect_bbox(bounds);
    let margins =
        [(bounds.x0 - c.rect.x0).max(0.0), (bounds.y0 - c.rect.y0).max(0.0), (c.rect.x1 - bounds.x1).max(0.0), (c.rect.y1 - bounds.y1).max(0.0)];
    let mut body = crate::text::model_body(ex, &all, k, opacity, [0.0; 4]);
    body.body = Default::default();
    (body, margins)
}

fn table(ex: &mut Exporter, t: &TableFrag, m: Affine, k: f64, opacity: f32) {
    if t.cells.is_empty() {
        return;
    }
    let Some((xfrm, dm)) = box_of(t.rect, m) else { return };
    if dm.rot.abs() > 0.01 || xfrm.flip_v {
        ex.warn("tables in rotated or flipped frames are exported upright");
    }
    let xs = edges(t.cells.iter().flat_map(|c| [c.rect.x0, c.rect.x1]).collect());
    let ys = edges(t.cells.iter().flat_map(|c| [c.rect.y0, c.rect.y1]).collect());
    if xs.len() < 2 || ys.len() < 2 {
        return;
    }
    let (nc, nr) = (xs.len() - 1, ys.len() - 1);
    // Which placed cell starts at each grid position, and which positions merged cells cover.
    let mut origin: Vec<Option<&PlacedCell>> = vec![None; nc * nr];
    let mut covered: Vec<(bool, bool)> = vec![(false, false); nc * nr];
    let mut span: Vec<(usize, usize)> = vec![(1, 1); nc * nr];
    for c in &t.cells {
        let (c0, c1) = (index(&xs, c.rect.x0), index(&xs, c.rect.x1));
        let (r0, r1) = (index(&ys, c.rect.y0), index(&ys, c.rect.y1));
        if c1 <= c0 || r1 <= r0 {
            continue;
        }
        let Some(slot) = origin.get_mut(r0 * nc + c0) else { continue };
        *slot = Some(c);
        if let Some(sp) = span.get_mut(r0 * nc + c0) {
            *sp = (c1 - c0, r1 - r0);
        }
        for r in r0..r1 {
            for col in c0..c1 {
                if (r, col) != (r0, c0)
                    && let Some(cv) = covered.get_mut(r * nc + col)
                {
                    *cv = (col > c0, r > r0);
                }
            }
        }
    }
    if t.cells.iter().any(|c| c.graphic.is_some()) {
        ex.warn("graphic cells are exported empty");
    }
    if t.cells.iter().any(|c| !c.diagonals.is_empty() && !c.diagonals_in_front) {
        ex.warn("diagonal lines drawn behind cell contents are exported without that drawing order");
    }
    let edges_of = EdgeIndex::new(&t.strokes);
    let id = ex.id();
    let mut model = craft_pptx::table::Table {
        cols: xs.windows(2).map(|w| (w[1] - w[0]) * k).collect(),
        rows: ys
            .windows(2)
            .map(|w| craft_pptx::table::Row { height: (w[1] - w[0]) * k, cells: vec![craft_pptx::table::Cell::default(); nc] })
            .collect(),
        style: String::new(),
        first_row: false,
        first_col: false,
        last_row: false,
        last_col: false,
        band_row: false,
        band_col: false,
        ..Default::default()
    };
    for row in 0..nr {
        for col in 0..nc {
            let at = row * nc + col;
            let Some(cell) = model.rows.get_mut(row).and_then(|r| r.cells.get_mut(col)) else { continue };
            let (horizontal, vertical) = covered.get(at).copied().unwrap_or((false, false));
            if horizontal || vertical {
                cell.h_merge = horizontal;
                cell.v_merge = vertical;
                continue;
            }
            let (grid_span, row_span) = span.get(at).copied().unwrap_or((1, 1));
            cell.grid_span = u32::try_from(grid_span).unwrap_or(u32::MAX);
            cell.row_span = u32::try_from(row_span).unwrap_or(u32::MAX);
            let Some(placed) = origin.get(at).copied().flatten() else {
                cell.fill = Some(craft_pptx::Fill::None);
                cell.margins = Some([0.0; 4]);
                continue;
            };
            let (text, [left, top, right, bottom]) = model_cell_text(ex, placed, k, opacity);
            cell.text = text;
            cell.margins = Some([left * k, right * k, top * k, bottom * k]);
            // Text turned a quarter keeps its turn; PowerPoint has no upside-down cell text.
            cell.vertical = match placed.rotation {
                90 => Some(craft_pptx::text::TextDir::Vertical),
                270 => Some(craft_pptx::text::TextDir::Vertical270),
                _ => None,
            };
            if placed.rotation == 180 {
                ex.warn("table cell text turned 180° is exported horizontally");
            }
            cell.fill = Some(
                placed
                    .fill
                    .as_ref()
                    .and_then(|(swatch, tint)| ex.model_color(swatch, *tint, opacity))
                    .map_or(craft_pptx::Fill::None, craft_pptx::Fill::solid),
            );
            let bounds = placed.rect;
            let edge = |side: char| {
                let (a, b) = match side {
                    'L' => ((bounds.x0, bounds.y0), (bounds.x0, bounds.y1)),
                    'R' => ((bounds.x1, bounds.y0), (bounds.x1, bounds.y1)),
                    'T' => ((bounds.x0, bounds.y0), (bounds.x1, bounds.y0)),
                    _ => ((bounds.x0, bounds.y1), (bounds.x1, bounds.y1)),
                };
                edges_of.stroke(a, b)
            };
            cell.borders = ['L', 'R', 'T', 'B'].map(|side| Some(model_border(ex, edge(side), k, opacity)));
            // Cell Options › Diagonal Lines.
            let diagonal = |down: bool| placed.diagonals.iter().find(|s| ((s.a.x < s.b.x) == (s.a.y < s.b.y)) == down);
            cell.diag_down = diagonal(true).map(|seg| model_border(ex, Some(seg), k, opacity));
            cell.diag_up = diagonal(false).map(|seg| model_border(ex, Some(seg), k, opacity));
        }
    }
    ex.native_shapes.push(craft_pptx::Shape {
        id: craft_pptx::ShapeId(id),
        name: format!("Table {id}"),
        xfrm: Some(craft_pptx::Xfrm::new(xfrm.rect.x0, xfrm.rect.y0, xfrm.rect.width(), xfrm.rect.height())),
        kind: craft_pptx::ShapeKind::Table(model),
        ..Default::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_doc::CellStroke;
    use designcraft_geom::Point;

    fn seg(a: (f64, f64), b: (f64, f64), weight: f64) -> StrokeSeg {
        StrokeSeg { a: Point::new(a.0, a.1), b: Point::new(b.0, b.1), stroke: CellStroke { weight, ..CellStroke::default() } }
    }

    /// What the index replaced: every segment tested for every side.
    fn scan(strokes: &[StrokeSeg], a: (f64, f64), b: (f64, f64)) -> Option<usize> {
        let vertical = (a.0 - b.0).abs() < 0.25;
        let (lo, hi) = if vertical { (a.1, b.1) } else { (a.0, b.0) };
        let (mut covered, mut first) = (0.0, None);
        for (i, s) in strokes.iter().enumerate() {
            let (on, s0, s1) = if vertical {
                ((s.a.x - a.0).abs() < 0.75 && (s.b.x - a.0).abs() < 0.75, s.a.y.min(s.b.y), s.a.y.max(s.b.y))
            } else {
                ((s.a.y - a.1).abs() < 0.75 && (s.b.y - a.1).abs() < 0.75, s.a.x.min(s.b.x), s.a.x.max(s.b.x))
            };
            let overlap = s1.min(hi) - s0.max(lo);
            if on && overlap > 0.0 {
                covered += overlap;
                first.get_or_insert(i);
            }
        }
        first.filter(|_| covered > 0.5 * (hi - lo))
    }

    #[test]
    fn the_indexed_side_lookup_matches_a_full_scan_on_a_grid_with_pieces_and_a_long_stroke() {
        let (rows, cols) = (12usize, 9usize);
        let mut strokes = Vec::new();
        // The table border drawn as one long stroke per side, the inner lines in pieces of one cell.
        strokes.push(seg((0.0, 0.0), (cols as f64 * 40.0, 0.0), 2.0));
        for r in 0..=rows {
            for c in 0..cols {
                strokes.push(seg((c as f64 * 40.0, r as f64 * 20.0), ((c + 1) as f64 * 40.0, r as f64 * 20.0 + 0.3), 1.0 + (r % 3) as f64));
            }
        }
        for c in 0..=cols {
            for r in 0..rows {
                strokes.push(seg((c as f64 * 40.0, r as f64 * 20.0), (c as f64 * 40.0 - 0.2, (r + 1) as f64 * 20.0), 0.5 + (c % 2) as f64));
            }
        }
        let index = EdgeIndex::new(&strokes);
        for r in 0..rows {
            for c in 0..cols {
                let (x0, x1, y0, y1) = (c as f64 * 40.0, (c + 1) as f64 * 40.0, r as f64 * 20.0, (r + 1) as f64 * 20.0);
                for (a, b) in [((x0, y0), (x1, y0)), ((x0, y1), (x1, y1)), ((x0, y0), (x0, y1)), ((x1, y0), (x1, y1))] {
                    let got = index.stroke(a, b).map(|s| s as *const StrokeSeg);
                    let want = scan(&strokes, a, b).map(|i| &strokes[i] as *const StrokeSeg);
                    assert_eq!(got, want, "side {a:?}-{b:?}");
                }
            }
        }
        // Sides a little off their stroke's line, so the stroke is in the bucket before or after theirs.
        for d in [-0.7, -0.3, 0.3, 0.5] {
            let (a, b) = ((80.0 + d, 20.0), (80.0 + d, 40.0));
            let want = scan(&strokes, a, b).map(|i| &strokes[i] as *const StrokeSeg);
            assert!(want.is_some(), "no stroke within the tolerance at {d}");
            assert_eq!(index.stroke(a, b).map(|s| s as *const StrokeSeg), want, "side {a:?}-{b:?}");
        }
        // A side spanning several cells, and one with nothing on it.
        let wide = ((0.0, 0.0), (80.0, 0.0));
        assert_eq!(
            index.stroke(wide.0, wide.1).map(|s| s as *const StrokeSeg),
            scan(&strokes, wide.0, wide.1).map(|i| &strokes[i] as *const StrokeSeg)
        );
        assert!(index.stroke((1000.0, 0.0), (1000.0, 20.0)).is_none());
    }

    #[test]
    fn a_side_looks_at_the_segments_near_it_not_the_whole_table() {
        // 2000 pieces of one vertical line; a side at the far end must not touch the first ones.
        let strokes: Vec<StrokeSeg> = (0..2000).map(|r| seg((0.0, r as f64 * 10.0), (0.0, (r + 1) as f64 * 10.0), 1.0)).collect();
        let index = EdgeIndex::new(&strokes);
        let near = index.vertical.near(0.0, 19_900.0, 20_000.0);
        assert!(near.len() <= 12, "{} of 2000", near.len());
    }

    #[test]
    fn a_long_stroke_on_a_line_does_not_make_every_side_there_look_at_every_piece() {
        // One stroke along the whole line (a row pattern's) beside 2000 pieces of another boundary at
        // the same y: a side near the end gets the long stroke and the pieces under it, not the rest.
        let mut strokes = vec![seg((0.0, 0.0), (20_000.0, 0.0), 1.0)];
        strokes.extend((0..2000).map(|c| seg((c as f64 * 10.0, 0.0), ((c + 1) as f64 * 10.0, 0.0), 1.0)));
        let index = EdgeIndex::new(&strokes);
        let near = index.horizontal.near(0.0, 19_900.0, 20_000.0);
        assert!(near.contains(&0), "the long stroke overlaps the side");
        assert!(near.len() <= 13, "{} of 2001", near.len());
        let got = index.stroke((19_900.0, 0.0), (20_000.0, 0.0)).map(|s| s as *const StrokeSeg);
        assert_eq!(got, scan(&strokes, (19_900.0, 0.0), (20_000.0, 0.0)).map(|i| &strokes[i] as *const StrokeSeg));
    }
}
