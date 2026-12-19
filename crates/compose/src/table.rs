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
use designcraft_geom::{Point, Rect};

use crate::{ComposeOptions, ComposedStory, Cursor, FrameSpec, Line};

/// A cell placed in a frame (frame inner space).
#[derive(Clone, Debug)]
pub struct PlacedCell {
    pub row: usize,
    pub col: usize,
    pub rect: Rect,
    /// Fill swatch and tint (cell fill or alternating fill).
    pub fill: Option<(String, f32)>,
    /// Where the cell's composed text (its frame 0, in content space) sits in the frame.
    pub origin: Point,
    pub text: Arc<ComposedStory>,
    /// The cell's story text (exporters map glyphs back to text).
    pub source: Arc<str>,
    /// Inset content box. Text baselines fit here; descenders may enter the bottom inset.
    /// Graphic content is clipped to this box.
    pub clip: Rect,
    pub overset: bool,
    /// A header/footer row repeated in a continuation fragment.
    pub repeated: bool,
    /// Graphic cell content (drawn at `clip`'s top left, clipped to it).
    pub graphic: Option<designcraft_doc::Graphic>,
    /// The cell's diagonal lines (Cell Options › Diagonal Lines), corner to corner of `rect`.
    pub diagonals: Vec<StrokeSeg>,
    /// Whether the diagonals are drawn over the cell's contents (otherwise under them).
    pub diagonals_in_front: bool,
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
/// physical cell. The bottom inset can contain ordinary descenders; adding both the inset and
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
            }
            let align = extents.iter().map(|e| e.align_height(cell.insets[2])).fold(0.0, f64::max);
            (extents.iter().map(|e| e.fit_height(cell.insets[2])).collect(), align)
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
/// rows. Its neighbour is the column the table would continue into.
fn footer_shows(o: &designcraft_doc::TableOptions, frames: &[FrameSpec], cols: &[Vec<Rect>], cur: &Cursor) -> bool {
    o.repeat_footer
        && (o.footer_break == Break::EveryColumn || {
            let mut next = cur.clone();
            next.next_column(cols);
            parted(frames, o.footer_break, cur.fi, (next.fi < frames.len()).then_some(next.fi))
        })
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
    let col_rect = |cur: &Cursor| cur.clip(cols[cur.fi][cur.col.min(cols[cur.fi].len() - 1)]);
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
        colx[c + cs] - colx[c] - cell.insets[1] - cell.insets[3]
    };
    // Compose every owner cell, for the page side of the frame it is set in.
    let compose_all = |host: &FrameSpec| -> Vec<Option<CellLayout>> {
        let mut layouts: Vec<Option<CellLayout>> = Vec::with_capacity(nr * nc);
        for r in 0..nr {
            for c in 0..nc {
                if !is_owner(r, c) {
                    layouts.push(None);
                    continue;
                }
                layouts.push(Some(compose_cell(doc, &table.cells[r * nc + c], cell_w(r, c), &cell_opts_of(r * nc + c), host)));
            }
        }
        layouts
    };
    let mut host = &frames[cur.fi];
    let mut layouts = compose_all(host);
    // A fragment set on another page than the host's (the table moved on, or broke across a page)
    // sets its cells that show their page again, in the frame it is set in, unless the story is
    // composed for a page. The rows keep the heights measured in the host.
    let paged: Vec<bool> = (0..nr * nc).map(|i| layouts[i].is_some() && shows_its_page(&table.cells[i].text)).collect();
    let any_paged = opts.page.is_none() && paged.contains(&true);
    // Row heights.
    let need = |r: usize, c: usize| -> f64 {
        let cell = &table.cells[r * nc + c];
        layouts[r * nc + c].as_ref().map_or(0.0, |l| l.content_h) + cell.insets[0] + cell.insets[2]
    };
    let mut heights: Vec<f64> = table
        .rows
        .iter()
        .enumerate()
        .map(|(r, row)| match row.mode {
            RowHeightMode::Exactly => row.height.max(0.0),
            RowHeightMode::AtLeast => {
                let content = (0..nc).filter(|&c| is_owner(r, c) && table.cells[r * nc + c].row_span <= 1).map(|c| need(r, c)).fold(0.0, f64::max);
                content.max(row.height)
            }
        })
        .collect();
    // Row-spanning cells grow the last row they span (unless it is fixed).
    for r in 0..nr {
        for c in 0..nc {
            let cell = &table.cells[r * nc + c];
            if !is_owner(r, c) || cell.row_span <= 1 {
                continue;
            }
            let end = (r + cell.row_span as usize).min(nr);
            let have: f64 = heights[r..end].iter().sum();
            let n = need(r, c);
            if n > have
                && let Some(i) = (r..end).rev().find(|&i| table.rows[i].mode == RowHeightMode::AtLeast)
            {
                heights[i] += n - have;
            }
        }
    }
    let group_end = row_groups(table, &owners);
    let header = table.header_rows();
    let footer = table.footer_rows();
    let body_end = nr - footer;
    let keep_end = keep_groups(table, &group_end, body_end);
    let sum = |a: usize, b: usize| heights[a..b].iter().sum::<f64>();
    let footer_h = sum(body_end, nr);
    let o = &table.options;
    // InDesign measures Space Before from the previous line's baseline (the descenders may hang
    // into it), as it measures text after the table from the table's bottom.
    let mut y = match cur.last_baseline {
        // A table's space after does not carry into a table directly below it (only the next table's
        // space before counts).
        Some(b) => b + if cur.after_table { 0.0 } else { cur.pending } + o.space_before,
        None => col.y0,
    };
    // A keep-all anchor makes a table atomic: it moves to the first following column (in any
    // frame) that holds it whole, at the widths composed for this column (a narrower column
    // would need the table recomposed). When none does, it splits from here, as other tables do.
    let whole_height = whole_shown_height(&heights, header, body_end, o);
    if pp.keep_all_lines && y + whole_height > col.y1 + 0.01 {
        let here = cur.clone();
        let mut found = None;
        while found.is_none() {
            cur.next_column(cols);
            if !skip_path_frames(cur, frames) {
                break;
            }
            let c = col_rect(cur);
            if c.y0 + whole_height <= c.y1 + 0.01 && pp.left_indent + total_w + pp.right_indent <= c.width() + 0.01 {
                found = Some(c);
            }
        }
        match found {
            Some(c) => {
                col = c;
                y = c.y0;
                // The table sits in this column: its offset is this column's, and its cells are
                // set for the page (and side of the spine) of the frame it landed in.
                (x_off, pinned_to_start) = offset_in(c);
                if !same_page(host, &frames[cur.fi]) {
                    host = &frames[cur.fi];
                    layouts = compose_all(host);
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
                out.entry(r * nc + c).or_insert_with(|| compose_cell(doc, &table.cells[r * nc + c], cell_w(r, c), &cell_opts_of(r * nc + c), frame));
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
    let footer_in = |cur: &Cursor| footer_shows(o, frames, cols, cur);
    // The fragment that ends the body shows the footer rows unless Skip Last hides them.
    let last_footer_h = if o.skip_last_footer { 0.0 } else { footer_h };
    // The frame of the last emitted fragment; whether one showed the header rows; where the last
    // footer rows of a fragment that does not end the body went (frame, fragment index).
    let mut prev_fi: Option<usize> = None;
    let mut header_shown = false;
    let mut last_footer: Option<(usize, usize)> = None;
    let mut header_here = !o.skip_first_header;
    place_rows(shown(header_here, 0..header), &mut y, false, &mut frag_rows);
    let mut footer_here = footer_in(cur);
    // Table rows do not add story footnotes; cell-local notes are composed separately.
    let column_reserve = |notes: &mut crate::notes::Notes, cur: &Cursor, col: Rect| {
        let note_w = notes.area(&cols[cur.fi], cur.col).map_or(col.width(), |a| a.width());
        let column = crate::notes::NoteColumn { frame_index: cur.fi, column_index: cur.col, width: note_w, frame: &frames[cur.fi] };
        notes.reserve(doc, column, &[], opts)
    };
    let mut reserve = column_reserve(notes, cur, col);
    let mut r = header;
    let mut forced: Option<StartParagraph> = None;
    let mut loose = 0;
    let mut started = None;
    loop {
        let bottom = col.y1 - reserve;
        if r >= body_end {
            // A table with no body rows still has to fit its header and footer rows inside the column.
            if y + last_footer_h <= bottom + 0.01 {
                break;
            }
        } else {
            let at_col_top = cur.last_baseline.is_none() && (top - col.y0).abs() < 1e-6;
            // A row its start option has just moved needs no further move.
            let met = started == Some(r) || (r == header && first_row_met == Some((cur.fi, cur.col)));
            forced = forced.or(row_start(table.rows[r].start, body_placed == 0 && at_col_top, cur, frames, doc).filter(|_| !met));
            let room = bottom - (col.y0 + if first_frag || o.repeat_header { sum(0, header) } else { 0.0 });
            // A run is only judged against an empty column once it is at the top of one that its row
            // start doesn't still move on from.
            let at_top = body_placed == 0 && at_col_top && forced.is_none();
            let ge = next_group(&heights, r, (keep_end[r].min(body_end), group_end[r].min(body_end)), room - footer_h, at_top, &mut loose);
            let gh = sum(r, ge);
            // Room is kept for the footer rows only where they show.
            let need_footer = if ge == body_end {
                last_footer_h
            } else if footer_here {
                footer_h
            } else {
                0.0
            };
            if forced.is_none() && y + gh + need_footer <= bottom + 0.01 {
                place_rows(r..ge, &mut y, false, &mut frag_rows);
                body_placed += 1;
                r = ge;
                continue;
            }
        }
        // Continue in the next column / frame.
        if body_placed > 0 {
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
        match forced.take() {
            Some(start) => {
                cur.start(start, cols, frames, doc);
                started = Some(r);
            }
            None => cur.next_column(cols),
        }
        if !skip_path_frames(cur, frames) {
            // Overset: the last footer rows shown are the ones to edit.
            unrepeat_at(out, last_footer, body_end..nr);
            return false;
        }
        col = col_rect(cur);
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
    true
}

/// Type on a path sets one line along the path, so a table never goes there: the cursor moves on
/// to the next frame that is not on a path. False when no frame is left.
fn skip_path_frames(cur: &mut Cursor, frames: &[FrameSpec]) -> bool {
    while frames.get(cur.fi).is_some_and(|f| f.opts.path.is_some()) {
        cur.next_frame();
    }
    cur.fi < frames.len()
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

/// Keep with Next Row: where each row's group ends when the rows kept with the next stay with
/// it (`group_end`: the groups merged cells hold together). A row moves on to the next column
/// only with the rows after it; unlike merged cells, InDesign lets go of the keep when the rows
/// can't fit an empty column.
fn keep_groups(table: &Table, group_end: &[usize], body_end: usize) -> Vec<usize> {
    let mut keep_end = group_end.to_vec();
    for r in (0..body_end).rev() {
        let e = group_end[r];
        // A row with a start option ends the kept run before it, so it can start where it asks.
        if e < body_end && table.rows[e - 1].keep_with_next && table.rows[e].start == StartParagraph::Anywhere {
            keep_end[r] = keep_end[e];
        }
    }
    keep_end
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
        // The rules, shading and borders of paragraphs that are all overset go with them.
        let shown: std::collections::BTreeSet<usize> = frame.lines.iter().map(|l| l.para).collect();
        frame.decos.retain(|d| d.paras.as_ref().is_none_or(|paras| paras.start < paras.end && shown.range(paras.clone()).next().is_some()));
        frame.notes.retain(|note| keep > 0 && note.rect.y1 <= clip_height + 0.01);
        frame.range.end = frame.lines.last().map_or(frame.range.start, |l| l.range.end);
    }
    if let Some(at) = overset_at {
        t.overset_at = Some(at);
    }
    Arc::new(t)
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
            let clip = Rect::new(rect.x0 + cell.insets[1], rect.y0 + cell.insets[0], rect.x1 - cell.insets[3], rect.y1 - cell.insets[2]);
            let space = clip.height() - lay.content_h;
            // Justify by the font-based height, not the ink: cells of one font share a baseline.
            // The ink counts when it reaches deeper, so it never hangs out of the cell.
            let space_align = clip.height() - lay.align_h.max(lay.content_h);
            let dy = match cell.vj {
                VerticalJustification::Center if space_align > 0.0 => space_align / 2.0,
                VerticalJustification::Bottom if space_align > 0.0 => space_align,
                _ => 0.0,
            };
            let overset = space < -0.01 || lay.text.is_overset();
            let text = if overset { clip_overset(lay, clip.height()) } else { lay.text.clone() };
            cells.push(PlacedCell {
                row: r,
                col: c,
                rect,
                fill,
                origin: Point::new(clip.x0, clip.y0 + dy),
                text,
                source: Arc::from(cell.text.text.as_str()),
                clip,
                overset,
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
    let strokes = fragment_strokes(table, rows, heights, colx, x0, bottom, owners);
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

/// The table's alternating row and column strokes, as drawn on body edges no cell supplies.
/// Uniform active groups do not depend on which shared edge starts the pattern. Nonuniform
/// and skipped patterns stay intact in the model until their phase is verified.
fn table_patterns(table: &Table) -> (Option<&CellStroke>, Option<&CellStroke>) {
    fn uniform(p: &Option<designcraft_doc::AltStrokes>) -> Option<&CellStroke> {
        p.as_ref().filter(|p| p.skip_first == 0 && p.skip_last == 0).and_then(|p| p.uniform_stroke())
    }
    (uniform(&table.options.row_strokes), uniform(&table.options.column_strokes))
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
    let (row_pattern, column_pattern) = table_patterns(table);
    let body = table.body_rows();
    let mut out = Vec::new();
    match side {
        0 | 2 => {
            let boundary = if side == 0 { r } else { end_row };
            let above = boundary.checked_sub(1);
            let pattern = if above.is_some_and(|a| body.contains(&a)) && body.contains(&boundary) { row_pattern } else { None };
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
            for rr in r..end_row {
                let other = other_col.and_then(|oc| owner(rr, oc));
                let (left, right) = if side == 1 { (other, me) } else { (me, other) };
                let pattern = if body.contains(&rr) { column_pattern } else { None };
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
) -> Vec<StrokeSeg> {
    let nc = table.ncols();
    let right = x0 + colx.last().copied().unwrap_or(0.0);
    let rtl = table.options.direction == designcraft_doc::TextDirection::RightToLeft;
    let owner = |r: usize, c: usize| {
        let &(r, c) = owners.get(r.checked_mul(nc)?.checked_add(c)?)?;
        Some(((r, c), table.cell(r, c)?))
    };
    let x = |c: usize| colx.get(c).map(|&offset| if rtl { right - offset } else { x0 + offset });
    let (row_stroke, column_stroke) = table_patterns(table);
    let body = table.body_rows();
    let mut strokes = Vec::new();
    for boundary in 0..=rows.len() {
        let before = boundary.checked_sub(1).and_then(|r| rows.get(r));
        let after = rows.get(boundary);
        let y = after.map_or(bottom, |row| row.1);
        let pattern =
            if before.is_some_and(|row| body.contains(&row.0)) && after.is_some_and(|row| body.contains(&row.0)) { row_stroke } else { None };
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
            let (Some(a), Some(b)) = (x(c), x(c + 1)) else { continue };
            let edge = boundary_stroke(table, above, below, 2, 0, pattern);
            push_boundary_stroke(&mut strokes, &mut previous, Point::new(a.min(b), y), Point::new(a.max(b), y), edge);
        }
    }
    let row_segments = strokes.len();
    for boundary in 0..=nc {
        let Some(x) = x(boundary) else { continue };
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
            let Some(&height) = heights.get(r) else { continue };
            let edge = boundary_stroke(table, left, right, 3, 1, if body.contains(&r) { column_stroke } else { None });
            push_boundary_stroke(&mut strokes, &mut previous, Point::new(x, y), Point::new(x, y + height), edge);
        }
    }
    // Shared edges have a single winner; at crossings the stroke priority decides first, then the
    // table's stroke drawing order. Later segments draw on top; the sort is stable.
    let order = table.options.stroke_order;
    let mut keyed: Vec<_> =
        strokes.into_iter().enumerate().map(|(i, (seg, priority))| (stroke_order_key(order, i < row_segments, &seg.stroke), priority, seg)).collect();
    keyed.sort_by_key(|&(key, priority, _)| (priority, key));
    keyed.into_iter().map(|(_, _, seg)| seg).collect()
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
                let local = Point::new(p.x - c.origin.x, p.y - c.origin.y);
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
    /// Moves the fragment's and the cell's own coordinates into frame inner space. Zero for a
    /// cell of a table in the frame's text; for a cell of a nested table, where its container
    /// cell's text sits in the frame.
    pub offset: designcraft_geom::kurbo::Vec2,
    /// The part of the frame where the cell shows: `None` for a cell of a table in the frame's
    /// text, else the intersection of the container cells' rectangles (frame inner space).
    pub clip: Option<Rect>,
}

impl FoundCell<'_> {
    /// Where the cell's text sits in frame inner space.
    pub fn origin(&self) -> Point {
        self.cell.origin + self.offset
    }

    /// Does part of the cell lie outside the container cells that show it (a nested table wider
    /// than its container cell)? A cell of a table in the frame's text is never clipped.
    pub fn is_clipped(&self) -> bool {
        const EPS: f64 = 1e-6;
        self.clip.is_some_and(|k| {
            let r = self.cell.rect + self.offset;
            r.x0 < k.x0 - EPS || r.x1 > k.x1 + EPS || r.y0 < k.y0 - EPS || r.y1 > k.y1 + EPS
        })
    }
}

/// The cell at (`row`, `col`) of table `table`, anywhere in the frames' tables or in tables
/// nested in their cells. The first non-repeated placement wins, else the first.
pub fn find_cell_placed(cs: &ComposedStory, table: u64, row: usize, col: usize) -> Option<FoundCell<'_>> {
    let mut found = None;
    for (fi, ft) in cs.frames.iter().enumerate() {
        if search_cell(
            ft,
            (table, row, col),
            Within { frame: fi, offset: designcraft_geom::kurbo::Vec2::ZERO, clip: None, depth: 0, repeated: false },
            &mut found,
        ) {
            break;
        }
    }
    found
}

/// Where a nested frame text sits during [`search_cell`].
#[derive(Clone, Copy)]
struct Within {
    frame: usize,
    offset: designcraft_geom::kurbo::Vec2,
    clip: Option<Rect>,
    depth: usize,
    /// A container cell is a repeated header or footer cell, so every cell in it is too.
    repeated: bool,
}

/// Depth-first search of `ft`'s tables for a cell; true once a non-repeated placement is found.
fn search_cell<'a>(ft: &'a crate::FrameText, (table, row, col): (u64, usize, usize), at: Within, found: &mut Option<FoundCell<'a>>) -> bool {
    let Within { frame, offset, clip, depth, repeated } = at;
    for t in &ft.tables {
        if t.table == table
            && let Some(cell) = t.cell(row, col)
        {
            let hit = FoundCell { frame, frag: t, cell, offset, clip };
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
            let shown = c.rect + offset;
            let clip = Some(clip.map_or(shown, |k| k.intersect(shown)));
            let at = Within { frame, offset: offset + c.origin.to_vec2(), clip, depth: depth + 1, repeated: repeated || c.repeated };
            if search_cell(inner, (table, row, col), at, found) {
                return true;
            }
        }
    }
    false
}

/// Every fragment of table `table` in `ft`, nested ones included, each with the offset into
/// frame inner space and the part of the frame where it shows (see [`FoundCell`]).
pub fn table_frags(ft: &crate::FrameText, table: u64) -> Vec<(&TableFrag, designcraft_geom::kurbo::Vec2, Option<Rect>)> {
    fn walk<'a>(
        ft: &'a crate::FrameText,
        table: u64,
        offset: designcraft_geom::kurbo::Vec2,
        clip: Option<Rect>,
        depth: usize,
        out: &mut Vec<(&'a TableFrag, designcraft_geom::kurbo::Vec2, Option<Rect>)>,
    ) {
        for t in &ft.tables {
            if t.table == table {
                out.push((t, offset, clip));
            }
            if depth >= designcraft_doc::TABLE_LOOKUP_DEPTH {
                continue;
            }
            for c in &t.cells {
                let Some(inner) = c.text.frames.first().filter(|f| c.graphic.is_none() && !f.tables.is_empty()) else { continue };
                let shown = c.rect + offset;
                let clip = Some(clip.map_or(shown, |k| k.intersect(shown)));
                walk(inner, table, offset + c.origin.to_vec2(), clip, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(ft, table, designcraft_geom::kurbo::Vec2::ZERO, None, 0, &mut out);
    out
}

/// Frame index and placed cell for a cell address (the first, non-repeated occurrence), also
/// in nested tables. The cell's own coordinates are those of its table's container; see
/// [`find_cell_placed`] for where it lies in the frame.
pub fn find_cell(cs: &ComposedStory, table: u64, row: usize, col: usize) -> Option<(usize, &TableFrag, &PlacedCell)> {
    find_cell_placed(cs, table, row, col).map(|f| (f.frame, f.frag, f.cell))
}

/// Caret geometry for byte `pos` of a cell's story, in frame inner space:
/// (frame index, x, baseline, ascent, descent). For a cell of a nested table it lies in the
/// container cell's rectangle only where the cell shows; see [`find_cell_placed`]'s `clip`.
pub fn cell_caret(cs: &ComposedStory, table: u64, row: usize, col: usize, pos: usize) -> Option<(usize, f64, f64, f64, f64)> {
    let f = find_cell_placed(cs, table, row, col)?;
    let o = f.origin();
    match crate::caret(&f.cell.text, pos) {
        Some((_, x, bl, a, d)) => Some((f.frame, x + o.x, bl + o.y, a, d)),
        None => Some((f.frame, o.x, o.y + 10.0, 9.0, 3.0)),
    }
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
}

#[cfg(test)]
mod border_tests;
