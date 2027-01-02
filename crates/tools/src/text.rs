//! Type tool (T): click in a frame to place the caret, drag in a frame to select text, drag on
//! empty canvas to draw a new text frame, click on empty canvas to deselect. Keys move the caret / delete; typing goes through
//! `text.insert` (sent by the UI as text input). Dragging a table's row or column border resizes
//! it (`table.resizeBorder`); with Alt pressed during the drag it adds or removes rows or columns
//! (`table.dragTracks`). Dragging the lower-end corner of a table laid out in one frame resizes the
//! whole table (`table.resizeTable`). Clicking or dragging a table's top edge, start edge, or top-start
//! corner selects columns, rows, or the whole table (`table.select`).
//!
//! IME: the marked text of a composition is a preview of `text.insert` at the caret (so it lays
//! out in place like typed text), underlined, until the IME commits it (one `text.insert`, one
//! undo step) or clears it (the preview goes, leaving no undo step). A delete-surrounding batch
//! is one `text.deleteSurrounding` instead; the engine runs it through the command pipeline.

use std::ops::Range;

use designcraft_compose as compose;
use designcraft_doc::{ItemId, SpreadRef, StoryId, TextSel};
use designcraft_geom::{Affine, Point, Rect, Vec2};
use serde_json::json;

use crate::{
    Action, Cursor, Mods, Overlay, OverlayRole, PointerEvent, PointerKind, Tool, ToolContext, ToolKey,
    frame::{measure_overlay, snapped_drag_rect},
    rect_json, spread_json,
};

/// IME marked text shown at the caret through a preview of `text.insert`, not yet typed.
#[derive(Clone, Debug, PartialEq)]
struct Preedit {
    text: String,
    /// The clause being converted (empty: the IME's cursor), in bytes of `text`.
    active: Option<Range<usize>>,
}

#[derive(Default)]
pub struct TypeTool {
    /// Vertical Type Tool: frames it draws set text vertically.
    pub vertical: bool,
    start: Option<Point>,
    /// Snapped press anchor while drawing a new text frame, captured once before the preview frame
    /// enters the document so later drag events never re-snap against it.
    draw_anchor: Option<(SpreadRef, Point)>,
    /// Current canvas pointer position while drawing a new text frame (for the size readout).
    cur: Point,
    /// Latest preview rectangle while drawing a new text frame (spread space).
    draw_rect: Option<Rect>,
    /// Caret frame before `Begin`, so a refused or failed preview never excludes the user's old frame.
    pre_drag_frame: Option<ItemId>,
    selecting: Option<u64>,
    drawing: bool,
    /// A press on an empty frame: (frame, press point in spread space). A click turns it into a
    /// text frame with the caret in it; a drag draws a new text frame over it, as in InDesign.
    convert: Option<(u64, Point)>,
    /// A press near the top-left corner of a margin or column: a click creates a text frame of
    /// that column/margin size; a drag draws a custom text frame instead.
    corner_frame: Option<(SpreadRef, Rect)>,
    /// A press on a table whose whole rows or columns are selected: (frame, press point in
    /// spread space) — a drag moves them (copies them with Alt held at the release), a click
    /// places the caret.
    cell_drag: Option<(u64, Point)>,
    /// Snap guides while drawing a frame.
    guides: Vec<Overlay>,
    /// The press selected a word, line, paragraph or story (several clicks): a drag extends the
    /// selection by that unit (#981).
    unit: Option<&'static str>,
    preedit: Option<Preedit>,
    /// A press on a table row or column border: a drag resizes it.
    border: Option<BorderDrag>,
    /// A press on a table's lower-end corner: a drag resizes the whole table.
    corner: Option<CornerDrag>,
    /// A press on a table's top edge, start edge, or top-start corner: selects columns, rows, or
    /// the whole table, and extends across tracks while dragged.
    edge: Option<EdgeSelect>,
    /// A press on empty page or pasteboard: a click (with or without Shift) deselects, as in
    /// InDesign; a drag draws a new text frame instead.
    deselect: bool,
}

/// Reach outside a table's outer edge (in screen pixels) for row, column, and table selection.
const EDGE_OUTER_PX: f64 = 4.0;

