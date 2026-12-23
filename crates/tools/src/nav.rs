//! Hand (H) and Zoom (Z) tools.

use designcraft_geom::{Point, Rect};
use serde_json::json;

use crate::{Action, Cursor, Mods, Overlay, PointerEvent, PointerKind, Tool, ToolContext};

/// Hand tool: drag to pan. Alt-press starts Power Zoom: the view zooms out to the spread, the
/// pointer aims a rectangle of the previous view, and releasing zooms back in there.
#[derive(Default)]
pub struct HandTool {
    last: Option<Point>,
    power: bool,
}

impl Tool for HandTool {
    fn id(&self) -> &'static str {
        "hand"
    }
    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        match ev.kind {
            PointerKind::Down if ev.mods.alt => {
                self.power = true;
                self.last = Some(ev.pos);
                vec![Action::View(json!({"powerZoom": "start", "at": [ev.pos.x, ev.pos.y]}))]
            }
            PointerKind::Down => {
                self.last = Some(ev.pos);
                vec![]
            }
            PointerKind::Drag if self.power => vec![Action::View(json!({"powerZoom": "move", "at": [ev.pos.x, ev.pos.y]}))],
            PointerKind::Up if self.power => {
                self.power = false;
                self.last = None;
                vec![Action::View(json!({"powerZoom": "end", "at": [ev.pos.x, ev.pos.y]}))]
            }
            PointerKind::Drag => {
                // Canvas positions shift as we pan, so convert the delta to screen pixels once.
                let Some(l) = self.last else { return vec![] };
                let d = (ev.pos - l) * cx.zoom;
                vec![Action::View(json!({"pan": [d.x, d.y]}))]
            }
            PointerKind::Up => {
                self.last = None;
                vec![]
            }
            _ => vec![],
        }
    }
    fn cursor(&self, _cx: &ToolContext, _p: Point, _m: Mods) -> Cursor {
        if self.last.is_some() { Cursor::HandGrab } else { Cursor::Hand }
    }
    fn busy(&self) -> bool {
        self.last.is_some()
    }
}

/// Zoom tool: click zooms in (Alt: out); dragging left or right zooms out or in continuously
/// around the press point (scrubby zoom).
#[derive(Clone, Default)]
pub struct ZoomTool {
    /// Press point (canvas), zoom at the press, whether it has been dragged.
    press: Option<(Point, f64, bool)>,
}

/// Screen pixels of horizontal drag per e-fold of zoom.
const SCRUB_PX: f64 = 150.0;

impl Tool for ZoomTool {
    fn id(&self) -> &'static str {
        "zoom"
    }
    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        match ev.kind {
            PointerKind::Down => {
                self.press = Some((ev.pos, cx.zoom, false));
                vec![]
            }
            PointerKind::Drag => {
                let Some((start, z0, _)) = self.press else { return vec![] };
                // The press point stays put on screen, so this is the on-screen distance.
                let dx = (ev.pos.x - start.x) * cx.zoom;
                if dx.abs() < 3.0 && self.press.is_some_and(|p| !p.2) {
                    return vec![];
                }
                self.press = Some((start, z0, true));
                let want = (z0 * (dx / SCRUB_PX).exp()).clamp(0.05, 40.0);
                vec![Action::View(json!({"zoomAt": [start.x, start.y], "factor": want / cx.zoom.max(1e-9)}))]
            }
            PointerKind::Up => {
                let dragged = self.press.take().is_some_and(|p| p.2);
                if dragged {
                    return vec![];
                }
                let f = if ev.mods.alt { 0.5 } else { 2.0 };
                vec![Action::View(json!({"zoomAt": [ev.pos.x, ev.pos.y], "factor": f}))]
            }
            _ => vec![],
        }
    }
    fn busy(&self) -> bool {
        self.press.is_some_and(|p| p.2)
    }
    fn cursor(&self, _cx: &ToolContext, _p: Point, m: Mods) -> Cursor {
        if m.alt { Cursor::ZoomOut } else { Cursor::ZoomIn }
    }
}

/// The loaded place cursor: click places at actual size, drag draws the frame, click on an empty
/// frame places into it, click on a table cell places into the cell.
#[derive(Default)]
pub struct PlaceGun {
    start: Option<Point>,
    cur: Point,
    /// Where the pointer last moved with no button down (the cell under it is outlined).
    hover: Option<Point>,
    columns: usize,
    rows: usize,
    column_gutter: f64,
    row_gutter: f64,
}

