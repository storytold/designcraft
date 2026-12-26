//! Tables to and from craft-objects tables.
//!
//! Both directions convert the table and its cells' stories only, wherever the table is placed: a
//! caller puts the `co::Table` in a node of its own or in a story's table paragraph, and a pasted
//! table in a story.
//!
//! DesignCraft keeps a cell's styles applied in its own attributes, so a cell's values are already
//! its cell style's over its table style's; writing adds the table's alternating fills and
//! strokes and its border as the renderer resolves them. Columns are in reading order in
//! DesignCraft and as drawn in craft-objects, so a right-to-left table's columns and cells are
//! reversed. Cell insets and edge strokes are physical (top, left, bottom, right) in both.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;

use craft_objects::model::{self as co, Feature};
use designcraft_color::GradientKind;
use designcraft_color::swatch::SwatchValue;
use designcraft_compose::{PlacedCell, StrokeSeg, TableFrag};
use designcraft_doc::{
    AutoSize, Cell, CellStroke, Content, DiagonalLines, Fill, FirstBaseline, Item, ItemId, ParaFormat, RowHeightMode, RowKind, Shape, Story, StoryId,
    StrokeType, Table, TextDirection, TextFrame, TextFrameOptions, VerticalJustification,
};
use designcraft_geom::{Affine, BezPath, PathData, Point, Rect};
use designcraft_render::{EdgeLine, EdgeMark};

use super::read::Reader;
use super::text::{range, read_styles, story_in, story_out, text_parts, within};
use super::write::{Writer, subpaths};
use crate::cmd::table::{MAX_TRACK, MIN_TRACK, composed_row_heights};