/// A table selection edge hit on hover or press, with the frame's canvas → inner-space mapping.
#[derive(Clone, Copy)]
struct EdgeHit {
    frame: ItemId,
    story: StoryId,
    hit: compose::TableEdgeHit,
    inv: Affine,
    cursor: Cursor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgeAxis {
    Column,
    Row,
    Table,
}

/// Active column, row, or table selection started on a table's outer edge.
#[derive(Clone, Copy)]
struct EdgeSelect {
    frame: ItemId,
    story: StoryId,
    table: u64,
    axis: EdgeAxis,
    anchor: (usize, usize),
    last: (usize, usize),
    last_frame: ItemId,
    frag_rect: Rect,
    inv: Affine,
    cursor: Cursor,
}

/// Map a canvas-space inward direction vector (`+x` right, `+y` down) to the 8-way selection arrow.
fn select_cursor(d: Vec2) -> Cursor {
    if !(d.x.is_finite() && d.y.is_finite()) || (d.x == 0.0 && d.y == 0.0) {
        return Cursor::TableSelectS;
    }
    let idx = (d.y.atan2(d.x) / std::f64::consts::FRAC_PI_4).round().rem_euclid(8.0) as usize;
    match idx {
        0 => Cursor::TableSelectE,
        1 => Cursor::TableSelectSe,
        2 => Cursor::TableSelectS,
        3 => Cursor::TableSelectSw,
        4 => Cursor::TableSelectW,
        5 => Cursor::TableSelectNw,
        6 => Cursor::TableSelectN,
        _ => Cursor::TableSelectNe,
    }
}

enum FrameEdge {
    Hit(EdgeHit),
    Occluded,
    Miss,
}

fn edge_at_frame(
    cx: &ToolContext,
    sr: SpreadRef,
    it: &designcraft_doc::Item,
    pos: Point,
    stories: &mut std::collections::HashMap<StoryId, std::sync::Arc<compose::ComposedStory>>,
) -> FrameEdge {
    let Some(sid) = it.text_frame().map(|tf| tf.story) else { return FrameEdge::Miss };
    let Some(story) = cx.doc.story(sid) else { return FrameEdge::Miss };
    if story.tables.is_empty() {
        return FrameEdge::Miss;
    }
    let xf = cx.layout.xf(sr) * cx.doc.text_xf(it);
    let det = xf.determinant().abs();
    if !(det.is_finite() && det > 1e-12) {
        return FrameEdge::Miss;
    }
    let inv = xf.inverse();
    let local = inv * pos;
    let cs = stories.entry(sid).or_insert_with(|| cx.cache.get(cx.doc, sid, None));
    let Some(fi) = cs.frames.iter().position(|f| f.frame == it.id) else {
        return FrameEdge::Miss;
    };
    if let Some(hit) = compose::hit_table_edge(cs, fi, &story.tables, local, cx.tol(EDGE_OUTER_PX) / det.sqrt()) {
        let d_inner = match hit.edge {
            compose::TableEdge::Column(_) => Vec2::new(0.0, 1.0),
            compose::TableEdge::Row(_) => Vec2::new(if hit.rtl { -1.0 } else { 1.0 }, 0.0),
            compose::TableEdge::Table => Vec2::new(if hit.rtl { -1.0 } else { 1.0 }, 1.0),
        };
        let origin = xf * Point::ORIGIN;
        let d = (xf * Point::new(d_inner.x, d_inner.y)) - origin;
        return FrameEdge::Hit(EdgeHit { frame: it.id, story: sid, hit, inv, cursor: select_cursor(d) });
    }
    if cs.frames[fi].tables.iter().any(|t| t.rect.contains(local)) {
        return FrameEdge::Occluded;
    }
    FrameEdge::Miss
}

/// The table selection edge (top edge, start edge, or top-start corner) near canvas point `pos`.
fn edge_at(cx: &ToolContext, pos: Point) -> Option<EdgeHit> {
    let (sr, sp) = cx.layout.spread_at(pos)?;
    let spread = cx.doc.spread(sr)?;
    let has_tables = spread.items.iter().any(|it| it.text_frame().and_then(|tf| cx.doc.story(tf.story)).is_some_and(|s| !s.tables.is_empty()));
    if !has_tables {
        return None;
    }
    let is_parent = matches!(sr, SpreadRef::Parent(_));
    let hit_tol = cx.tol(4.0);
    let mut items: Vec<&designcraft_doc::Item> = spread.items.iter().map(std::sync::Arc::as_ref).collect();
    items.sort_by_key(|it| cx.doc.layer_rank(it.layer));
    let mut stories = std::collections::HashMap::new();
    for it in items.into_iter().rev() {
        let layer = cx.doc.layer(it.layer);
        if it.hidden || layer.is_some_and(|l| !l.visible || l.locked) || (is_parent && it.locked) {
            continue;
        }
        match edge_at_frame(cx, sr, it, pos, &mut stories) {
            FrameEdge::Hit(hit) => return Some(hit),
            FrameEdge::Occluded => return None,
            FrameEdge::Miss => {}
        }
        if designcraft_doc::edit_hit(it, sp, hit_tol) {
            return None;
        }
    }
    None
}

fn edge_anchor(cx: &ToolContext, story: StoryId, table: u64, axis: EdgeAxis, idx: usize, shift: bool) -> (usize, usize) {
    if !shift || axis == EdgeAxis::Table {
        return (idx, idx);
    }
    let Some(t) = cx.doc.story(story).and_then(|s| s.find_table(table)) else {
        return (idx, idx);
    };
    let (nr, nc) = (t.nrows(), t.ncols());
    if let Some(ts) = cx.selection.cells.filter(|ts| ts.story == story && ts.table == table) {
        let r = ts.range;
        return match axis {
            EdgeAxis::Column if !(r.c0 == 0 && r.c1 + 1 == nc && !(r.r0 == 0 && r.r1 + 1 == nr)) => (r.c0, r.c1),
            EdgeAxis::Row if !(r.r0 == 0 && r.r1 + 1 == nr && !(r.c0 == 0 && r.c1 + 1 == nc)) => (r.r0, r.r1),
            _ => (idx, idx),
        };
    }
    if let Some(c) = cx.selection.text.filter(|t| t.story == story).and_then(|t| t.cell).filter(|c| c.table == table && c.footnote_id().is_none()) {
        return match axis {
            EdgeAxis::Column => (c.col, c.col),
            EdgeAxis::Row => (c.row, c.row),
            EdgeAxis::Table => (idx, idx),
        };
    }
    (idx, idx)
}

fn edge_select_preview(story: StoryId, table: u64, frame: ItemId, axis: EdgeAxis, range: (usize, usize)) -> Action {
    let params = match axis {
        EdgeAxis::Column => json!({"story": story.0, "table": table, "frame": frame.0, "cols": [range.0, range.1], "what": "column"}),
        EdgeAxis::Row => json!({"story": story.0, "table": table, "frame": frame.0, "rows": [range.0, range.1], "what": "row"}),
        EdgeAxis::Table => json!({"story": story.0, "table": table, "frame": frame.0, "what": "table"}),
    };
    Action::Preview("table.select".into(), params)
}

/// A table border under the pointer, and the frame's canvas → inner-space mapping.
#[derive(Clone, Copy)]
struct BorderDrag {
    frame: u64,
    story: u64,
    hit: compose::BorderHit,
    /// Canvas → frame inner space (through rotations, scaling and turned spreads).
    inv: Affine,
    /// Press point in frame inner space.
    start: Point,
    begun: bool,
    /// The border runs vertically on the canvas (column borders on an unrotated frame).
    horizontal_drag: bool,
}

/// The first table part `part` finds at canvas point `pos`, asking the frames of the spread there
/// frontmost first. A table wider than its frame overflows it, so a frame with tables is asked even
/// where `pos` lies outside its outline. An item under `pos`, or a table body there, hides what lies
/// behind it. A part found in a locked frame gives `None` and also hides what lies behind it.
fn table_part_at<T>(cx: &ToolContext, pos: Point, mut part: impl FnMut(&designcraft_doc::Item) -> Option<T>) -> Option<T> {
    let tol = cx.tol(4.0);
    let (sr, sp) = cx.layout.spread_containing(pos, tol)?;
    let spread = cx.doc.spread(sr)?;
    let is_parent = matches!(sr, SpreadRef::Parent(_));
    let mut items: Vec<&designcraft_doc::Item> = spread.items.iter().map(std::sync::Arc::as_ref).collect();
    items.sort_by_key(|it| cx.doc.layer_rank(it.layer));
    for it in items.into_iter().rev() {
        let layer = cx.doc.layer(it.layer);
        if it.hidden || layer.is_some_and(|l| !l.visible || l.locked) || (is_parent && it.locked) {
            continue;
        }
        if let Some(found) = part(it) {
            return (!it.locked).then_some(found);
        }
        if designcraft_doc::edit_hit(it, sp, tol) || over_table_body(cx, it, pos) {
            return None;
        }
    }
    None
}

/// Whether canvas point `pos` lies on a table that text frame `it` lays out, inside the frame or
/// overflowing it.
fn over_table_body(cx: &ToolContext, it: &designcraft_doc::Item, pos: Point) -> bool {
    let Some(sid) = it.text_frame().map(|tf| tf.story) else { return false };
    if cx.doc.story(sid).is_none_or(|s| s.tables.is_empty()) {
        return false;
    }
    let Some(xf) = cx.item_canvas_xf(it.id).map(|x| x * cx.doc.text_xf(it)) else { return false };
    let det = xf.determinant().abs();
    if !(det.is_finite() && det > 1e-12) {
        return false;
    }
    let local = xf.inverse() * pos;
    let cs = cx.cache.get(cx.doc, sid, None);
    cs.frames.iter().find(|f| f.frame == it.id).is_some_and(|f| f.tables.iter().any(|t| t.rect.contains(local)))
}

/// The row or column border of a table near canvas point `pos`, in an unlocked text frame. The far
/// border of a table wider than its frame counts too.
fn border_at(cx: &ToolContext, pos: Point) -> Option<BorderDrag> {
    table_part_at(cx, pos, |it| border_in(cx, it, pos))
}

/// The row or column border near canvas point `pos` of a table that text frame `it` lays out.
fn border_in(cx: &ToolContext, it: &designcraft_doc::Item, pos: Point) -> Option<BorderDrag> {
    let id = it.id;
    let sid = it.text_frame()?.story;
    let story = cx.doc.story(sid)?;
    if story.tables.is_empty() {
        return None;
    }
    let xf = cx.item_canvas_xf(id)? * cx.doc.text_xf(it);
    let det = xf.determinant().abs();
    if !(det.is_finite() && det > 1e-12) {
        return None;
    }
    let inv = xf.inverse();
    let start = inv * pos;
    let cs = cx.cache.get(cx.doc, sid, None);
    let fi = cs.frames.iter().position(|f| f.frame == id)?;
    let hit = compose::hit_border(&cs, fi, &story.tables, start, cx.tol(4.0) / det.sqrt())?;
    let axis = if hit.column { Point::new(1.0, 0.0) } else { Point::new(0.0, 1.0) };
    let v = (xf * axis) - (xf * Point::ORIGIN);
    Some(BorderDrag { frame: id.0, story: sid.0, hit, inv, start, begun: false, horizontal_drag: v.x.abs() >= v.y.abs() })
}

impl BorderDrag {
    fn cursor(&self) -> Cursor {
        if self.horizontal_drag { Cursor::ResizeH } else { Cursor::ResizeV }
    }