impl Tool for PlaceGun {
    fn id(&self) -> &'static str {
        "placeGun"
    }
    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        match ev.kind {
            PointerKind::Down => {
                self.start = Some(ev.pos);
                self.columns = 1;
                self.rows = 1;
                self.column_gutter = PLACE_GRID_GUTTER;
                self.row_gutter = PLACE_GRID_GUTTER;
                self.cur = ev.pos;
                vec![]
            }
            PointerKind::Drag => {
                self.cur = ev.pos;
                vec![]
            }
            PointerKind::Move => {
                self.hover = Some(ev.pos);
                vec![]
            }
            PointerKind::Up => {
                self.hover = Some(ev.pos);
                let Some(a) = self.start.take() else { return vec![] };
                let click = (ev.pos - a).hypot() < cx.tol(3.0);
                // A click on a table cell places into the cell; a drag from one draws a frame on
                // the page as anywhere else.
                if click && let Some(cell) = cell_drop_at(cx, a) {
                    return vec![Action::Exec(
                        "place.drop".into(),
                        json!({"story": cell.story.0, "table": cell.table, "row": cell.row, "col": cell.col, "pos": cell.pos}),
                    )];
                }
                let Some((sr, sa)) = cx.layout.spread_at(a) else { return vec![] };
                let b = cx.layout.to_spread(sr, ev.pos);
                if click
                    && let Some((_, id)) = cx.hit(a)
                    && cx.doc.item(id).is_some_and(|i| i.path.encloses_area() && i.takes_graphic())
                {
                    return vec![Action::Exec("place.drop".into(), json!({"frame": id.0}))];
                }
                // Under the drag threshold it's a click, as the overlay shows: actual size there
                // (the next queued image, with several loaded).
                if click {
                    return vec![Action::Exec("place.drop".into(), json!({"spread": crate::spread_json(sr), "x": sa.x, "y": sa.y}))];
                }
                // Arrow keys during the drag set a grid: the queued images fill its cells. A drag
                // too small for the grid's cells places one frame instead, as the overlay shows.
                let r = designcraft_geom::Rect::from_points(sa, b);
                if !grid_cells(r, self.columns, self.rows, self.column_gutter, self.row_gutter).is_empty() {
                    let mut params = json!({
                        "spread": crate::spread_json(sr),
                        "rect": [r.x0, r.y0, r.x1, r.y1],
                        "columns": self.columns,
                        "rows": self.rows,
                        "columnGutter": self.column_gutter,
                        "rowGutter": self.row_gutter,
                    });
                    if self.column_gutter == self.row_gutter {
                        params["gutter"] = json!(self.column_gutter);
                    }
                    return vec![Action::Exec("place.grid".into(), params)];
                }
                // The frame the drag drew: at the graphic's proportions from where it started.
                let r = cx.loaded.map_or_else(|| designcraft_geom::Rect::from_points(sa, b), |size| proportional(sa, b, size).0);
                vec![Action::Exec(
                    "place.drop".into(),
                    json!({"spread": crate::spread_json(sr), "x": sa.x, "y": sa.y, "rect": [r.x0, r.y0, r.x1, r.y1]}),
                )]
            }
            _ => vec![],
        }
    }
    fn busy(&self) -> bool {
        self.start.is_some()
    }
    fn key(&mut self, cx: &ToolContext, key: crate::ToolKey, mods: Mods) -> Vec<Action> {
        use crate::ToolKey;
        // Escape drops the current image and loads the next; `place.cancel` clears them all. With
        // nothing loaded there is nothing to drop: Escape only leaves the tool.
        if key == ToolKey::Escape {
            self.start = None;
            if cx.loaded.is_none() {
                return vec![Action::SwitchTool("selection".into())];
            }
            return vec![Action::Exec("place.skip".into(), json!({}))];
        }
        // During a drag the arrow keys change the grid (or its gutters with Cmd/Ctrl), and are
        // handled even at a limit, so they don't go on to nudge the selection.
        if self.start.is_some() {
            if mods.cmd || mods.ctrl {
                let base = cx.doc.settings.keyboard_increment;
                let step = if base.is_finite() && base > 0.0 { base } else { 1.0 } * if mods.shift { 10.0 } else { 1.0 };
                match key {
                    ToolKey::Right => self.column_gutter = (self.column_gutter + step).clamp(0.0, MAX_PLACE_GRID_GUTTER),
                    ToolKey::Left => self.column_gutter = (self.column_gutter - step).clamp(0.0, MAX_PLACE_GRID_GUTTER),
                    ToolKey::Up => self.row_gutter = (self.row_gutter + step).clamp(0.0, MAX_PLACE_GRID_GUTTER),
                    ToolKey::Down => self.row_gutter = (self.row_gutter - step).clamp(0.0, MAX_PLACE_GRID_GUTTER),
                    _ => return vec![],
                }
                return vec![Action::Handled];
            }
            match key {
                ToolKey::Right => self.columns = (self.columns + 1).min(100),
                ToolKey::Left => self.columns = self.columns.saturating_sub(1).max(1),
                ToolKey::Up => self.rows = (self.rows + 1).min(100),
                ToolKey::Down => self.rows = self.rows.saturating_sub(1).max(1),
                _ => return vec![],
            }
            return vec![Action::Handled];
        }
        // Between drags the arrows cycle the loaded images, and don't nudge the selection.
        let dir = match key {
            ToolKey::Right | ToolKey::Down => 1,
            ToolKey::Left | ToolKey::Up => -1,
            _ => return vec![],
        };
        if cx.loaded.is_none() {
            return vec![];
        }
        vec![Action::Exec("place.cycle".into(), json!({"dir": dir}))]
    }
    fn overlays(&self, cx: &ToolContext) -> Vec<crate::Overlay> {
        let Some(a) = self.start else {
            // Hovering with an image loaded: the dashed outline of the cell a click places into,
            // so the target shows by its outline as well as its colour.
            let (Some(_), Some(h)) = (cx.loaded, self.hover) else { return vec![] };
            return cell_drop_at(cx, h)
                .map(|cell| vec![crate::Overlay::Path { path: cell.outline, role: crate::OverlayRole::PlaceTarget, dashed: true }])
                .unwrap_or_default();
        };
        // Under the drag threshold the release is a click (actual size where it was pressed):
        // no frame is drawn yet, the loaded cursor shows what lands.
        let click = (self.cur - a).hypot() < cx.tol(3.0);
        // A grid draws its cells; one too small for them falls back to the single frame, as the
        // release does. The cells are the release's, worked out on the spread: on a rotated spread
        // its columns don't run across the canvas.
        if !click && let Some((sr, sa)) = cx.layout.spread_at(a) {
            let cells = grid_cells(
                designcraft_geom::Rect::from_points(sa, cx.layout.to_spread(sr, self.cur)),
                self.columns,
                self.rows,
                self.column_gutter,
                self.row_gutter,
            );
            if !cells.is_empty() {
                let on_canvas = |x: f64, y: f64| cx.layout.to_canvas(sr, Point::new(x, y));
                return cells
                    .into_iter()
                    .map(|c| crate::Overlay::Marquee(designcraft_geom::Rect::from_points(on_canvas(c.x0, c.y0), on_canvas(c.x1, c.y1))))
                    .collect();
            }
        }
        let Some(size) = cx.loaded else {
            return vec![crate::Overlay::Marquee(designcraft_geom::Rect::from_points(a, self.cur))];
        };
        if click {
            return vec![];
        }
        // As InDesign: the frame the graphic will fill, and its scale beside the pointer.
        let (r, k) = drawn_frame(a, self.cur, size);
        let pct = format!("{:.2}%", k * 100.0);
        vec![
            crate::Overlay::Marquee(r),
            crate::Overlay::Measure {
                p: self.cur,
                text: format!(
                    "X: {pct}
Y: {pct}"
                ),
            },
        ]
    }
    fn cursor(&self, cx: &ToolContext, _p: Point, _m: Mods) -> Cursor {
        // Drawing the frame: the crosshair (the loaded graphic's thumbnail would hide the frame).
        // Under the drag threshold no frame is drawn yet (the release is a click), so the
        // thumbnail stays, as the overlay does. With no graphic loaded there's no thumbnail to
        // show: the crosshair throughout.
        let drawing = cx.loaded.is_none() || self.start.is_some_and(|a| (self.cur - a).hypot() >= cx.tol(3.0));
        if drawing { Cursor::Crosshair } else { Cursor::LoadedGraphic }
    }
}