/// `table`, a table of story `host`, as a craft-objects table; each cell with text adds its story
/// to the payload. Returns the table and whether it lost anything that changes what is drawn (the
/// caller then adds a rendered fallback).
///
/// Rows are as tall as `w.cache` lays them out in `host` (their stored height where it lays out
/// none), fills and edges as the renderer resolves them. Lost, and flagged: diagonal lines,
/// images in cells, cell text rotation, a first baseline other than the ascent, tables inside
/// cells, Justify cells with two or more lines (written Top), striped, wavy and hashed edge types (written solid), the gap colour of dashed and dotted
/// edges, and a top or left edge of a merged cell whose neighbours there take different strokes
/// (written with the first one). Footer rows are written as body rows and flagged too, since a
/// table split across frames repeats them. Not flagged, as they change nothing drawn: table and
/// cell style names, the header and footer repeat options, the formatting of empty cells and the
/// edge priorities (written as resolved). The space before and after is the caller's: a table in a
/// story's text flow carries it on its paragraph.
pub(super) fn table_out(w: &mut Writer, host: StoryId, table: &Table) -> (co::Table, bool) {
    let (nr, nc) = (table.nrows(), table.ncols());
    let rtl = table.options.direction == TextDirection::RightToLeft;
    // Logical and drawn columns map to each other the same way.
    let flip = |c: usize| if rtl { nc - 1 - c } else { c };
    let composed = w.cache.get(w.doc, host, None);
    let heights = composed_row_heights(&composed, table);
    let spread = spread_cells(&composed, table);
    let mut lost = false;
    let columns: Vec<f64> = (0..nc).map(|pc| table.columns[flip(pc)].width).collect();
    let rows = table
        .rows
        .iter()
        .zip(&heights)
        .map(|(row, h)| {
            lost |= row.kind == RowKind::Footer;
            let mut out = co::TableRow::new(*h);
            out.height_rule = match row.mode {
                RowHeightMode::Exactly => co::HeightRule::Exact,
                RowHeightMode::AtLeast => co::HeightRule::AtLeast,
            };
            out.header = row.kind == RowKind::Header;
            out
        })
        .collect();
    let xs = edges(&columns);
    let ys = edges(&heights);
    let mut out = co::Table::new(columns, rows);
    out.direction = if rtl { co::Direction::Rtl } else { co::Direction::Ltr };
    // The renderer fills every cell in the table's gradient space.
    let table_box = Rect::new(0.0, 0.0, xs[nc], ys[nr]);
    let owners = table.owners();
    let mut formats: HashMap<String, co::CellFormatId> = HashMap::new();
    for r in 0..nr {
        for c in 0..nc {
            if owners[r * nc + c] != (r, c) {
                continue;
            }
            let cell = &table.cells[r * nc + c];
            let rs = (cell.row_span.max(1) as usize).min(nr - r);
            let cs = (cell.col_span.max(1) as usize).min(nc - c);
            let pc = if rtl { nc - c - cs } else { c };
            lost |= cell.graphic.is_some()
                || (cell.diagonal.lines != DiagonalLines::None && cell.diagonal.stroke.is_visible())
                || cell.rotation != 0.0
                || !matches!(cell.first_baseline, FirstBaseline::Ascent | FirstBaseline::EmboxHeight)
                || cell.first_baseline_min != 0.0
                || !cell.text.tables.is_empty()
                || (cell.vj == VerticalJustification::Justify && spread.contains(&(r, c)));
            let mut format = co::CellFormat::default();
            if let Some((swatch, tint)) = table.drawn_fill(r, c) {
                let fill = Fill { swatch: swatch.to_string(), tint, gradient_angle: cell.gradient_angle.filter(|_| cell.has_fill()), ..Fill::none() };
                format.fills.extend(w.fill_paint(&fill, table_box));
            }
            let mut side = |s: usize, lost: &mut bool| {
                let strokes = designcraft_compose::table::cell_side_strokes(table, &owners, (r, c), s);
                let first = strokes.first()?.stroke;
                // The top and left edges are the cell's own in craft-objects; the bottom and right
                // ones are its neighbours' wherever it has some.
                if (s == 0 || s == 1) && strokes.iter().any(|o| !same_look(o.stroke, first)) {
                    *lost = true;
                }
                let length = if s.is_multiple_of(2) { xs[pc + cs] - xs[pc] } else { ys[r + rs] - ys[r] };
                border_out(w, first, length, lost)
            };
            let top = side(0, &mut lost);
            let left = side(1, &mut lost);
            let bottom = side(2, &mut lost);
            let right = side(3, &mut lost);
            format.borders = co::CellBorders { top, right, bottom, left };
            let [top, left, bottom, right] = cell.insets;
            format.insets = co::Insets { top, right, bottom, left };
            format.vertical_align = match cell.vj {
                VerticalJustification::Center => co::VerticalAlign::Centre,
                VerticalJustification::Bottom => co::VerticalAlign::Bottom,
                // craft-objects has no Justify: its text is set from the top. A cell whose lines
                // DesignCraft spreads is flagged lost (see `spread_cells`).
                VerticalJustification::Top | VerticalJustification::Justify => co::VerticalAlign::Top,
            };
            let story = (cell.graphic.is_none() && !cell.text.text.is_empty()).then(|| {
                let bounds = Rect::new(0.0, 0.0, xs[pc + cs] - xs[pc], ys[r + rs] - ys[r]);
                let story = story_out(w, &cell.text, None, bounds);
                let id = co::StoryId(w.payload.stories.len() as u32);
                w.payload.stories.push(story);
                id
            });
            let format = (format != co::CellFormat::default()).then(|| {
                // Debug output tells every value apart, floats included.
                *formats.entry(format!("{format:?}")).or_insert_with(|| {
                    out.formats.push(format);
                    co::CellFormatId(out.formats.len() as u32 - 1)
                })
            });
            for rr in r..r + rs {
                for cc in pc..pc + cs {
                    if let Some(covered) = out.cell_mut(rr, cc) {
                        covered.covered = true;
                    }
                }
            }
            if let Some(own) = out.cell_mut(r, pc) {
                *own = co::TableCell::new();
                own.format = format;
                own.story = story;
                own.row_span = span(rs);
                own.col_span = span(cs);
            }
        }
    }
    (out, lost)
}