    /// Begin (once) and preview the resize for the pointer at canvas `pos`; with `alt`, adding or
    /// removing rows or columns instead. Each preview starts from the press snapshot, so Alt may go
    /// down or up at any time during the drag.
    fn drag(&mut self, pos: Point, keep: bool, alt: bool) -> Vec<Action> {
        let d = (self.inv * pos) - self.start;
        let mut delta = if self.hit.column { d.x } else { d.y };
        if self.hit.mirrored {
            delta = -delta;
        }
        if !delta.is_finite() {
            return vec![];
        }
        let mut out = vec![];
        if !self.begun {
            self.begun = true;
            out.push(Action::Begin(if self.hit.column { "Resize Column" } else { "Resize Row" }.into()));
        }
        let mut p = json!({
            "frame": self.frame,
            "story": self.story,
            "table": self.hit.table,
            "axis": if self.hit.column { "column" } else { "row" },
            "index": self.hit.index,
            "delta": delta,
        });
        let cmd = if alt {
            "table.dragTracks"
        } else {
            p["keepTableSize"] = json!(keep);
            "table.resizeBorder"
        };
        out.push(Action::Preview(cmd.into(), p));
        out
    }
}

/// A table's lower-end corner under the pointer, and the frame's canvas → inner-space mapping.
#[derive(Clone, Copy)]
struct CornerDrag {
    frame: u64,
    story: u64,
    hit: compose::table::CornerHit,
    /// Canvas → frame inner space.
    inv: Affine,
    /// Press point in frame inner space.
    start: Point,
    begun: bool,
    cursor: Cursor,
}

/// The lower-end corner of a one-fragment table near canvas point `pos`, in an unlocked text
/// frame. It wins over the bottom and end edges that meet there. The corner of a table wider than
/// its frame counts too.
fn corner_at(cx: &ToolContext, pos: Point) -> Option<CornerDrag> {
    table_part_at(cx, pos, |it| corner_in(cx, it, pos))
}

/// The lower-end corner near canvas point `pos` of a one-fragment table that text frame `it` lays out.
fn corner_in(cx: &ToolContext, it: &designcraft_doc::Item, pos: Point) -> Option<CornerDrag> {
    let id = it.id;
    let sid = it.text_frame()?.story;
    let story = cx.doc.story(sid)?;
    if story.tables.is_empty() {
        return None;
    }
    let xf = cx.item_canvas_xf(id)? * cx.doc.text_xf(it);
    let det = xf.determinant().abs();
    if !(det.is_finite() && det > 1e-12) {
        return None;
    }
    let inv = xf.inverse();
    let start = inv * pos;
    let cs = cx.cache.get(cx.doc, sid, None);
    let fi = cs.frames.iter().position(|f| f.frame == id)?;
    let hit = compose::table::hit_table_corner(&cs, fi, &story.tables, start, cx.tol(4.0) / det.sqrt())?;
    // The diagonal the corner moves along (outwards: end and down), as the canvas shows it.
    let out = Point::new(if hit.mirrored { -1.0 } else { 1.0 }, 1.0);
    let v = (xf * out) - (xf * Point::ORIGIN);
    let cursor = if v.x * v.y >= 0.0 { Cursor::ResizeNwSe } else { Cursor::ResizeNeSw };
    Some(CornerDrag { frame: id.0, story: sid.0, hit, inv, start, begun: false, cursor })
}

impl CornerDrag {
    /// Begin (once) and preview the table resize for the pointer at canvas `pos`.
    fn drag(&mut self, pos: Point, proportional: bool) -> Vec<Action> {
        let d = (self.inv * pos) - self.start;
        let dx = if self.hit.mirrored { -d.x } else { d.x };
        if !(dx.is_finite() && d.y.is_finite()) {
            return vec![];
        }
        let mut out = vec![];
        if !self.begun {
            self.begun = true;
            out.push(Action::Begin("Resize Table".into()));
        }
        out.push(Action::Preview(
            "table.resizeTable".into(),
            json!({
                "frame": self.frame,
                "story": self.story,
                "table": self.hit.table,
                "dx": dx,
                "dy": d.y,
                "proportional": proportional,
            }),
        ));
        out
    }
}

/// Are whole rows or whole columns of a table selected?
fn whole_rows_or_cols(cx: &ToolContext) -> bool {
    let Some(ts) = cx.selection.cells else { return false };
    let Some(t) = cx.doc.story(ts.story).and_then(|s| s.find_table(ts.table)) else { return false };
    let r = ts.range;
    (r.c0 == 0 && r.c1 + 1 == t.ncols()) || (r.r0 == 0 && r.r1 + 1 == t.nrows())
}

/// Is canvas point `pos` over a cell of the selected whole rows or columns (where a press starts
/// dragging them)? Cells of a table wider than its frame count where they overflow it too.
fn over_selected_tracks(cx: &ToolContext, pos: Point) -> bool {
    selected_tracks_frame(cx, pos).is_some()
}

/// The unlocked text frame laying out the cell of the selected whole rows or columns under canvas
/// point `pos`, inside the frame or where the table overflows it.
fn selected_tracks_frame(cx: &ToolContext, pos: Point) -> Option<ItemId> {
    if !whole_rows_or_cols(cx) {
        return None;
    }
    let ts = cx.selection.cells?;
    table_part_at(cx, pos, |it| {
        let sid = it.text_frame()?.story;
        if cx.doc.story(sid).is_none_or(|s| s.tables.is_empty()) {
            return None;
        }
        let xf = cx.item_canvas_xf(it.id)? * cx.doc.text_xf(it);
        let det = xf.determinant().abs();
        if !(det.is_finite() && det > 1e-12) {
            return None;
        }
        let cs = cx.cache.get(cx.doc, sid, None);
        let fi = cs.frames.iter().position(|f| f.frame == it.id)?;
        // A cell of any table here ends the search: only the selected tracks' cells start a drag.
        compose::hit_cell(&cs, fi, xf.inverse() * pos)
            .map(|(table, r, c, _)| (sid == ts.story && table == ts.table && ts.range.contains(r, c)).then_some(it.id))
    })
    .flatten()
}

impl TypeTool {
    pub fn vertical() -> Self {
        TypeTool { vertical: true, ..Default::default() }
    }
}

/// The text an IME commit types: `\r` becomes a paragraph break, and other control characters
/// are dropped (Tab and the line break stay). The engine and the UI share this so a commit's
/// exact accepted text is known without inspecting the document.
pub fn ime_commit_text(text: &str) -> String {
    text.chars().map(|c| if c == '\r' { '\n' } else { c }).filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
}

/// Byte range in `s` of the characters `r` (IME ranges count characters; carets count bytes).
/// `None` when `r` runs past the end of `s` or backwards.
fn char_range_to_bytes(s: &str, r: Range<usize>) -> Option<Range<usize>> {
    let n = s.chars().count();
    let byte = |c: usize| if c == n { Some(s.len()) } else { s.char_indices().nth(c).map(|(i, _)| i) };
    let (a, b) = (byte(r.start)?, byte(r.end)?);
    (a <= b).then_some(a..b)
}

/// Text space → canvas for frame `fid` (with the quarter turn of a vertical frame).
fn text_canvas_xf(cx: &ToolContext, fid: ItemId) -> Option<Affine> {
    Some(cx.item_canvas_xf(fid)? * cx.doc.text_xf(cx.doc.item(fid)?))
}

/// Where the marked text starts: the preview typed it just before the caret.
fn marked_start(cx: &ToolContext, ts: TextSel, p: &Preedit) -> usize {
    let text = cx.doc.text_story(ts.story, ts.cell).map_or("", |s| s.text.as_str());
    designcraft_doc::story::floor_char_boundary(text, ts.focus.saturating_sub(p.text.len()))
}

/// A line in a frame's text space: `m` takes it to canvas space, and `clip`, where set, is the
/// part of that space where it shows (the container cells of a nested table's cell).
#[derive(Clone, Copy)]
struct TextSeg {
    a: Point,
    b: Point,
    m: Affine,
    clip: Option<Rect>,
}

impl TextSeg {
    /// The whole line in canvas space, shown or not.
    fn canvas(self) -> (Point, Point) {
        (self.m * self.a, self.m * self.b)
    }