/// A table cell the loaded place cursor places into.
struct CellDrop {
    story: designcraft_doc::StoryId,
    table: u64,
    row: usize,
    col: usize,
    /// Byte of the cell's text under the point, where an inline graphic goes.
    pos: usize,
    /// The part of the cell that shows, on the canvas.
    outline: designcraft_geom::BezPath,
}

/// The table cell under canvas point `p` (the innermost one that shows) in a text frame that is
/// visible and unlocked, on a visible unlocked layer, as is every group holding it (as
/// `place.drop` requires).
fn cell_drop_at(cx: &ToolContext, p: Point) -> Option<CellDrop> {
    let (_, top) = cx.hit(p)?;
    let (_, id) = cx.hit_text_frame(p)?;
    let unavailable = |it: &designcraft_doc::Item| it.hidden || it.locked || cx.doc.layer(it.layer).is_some_and(|l| !l.visible || l.locked);
    if cx.doc.item(top).is_none_or(unavailable) {
        return None;
    }
    let mut loc = cx.doc.find(id)?;
    while !loc.path.is_empty() {
        if cx.doc.item_at(&loc).is_none_or(unavailable) {
            return None;
        }
        loc.path.pop();
    }
    let it = cx.doc.item(id)?;
    let sid = it.text_frame()?.story;
    if cx.doc.story(sid)?.tables.is_empty() {
        return None;
    }
    let xf = cx.item_canvas_xf(id)? * cx.doc.text_xf(it);
    let det = xf.determinant().abs();
    if !(det.is_finite() && det > 1e-12) {
        return None;
    }
    let local = xf.inverse() * p;
    let cs = cx.cache.get(cx.doc, sid, None);
    let fi = cs.frames.iter().position(|f| f.frame == id)?;
    let (table, row, col, pos) = designcraft_compose::hit_cell(&cs, fi, local)?;
    let r = shown_cell_rect(cs.frames.get(fi)?, (table, row, col), local)?;
    let mut outline = designcraft_geom::BezPath::new();
    outline.move_to(xf * Point::new(r.x0, r.y0));
    outline.line_to(xf * Point::new(r.x1, r.y0));
    outline.line_to(xf * Point::new(r.x1, r.y1));
    outline.line_to(xf * Point::new(r.x0, r.y1));
    outline.close_path();
    Some(CellDrop { story: sid, table, row, col, pos, outline })
}

/// The rectangle of cell `at` (table, row, col) under `p` in frame text `ft`, nested tables
/// included (frame inner space); a nested cell's is clipped to its container cells, as drawn.
fn shown_cell_rect(ft: &designcraft_compose::FrameText, (table, row, col): (u64, usize, usize), p: Point) -> Option<Rect> {
    designcraft_compose::placed_table_frags(ft, table).into_iter().find_map(|(t, xf, clip)| {
        let r = xf.transform_rect_bbox(t.cell(row, col)?.rect);
        let shown = clip.map_or(r, |k| k.intersect(r));
        shown.contains(p).then_some(shown)
    })
}

/// The default gutter between place-grid cells, in points. The tool sends its gutters with
/// `place.grid`, so the preview and what lands can't disagree if the command's default changes.
const PLACE_GRID_GUTTER: f64 = 6.0;
/// Upper bound on interactive place-grid gutters, in points.
const MAX_PLACE_GRID_GUTTER: f64 = 10_000.0;

/// The cells of a `columns` × `rows` place grid drawn over `rect`, with `column_gutter` between
/// columns and `row_gutter` between rows, as `place.grid` lays them out. None for a 1 × 1 grid, or
/// when `rect` is too small for the cells to have a positive size: then the drag places one frame.
fn grid_cells(rect: designcraft_geom::Rect, columns: usize, rows: usize, column_gutter: f64, row_gutter: f64) -> Vec<designcraft_geom::Rect> {
    let (columns, rows) = (columns.clamp(1, 100), rows.clamp(1, 100));
    if columns == 1 && rows == 1 {
        return vec![];
    }
    if !column_gutter.is_finite() || column_gutter < 0.0 || !row_gutter.is_finite() || row_gutter < 0.0 {
        return vec![];
    }
    let w = (rect.width() - column_gutter * (columns - 1) as f64) / columns as f64;
    let h = (rect.height() - row_gutter * (rows - 1) as f64) / rows as f64;
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return vec![];
    }
    (0..rows)
        .flat_map(|row| {
            (0..columns).map(move |column| {
                let x = rect.x0 + column as f64 * (w + column_gutter);
                let y = rect.y0 + row as f64 * (h + row_gutter);
                designcraft_geom::Rect::new(x, y, x + w, y + h)
            })
        })
        .collect()
}

/// A dragged frame `place.drop` takes only when it is wider and taller than this, in points;
/// a thinner one places the graphic at its natural size instead.
pub const PLACE_DRAG_MIN: f64 = 2.0;

