//! The table cursor of Table › Create Table without a text caret: a drag on a spread draws the new
//! table's frame, and a click makes one of a default size at the click point. Enter makes one of
//! that size at the pointer when it is over a page, else at the top-left margin corner of the page
//! under the view centre. Each runs one `table.insert {rect, spread, …}`. Esc, a tool change,
//! another document or a second Create Table disarms it without an edit.

use super::{CanvasLayout, DesignApp, Point, Pos2, Rect, Stroke, Tokens, Xf, json, pos2, vec2};
use designcraft_doc::SpreadRef;
use serde_json::Value;

/// A press that moves less than this many screen pixels is a click.
const CLICK_PX: f32 = 4.0;
/// A clicked table's size per column and its least height per row, in points (spec, open question 6).
const CLICK_COLUMN_PT: f64 = 72.0;
const CLICK_ROW_PT: f64 = 18.0;

/// A clicked table's row height: at least [`CLICK_ROW_PT`], and enough for the top and bottom insets and one line of the
/// paragraph style of each cell `table.insert` makes with `params` (under the table style they take), so the rows fit
/// the frame made for them.
pub(super) fn click_row_height(doc: &designcraft_doc::Document, params: &Value, header: usize, footer: usize, cols: usize) -> f64 {
    // A point to spare, so rounding in composition never pushes the last row out.
    let row = designcraft_engine::cmd::table::insert_row_height(doc, params, header, footer, cols) + 1.0;
    if row.is_finite() { row.ceil().max(CLICK_ROW_PT) } else { CLICK_ROW_PT }
}

/// The armed table cursor (UI state only).
#[derive(Clone, Debug)]
pub struct TableCursor {
    /// `table.insert`'s parameters from the Create Table dialog, without `rect` and `spread`.
    pub params: Value,
    /// The document it was armed in.
    pub doc: u64,
    /// The tool active when it was armed: another tool disarms it.
    pub tool: String,
    /// The press in progress: its pane, the spread it started on and the point there (spread coordinates, so a
    /// scroll or zoom during the drag keeps it), and where the pointer is (screen).
    pub drag: Option<(u8, SpreadRef, Point, Pos2)>,
}

/// Arm the table cursor with the dialog's `table.insert` parameters, and say so in the status bar and the live region.
pub(crate) fn arm(app: &mut DesignApp, params: Value) -> Result<(), String> {
    let doc = app.session.active().map(|st| st.uid).ok_or("no document open")?;
    let tool = app.session.tool_id().to_string();
    app.ui.table_cursor = Some(TableCursor { params, doc, tool, drag: None });
    let text =
        crate::i18n::tr(&app.ui.language, "Drag to draw the table, press Enter to place it at the pointer, or press Esc to cancel.").to_string();
    app.status_announced(text);
    Ok(())
}

/// Disarm the table cursor without an edit, and say so in the status bar and the live region.
pub(crate) fn disarm(app: &mut DesignApp) {
    if app.ui.table_cursor.take().is_some() {
        let text = crate::i18n::tr(&app.ui.language, "Create Table canceled.").to_string();
        app.status_announced(text);
    }
}

