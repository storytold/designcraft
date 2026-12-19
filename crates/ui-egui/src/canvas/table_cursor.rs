//! The table cursor of Table › Create Table without a text caret: a drag on a spread draws the new
//! table's frame, and a click makes one of a default size at the click point. Both run one
//! `table.insert {rect, spread, …}`. Esc, a tool change, another document or a second Create
//! Table disarms it without an edit.

use super::{CanvasLayout, DesignApp, Pos2, Rect, Stroke, Tokens, Xf, json, pos2, vec2};
use serde_json::Value;

/// A press that moves less than this many screen pixels is a click.
const CLICK_PX: f32 = 4.0;
/// A clicked table's size per column and per row, in points (spec, open question 6).
const CLICK_COLUMN_PT: f64 = 72.0;
const CLICK_ROW_PT: f64 = 18.0;

/// The armed table cursor (UI state only).
#[derive(Clone, Debug)]
pub struct TableCursor {
    /// `table.insert`'s parameters from the Create Table dialog, without `rect` and `spread`.
    pub params: Value,
    /// The document it was armed in.
    pub doc: u64,
    /// The tool active when it was armed: another tool disarms it.
    pub tool: String,
    /// The press in progress: its pane, where it started and where the pointer is (screen).
    pub drag: Option<(u8, Pos2, Pos2)>,
}

/// Arm the table cursor with the dialog's `table.insert` parameters, and say so in the status bar (the live region).
pub(crate) fn arm(app: &mut DesignApp, params: Value) {
    let Some(doc) = app.session.active().map(|st| st.uid) else { return };
    let tool = app.session.tool_id().to_string();
    app.ui.table_cursor = Some(TableCursor { params, doc, tool, drag: None });
    let text = crate::i18n::tr(&app.ui.language, "Drag to draw the table, or press Esc to cancel.").to_string();
    app.status(text);
}

/// Disarm the table cursor without an edit.
pub(crate) fn disarm(app: &mut DesignApp) {
    if app.ui.table_cursor.take().is_some() {
        let text = crate::i18n::tr(&app.ui.language, "Create Table canceled.").to_string();
        app.status(text);
    }
}

/// The pointer and Esc while the table cursor is armed. True when it took this pass's input (the tools see none of it).
pub(super) fn handle(app: &mut DesignApp, ui: &mut egui::Ui, resp: &egui::Response, rect: Rect, xf: &Xf) -> bool {
    let Some(mut tc) = app.ui.table_cursor.clone() else { return false };
    if app.session.active().is_none_or(|st| st.uid != tc.doc) || app.session.tool_id() != tc.tool {
        disarm(app);
        return false;
    }
    if !super::input::modal_open(app) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        disarm(app);
        return true;
    }
    let (pressed, released, origin, latest) = ui.input(|i| {
        (i.pointer.primary_pressed(), i.pointer.primary_released() || !i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.latest_pos())
    });
    if tc.drag.is_none()
        && pressed
        && resp.hovered()
        && let Some(o) = origin.filter(|o| rect.contains(*o))
    {
        tc.drag = Some((app.pane, o, o));
    }
    let Some((pane, start, mut end)) = tc.drag.filter(|d| d.0 == app.pane) else {
        app.ui.table_cursor = Some(tc);
        return true;
    };
    if let Some(p) = latest.filter(|p| p.is_finite()) {
        end = p;
    }
    if !released {
        tc.drag = Some((pane, start, end));
        app.ui.table_cursor = Some(tc);
        return true;
    }
    tc.drag = None;
    app.ui.table_cursor = Some(tc.clone());
    let Some((spread, r)) = spread_rect(app, xf, start, end, &tc.params) else { return true };
    let mut params = tc.params.clone();
    if let Some(p) = params.as_object_mut() {
        p.insert("rect".into(), json!(r));
        p.insert("spread".into(), json!(spread));
    }
    match app.run("table.insert", params) {
        Ok(_) => app.ui.table_cursor = None,
        // Still armed: the next drag tries again, Esc gives up.
        Err(e) => app.status(e),
    }
    true
}

/// The frame a press from `start` to `end` (screen) asks for: the dragged rectangle, or for a click a table of the
/// default size with its top left at the click; in the coordinates of the spread under `start`.
fn spread_rect(app: &DesignApp, xf: &Xf, start: Pos2, end: Pos2, params: &Value) -> Option<(designcraft_doc::SpreadRef, [f64; 4])> {
    let st = app.session.active()?;
    let layout = CanvasLayout::new(&st.doc, st.editing_parents);
    let (spread, a) = layout.spread_at(xf.to_canvas(start))?;
    if (end - start).length() < CLICK_PX {
        let n = |key: &str, default: f64| params.get(key).and_then(Value::as_f64).unwrap_or(default).max(0.0);
        let rows = n("rows", 4.0).max(1.0) + n("headerRows", 0.0) + n("footerRows", 0.0);
        let cols = n("cols", 4.0).max(1.0);
        return Some((spread, [a.x, a.y, a.x + cols * CLICK_COLUMN_PT, a.y + rows * CLICK_ROW_PT]));
    }
    let b = layout.to_spread(spread, xf.to_canvas(end));
    Some((spread, [a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)]))
}

/// The armed cursor's crosshair, and while dragging the dashed frame with its size beside it, so colour is not the only
/// sign. Drawn after the canvas sets the tool's cursor, which this one replaces.
pub(super) fn draw(app: &DesignApp, ui: &egui::Ui, painter: &egui::Painter, xf: &Xf, hovered: bool) {
    let Some(tc) = app.ui.table_cursor.as_ref() else { return };
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    let Some((pane, start, end)) = tc.drag else { return };
    if pane != app.pane || (end - start).length() < CLICK_PX {
        return;
    }
    let tok = Tokens::get(painter.ctx());
    let r = Rect::from_two_pos(start, end);
    let stroke = Stroke::new(1.0, tok.accent);
    for (a, b) in
        [(r.left_top(), r.right_top()), (r.right_top(), r.right_bottom()), (r.right_bottom(), r.left_bottom()), (r.left_bottom(), r.left_top())]
    {
        super::page_decor::dashed(painter, a, b, stroke, 4.0, 3.0);
    }
    let Some(st) = app.session.active() else { return };
    let Some((_, [x0, y0, x1, y1])) = spread_rect(app, xf, start, end, &tc.params) else { return };
    let units = &st.doc.settings;
    let w = designcraft_geom::units::format_measure_prec(x1 - x0, units.horizontal_units, 2);
    let h = designcraft_geom::units::format_measure_prec(y1 - y0, units.vertical_units, 2);
    let g = painter.layout_no_wrap(format!("{w} × {h}"), egui::FontId::proportional(11.0), tok.readout_text);
    let at = pos2(r.max.x, r.max.y) + vec2(10.0, 10.0);
    let label = Rect::from_min_size(at, g.size() + vec2(10.0, 6.0));
    painter.rect_filled(label, 3.0, tok.readout_bg);
    painter.galley(label.min + vec2(5.0, 3.0), g, tok.readout_text);
}