    /// The part of the line inside its clip, in canvas space; `None` when no part of it shows.
    fn shown(self) -> Option<(Point, Point)> {
        let (a, b) = match self.clip {
            Some(k) => clip_segment(self.a, self.b, k)?,
            None => (self.a, self.b),
        };
        Some((self.m * a, self.m * b))
    }
}

/// The part of segment `a`-`b` inside `k` (Liang-Barsky); `None` when no part of it is.
fn clip_segment(a: Point, b: Point, k: Rect) -> Option<(Point, Point)> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-d.x, a.x - k.x0), (d.x, k.x1 - a.x), (-d.y, a.y - k.y0), (d.y, k.y1 - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    (t0 < t1).then(|| (a + d * t0, a + d * t1))
}

/// The caret line (top, bottom) at byte `pos` of the selection's text, in its frame's text
/// space, with the clip of a nested table's cell; `None` when `pos` isn't composed (overset).
fn caret_line(cx: &ToolContext, ts: TextSel, pos: usize) -> Option<TextSeg> {
    let cs = cx.cache.get(cx.doc, ts.story, None);
    // A cell's caret runs across its line, which turned text turns with it.
    if let Some(c) = ts.cell.filter(|c| c.footnote_id().is_none()) {
        let f = compose::find_cell_placed(&cs, c.table, c.row, c.col)?;
        let m = text_canvas_xf(cx, cs.frames.get(f.frame)?.frame)?;
        let (top, bottom) = f.cell.caret_line(pos);
        // A cell of a nested table shows only inside its container cells.
        return Some(TextSeg { a: f.xf * top, b: f.xf * bottom, m, clip: f.clip });
    }
    let (fi, x, bl, asc, desc) = match ts.cell {
        Some(c) => compose::note_caret(&cs, c.footnote_id()?, pos)?,
        None => compose::caret(&cs, pos)?,
    };
    let ft = cs.frames.get(fi)?;
    let m = text_canvas_xf(cx, ft.frame)?;
    // Type on a path: the caret stands across the path where it is along it.
    let map = cx.doc.item(ft.frame).filter(|_| ts.cell.is_none()).and_then(|it| compose::PathTextMap::new(it, ft));
    let on = |p: Point| map.as_ref().map_or(p, |map| map.to_path(p));
    Some(TextSeg { a: on(Point::new(x, bl - asc)), b: on(Point::new(x, bl + desc)), m, clip: None })
}

/// The caret line (top, bottom) in canvas space at the moving end of the text selection (the end
/// Shift-arrows move), wherever the selection is: body text, a table cell or a footnote. `None`
/// with no text selection, where that end isn't composed (overset), or where it is clipped away
/// (a nested table's cell outside its container cells).
pub fn text_caret(cx: &ToolContext) -> Option<(Point, Point)> {
    let ts = cx.selection.text?;
    caret_line(cx, ts, ts.focus)?.shown()
}

/// Underlines under bytes `r` of the selection's text, in their frames' text space.
fn underlines(cx: &ToolContext, ts: TextSel, r: Range<usize>) -> Vec<TextSeg> {
    let mut out = Vec::new();
    // `place`: takes the lines' own space into the frame's text space.
    let mut add = |lines: &[compose::Line], m: Affine, place: Affine, clip: Option<Rect>| {
        for l in lines {
            let (s, e) = (r.start.max(l.range.start), r.end.min(l.range.end));
            if s < e {
                for q in compose::highlight_quads(l, s, e, false) {
                    out.push(TextSeg { a: place * q[3], b: place * q[2], m, clip });
                }
            }
        }
    };
    let cs = cx.cache.get(cx.doc, ts.story, None);
    match ts.cell {
        // A cell's or footnote's text is composed on its own and placed in the frame.
        Some(c) => {
            let found = match c.footnote_id() {
                Some(id) => compose::find_note(&cs, id).map(|(fi, n)| (fi, Affine::translate(n.origin.to_vec2()), n.text.clone(), None)),
                None => compose::find_cell_placed(&cs, c.table, c.row, c.col).map(|f| (f.frame, f.text_xf(), f.cell.text.clone(), f.clip)),
            };
            if let Some((fi, place, text, clip)) = found
                && let Some(m) = cs.frames.get(fi).and_then(|ft| text_canvas_xf(cx, ft.frame))
                && let Some(ft) = text.frames.first()
            {
                add(&ft.lines, m, place, clip);
            }
        }
        None => {
            for ft in &cs.frames {
                if let Some(m) = text_canvas_xf(cx, ft.frame) {
                    add(&ft.lines, m, Affine::IDENTITY, None);
                }
            }
        }
    }
    out
}