/// The pointer, Enter and Esc while the table cursor is armed. True when it took this pass's input (the tools see none
/// of it).
pub(super) fn handle(app: &mut DesignApp, ui: &mut egui::Ui, resp: &egui::Response, rect: Rect, xf: &Xf) -> bool {
    let Some(mut tc) = app.ui.table_cursor.clone() else { return false };
    let held = tc.drag.is_some_and(|d| d.0 == app.pane);
    if app.session.active().is_none_or(|st| st.uid != tc.doc) || app.session.tool_id() != tc.tool {
        disarm(app);
        return false;
    }
    if !super::input::modal_open(app) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        disarm(app);
        return true;
    }
    // A quarter-turned view's rectangle is unrotated: the visible bounds are the response's.
    let in_view = |o: Pos2| if xf.rot == 0 { rect.contains(o) } else { resp.rect.contains(o) };
    // Enter, with the canvas holding the keyboard and no press under way, places a table of the click size.
    let canvas_keys = !super::input::modal_open(app) && super::input::keyboard_pane(app) && ui.memory(|m| m.focused().is_none_or(|f| f == resp.id));
    if tc.drag.is_none()
        && canvas_keys
        && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.is_none())
        && let Some(at) = keyboard_point(app, xf, resp.hover_pos().filter(|p| in_view(*p)))
    {
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        if let Some(r) = app.session.active().map(|st| click_rect(&st.doc, at.1, &tc.params)) {
            place(app, at.0, r, &tc.params);
        }
        return true;
    }
    let (pressed, released, origin, latest) = ui.input(|i| {
        (i.pointer.primary_pressed(), i.pointer.primary_released() || !i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.latest_pos())
    });
    // A click whose press and release arrive in one pass has no press origin left.
    let origin = origin.or_else(|| super::input::recent_primary_press(ui));
    if tc.drag.is_none()
        && pressed
        && resp.hovered()
        && let Some(o) = origin.filter(|o| in_view(*o))
        && let Some((spread, at)) = app.session.active().and_then(|st| CanvasLayout::new(&st.doc, st.editing_parents).spread_at(xf.to_canvas(o)))
    {
        tc.drag = Some((app.pane, spread, at, o));
    }
    let Some((pane, spread, start, mut end)) = tc.drag.filter(|d| d.0 == app.pane) else {
        app.ui.table_cursor = Some(tc);
        return true;
    };
    // A release ends the gesture where the button came up, not where the pointer moved after it.
    let (released, release) = ui.input(|i| gesture_release(&i.events, held, released));
    if let Some(p) = release.or(latest).filter(|p| p.is_finite()) {
        end = p;
    }
    if !released {
        tc.drag = Some((pane, spread, start, end));
        app.ui.table_cursor = Some(tc);
        return true;
    }
    tc.drag = None;
    app.ui.table_cursor = Some(tc.clone());
    let Some(r) = spread_rect(app, xf, (spread, start), end, &tc.params) else { return true };
    place(app, spread, r, &tc.params);
    true
}

/// Run `table.insert` with the armed `params` for frame `r` on `spread`, and disarm on success.
fn place(app: &mut DesignApp, spread: SpreadRef, r: [f64; 4], params: &Value) {
    let mut params = params.clone();
    if let Some(p) = params.as_object_mut() {
        p.insert("rect".into(), json!(r));
        p.insert("spread".into(), json!(spread));
    }
    match app.run("table.insert", params) {
        Ok(_) => app.ui.table_cursor = None,
        // Still armed: the next try may work, Esc gives up.
        Err(e) => app.status_announced(e),
    }
}

/// Where Enter places the table, as a spread and a point in it: the pointer (screen point `pointer`, when over the
/// canvas) if it is over a page, else the top-left margin corner of the page under the view centre.
fn keyboard_point(app: &DesignApp, xf: &Xf, pointer: Option<Pos2>) -> Option<(SpreadRef, Point)> {
    let st = app.session.active()?;
    let layout = CanvasLayout::new(&st.doc, st.editing_parents);
    if let Some(c) = pointer.map(|p| xf.to_canvas(p))
        && let Some((spread, _)) = layout.page_at(&st.doc, c)
    {
        return Some((spread, layout.to_spread(spread, c)));
    }
    let (spread, page) = super::current_spread_page(app)?;
    let m = st.doc.spread(spread)?.pages.get(page)?.margin_rect();
    Some((spread, Point::new(m.x0, m.y0)))
}

/// The frame of a table of the click size with its top left at spread point `a`.
fn click_rect(doc: &designcraft_doc::Document, a: Point, params: &Value) -> [f64; 4] {
    let n = |key: &str, default: f64| params.get(key).and_then(Value::as_f64).unwrap_or(default).max(0.0);
    let (header, footer) = (n("headerRows", 0.0), n("footerRows", 0.0));
    let rows = n("rows", 4.0).max(1.0) + header + footer;
    let cols = n("cols", 4.0).max(1.0);
    let row = click_row_height(doc, params, header as usize, footer as usize, cols as usize);
    [a.x, a.y, a.x + cols * CLICK_COLUMN_PT, a.y + rows * row]
}