/// Cells of `table` laid out in `cs` with two or more lines: under Justify, their lines spread
/// over the cell's depth, which a top-set copy loses.
fn spread_cells(cs: &designcraft_compose::ComposedStory, table: &Table) -> std::collections::HashSet<(usize, usize)> {
    cs.frames
        .iter()
        .flat_map(|ft| designcraft_compose::placed_table_frags(ft, table.id))
        .flat_map(|(f, ..)| &f.cells)
        .filter(|c| c.text.frames.first().is_some_and(|f| f.lines.len() >= 2))
        .map(|c| (c.row, c.col))
        .collect()
}

/// Table fragment `frag` of a composed frame as nodes of the format's 1.0 kinds, as the renderer
/// draws it: the cell fills, then each cell's diagonals, graphic or text, then the edges and the
/// border. `xf` maps the frame's text space into the nodes' space. A text node's outline fallback
/// draws its tables with these, so readers without tables see them as DesignCraft shows them.
pub(super) fn drawn(w: &mut Writer, frag: &TableFrag, xf: Affine) -> Vec<co::Node> {
    let mut nodes = Vec::new();
    // The renderer fills every cell in the table's gradient space.
    let table_box = xf.transform_rect_bbox(frag.rect);
    for c in &frag.cells {
        let Some((swatch, tint)) = &c.fill else { continue };
        let fill = Fill { swatch: swatch.clone(), tint: *tint, gradient_angle: c.fill_angle, ..Fill::none() };
        if let Some(paint) = w.fill_paint(&fill, table_box) {
            nodes.push(w.path(rect_subpaths(c.rect, xf), vec![paint], Vec::new()));
        }
    }
    for c in &frag.cells {
        if !c.diagonals_in_front {
            diagonals(w, c, xf, &mut nodes);
        }
        if let Some(g) = &c.graphic {
            nodes.extend(cell_graphic(w, g, c.clip, xf));
        } else if let Some(cft) = c.text.frames.first() {
            let (tables, glyphs) = text_parts(w, &c.text, cft, xf * c.text_xf());
            // Clip Contents to Cell: the text is cut at the cell's edges, as on screen. Nested tables are cut there
            // either way, as the renderer cuts them.
            if c.clip_contents {
                let all: Vec<co::Node> = tables.into_iter().chain(glyphs).collect();
                if !all.is_empty() {
                    nodes.push(clipped_to(w, c.rect, xf, all));
                }
            } else {
                if !tables.is_empty() {
                    nodes.push(clipped_to(w, c.rect, xf, tables));
                }
                nodes.extend(glyphs);
            }
        }
        if c.diagonals_in_front {
            diagonals(w, c, xf, &mut nodes);
        }
    }
    for s in &frag.strokes {
        edge(w, s, frag.corner_capped(s), xf, &mut nodes);
    }
    nodes
}

fn rect_subpaths(r: Rect, xf: Affine) -> Vec<co::SubPath> {
    subpaths(&designcraft_geom::shapes::rectangle(r).transformed(xf))
}

fn line_subpaths(a: Point, b: Point, xf: Affine) -> Vec<co::SubPath> {
    let mut bp = BezPath::new();
    bp.move_to(a);
    bp.line_to(b);
    subpaths(&PathData::from_bezpath(&(xf * bp)))
}

/// Cell `c`'s diagonal lines, clipped to the cell.
fn diagonals(w: &mut Writer, c: &PlacedCell, xf: Affine, nodes: &mut Vec<co::Node>) {
    if c.diagonals.is_empty() {
        return;
    }
    let mut lines = Vec::new();
    for s in &c.diagonals {
        edge(w, s, (s.a, s.b), xf, &mut lines);
    }
    nodes.push(clipped_to(w, c.rect, xf, lines));
}

/// `children` in a group clipped to `rect`.
fn clipped_to(w: &mut Writer, rect: Rect, xf: Affine, children: Vec<co::Node>) -> co::Node {
    let mut all = vec![w.path(rect_subpaths(rect, xf), Vec::new(), Vec::new())];
    all.extend(children);
    w.node(co::NodeKind::Group(co::Group { children: all, clip: co::ClipMode::Outline, ..Default::default() }))
}