/// The frontmost item under canvas point `p` that a Type tool click places a caret into:
/// any text frame (locked ones too, as in InDesign) or an unlocked empty frame that becomes one.
fn text_target_at(cx: &ToolContext, p: Point) -> Option<(ItemId, bool)> {
    let (_, id) = cx.hit(p)?;
    let it = cx.doc.item(id)?;
    if matches!(it.content, designcraft_doc::Content::Graphic(_) | designcraft_doc::Content::Group { .. }) {
        return None;
    }
    (it.is_text_frame() || !it.locked).then_some((id, it.is_text_frame()))
}

/// The column (or margin box, for a single column) whose top-left corner lies within the guide
/// snap zone of canvas point `pos`.
fn column_corner_at(cx: &ToolContext, pos: Point) -> Option<(SpreadRef, Rect)> {
    if !cx.snap.snap_to_guides || !cx.snap.show_guides {
        return None;
    }
    let zone = cx.snap.zone_px;
    if !zone.is_finite() || zone <= 0.0 {
        return None;
    }
    let tol = cx.tol(zone);
    if !tol.is_finite() || tol <= 0.0 {
        return None;
    }
    let (sr, sp) = cx.layout.spread_at(pos)?;
    let spread = cx.doc.spread(sr)?;
    let mut best: Option<(f64, Rect)> = None;
    for page in &spread.pages {
        for col in page.column_rects() {
            if !(col.x0.is_finite() && col.y0.is_finite() && col.x1.is_finite() && col.y1.is_finite()) || col.width() <= 0.0 || col.height() <= 0.0 {
                continue;
            }
            let dx = (sp.x - col.x0).abs();
            let dy = (sp.y - col.y0).abs();
            if dx <= tol && dy <= tol {
                let d = dx.hypot(dy);
                if d.is_finite() && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, col));
                }
            }
        }
    }
    best.map(|(_, r)| (sr, r))
}

impl TypeTool {
    fn pointer_down(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        self.start = Some(ev.pos);
        self.draw_anchor = None;
        self.cur = ev.pos;
        self.draw_rect = None;
        self.pre_drag_frame = None;
        self.drawing = false;
        self.selecting = None;
        self.cell_drag = None;
        self.unit = None;
        self.border = None;
        self.corner = None;
        self.edge = None;
        self.convert = None;
        self.corner_frame = None;
        self.deselect = false;
        if ev.kind == PointerKind::Down
            && let Some(c) = corner_at(cx, ev.pos)
        {
            self.corner = Some(c);
            return vec![];
        }
        let on_border = border_at(cx, ev.pos);
        if ev.kind == PointerKind::Down
            && let Some(b) = on_border
        {
            self.border = Some(b);
            return vec![];
        }
        if on_border.is_none()
            && let Some(e) = edge_at(cx, ev.pos)
        {
            let (axis, anchor, range) = match e.hit.edge {
                compose::TableEdge::Column(c) => {
                    let a = edge_anchor(cx, e.story, e.hit.table, EdgeAxis::Column, c, ev.mods.shift);
                    (EdgeAxis::Column, a, (a.0.min(c), a.1.max(c)))
                }
                compose::TableEdge::Row(r) => {
                    let a = edge_anchor(cx, e.story, e.hit.table, EdgeAxis::Row, r, ev.mods.shift);
                    (EdgeAxis::Row, a, (a.0.min(r), a.1.max(r)))
                }
                compose::TableEdge::Table => (EdgeAxis::Table, (0, 0), (0, 0)),
            };
            self.edge = Some(EdgeSelect {
                frame: e.frame,
                story: e.story,
                table: e.hit.table,
                axis,
                anchor,
                last: range,
                last_frame: e.frame,
                frag_rect: e.hit.rect,
                inv: e.inv,
                cursor: e.cursor,
            });
            return vec![Action::Begin("Select Table".into()), edge_select_preview(e.story, e.hit.table, e.frame, axis, range)];
        }
        // A press on the selected whole rows or columns, also where their table overflows its
        // frame: wait to see whether this is a drag.
        if ev.click_count() == 1
            && !ev.mods.shift
            && let Some(fid) = selected_tracks_frame(cx, ev.pos)
        {
            let sp = cx.layout.spread_at(ev.pos).map(|(_, p)| p).unwrap_or(ev.pos);
            self.cell_drag = Some((fid.0, sp));
            return vec![];
        }
        // Text frames take the caret (locked ones too, as in InDesign); an empty frame
        // becomes one, unless it's locked: then the press draws a new text frame over it.
        if let Some((id, is_text_frame)) = text_target_at(cx, ev.pos) {
            let sp = cx.layout.spread_at(ev.pos).map(|(_, p)| p).unwrap_or(ev.pos);
            let clicks = ev.click_count();
            // Whole rows/columns selected: wait to see whether this is a drag.
            if clicks == 1 && !ev.mods.shift && whole_rows_or_cols(cx) {
                self.cell_drag = Some((id.0, sp));
                return vec![];
            }
            // An empty frame: wait to see whether this is a click or a drag.
            if clicks == 1 && !ev.mods.shift && !is_text_frame {
                self.convert = Some((id.0, sp));
                return vec![];
            }
            self.selecting = Some(id.0);
            // Two presses select a word (or a run of spaces), three a line, four a
            // paragraph, five the story.
            if clicks >= 2 {
                let unit = match clicks {
                    2 => "word",
                    3 => "line",
                    4 => "paragraph",
                    _ => "story",
                };
                self.unit = Some(unit);
                return vec![Action::Exec("text.selectAt".into(), json!({"frame": id.0, "point": [sp.x, sp.y], "unit": unit}))];
            }
            let cmd = if ev.mods.shift { "text.extendTo" } else { "text.placeCaret" };
            return vec![Action::Exec(cmd.into(), json!({"frame": id.0, "point": [sp.x, sp.y]}))];
        }
        let empty_hit = cx.hit(ev.pos).is_none();
        // Top-left corner of a margin or column on empty space: a click creates a text frame
        // filling that column/margin box; a drag draws a custom frame instead.
        if ev.click_count() == 1 && !ev.mods.shift && empty_hit {
            self.corner_frame = column_corner_at(cx, ev.pos);
        }
        // Nothing under the press: wait to see whether this is a click or a drag.
        self.deselect = self.corner_frame.is_none() && empty_hit;
        vec![]
    }