/// The frame `place.drop` makes for a place-cursor drag from `a` to `b`: the proportional frame
/// (see [`proportional`]), or the graphic at natural size from `a` when that frame is at most
/// [`PLACE_DRAG_MIN`] in either direction. With its scale.
fn drawn_frame(a: Point, b: Point, size: (f64, f64)) -> (designcraft_geom::Rect, f64) {
    let (r, k) = proportional(a, b, size);
    if r.width() > PLACE_DRAG_MIN && r.height() > PLACE_DRAG_MIN {
        (r, k)
    } else {
        (designcraft_geom::Rect::new(a.x, a.y, a.x + size.0, a.y + size.1), 1.0)
    }
}

/// The frame a place-cursor drag from `a` to `b` draws for a graphic of natural `size`: the
/// graphic's proportions, from `a` towards `b`, as large as fits the drag. With its scale.
fn proportional(a: Point, b: Point, size: (f64, f64)) -> (designcraft_geom::Rect, f64) {
    let (w, h) = (size.0.max(1e-6), size.1.max(1e-6));
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let k = (dx.abs() / w).min(dy.abs() / h);
    let k = if k.is_finite() { k } else { 0.0 };
    let c = Point::new(a.x + (w * k).copysign(dx), a.y + (h * k).copysign(dy));
    (designcraft_geom::Rect::from_points(a, c), k)
}

/// Page tool (Shift+P): click a page to select it; drag one of its handles to preview its liquid
/// page rule (the page springs back on release), Alt-drag to resize it, Shift to keep its
/// proportions; double-click a page for exact sizes.
#[derive(Default)]
pub struct PageTool {
    drag: Option<PageDrag>,
    /// The pin or lock under the pointer (for its tooltip).
    hover: Option<(LiquidControl, Point)>,
}

/// An object's liquid control on an object-based page: a side's pin (top, right, bottom, left) or
/// the width/height lock.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LiquidControl {
    Pin(usize),
    Width,
    Height,
}

impl LiquidControl {
    /// The `liquid.object` parameter it toggles.
    fn key(self) -> &'static str {
        match self {
            LiquidControl::Pin(0) => "pinTop",
            LiquidControl::Pin(1) => "pinRight",
            LiquidControl::Pin(2) => "pinBottom",
            LiquidControl::Pin(_) => "pinLeft",
            LiquidControl::Width => "resizeWidth",
            LiquidControl::Height => "resizeHeight",
        }
    }

    /// InDesign's tooltip for the control in its current state.
    fn tip(self, l: &designcraft_doc::ObjectLiquid) -> &'static str {
        match self {
            LiquidControl::Pin(i) if [l.pin_top, l.pin_right, l.pin_bottom, l.pin_left][i.min(3)] => {
                "Object is pinned relative to the page edge. Click to release."
            }
            LiquidControl::Pin(_) => "Click to pin the object relative to the page edge.",
            LiquidControl::Width if l.resize_width => "The object changes width as the page changes width. Click to lock the object width.",
            LiquidControl::Width => "The object's width is locked. Click to let the object change width as the page changes width.",
            LiquidControl::Height if l.resize_height => "The object changes height as the page changes height. Click to lock the object height.",
            LiquidControl::Height => "The object's height is locked. Click to let the object change height as the page changes height.",
        }
    }

    fn value(self, l: &designcraft_doc::ObjectLiquid) -> bool {
        match self {
            LiquidControl::Pin(0) => l.pin_top,
            LiquidControl::Pin(1) => l.pin_right,
            LiquidControl::Pin(2) => l.pin_bottom,
            LiquidControl::Pin(_) => l.pin_left,
            LiquidControl::Width => l.resize_width,
            LiquidControl::Height => l.resize_height,
        }
    }
}

/// Screen pixels between an object's edge and its pin (the canvas draws them there too).
pub const PIN_OFFSET_PX: f64 = 14.0;
/// Screen pixels between an object's centre and its width/height locks.
pub const LOCK_OFFSET_PX: f64 = 10.0;

/// Where an object's liquid controls sit (canvas): pins outside each edge's middle, the width lock
/// right of the centre, the height lock above it.
fn liquid_control_points(cx: &ToolContext, r: designcraft_geom::Rect) -> [(LiquidControl, Point); 6] {
    let (c, o, k) = (r.center(), cx.tol(PIN_OFFSET_PX), cx.tol(LOCK_OFFSET_PX));
    [
        (LiquidControl::Pin(0), Point::new(c.x, r.y0 - o)),
        (LiquidControl::Pin(1), Point::new(r.x1 + o, c.y)),
        (LiquidControl::Pin(2), Point::new(c.x, r.y1 + o)),
        (LiquidControl::Pin(3), Point::new(r.x0 - o, c.y)),
        (LiquidControl::Width, Point::new(c.x + k, c.y)),
        (LiquidControl::Height, Point::new(c.x, c.y - k)),
    ]
}

/// A page handle being dragged.
#[derive(Clone, Copy, Debug)]
struct PageDrag {
    spread: designcraft_doc::SpreadRef,
    parent: Option<designcraft_doc::SpreadId>,
    /// Page index within the spread.
    page: usize,
    /// Reference-point index of the handle (0–8, row-major; 4 is the centre and has none).
    handle: usize,
    start: Point,
    cur: Point,
    /// The page's size when the drag began.
    size: (f64, f64),
    alt: bool,
}

/// The eight handles of a page rect: (reference-point index, canvas point).
fn page_handles(r: designcraft_geom::Rect) -> impl Iterator<Item = (usize, Point)> {
    (0..9).filter(|i| *i != 4).map(move |i| (i, Point::new(r.x0 + r.width() * (i % 3) as f64 / 2.0, r.y0 + r.height() * (i / 3) as f64 / 2.0)))
}

/// The liquid page rule as the Page tool tags a page.
pub fn rule_label(rule: designcraft_doc::LiquidRule) -> &'static str {
    use designcraft_doc::LiquidRule as R;
    match rule {
        R::Off => "Off",
        R::Scale => "Scale",
        R::ReCenter => "Re-center",
        R::ObjectBased => "Object-Based",
        R::GuideBased => "Guide-Based",
        R::ControlledByParent => "Controlled by Parent",
    }
}