/// A cell's graphic at the top left of its inset box `clip`, clipped to it.
fn cell_graphic(w: &mut Writer, g: &designcraft_doc::Graphic, clip: Rect, xf: Affine) -> Option<co::Node> {
    let doc = w.doc;
    let path = designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, clip.width(), clip.height()));
    let mut frame = Item::new(ItemId(0), doc.default_layer(), designcraft_doc::Shape::Rectangle, path);
    frame.content = Content::Graphic(g.clone());
    let mut node = w.image(&frame)?;
    node.transform = Some(xf * Affine::translate((clip.x0, clip.y0)) * node.transform.unwrap_or(Affine::IDENTITY));
    Some(node)
}

/// One cell edge or diagonal as the renderer draws it ([`designcraft_render::edge_marks`]).
/// `capped` holds the ends the fills run between.
fn edge(w: &mut Writer, s: &StrokeSeg, capped: (Point, Point), xf: Affine, nodes: &mut Vec<co::Node>) {
    let st = &s.stroke;
    let paint = w.solid(&st.color, st.tint);
    if matches!(paint, co::Paint::None) {
        return;
    }
    for mark in designcraft_render::edge_marks(w.doc, s, capped, 0.01) {
        let node = match mark {
            EdgeMark::Gap(a, b) => {
                let mut gap = co::Stroke::new(w.solid(&st.gap_color, st.gap_tint), st.weight);
                gap.cap = co::Cap::Butt;
                w.path(line_subpaths(a, b, xf), Vec::new(), vec![gap])
            }
            EdgeMark::Fill(o) => w.path(subpaths(&PathData::from_bezpath(&(xf * o))), vec![paint.clone()], Vec::new()),
            EdgeMark::Line(a, b, line) => w.path(line_subpaths(a, b, xf), Vec::new(), vec![line_stroke(paint.clone(), st.weight, &line)]),
        };
        nodes.push(node);
    }
}

/// Edge line `line`, `weight` wide in `paint`, as a craft-objects stroke: dots as round-capped
/// zero-length dashes.
fn line_stroke(paint: co::Paint, weight: f64, line: &EdgeLine) -> co::Stroke {
    let mut out = co::Stroke::new(paint, weight);
    (out.cap, out.dash) = match line {
        EdgeLine::Solid => (co::Cap::Square, Vec::new()),
        EdgeLine::Dashed(p) => (co::Cap::Butt, p.clone()),
        EdgeLine::Dotted => (co::Cap::Round, vec![0.0, weight * 3.0]),
    };
    out
}

/// Whether two edge strokes draw alike: both invisible, or equal.
fn same_look(a: &CellStroke, b: &CellStroke) -> bool {
    (!a.is_visible() && !b.is_visible()) || a == b
}

/// Edge stroke `s` of an edge `length` points long, drawn as the renderer draws it
/// ([`EdgeLine::of`]). Stripes, wavy and hashed edges are written solid, and they and a gap colour
/// set `lost`.
fn border_out(w: &mut Writer, s: &CellStroke, length: f64, lost: &mut bool) -> Option<co::Stroke> {
    if !s.is_visible() {
        return None;
    }
    let paint = w.solid(&s.color, s.tint);
    if matches!(paint, co::Paint::None) {
        return None;
    }
    let kind = w.doc.stroke_kind(&s.kind);
    *lost |= !matches!(kind, StrokeType::Solid | StrokeType::Dashed { .. } | StrokeType::Dotted);
    *lost |= kind != StrokeType::Solid && w.doc.resolve_color(&s.gap_color, s.gap_tint).is_some();
    Some(line_stroke(paint, s.weight, &EdgeLine::of(&kind, s.weight, length)))
}

/// The grid line positions: 0, then each running total of `sizes`.
fn edges(sizes: &[f64]) -> Vec<f64> {
    std::iter::once(0.0)
        .chain(sizes.iter().scan(0.0, |total, size| {
            *total += size;
            Some(*total)
        }))
        .collect()
}

fn span(n: usize) -> NonZeroU32 {
    NonZeroU32::new(u32::try_from(n).unwrap_or(u32::MAX)).unwrap_or(NonZeroU32::MIN)
}