/// Whether a pass with `events` ends the gesture's press (`held`: the press came in an earlier pass; `released`: egui
/// saw the button come up, or it is no longer down), and where the button came up. A pass can carry the held press's
/// release and then a new press, as on the canvas tools' path: that release ends the gesture, at its own position.
pub(super) fn gesture_release(events: &[egui::Event], held: bool, released: bool) -> (bool, Option<Pos2>) {
    if held && let (Some(at), _) = super::input::primary_release_before_press(events) {
        return (true, Some(at));
    }
    (released, if released { super::input::primary_release_pos(events) } else { None })
}

/// Where the press that started at point `a` of `spread` shows on screen now.
fn start_on_screen(app: &DesignApp, xf: &Xf, (spread, a): (SpreadRef, Point)) -> Option<Pos2> {
    let st = app.session.active()?;
    Some(xf.to_screen(CanvasLayout::new(&st.doc, st.editing_parents).to_canvas(spread, a)))
}

/// The frame a press from point `a` of `spread` to `end` (screen) asks for, in that spread's coordinates: the dragged
/// rectangle, or for a click a table of the default size with its top left at the click.
fn spread_rect(app: &DesignApp, xf: &Xf, (spread, a): (SpreadRef, Point), end: Pos2, params: &Value) -> Option<[f64; 4]> {
    let st = app.session.active()?;
    let layout = CanvasLayout::new(&st.doc, st.editing_parents);
    let start = xf.to_screen(layout.to_canvas(spread, a));
    if (end - start).length() < CLICK_PX {
        return Some(click_rect(&st.doc, a, params));
    }
    let b = layout.to_spread(spread, xf.to_canvas(end));
    Some([a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)])
}

/// The pointer over the canvas: the crosshair while the table cursor is armed, else the tool's cursor `c`.
pub(super) fn cursor(app: &DesignApp, c: designcraft_tools::Cursor) -> designcraft_tools::Cursor {
    if app.ui.table_cursor.is_some() { designcraft_tools::Cursor::Crosshair } else { c }
}

/// While dragging with the armed cursor, the dashed frame with its size beside it, so colour is not the only sign.
pub(super) fn draw(app: &DesignApp, painter: &egui::Painter, xf: &Xf) {
    let Some(tc) = app.ui.table_cursor.as_ref() else { return };
    let Some((pane, spread, at, end)) = tc.drag else { return };
    let Some(start) = start_on_screen(app, xf, (spread, at)).filter(|s| pane == app.pane && (end - *s).length() >= CLICK_PX) else { return };
    let tok = Tokens::get(painter.ctx());
    let r = Rect::from_two_pos(start, end);
    let stroke = Stroke::new(1.0, tok.accent);
    for (a, b) in
        [(r.left_top(), r.right_top()), (r.right_top(), r.right_bottom()), (r.right_bottom(), r.left_bottom()), (r.left_bottom(), r.left_top())]
    {
        super::page_decor::dashed(painter, a, b, stroke, 4.0, 3.0);
    }
    let Some(st) = app.session.active() else { return };
    let Some([x0, y0, x1, y1]) = spread_rect(app, xf, (spread, at), end, &tc.params) else { return };
    let units = &st.doc.settings;
    let w = designcraft_geom::units::format_measure_prec(x1 - x0, units.horizontal_units, 2);
    let h = designcraft_geom::units::format_measure_prec(y1 - y0, units.vertical_units, 2);
    let g = painter.layout_no_wrap(format!("{w} × {h}"), egui::FontId::proportional(11.0), tok.readout_text);
    let at = pos2(r.max.x, r.max.y) + vec2(10.0, 10.0);
    let label = Rect::from_min_size(at, g.size() + vec2(10.0, 6.0));
    painter.rect_filled(label, 3.0, tok.readout_bg);
    painter.galley(label.min + vec2(5.0, 3.0), g, tok.readout_text);
}