/// Whether page `abs` follows the object-based rule (its own, or its parent page's).
fn object_based(doc: &designcraft_doc::Document, abs: usize) -> bool {
    use designcraft_doc::LiquidRule as R;
    let Some((si, pi)) = doc.page_loc(abs) else { return false };
    match doc.spreads[si].pages[pi].liquid {
        R::ObjectBased => true,
        R::ControlledByParent => {
            doc.parent_page_for(abs).and_then(|(ppi, ppg)| doc.parents.get(ppi)?.pages.get(ppg).map(|p| p.liquid == R::ObjectBased)).unwrap_or(false)
        }
        _ => false,
    }
}

impl PageTool {
    /// The selected object's liquid settings, canvas bounds and page bounds when the Page tool
    /// shows its pins: one object selected on the selected page, whose rule is object-based.
    fn liquid_target(
        cx: &ToolContext,
    ) -> Option<(designcraft_doc::ItemId, designcraft_doc::ObjectLiquid, designcraft_geom::Rect, designcraft_geom::Rect)> {
        if cx.layout.slots.first().is_some_and(|s| matches!(s.spread, designcraft_doc::SpreadRef::Parent(_))) {
            return None;
        }
        let page = cx.selection.page?;
        let [id] = cx.selection.items.as_slice() else { return None };
        let (si, _) = cx.doc.page_loc(page)?;
        if !object_based(cx.doc, page) || cx.doc.page_of_item(*id) != Some(page) {
            return None;
        }
        let it = cx.doc.item(*id)?;
        let l = it.liquid.unwrap_or(designcraft_doc::ObjectLiquid { resize_width: true, resize_height: true, ..Default::default() });
        let r = cx.layout.xf(designcraft_doc::SpreadRef::Doc(si)).transform_rect_bbox(it.bounds());
        Some((*id, l, r, cx.layout.page_rect(cx.doc, page)?))
    }

    /// The selected object's pin or lock under `p`.
    fn control_at(cx: &ToolContext, p: Point) -> Option<(designcraft_doc::ItemId, designcraft_doc::ObjectLiquid, LiquidControl)> {
        let (id, l, r, _) = Self::liquid_target(cx)?;
        liquid_control_points(cx, r).into_iter().find(|(_, q)| (q.x - p.x).hypot(q.y - p.y) <= cx.tol(6.0)).map(|(c, _)| (id, l, c))
    }

    /// The selected page's handle under `p`.
    fn handle_at(&self, cx: &ToolContext, p: Point) -> Option<(designcraft_doc::SpreadRef, usize, usize)> {
        let (sr, page) = cx.layout.selected_page(cx.doc, cx.selection)?;
        let r = cx.layout.spread_page_rect(cx.doc, sr, page)?;
        page_handles(r).find(|(_, h)| (h.x - p.x).abs() <= cx.tol(5.0) && (h.y - p.y).abs() <= cx.tol(5.0)).map(|(i, _)| (sr, page, i))
    }

    /// The new page size for the drag at `p`: the handle's edges follow the pointer (Shift: in
    /// proportion).
    fn size_at(cx: &ToolContext, d: &PageDrag, p: Point, shift: bool) -> (f64, f64) {
        let v = cx.layout.delta_to_spread(d.spread, p - d.start);
        let (col, row) = (d.handle % 3, d.handle / 3);
        let dx = match col {
            0 => -v.x,
            2 => v.x,
            _ => 0.0,
        };
        let dy = match row {
            0 => -v.y,
            2 => v.y,
            _ => 0.0,
        };
        let (w0, h0) = d.size;
        let (mut w, mut h) = ((w0 + dx).max(1.0), (h0 + dy).max(1.0));
        if shift {
            // The axis being dragged (the larger change at a corner) sets the scale.
            let k = match (col == 1, row == 1) {
                (true, _) => h / h0,
                (_, true) => w / w0,
                _ if (w / w0 - 1.0).abs() >= (h / h0 - 1.0).abs() => w / w0,
                _ => h / h0,
            };
            (w, h) = ((w0 * k).max(1.0), (h0 * k).max(1.0));
        }
        (w, h)
    }
}