/// Craft-objects table `t` as a DesignCraft table with id `id`; its cells' stories come from the
/// reader's payload, with their styles read into the clipping like other pasted text. `None`, with
/// [`Feature::Table`] in the report, for a table over DesignCraft's limits
/// ([`designcraft_doc::MAX_TABLE_ROWS`], [`designcraft_doc::MAX_TABLE_COLS`],
/// [`designcraft_doc::MAX_TABLE_CELLS`]) or with no rows or columns.
///
/// Column widths and row heights are kept within what a border drag allows, and insets within the
/// Inset fields' range. Header rows after the first body row read as body rows, and when every row
/// is a header row the last reads as a body row; neither changes what is drawn. Each edge takes the
/// stroke craft-objects draws there, and the bottom or right edge of a merged cell whose neighbours
/// there have different strokes takes none, so the neighbours' strokes win. Reported: a cell with
/// more than one fill (the topmost is kept), paints below full opacity, a gradient fill whose
/// geometry is not the one DesignCraft draws across the table, a gradient edge (drawn in one
/// colour), and dash offsets.
pub(super) fn table_in(r: &mut Reader, t: &co::Table, id: u64) -> Option<Table> {
    let (nr, nc) = (t.rows.len(), t.columns.len());
    let fits = nr > 0
        && nc > 0
        && nr <= designcraft_doc::MAX_TABLE_ROWS
        && nc <= designcraft_doc::MAX_TABLE_COLS
        && nr * nc <= designcraft_doc::MAX_TABLE_CELLS
        && t.cells.len() == nr * nc;
    if !fits {
        r.drop(Feature::Table);
        return None;
    }
    read_styles(r);
    let rtl = t.direction == co::Direction::Rtl;
    let header = t.rows.iter().take_while(|row| row.header).count().min(nr - 1);
    let widths: Vec<f64> = t.columns.iter().map(|w| within(*w, MIN_TRACK, MAX_TRACK)).collect();
    let heights: Vec<f64> = t.rows.iter().map(|row| within(row.height, MIN_TRACK, MAX_TRACK)).collect();
    let mut table = Table::new(id, nr - header, nc, header, 0, widths.iter().sum());
    if (table.nrows(), table.ncols()) != (nr, nc) {
        r.drop(Feature::Table);
        return None;
    }
    table.options.direction = if rtl { TextDirection::RightToLeft } else { TextDirection::LeftToRight };
    table.options.border = CellStroke::none();
    let flip = |c: usize| if rtl { nc - 1 - c } else { c };
    for (pc, w) in widths.iter().enumerate() {
        table.columns[flip(pc)].width = *w;
    }
    for (row, (src, h)) in table.rows.iter_mut().zip(t.rows.iter().zip(&heights)) {
        row.height = *h;
        row.mode = if src.height_rule == co::HeightRule::Exact { RowHeightMode::Exactly } else { RowHeightMode::AtLeast };
    }
    let xs = edges(&widths);
    let ys = edges(&heights);
    let table_box = Rect::new(0.0, 0.0, xs[nc], ys[nr]);
    // Each grid position's cell, as craft-objects draws it.
    let mut owner: Vec<Option<usize>> = vec![None; nr * nc];
    let mut spans = Vec::new();
    for (i, cell) in t.cells.iter().enumerate() {
        if cell.covered || owner[i].is_some() {
            continue;
        }
        let (row, pc) = (i / nc, i % nc);
        let rs = (cell.row_span.get() as usize).min(nr - row);
        let cs = (cell.col_span.get() as usize).min(nc - pc);
        for rr in row..row + rs {
            for cc in pc..pc + cs {
                owner[rr * nc + cc].get_or_insert(i);
            }
        }
        spans.push((i, row, pc, rs, cs));
    }
    let format = |i: Option<usize>| i.and_then(|i| t.cells[i].format).and_then(|f| t.formats.get(f.0 as usize));
    let default = co::CellFormat::default();
    let borders = |i: Option<usize>| &format(i).unwrap_or(&default).borders;
    for &(i, row, pc, rs, cs) in &spans {
        let src = &t.cells[i];
        let f = format(Some(i)).unwrap_or(&default);
        let mut cell = Cell::default();
        if f.fills.len() > 1 {
            r.drop(Feature::MultipleFills);
        }
        if let Some((mut fill, opacity)) = f.fills.iter().rev().find_map(|p| r.paint(p, table_box)) {
            if opacity < 1.0 {
                r.drop(Feature::Opacity);
            }
            // A cell keeps only an angle: the inverse of `Fill::linear_axis`, whose axis runs
            // along (cos a, -sin a). `drawn_gradient` then checks the vector is the one it draws.
            if let Some([x0, y0, x1, y1]) = fill.gradient_vector
                && !radial(r, &fill.swatch)
            {
                let angle = (-(y1 - y0)).atan2(x1 - x0).to_degrees();
                fill.gradient_angle = Some(angle).filter(|a| a.abs() > 1e-9);
            }
            if !drawn_gradient(r, &fill, table_box) {
                r.drop(Feature::Gradient);
            }
            (cell.fill, cell.fill_tint, cell.gradient_angle) = (fill.swatch, fill.tint, fill.gradient_angle);
        }
        // The edges craft-objects draws along a side: the neighbours' where there are some, as
        // the cell below or to the right wins; none where they differ.
        let after = |positions: Vec<Option<usize>>, theirs: fn(&co::CellBorders) -> &Option<co::Stroke>, own: &Option<co::Stroke>| {
            if positions.is_empty() {
                return own.clone();
            }
            let first = theirs(borders(positions[0]));
            positions.iter().all(|p| theirs(borders(*p)) == first).then(|| first.clone()).flatten()
        };
        let below: Vec<Option<usize>> = if row + rs < nr { (pc..pc + cs).map(|cc| owner[(row + rs) * nc + cc]).collect() } else { Vec::new() };
        let beside: Vec<Option<usize>> = if pc + cs < nc { (row..row + rs).map(|rr| owner[rr * nc + pc + cs]).collect() } else { Vec::new() };
        let bottom = after(below, |b| &b.top, &f.borders.bottom);
        let right = after(beside, |b| &b.left, &f.borders.right);
        let sides = [f.borders.top.as_ref(), f.borders.left.as_ref(), bottom.as_ref(), right.as_ref()];
        cell.strokes = sides.map(|s| border_in(r, s, table_box));
        cell.border_overrides = [true; 4];
        cell.stroke_defined = [true; 4];
        let co::Insets { top, right, bottom, left } = f.insets;
        cell.insets = [top, left, bottom, right].map(|v| within(v, 0.0, range::MAX_INSET));
        cell.vj = match f.vertical_align {
            co::VerticalAlign::Centre => VerticalJustification::Center,
            co::VerticalAlign::Bottom => VerticalJustification::Bottom,
            co::VerticalAlign::Justify => VerticalJustification::Justify,
            _ => VerticalJustification::Top,
        };
        if let Some(story) = src.story.and_then(|s| r.payload.stories.get(s.0 as usize)) {
            let bounds = Rect::new(0.0, 0.0, xs[pc + cs] - xs[pc], ys[row + rs] - ys[row]);
            cell.text = story_in(r, story, bounds);
        }
        let c = if rtl { nc - pc - cs } else { pc };
        for rr in row..row + rs {
            for cc in c..c + cs {
                table.cells[rr * nc + cc] = cell.blank_like();
            }
        }
        cell.row_span = rs as u32;
        cell.col_span = cs as u32;
        table.cells[row * nc + c] = cell;
    }
    if table.check().is_err() {
        r.drop(Feature::Table);
        return None;
    }
    Some(table)
}