    fn pointer_drag(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        let Some(a) = self.start else { return vec![] };
        if let Some(c) = self.corner.as_mut() {
            // A click with a little wobble must not resize.
            if !c.begun && (ev.pos - a).hypot() < cx.tol(3.0) {
                return vec![];
            }
            return c.drag(ev.pos, ev.mods.shift);
        }
        if let Some(b) = self.border.as_mut() {
            // A click with a little wobble must not resize.
            if !b.begun && (ev.pos - a).hypot() < cx.tol(3.0) {
                return vec![];
            }
            return b.drag(ev.pos, ev.mods.shift, ev.mods.alt);
        }
        if let Some(e) = self.edge.as_mut() {
            let Some(table) = cx.doc.story(e.story).and_then(|s| s.find_table(e.table)) else {
                return vec![];
            };
            let (frame, next) = match e.axis {
                EdgeAxis::Table => return vec![],
                EdgeAxis::Column => {
                    let local = e.inv * ev.pos;
                    let Some(c) = compose::table_column_at_x(table, e.frag_rect, local.x, true) else {
                        return vec![];
                    };
                    (e.frame, (e.anchor.0.min(c), e.anchor.1.max(c)))
                }
                EdgeAxis::Row => {
                    let cs = cx.cache.get(cx.doc, e.story, None);
                    let tol = cx.tol(EDGE_OUTER_PX);
                    let mut found = None;
                    let mut fallback: Option<(f64, ItemId, usize)> = None;
                    for ft in &cs.frames {
                        if !ft.tables.iter().any(|t| t.table == e.table) {
                            continue;
                        }
                        let Some(loc) = cx.doc.find(ft.frame) else { continue };
                        let Some(it) = cx.doc.item_at(&loc) else { continue };
                        let Some(slot) = cx.layout.slot(loc.spread) else { continue };
                        let xf = slot.xf * cx.doc.parent_xf(&loc) * cx.doc.text_xf(it);
                        let det = xf.determinant().abs();
                        if !(det.is_finite() && det > 1e-12) {
                            continue;
                        }
                        let local = xf.inverse() * ev.pos;
                        let local_tol = tol / det.sqrt();
                        for frag in ft.tables.iter().filter(|t| t.table == e.table) {
                            if (frag.rect.x0 - local_tol..=frag.rect.x1 + local_tol).contains(&local.x)
                                && (frag.rect.y0..=frag.rect.y1).contains(&local.y)
                                && let Some(row) = compose::table_row_at_y(frag, local.y, false)
                            {
                                found = Some((ft.frame, row));
                                break;
                            }
                            if frag.rect.x0.is_finite()
                                && frag.rect.x1.is_finite()
                                && frag.rect.y0.is_finite()
                                && frag.rect.y1.is_finite()
                                && frag.rect.x0 <= frag.rect.x1
                                && frag.rect.y0 <= frag.rect.y1
                            {
                                let clamped = Point::new(local.x.clamp(frag.rect.x0, frag.rect.x1), local.y.clamp(frag.rect.y0, frag.rect.y1));
                                if let Some(row) = compose::table_row_at_y(frag, clamped.y, true) {
                                    let d = (ev.pos - xf * clamped).hypot();
                                    if d.is_finite() && fallback.is_none_or(|(bd, ..)| d < bd) {
                                        fallback = Some((d, ft.frame, row));
                                    }
                                }
                            }
                        }
                        if found.is_some() {
                            break;
                        }
                    }
                    let (frame, r) = match found {
                        Some(hit) => hit,
                        None => {
                            let Some((_, frame, row)) = fallback else {
                                return vec![];
                            };
                            (frame, row)
                        }
                    };
                    (frame, (e.anchor.0.min(r), e.anchor.1.max(r)))
                }
            };
            if next == e.last && frame == e.last_frame {
                return vec![];
            }
            e.last = next;
            e.last_frame = frame;
            return vec![edge_select_preview(e.story, e.table, frame, e.axis, next)];
        }
        if self.cell_drag.is_some() {
            return vec![];
        }
        if let Some(fid) = self.selecting {
            let sp = cx.layout.spread_at(ev.pos).map(|(_, p)| p).unwrap_or(ev.pos);
            let mut p = json!({"frame": fid, "point": [sp.x, sp.y]});
            // After several clicks the drag grows the selection by whole units.
            if let Some(unit) = self.unit {
                p["unit"] = json!(unit);
            }
            return vec![Action::Exec("text.extendTo".into(), p)];
        }
        if (ev.pos - a).hypot() < cx.tol(3.0) && !self.drawing {
            return vec![];
        }
        let (sr, sa) = match self.draw_anchor {
            Some(anchor) => anchor,
            None => {
                let Some((sr, sa)) = cx.layout.spread_at(a) else { return vec![] };
                // Drawn like the frame tools: the press point snaps once before the preview exists.
                let sa = if cx.snap.any() { crate::snap::snap_point(cx, sr, sa).0 } else { sa };
                self.draw_anchor = Some((sr, sa));
                (sr, sa)
            }
        };
        let preview_id = if self.drawing { cx.selection.text.and_then(|t| t.frame).filter(|&id| Some(id) != self.pre_drag_frame) } else { None };
        let (r, guides) = snapped_drag_rect(cx, sr, sa, cx.layout.to_spread(sr, ev.pos), ev.mods, preview_id.as_slice());
        // Match `frame.create`'s 0.5 pt minimum size so the readout reflects the displayed frame.
        let r = Rect::new(r.x0, r.y0, r.x1.max(r.x0 + 0.5), r.y1.max(r.y0 + 0.5));
        self.cur = ev.pos;
        self.draw_rect = Some(r);
        self.guides = guides;
        let mut out = vec![];
        if !self.drawing {
            self.drawing = true;
            self.pre_drag_frame = cx.selection.text.and_then(|t| t.frame);
            self.convert = None;
            self.corner_frame = None;
            self.deselect = false;
            out.push(Action::Begin("Create Text Frame".into()));
        }
        out.push(Action::Preview(
            "frame.create".into(),
            json!({"spread": spread_json(sr), "shape": "rectangle", "content": "text", "rect": rect_json(r), "caret": true, "vertical": self.vertical}),
        ));
        out
    }

    fn pointer_up(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        self.guides.clear();
        self.draw_anchor = None;
        self.draw_rect = None;
        self.pre_drag_frame = None;
        let start = self.start.take();
        let corner = self.corner_frame.take();
        // A modifier pressed or released since the last drag event changes what the release commits: preview again with
        // the release's modifiers first.
        if let Some(mut c) = self.corner.take() {
            return if c.begun { c.drag(ev.pos, ev.mods.shift).into_iter().chain([Action::Commit]).collect() } else { vec![] };
        }
        if let Some(mut b) = self.border.take() {
            return if b.begun { b.drag(ev.pos, ev.mods.shift, ev.mods.alt).into_iter().chain([Action::Commit]).collect() } else { vec![] };
        }
        if self.edge.take().is_some() {
            return vec![Action::Commit];
        }
        if let Some((fid, from)) = self.cell_drag.take() {
            let sp = cx.layout.spread_at(ev.pos).map(|(_, p)| p).unwrap_or(ev.pos);
            let moved = start.is_some_and(|a| (ev.pos - a).hypot() >= cx.tol(3.0));
            return if moved {
                vec![Action::Exec("table.dropCells".into(), json!({"frame": fid, "from": [from.x, from.y], "to": [sp.x, sp.y], "copy": ev.mods.alt}))]
            } else {
                vec![Action::Exec("text.placeCaret".into(), json!({"frame": fid, "point": [from.x, from.y]}))]
            };
        }
        if std::mem::take(&mut self.drawing) {
            self.selecting = None;
            return vec![Action::Commit];
        }
        // A click in an empty frame: it becomes a text frame with the caret in it. A release
        // away from the press (with no drag in between) isn't a click: nothing changes.
        if let Some((fid, at)) = self.convert.take() {
            if start.is_some_and(|a| (ev.pos - a).hypot() >= cx.tol(3.0)) {
                return vec![];
            }
            return vec![Action::Exec("text.placeCaret".into(), json!({"frame": fid, "point": [at.x, at.y]}))];
        }
        // A click near the top-left corner of a margin or column creates a text frame of that size.
        if let Some((sr, r)) = corner {
            if start.is_some_and(|a| (ev.pos - a).hypot() >= cx.tol(3.0)) {
                return vec![];
            }
            return vec![Action::Exec(
                "frame.create".into(),
                json!({"spread": spread_json(sr), "shape": "rectangle", "content": "text", "rect": rect_json(r), "caret": true, "vertical": self.vertical}),
            )];
        }
        // A click on empty page or pasteboard drops the caret and the selected frame. Deselecting
        // changes no content, so it's no undo step (`edit.deselectAll` keeps none).
        if std::mem::take(&mut self.deselect) {
            let moved = start.is_some_and(|a| (ev.pos - a).hypot() >= cx.tol(3.0));
            return if moved || cx.selection.is_empty() { vec![] } else { vec![Action::Exec("edit.deselectAll".into(), json!({}))] };
        }
        // Ends a press in text: drops dragged text, or is ignored by the engine.
        if let Some(fid) = self.selecting.take() {
            let sp = cx.layout.spread_at(ev.pos).map(|(_, p)| p).unwrap_or(ev.pos);
            let moved = start.is_some_and(|a| (ev.pos - a).hypot() >= cx.tol(3.0));
            return vec![Action::Exec("text.release".into(), json!({"frame": fid, "point": [sp.x, sp.y], "moved": moved, "copy": ev.mods.alt}))];
        }
        vec![]
    }
}