impl Tool for PageTool {
    fn id(&self) -> &'static str {
        "page"
    }
    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        match ev.kind {
            PointerKind::Down => {
                if let Some((spread, page, handle)) = self.handle_at(cx, ev.pos) {
                    let Some(pg) = cx.doc.spread(spread).and_then(|sp| sp.pages.get(page)) else { return vec![] };
                    self.drag = Some(PageDrag {
                        spread,
                        parent: match spread {
                            designcraft_doc::SpreadRef::Parent(si) => cx.doc.parents.get(si).map(|sp| sp.id),
                            _ => None,
                        },
                        page,
                        handle,
                        start: ev.pos,
                        cur: ev.pos,
                        size: (pg.width, pg.height),
                        alt: ev.mods.alt,
                    });
                    return vec![Action::Begin("Resize Page".into())];
                }
                // An object-based page's object: a click on a pin or lock toggles it.
                if let Some((id, l, c)) = Self::control_at(cx, ev.pos) {
                    return vec![Action::Exec("liquid.object".into(), json!({"ids": [id.0], c.key(): !c.value(&l)}))];
                }
                // A click selects the page under the pointer (none on the pasteboard), and on an
                // object-based page the object clicked too.
                let target = cx.layout.page_at(cx.doc, ev.pos);
                if let Some((designcraft_doc::SpreadRef::Parent(si), page)) = target {
                    let Some(sp) = cx.doc.parents.get(si) else { return vec![] };
                    return vec![Action::Exec("layout.selectParentPage".into(), json!({"parent": sp.id.0, "page": page}))];
                }
                if cx.layout.slots.first().is_some_and(|s| matches!(s.spread, designcraft_doc::SpreadRef::Parent(_))) {
                    return vec![Action::Exec("layout.selectParentPage".into(), json!({"parent": null}))];
                }
                let page = target.and_then(|(sr, pi)| match sr {
                    designcraft_doc::SpreadRef::Doc(si) => Some(cx.doc.first_page_of_spread(si) + pi),
                    _ => None,
                });
                let object = page
                    .filter(|p| object_based(cx.doc, *p))
                    .and_then(|p| cx.pick(ev.pos).map(|(_, id)| id).filter(|id| cx.doc.page_of_item(*id) == Some(p)));
                let ids: Vec<u64> = object.map(|id| id.0).into_iter().collect();
                if page == cx.selection.page && cx.selection.items.iter().map(|i| i.0).eq(ids.iter().copied()) {
                    return vec![];
                }
                vec![Action::Exec("layout.selectPage".into(), json!({"page": page.map(|p| p + 1), "ids": ids}))]
            }
            PointerKind::Drag => {
                let Some(d) = self.drag.as_mut() else { return vec![] };
                d.cur = ev.pos;
                d.alt |= ev.mods.alt;
                let mut d = *d;
                if let Some(id) = d.parent {
                    let Some(si) = cx.doc.parent_index(id) else {
                        self.drag = None;
                        return vec![Action::Cancel];
                    };
                    d.spread = designcraft_doc::SpreadRef::Parent(si);
                }
                let (w, h) = Self::size_at(cx, &d, ev.pos, ev.mods.shift);
                let Some((cmd, params)) =
                    crate::layout::page_size_command(cx.doc, d.spread, d.page, json!({"width": w, "height": h, "anchor": 8 - d.handle}))
                else {
                    return vec![];
                };
                vec![Action::Preview(cmd.into(), params)]
            }
            PointerKind::Up => match self.drag.take() {
                // Alt-drag resizes; a plain drag previews the liquid rule and springs back.
                Some(d) if d.alt || ev.mods.alt => vec![Action::Commit],
                Some(_) => vec![Action::Cancel],
                None => vec![],
            },
            PointerKind::DoubleClick => {
                // Exact sizes: the Page Size dialog for the page.
                let Some((sr, pi)) = cx.layout.page_at(cx.doc, ev.pos) else { return vec![] };
                let Some(pg) = cx.doc.spread(sr).and_then(|sp| sp.pages.get(pi)) else { return vec![] };
                let Some((cmd, params)) = crate::layout::page_size_command(cx.doc, sr, pi, json!({"width": pg.width, "height": pg.height})) else {
                    return vec![];
                };
                vec![Action::Dialog(format!("cmd:{cmd}"), params)]
            }
            PointerKind::Move => {
                self.hover = Self::control_at(cx, ev.pos).map(|(_, _, c)| (c, ev.pos));
                vec![]
            }
        }
    }
    fn overlays(&self, cx: &ToolContext) -> Vec<Overlay> {
        let Some((sr, pi)) = cx.layout.selected_page(cx.doc, cx.selection) else { return vec![] };
        let Some(r) = cx.layout.spread_page_rect(cx.doc, sr, pi) else { return vec![] };
        let Some(pg) = cx.doc.spread(sr).and_then(|sp| sp.pages.get(pi)) else { return vec![] };
        let mut v = vec![Overlay::PageHandles(r), Overlay::Tag { p: Point::new(r.x0, r.y0 - cx.tol(6.0)), text: rule_label(pg.liquid).into() }];
        if let Some((_, l, object, page)) = Self::liquid_target(cx) {
            v.push(Overlay::LiquidPins {
                object,
                page,
                pins: [l.pin_top, l.pin_right, l.pin_bottom, l.pin_left],
                resize: [l.resize_width, l.resize_height],
            });
            if let Some((c, p)) = self.hover {
                v.push(Overlay::Tip { p, text: c.tip(&l).into() });
            }
        }
        if let Some(d) = self.drag {
            v.push(Overlay::Measure {
                p: d.cur,
                text: format!(
                    "W: {}\nH: {}",
                    designcraft_geom::format_measure(pg.width, cx.doc.settings.horizontal_units),
                    designcraft_geom::format_measure(pg.height, cx.doc.settings.vertical_units)
                ),
            });
        }
        v
    }
    fn cursor(&self, cx: &ToolContext, p: Point, _m: Mods) -> Cursor {
        if self.drag.is_none() && Self::control_at(cx, p).is_some() {
            return Cursor::Hand;
        }
        let handle = self.drag.map(|d| d.handle).or_else(|| self.handle_at(cx, p).map(|(_, _, h)| h));
        match handle {
            Some(1 | 7) => Cursor::ResizeV,
            Some(3 | 5) => Cursor::ResizeH,
            Some(0 | 8) => Cursor::ResizeNwSe,
            Some(_) => Cursor::ResizeNeSw,
            None => Cursor::Arrow,
        }
    }
    fn busy(&self) -> bool {
        self.drag.is_some()
    }
}

/// Type on a Path tool (Shift+T): click a path to put type on it; typing goes there.
#[derive(Default)]
pub struct PathTypeTool;

impl Tool for PathTypeTool {
    fn id(&self) -> &'static str {
        "typeOnPath"
    }
    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        if ev.kind != PointerKind::Up {
            return vec![];
        }
        let Some((_, id)) = cx.hit(ev.pos) else { return vec![] };
        let Some(it) = cx.doc.item(id) else { return vec![] };
        match &it.content {
            designcraft_doc::Content::Unassigned => vec![Action::Exec("type.onPath".into(), json!({"id": id.0})), Action::SwitchTool("type".into())],
            _ => vec![],
        }
    }
    fn cursor(&self, _cx: &ToolContext, _p: Point, _m: Mods) -> Cursor {
        Cursor::Text
    }
}

struct GapDrag {
    vertical: bool,
    a: f64,
    z: f64,
    cross_lo: f64,
    cross_hi: f64,
    min_delta: f64,
    max_delta: f64,
    x_edges: [bool; 3],
    y_edges: [bool; 3],
    before: Vec<designcraft_doc::ItemId>,
    after: Vec<designcraft_doc::ItemId>,
    exclude: Vec<designcraft_doc::ItemId>,
}