/// A table placed as a node, `xf` being the node's transform into its parent's space: a text frame
/// at the table's size whose story holds only the table. The frame auto-sizes its height from the
/// top, so rows DesignCraft sets taller than the payload's stay in it. DesignCraft's frames take any
/// transform, rotated and skewed ones included. `None` when [`table_in`] refuses the table.
pub(super) fn table_frame(r: &mut Reader, t: &co::Table, xf: Affine) -> Option<Item> {
    let id = r.doc.alloc();
    let table = table_in(r, t, id)?;
    let width: f64 = table.columns.iter().map(|c| c.width).sum();
    let height: f64 = table.rows.iter().map(|row| row.height).sum();
    let mut st = table_story(table);
    st.id = StoryId(r.doc.alloc());
    let mut it = r.new_item(Shape::Rectangle, designcraft_geom::shapes::rectangle(Rect::new(0.0, 0.0, width, height)));
    it.xf = xf;
    st.frames = vec![it.id];
    // Auto-size reference 1: the top centre.
    let options = TextFrameOptions { auto_size: AutoSize::HeightOnly, auto_size_ref: 1, ..TextFrameOptions::default() };
    it.content = Content::Text(TextFrame { story: st.id, options });
    r.doc.stories.insert(st.id, Arc::new(st));
    Some(it)
}