impl Tool for TypeTool {
    fn id(&self) -> &'static str {
        if self.vertical { "verticalType" } else { "type" }
    }

    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        match ev.kind {
            PointerKind::Down | PointerKind::DoubleClick => self.pointer_down(cx, ev),
            PointerKind::Drag => self.pointer_drag(cx, ev),
            PointerKind::Up => self.pointer_up(cx, ev),
            PointerKind::Move => vec![],
        }
    }

    fn key(&mut self, cx: &ToolContext, key: ToolKey, mods: Mods) -> Vec<Action> {
        if key == ToolKey::Escape
            && let Some(c) = self.corner.take()
        {
            self.start = None;
            return if c.begun { vec![Action::Cancel] } else { vec![] };
        }
        if key == ToolKey::Escape
            && let Some(b) = self.border.take()
        {
            self.start = None;
            return if b.begun { vec![Action::Cancel] } else { vec![] };
        }
        if key == ToolKey::Escape && self.edge.take().is_some() {
            self.start = None;
            return vec![Action::Cancel];
        }
        if key == ToolKey::Escape && std::mem::take(&mut self.drawing) {
            self.start = None;
            self.draw_anchor = None;
            self.draw_rect = None;
            self.pre_drag_frame = None;
            self.guides.clear();
            return vec![Action::Cancel];
        }
        if key == ToolKey::Escape && (self.corner_frame.take().is_some() || self.convert.take().is_some()) {
            self.start = None;
            return vec![Action::Handled];
        }
        // The IME owns the keys while it composes (the UI holds them back; this is a guard).
        if cx.selection.text.is_none() || self.preedit.is_some() {
            return vec![];
        }
        // Words: Cmd+arrow on macOS, Ctrl+arrow elsewhere (`cmd`); Option/Alt+Shift+arrow extends
        // by words too.
        let mv =
            |dir: &str| vec![Action::Exec("text.move".into(), json!({"dir": dir, "extend": mods.shift, "word": mods.cmd || mods.ctrl || mods.alt}))];
        // Option/Alt+Left/Right: kerning at the caret, tracking of a selection; with Cmd (Ctrl
        // elsewhere), five times the increment.
        let kern = |sign: f64| {
            let steps = if mods.cmd || mods.ctrl { 5.0 } else { 1.0 };
            vec![Action::Exec("type.kernStep".into(), json!({"steps": sign * steps}))]
        };
        // Option/Alt+Up/Down: the leading of the selection (at a caret, of the next typing); with Cmd
        // (Ctrl elsewhere), five times the increment, as the kerning/tracking step above.
        let lead = |sign: f64| {
            let amount = if mods.cmd || mods.ctrl { 10.0 } else { 2.0 };
            vec![Action::Exec("type.leadingStep".into(), json!({"amount": sign * amount}))]
        };
        // A table cell's text, not a footnote's (which is addressed as a cell too).
        let in_cell = cx.selection.text.is_some_and(|t| t.cell.is_some_and(|c| c.footnote_id().is_none()));
        // Jumps inside a table; ahead of the arms below so Alt+Home/End is not a word-wise line move.
        let to_cell = |to: &str| vec![Action::Exec("table.moveToCell".into(), json!({"to": to}))];
        let plain = !(mods.shift || mods.alt || mods.cmd || mods.ctrl);
        let alt_only = mods.alt && !(mods.shift || mods.cmd || mods.ctrl);
        match key {
            ToolKey::Home if in_cell && alt_only => to_cell("firstInRow"),
            ToolKey::End if in_cell && alt_only => to_cell("lastInRow"),
            ToolKey::PageUp if in_cell && alt_only => to_cell("firstInColumn"),
            ToolKey::PageDown if in_cell && alt_only => to_cell("lastInColumn"),
            ToolKey::PageUp if in_cell && plain => to_cell("firstRowInFrame"),
            ToolKey::PageDown if in_cell && plain => to_cell("lastRowInFrame"),
            ToolKey::Left if mods.alt && !mods.shift => kern(-1.0),
            ToolKey::Right if mods.alt && !mods.shift => kern(1.0),
            ToolKey::Up if mods.alt && !mods.shift => lead(-1.0),
            ToolKey::Down if mods.alt && !mods.shift => lead(1.0),
            ToolKey::Left => mv("left"),
            ToolKey::Right => mv("right"),
            ToolKey::Up => mv("up"),
            ToolKey::Down => mv("down"),
            ToolKey::Home => mv("lineStart"),
            ToolKey::End => mv("lineEnd"),
            ToolKey::Backspace => vec![Action::Exec("text.delete".into(), json!({"forward": false, "word": mods.alt}))],
            ToolKey::Delete => vec![Action::Exec("text.delete".into(), json!({"forward": true, "word": mods.alt}))],
            ToolKey::Enter => vec![Action::Exec("text.insert".into(), json!({"text": if mods.shift { "\u{2028}" } else { "\n" }}))],
            // In a table cell Shift+Tab goes back a cell (Tab goes on through `text.insert`).
            ToolKey::Tab if mods.shift && in_cell => vec![Action::Exec("table.prevCell".into(), json!({}))],
            ToolKey::Tab => vec![Action::Exec("text.insert".into(), json!({"text": "\t"}))],
            // In a table Esc toggles between the cell's text and the cell, as InDesign.
            ToolKey::Escape if in_cell => vec![Action::Exec("table.toggleSelection".into(), json!({}))],
            ToolKey::Escape => vec![Action::SwitchTool("selection".into()), Action::Exec("text.exitToFrame".into(), json!({}))],
            _ => vec![],
        }
    }

    fn overlays(&self, cx: &ToolContext) -> Vec<Overlay> {
        if self.drawing {
            let mut v = self.guides.clone();
            if let Some(r) = self.draw_rect {
                v.push(measure_overlay(cx, self.cur, r));
            }
            return v;
        }
        let (Some(p), Some(ts)) = (&self.preedit, cx.selection.text) else { return vec![] };
        // Marked text: a thin underline, a thick one under the clause being converted.
        let start = marked_start(cx, ts, p);
        let line = |(a, b): (Point, Point)| Overlay::Line { a, b, role: OverlayRole::MarkedText, dashed: false };
        let mut o: Vec<Overlay> = underlines(cx, ts, start..start + p.text.len()).into_iter().filter_map(TextSeg::shown).map(line).collect();
        match &p.active {
            Some(r) if !r.is_empty() => {
                for seg in underlines(cx, ts, start + r.start..start + r.end) {
                    // A second line a pixel further from the text, clipped as the first.
                    let (a, b) = seg.canvas();
                    let d = b - a;
                    let n = Vec2::new(-d.y, d.x) * (cx.tol(1.0) / d.hypot().max(1e-9));
                    let inv = seg.m.inverse();
                    o.extend(TextSeg { a: inv * (a + n), b: inv * (b + n), ..seg }.shown().map(line));
                }
            }
            // The IME's cursor inside the marked text (the text caret stays at its end).
            Some(r) if r.start < p.text.len() => o.extend(caret_line(cx, ts, start + r.start).and_then(TextSeg::shown).map(line)),
            _ => {}
        }
        o
    }

    fn cursor(&self, cx: &ToolContext, p: Point, m: Mods) -> Cursor {
        if self.drawing {
            return Cursor::Crosshair;
        }
        if self.selecting.is_some() {
            return Cursor::Text;
        }
        if self.cell_drag.is_some() {
            return if m.alt { Cursor::Copy } else { Cursor::Move };
        }
        if let Some(c) = self.corner.as_ref().copied().or_else(|| if self.start.is_none() { corner_at(cx, p) } else { None }) {
            return c.cursor;
        }
        if let Some(b) = self.border.as_ref().copied().or_else(|| if self.start.is_none() { border_at(cx, p) } else { None }) {
            return b.cursor();
        }
        if let Some(c) = self.edge.as_ref().map(|e| e.cursor).or_else(|| if self.start.is_none() { edge_at(cx, p).map(|e| e.cursor) } else { None }) {
            return c;
        }
        if self.start.is_none() && !m.shift && over_selected_tracks(cx, p) {
            return Cursor::Move;
        }
        if text_target_at(cx, p).is_some() { Cursor::Text } else { Cursor::Crosshair }
    }

    fn busy(&self) -> bool {
        self.drawing || self.border.is_some() || self.corner.is_some() || self.edge.is_some()
    }

    fn clear_document_gesture(&mut self) -> bool {
        let had_edge = self.edge.take().is_some();
        self.selecting = None;
        self.cell_drag = None;
        self.unit = None;
        self.convert = None;
        self.corner_frame = None;
        self.deselect = false;
        if self.border.as_ref().is_some_and(|b| !b.begun) {
            self.border = None;
        }
        if self.corner.as_ref().is_some_and(|c| !c.begun) {
            self.corner = None;
        }
        if !self.drawing && self.border.is_none() && self.corner.is_none() {
            self.start = None;
            self.draw_anchor = None;
            self.draw_rect = None;
            self.pre_drag_frame = None;
        }
        had_edge
    }

    fn wants_text(&self, cx: &ToolContext) -> bool {
        cx.selection.text.is_some()
    }

    fn ime_preedit(&mut self, cx: &ToolContext, text: &str, active_chars: Option<Range<usize>>) -> Vec<Action> {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        // A cancelled composition: the preview goes, leaving no undo step. A clear with nothing
        // marked (some integrations send one when the IME is enabled) changes nothing, so it never
        // deletes the selected text.
        if text.is_empty() || cx.selection.text.is_none() {
            return if self.preedit.take().is_some() { vec![Action::Cancel] } else { vec![] };
        }
        if self.edge.take().is_some() {
            self.start = None;
        }
        let mut out = Vec::new();
        if self.preedit.is_none() {
            out.push(Action::Begin("Type".into()));
        }
        // Each update replaces the previous marked text (or the selected text). Marked text shows
        // as it is: typographer's quotes and autocorrect wait for the commit.
        out.push(Action::Preview("text.insert".into(), json!({"text": text, "raw": true})));
        self.preedit = Some(Preedit { active: active_chars.and_then(|r| char_range_to_bytes(&text, r)), text });
        out
    }

    /// Normalize commit text, cancel marked text, and emit one `text.insert` when text remains and a text selection is active.
    fn ime_commit(&mut self, cx: &ToolContext, text: &str) -> Vec<Action> {
        let text = ime_commit_text(text);
        // The marked text goes; the result is typed in its place like any typing: one command,
        // one undo step.
        let mut out = if self.preedit.take().is_some() { vec![Action::Cancel] } else { vec![] };
        if !text.is_empty() && cx.selection.text.is_some() {
            out.push(Action::Exec("text.insert".into(), json!({"text": text})));
        }
        out
    }

    fn ime_end(&mut self, cx: &ToolContext) -> Vec<Action> {
        match self.preedit.as_ref().map(|p| p.text.clone()) {
            Some(text) => self.ime_commit(cx, &text),
            None => vec![],
        }
    }

    fn composing(&self) -> bool {
        self.preedit.is_some()
    }

    fn ime_caret(&self, cx: &ToolContext) -> Option<(Point, Point)> {
        let ts = cx.selection.text?;
        // The candidate window follows the clause being converted (or the IME's cursor), else the
        // caret.
        let at = match &self.preedit {
            Some(p) => marked_start(cx, ts, p) + p.active.as_ref().map_or(0, |r| r.start),
            None => ts.range().start,
        };
        // A caret clipped away in a nested table's cell still places the window where it is.
        caret_line(cx, ts, at).map(TextSeg::canvas).or_else(|| {
            // Overset text has no caret on a page: the window goes to the out port of the story's
            // last frame.
            let fid = cx.doc.story(ts.story).and_then(|s| s.frames.last().copied()).or(ts.frame)?;
            let it = cx.doc.item(fid)?;
            let m = cx.item_canvas_xf(fid)? * it.xf;
            let r = it.inner_bounds();
            Some((m * Point::new(r.x1, r.y1 - 12.0), m * Point::new(r.x1, r.y1)))
        })
    }
}

#[cfg(test)]
mod ime_tests {
    use super::char_range_to_bytes;

    #[test]
    fn ime_character_ranges_become_byte_ranges() {
        assert_eq!(char_range_to_bytes("雅楽", 0..2), Some(0..6));
        assert_eq!(char_range_to_bytes("がg", 1..2), Some(3..4));
        assert_eq!(char_range_to_bytes("がg", 2..2), Some(4..4));
        // Past the end or backwards: no clause.
        assert_eq!(char_range_to_bytes("が", 1..3), None);
        #[allow(clippy::reversed_empty_ranges)]
        let backwards = 1..0;
        assert_eq!(char_range_to_bytes("がg", backwards), None);
    }
}