impl GapDrag {
    fn from_doc(doc: &designcraft_doc::Document, sr: designcraft_doc::SpreadRef, p: Point, adjacent_only: bool) -> Option<Self> {
        let g = doc.find_gap_in(sr, p, adjacent_only)?;
        let mut exclude = Vec::with_capacity(g.before.len() + g.after.len());
        exclude.extend_from_slice(&g.before);
        exclude.extend_from_slice(&g.after);
        let (min_delta, max_delta) = g.delta_bounds(doc);
        let flags = [!g.before.is_empty(), !g.before.is_empty() && !g.after.is_empty(), !g.after.is_empty()];
        let (x_edges, y_edges) = if g.vertical { (flags, [false; 3]) } else { ([false; 3], flags) };
        Some(Self {
            vertical: g.vertical,
            a: g.a,
            z: g.z,
            cross_lo: g.cross_lo,
            cross_hi: g.cross_hi,
            min_delta,
            max_delta,
            x_edges,
            y_edges,
            before: g.before,
            after: g.after,
            exclude,
        })
    }

    /// Current gap rectangle in spread coordinates, reflecting any live preview resize in `doc`.
    fn current_rect(&self, doc: &designcraft_doc::Document) -> Rect {
        let a = if self.before.is_empty() {
            self.a
        } else {
            let mut edge = f64::NEG_INFINITY;
            for id in &self.before {
                if let Some(it) = doc.item(*id) {
                    let b = it.bounds();
                    edge = edge.max(if self.vertical { b.x1 } else { b.y1 });
                }
            }
            if edge.is_finite() { edge } else { self.a }
        };
        let z = if self.after.is_empty() {
            self.z
        } else {
            let mut edge = f64::INFINITY;
            for id in &self.after {
                if let Some(it) = doc.item(*id) {
                    let b = it.bounds();
                    edge = edge.min(if self.vertical { b.x0 } else { b.y0 });
                }
            }
            if edge.is_finite() { edge } else { self.z }
        };
        let z = z.max(a);
        if self.vertical { Rect::new(a, self.cross_lo, z, self.cross_hi) } else { Rect::new(self.cross_lo, a, self.cross_hi, z) }
    }
}

/// Gap tool (U): drag the space between objects (or between an object and the page edge); all
/// aligned objects on both sides of the unobstructed gap resize so the gap moves. Hold Shift to
/// resize only the items directly beside the pointer.
#[derive(Default)]
pub struct GapTool {
    /// Spread, its spread → canvas transform and the press point in spread coordinates.
    start: Option<(designcraft_doc::SpreadRef, designcraft_geom::Affine, Point)>,
    gap_full: Option<GapDrag>,
    gap_local: Option<GapDrag>,
    /// Pre-drag document snapshot so snapping always matches the geometry `Session::preview`
    /// restores before applying `gap.move` (including when Shift toggles mid-drag or on release).
    snapshot: Option<designcraft_doc::Document>,
    drag_shift: bool,
    active: bool,
    /// Set when a document switch preserves an active drag so `overlays`/`cursor` hide the old
    /// document's visuals and `Up` refreshes the preview even if a discarded drag on another
    /// document already updated `drag_shift`. Cleared only on `Down`, `Up`, or inactive clear.
    needs_refresh: bool,
    /// Last hovered canvas point and Shift state (for the gap highlight overlay).
    hover: Option<(Point, bool)>,
    guides: Vec<Overlay>,
}

impl GapTool {
    fn active_gap(&self) -> Option<&GapDrag> {
        if self.drag_shift { self.gap_local.as_ref() } else { self.gap_full.as_ref() }
    }

    fn preview_params(
        &mut self,
        cx: &ToolContext,
        sr: designcraft_doc::SpreadRef,
        xf: designcraft_geom::Affine,
        p: Point,
        ev: &PointerEvent,
    ) -> serde_json::Value {
        let mut d = (xf.inverse() * ev.pos) - p;
        self.drag_shift = ev.mods.shift;
        self.guides.clear();
        if !ev.mods.cmd
            && cx.snap.any()
            && let Some(gap) = self.active_gap()
        {
            let raw = if gap.vertical { d.x } else { d.y };
            let proposed = if gap.vertical {
                Rect::new(gap.a + raw, gap.cross_lo, gap.z + raw, gap.cross_hi)
            } else {
                Rect::new(gap.cross_lo, gap.a + raw, gap.cross_hi, gap.z + raw)
            };
            let snap_cx = ToolContext {
                doc: self.snapshot.as_ref().unwrap_or(cx.doc),
                selection: cx.selection,
                cache: cx.cache,
                layout: cx.layout,
                zoom: cx.zoom,
                layer: cx.layer,
                snap: cx.snap,
                unit: cx.unit,
                stroke_in_front: cx.stroke_in_front,
                loaded: cx.loaded,
            };
            let hit = crate::snap::snap(
                &snap_cx,
                crate::SnapRequest {
                    spread: sr,
                    gesture: crate::Gesture::Resize,
                    rect: proposed,
                    x_edges: gap.x_edges,
                    y_edges: gap.y_edges,
                    exclude: &gap.exclude,
                    exclude_guides: &[],
                    copying: false,
                    lengths: [None, None],
                    angle: None,
                    radius: 0.0,
                    pointer: p + d,
                },
            );
            let snap_delta = if gap.vertical { hit.delta.x } else { hit.delta.y };
            let snapped = raw + snap_delta;
            if snap_delta.is_finite() && snapped >= gap.min_delta - 1e-6 && snapped <= gap.max_delta + 1e-6 {
                if gap.vertical {
                    d.x = snapped;
                } else {
                    d.y = snapped;
                }
                self.guides = hit.guides;
            }
        }
        let mut params = serde_json::json!({"spread": crate::spread_json(sr), "at": [p.x, p.y], "dx": d.x, "dy": d.y});
        if ev.mods.shift {
            params["adjacentOnly"] = serde_json::json!(true);
        }
        params
    }
}