/// A frameless story whose only paragraph holds `table`.
pub(super) fn table_story(table: Table) -> Story {
    let mut st = Story::with_text(StoryId(0), &designcraft_doc::TABLE_ANCHOR.to_string(), ParaFormat::default());
    st.paras[0].table = Some(table.id);
    st.tables.insert(table.id, Arc::new(table));
    st
}

/// Edge stroke `s` (`None` for no stroke) as a DesignCraft edge.
fn border_in(r: &mut Reader, s: Option<&co::Stroke>, bounds: Rect) -> CellStroke {
    let Some(s) = s else { return CellStroke::none() };
    let Some((fill, opacity)) = r.paint(&s.paint, bounds) else { return CellStroke::none() };
    if opacity < 1.0 {
        r.drop(Feature::Opacity);
    }
    if fill.gradient_vector.is_some() {
        r.drop(Feature::Gradient);
    }
    // The Stroke weight field's range.
    let weight = within(s.width, 0.0, 1000.0);
    let tol = 1e-6 * weight.max(1.0);
    let dotted = s.dash.len() == 2
        && s.dash[0] == 0.0
        && s.cap == co::Cap::Round
        && ((s.dash[1] - 3.0 * weight).abs() <= tol || (s.dash[1] - 2.0 * weight).abs() <= tol);
    let kind = if s.dash.is_empty() {
        StrokeType::Solid
    } else if dotted {
        StrokeType::Dotted
    } else {
        StrokeType::Dashed { pattern: s.dash.clone() }
    };
    if !s.dash.is_empty() && s.dash_offset != 0.0 {
        r.drop(Feature::Dash);
    }
    CellStroke { weight, color: fill.swatch, tint: fill.tint, kind, ..CellStroke::default() }
}

/// Whether DesignCraft draws `fill` (read with its gradient geometry) as the paint gave it: a
/// table's cells share one gradient across the table's box, along the cell's angle.
fn drawn_gradient(r: &Reader, fill: &Fill, table_box: Rect) -> bool {
    if fill.gradient_vector.is_none() {
        return true;
    }
    let drawn = Fill { gradient_vector: None, ..fill.clone() };
    let tolerance = 1e-3 * (1.0 + table_box.width().max(table_box.height()));
    let near = |a: Point, b: Point| (a - b).hypot() <= tolerance;
    if radial(r, &fill.swatch) {
        let ((c, rx, _), (dc, drx, _)) = (fill.radial_ellipse(table_box), drawn.radial_ellipse(table_box));
        near(c, dc) && (rx - drx).abs() <= tolerance
    } else {
        let ((a, b), (da, db)) = (fill.linear_axis(table_box), drawn.linear_axis(table_box));
        near(a, da) && near(b, db)
    }
}

/// Whether the document swatch `name` is a radial gradient.
fn radial(r: &Reader, name: &str) -> bool {
    r.doc
        .swatches
        .iter()
        .find(|s| s.name == name)
        .is_some_and(|s| matches!(&s.value, SwatchValue::Gradient { gradient } if gradient.kind == GradientKind::Radial))
}