impl Tool for GapTool {
    fn id(&self) -> &'static str {
        "gap"
    }

    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        match ev.kind {
            PointerKind::Move => {
                self.hover = Some((ev.pos, ev.mods.shift));
                vec![]
            }
            PointerKind::Down => {
                self.guides.clear();
                self.start = None;
                self.gap_full = None;
                self.gap_local = None;
                self.snapshot = None;
                self.drag_shift = ev.mods.shift;
                self.needs_refresh = false;
                self.hover = Some((ev.pos, ev.mods.shift));
                if let Some((sr, p)) = cx.layout.spread_at(ev.pos)
                    && let Some(full) = GapDrag::from_doc(cx.doc, sr, p, false)
                {
                    self.start = Some((sr, cx.layout.xf(sr), p));
                    self.gap_local = GapDrag::from_doc(cx.doc, sr, p, true);
                    self.gap_full = Some(full);
                }
                self.active = false;
                vec![]
            }
            PointerKind::Drag => {
                let Some((sr, xf, p)) = self.start else { return vec![] };
                let d = (xf.inverse() * ev.pos) - p;
                let mut out = vec![];
                if !self.active {
                    if d.hypot() < cx.tol(2.0) {
                        return vec![];
                    }
                    self.active = true;
                    self.snapshot = Some(cx.doc.clone());
                    out.push(Action::Begin("Move Gap".into()));
                }
                let params = self.preview_params(cx, sr, xf, p, ev);
                out.push(Action::Preview("gap.move".into(), params));
                out
            }
            PointerKind::Up => {
                let mut out = vec![];
                if self.active
                    && (ev.mods.shift != self.drag_shift || self.needs_refresh)
                    && let Some((sr, xf, p)) = self.start
                {
                    let params = self.preview_params(cx, sr, xf, p, ev);
                    out.push(Action::Preview("gap.move".into(), params));
                }
                self.start = None;
                self.gap_full = None;
                self.gap_local = None;
                self.snapshot = None;
                self.needs_refresh = false;
                self.guides.clear();
                self.hover = Some((ev.pos, ev.mods.shift));
                if std::mem::take(&mut self.active) {
                    out.push(Action::Commit);
                }
                out
            }
            _ => vec![],
        }
    }

    fn overlays(&self, cx: &ToolContext) -> Vec<Overlay> {
        if self.needs_refresh {
            return vec![];
        }
        let mut out = Vec::with_capacity(self.guides.len() + 1);
        if let Some((sr, xf, _)) = self.start {
            if let Some(gap) = self.active_gap() {
                let rot = cx.layout.slot(sr).map_or(0, |s| s.rotation);
                let rect = xf.transform_rect_bbox(gap.current_rect(cx.doc));
                out.push(Overlay::GapArea { rect, vertical: gap.vertical ^ (rot % 2 == 1) });
            }
        } else if let Some((pos, shift)) = self.hover
            && let Some((sr, sp)) = cx.layout.spread_at(pos)
            && let Some(gap) = cx.doc.find_gap_in(sr, sp, shift)
        {
            let rot = cx.layout.slot(sr).map_or(0, |s| s.rotation);
            let rect = cx.layout.xf(sr).transform_rect_bbox(gap.rect());
            out.push(Overlay::GapArea { rect, vertical: gap.vertical ^ (rot % 2 == 1) });
        }
        out.extend(self.guides.iter().cloned());
        out
    }

    fn cursor(&self, cx: &ToolContext, p: Point, mods: Mods) -> Cursor {
        if self.needs_refresh {
            return Cursor::Crosshair;
        }
        if let Some((sr, _, _)) = self.start {
            if let Some(gap) = self.active_gap() {
                let rot = cx.layout.slot(sr).map_or(0, |s| s.rotation);
                return if gap.vertical ^ (rot % 2 == 1) { Cursor::ResizeH } else { Cursor::ResizeV };
            }
        } else if let Some((sr, sp)) = cx.layout.spread_at(p)
            && let Some(gap) = cx.doc.find_gap_in(sr, sp, mods.shift)
        {
            let rot = cx.layout.slot(sr).map_or(0, |s| s.rotation);
            return if gap.vertical ^ (rot % 2 == 1) { Cursor::ResizeH } else { Cursor::ResizeV };
        }
        Cursor::Crosshair
    }

    fn busy(&self) -> bool {
        self.active
    }

    fn clear_document_gesture(&mut self) -> bool {
        if self.active {
            self.needs_refresh = true;
        } else {
            self.start = None;
            self.gap_full = None;
            self.gap_local = None;
            self.snapshot = None;
            self.needs_refresh = false;
        }
        self.guides.clear();
        self.hover = None;
        false
    }
}

/// Content Collector (B): click objects to put copies on the conveyor. Content Placer: click to
/// place the next collected object there.
pub struct ConveyorTool {
    placer: bool,
}

impl ConveyorTool {
    pub fn new(placer: bool) -> Self {
        Self { placer }
    }
}

impl Tool for ConveyorTool {
    fn id(&self) -> &'static str {
        if self.placer { "contentPlacer" } else { "contentCollector" }
    }

    fn pointer(&mut self, cx: &ToolContext, ev: &PointerEvent) -> Vec<Action> {
        if ev.kind != PointerKind::Down {
            return vec![];
        }
        if self.placer {
            let Some((sr, p)) = cx.layout.spread_at(ev.pos) else { return vec![] };
            return vec![Action::Exec("conveyor.place".into(), json!({"spread": crate::spread_json(sr), "x": p.x, "y": p.y, "keep": ev.mods.alt}))];
        }
        match cx.hit(ev.pos) {
            Some((_, id)) => vec![Action::Exec("conveyor.collect".into(), json!({"ids": [id.0]}))],
            None => vec![],
        }
    }

    fn cursor(&self, _cx: &ToolContext, _p: Point, _m: Mods) -> Cursor {
        Cursor::Crosshair
    }
}
